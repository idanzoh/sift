//! The search engine: parses the query, fans it out to registered providers, applies the query
//! AST/filters to provider results that do not filter themselves, merges by score, computes Top
//! Hit, sections and facets, and applies paging (Show More / Show All) with request cancellation.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::kind::{kind_label, kind_matches};
use crate::model::{
    ResultCategory, ResultItem, SearchFacet, SearchResponse, SearchSection,
};
use crate::paths::known_scope_prefix;
use crate::provider::{ProviderContext, ProviderQueryOptions, ResultProvider};
use crate::query::{
    DateField, ParsedQuery, QueryAtom, QueryExpr, QueryFilter, SearchQuery, SizeRange,
};
use crate::rank::TOP_HIT_MIN_SCORE;
use crate::text::{fold, text_contains};

const HARD_MAX_RESULTS: usize = 50;
const MAX_PAGE_OPTION_RESULTS: usize = 200;
const MAX_FETCH_RESULTS: usize = 200;

/// Paging/filter options for the extended `search_page` command (Show More / Show All).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchOptions {
    /// Page size override (None = `config.search.maxResults`). Clamped to 1..=200.
    pub limit: Option<usize>,
    /// Rows to skip (Show More accumulates limit, or uses offset).
    pub offset: usize,
    /// Facet/category filter id (canonical kind like `pdf` or `ResultCategory` like `document`).
    pub category: Option<String>,
}

pub struct SearchEngine {
    providers: Vec<Box<dyn ResultProvider>>,
    hard_max_results: usize,
}

impl Default for SearchEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchEngine {
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
            hard_max_results: HARD_MAX_RESULTS,
        }
    }

    /// Register a provider. Later registrations with the same id are ignored.
    pub fn register(&mut self, provider: Box<dyn ResultProvider>) {
        if self.providers.iter().any(|p| p.id() == provider.id()) {
            log::warn!("provider '{}' is already registered; ignoring duplicate", provider.id());
            return;
        }
        self.providers.push(provider);
    }

    /// Register `provider`, replacing any previously registered provider with the same id.
    pub fn replace(&mut self, provider: Box<dyn ResultProvider>) {
        self.unregister(provider.id());
        self.providers.push(provider);
    }

    /// Remove and return the provider with `id`, if present.
    pub fn unregister(&mut self, id: &str) -> Option<Box<dyn ResultProvider>> {
        let pos = self.providers.iter().position(|p| p.id() == id)?;
        Some(self.providers.remove(pos))
    }

    /// Drop every provider whose id does not satisfy `keep`. Returns the removed providers.
    pub fn retain_providers(&mut self, keep: impl Fn(&str) -> bool) -> Vec<Box<dyn ResultProvider>> {
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(self.providers.len());
        for provider in self.providers.drain(..) {
            if keep(provider.id()) {
                kept.push(provider);
            } else {
                removed.push(provider);
            }
        }
        self.providers = kept;
        removed
    }

    pub fn provider_ids(&self) -> Vec<&str> {
        self.providers.iter().map(|p| p.id()).collect()
    }

    pub fn clear_providers(&mut self) {
        self.providers.clear();
    }

    /// Run a search for `raw`. Returns a complete `SearchResponse` (empty items for empty input).
    pub fn search(&self, request_id: u64, raw: &str, config: &AppConfig) -> SearchResponse {
        self.search_with_options(request_id, raw, config, &SearchOptions::default(), None)
    }

    /// Extended search supporting paging/options and stale-request cancellation. `cancel` is
    /// polled between provider calls and before paging; when it returns `true` the response is
    /// marked `cancelled` with no items.
    pub fn search_with_options(
        &self,
        request_id: u64,
        raw: &str,
        config: &AppConfig,
        options: &SearchOptions,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> SearchResponse {
        let started = Instant::now();
        let cancelled = || cancel.is_some_and(|f| f());
        let parsed = ParsedQuery::parse(raw);
        if parsed.is_empty() {
            return SearchResponse {
                request_id,
                query: raw.to_string(),
                items: Vec::new(),
                elapsed_ms: elapsed_ms(started),
                is_partial: false,
                total_candidates: 0,
                facets: Vec::new(),
                sections: Vec::new(),
                top_hit_id: None,
                cancelled: false,
                warnings: parsed.warnings.clone(),
            };
        }
        if cancelled() {
            return cancelled_response(request_id, raw, &parsed, started);
        }

        let default_limit = (config.search.max_results as usize).clamp(1, self.hard_max_results);
        let page_limit = options
            .limit
            .unwrap_or(default_limit)
            .clamp(1, MAX_PAGE_OPTION_RESULTS);
        let offset = options.offset.min(MAX_FETCH_RESULTS);
        let fetch_limit = (offset + page_limit).clamp(1, MAX_FETCH_RESULTS);

        let query = search_query_from_parsed(&parsed, fetch_limit);
        let ctx = ProviderContext { config, request_id };
        let provider_options = ProviderQueryOptions {
            offset: 0,
            limit: Some(fetch_limit),
            category: options.category.clone(),
        };

        let mut merged: Vec<ResultItem> = Vec::new();
        let mut facets: BTreeMap<String, SearchFacet> = BTreeMap::new();
        let mut total_candidates = 0usize;
        let mut any_partial = false;

        for provider in &self.providers {
            if cancelled() {
                return cancelled_response(request_id, raw, &parsed, started);
            }
            let self_filters = provider.filters_itself();
            let provider_result = provider.query_with_options(&ctx, &query, &provider_options);
            any_partial |= provider_result.is_partial;

            let mut produced = 0usize;
            for item in provider_result.items {
                if let Some(category) = options.category.as_deref() {
                    if !item_matches_category_option(&item, category) {
                        continue;
                    }
                }
                if !self_filters && !item_matches_provider_expr(&parsed.expr, &item) {
                    continue;
                }
                if !self_filters {
                    add_item_facet(&mut facets, &item);
                }
                produced += 1;
                merged.push(item);
            }
            // Self-filtering providers report exact totals/facets over all matched candidates.
            if !provider_result.facets.is_empty() {
                for facet in provider_result.facets {
                    merge_facet(&mut facets, facet);
                }
            }
            let provider_total = provider_result
                .total_matches
                .unwrap_or(produced)
                .max(produced);
            total_candidates += provider_total;
        }

        if cancelled() {
            return cancelled_response(request_id, raw, &parsed, started);
        }

        // Stable score ordering (providers own their scores).
        merged.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Top Hit rule: first non-web item with a strong enough score; pinned to the front.
        let mut top_hit_id: Option<String> = None;
        if let Some(pos) = merged.iter().position(|item| {
            item.category != ResultCategory::WebSearch
                && item.score >= TOP_HIT_MIN_SCORE
                && item.provider != "placeholder-web"
        }) {
            let mut item = merged.remove(pos);
            item.badge = Some("Top Hit".into());
            top_hit_id = Some(item.id.clone());
            merged.insert(0, item);
        }

        let all_facets: Vec<SearchFacet> = sorted_facets(facets);
        let total_before_paging = merged.len();
        let page: Vec<ResultItem> = merged.into_iter().skip(offset).take(page_limit).collect();
        let sections = build_sections(&page, &all_facets);
        let _ = total_before_paging;

        SearchResponse {
            request_id,
            query: raw.to_string(),
            items: page,
            elapsed_ms: elapsed_ms(started),
            is_partial: any_partial,
            total_candidates,
            facets: all_facets,
            sections,
            top_hit_id,
            cancelled: false,
            warnings: parsed.warnings,
        }
    }
}

fn cancelled_response(
    request_id: u64,
    raw: &str,
    parsed: &ParsedQuery,
    started: Instant,
) -> SearchResponse {
    SearchResponse {
        request_id,
        query: raw.to_string(),
        items: Vec::new(),
        elapsed_ms: elapsed_ms(started),
        is_partial: false,
        total_candidates: 0,
        facets: Vec::new(),
        sections: Vec::new(),
        top_hit_id: None,
        cancelled: true,
        warnings: parsed.warnings.clone(),
    }
}

/// Build a [`SearchQuery`] from a parsed query for providers/tests.
pub fn search_query_from_parsed(parsed: &ParsedQuery, limit: usize) -> SearchQuery {
    SearchQuery {
        raw: parsed.raw.clone(),
        text: parsed.text.clone(),
        terms: parsed.terms.clone(),
        phrases: parsed.phrases.clone(),
        exclusions: parsed.exclusions.clone(),
        filters: parsed.filters.clone(),
        expr: parsed.expr.clone(),
        limit,
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

// ---------------------------------------------------------------------------------------------
// Facets & sections
// ---------------------------------------------------------------------------------------------

fn merge_facet(facets: &mut BTreeMap<String, SearchFacet>, facet: SearchFacet) {
    match facets.get_mut(&facet.id) {
        Some(existing) => {
            existing.count += facet.count;
            if existing.label.is_empty() {
                existing.label = facet.label;
            }
            if existing.category.is_none() {
                existing.category = facet.category;
            }
        }
        None => {
            facets.insert(facet.id.clone(), facet);
        }
    }
}

fn add_item_facet(facets: &mut BTreeMap<String, SearchFacet>, item: &ResultItem) {
    let kind_id = item.metadata.get("kind").cloned().or_else(|| {
        item.metadata
            .get("ext")
            .and_then(|ext| ext.split(',').next())
            .map(|e| e.trim().to_string())
    });
    let id = kind_id
        .clone()
        .unwrap_or_else(|| item.category.as_str().to_string());
    let label = kind_id
        .as_deref()
        .map(|kind| kind_label(kind).to_string())
        .unwrap_or_else(|| section_for(item.category).title.to_string());
    let category = kind_id
        .as_deref()
        .and_then(crate::kind::info_for_kind)
        .map(|info| info.category)
        .unwrap_or(item.category);
    merge_facet(
        facets,
        SearchFacet {
            id,
            label,
            count: 1,
            category: Some(category),
        },
    );
}

fn sorted_facets(facets: BTreeMap<String, SearchFacet>) -> Vec<SearchFacet> {
    let mut out: Vec<SearchFacet> = facets.into_values().collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    out
}

struct SectionInfo {
    id: &'static str,
    title: &'static str,
    category: Option<ResultCategory>,
}

fn section_for(category: ResultCategory) -> SectionInfo {
    match category {
        ResultCategory::File | ResultCategory::Folder => SectionInfo {
            id: "files",
            title: "Files & Folders",
            category: None,
        },
        ResultCategory::Document => SectionInfo {
            id: "documents",
            title: "Documents",
            category: Some(ResultCategory::Document),
        },
        ResultCategory::Application => SectionInfo {
            id: "applications",
            title: "Applications",
            category: Some(ResultCategory::Application),
        },
        ResultCategory::SystemSetting => SectionInfo {
            id: "settings",
            title: "System Settings",
            category: Some(ResultCategory::SystemSetting),
        },
        ResultCategory::Calculation
        | ResultCategory::UnitConversion
        | ResultCategory::CurrencyConversion => SectionInfo {
            id: "calculations",
            title: "Calculations",
            category: None,
        },
        ResultCategory::Stock => SectionInfo {
            id: "stocks",
            title: "Stocks",
            category: Some(ResultCategory::Stock),
        },
        ResultCategory::WebSearch => SectionInfo {
            id: "web",
            title: "Web",
            category: Some(ResultCategory::WebSearch),
        },
        ResultCategory::Email => SectionInfo {
            id: "email",
            title: "Mail",
            category: Some(ResultCategory::Email),
        },
        ResultCategory::Contact => SectionInfo {
            id: "contacts",
            title: "Contacts",
            category: Some(ResultCategory::Contact),
        },
        ResultCategory::CalendarEvent => SectionInfo {
            id: "events",
            title: "Events",
            category: Some(ResultCategory::CalendarEvent),
        },
        ResultCategory::Reminder => SectionInfo {
            id: "reminders",
            title: "Reminders",
            category: Some(ResultCategory::Reminder),
        },
        ResultCategory::Note => SectionInfo {
            id: "notes",
            title: "Notes",
            category: Some(ResultCategory::Note),
        },
        ResultCategory::Message => SectionInfo {
            id: "messages",
            title: "Messages",
            category: Some(ResultCategory::Message),
        },
        ResultCategory::Music => SectionInfo {
            id: "music",
            title: "Music",
            category: Some(ResultCategory::Music),
        },
        ResultCategory::Clipboard => SectionInfo {
            id: "clipboard",
            title: "Clipboard",
            category: Some(ResultCategory::Clipboard),
        },
        ResultCategory::QuickKey | ResultCategory::Command | ResultCategory::Snippet => {
            SectionInfo {
                id: "actions",
                title: "Actions",
                category: None,
            }
        }
        ResultCategory::Dictionary => SectionInfo {
            id: "dictionary",
            title: "Dictionary",
            category: Some(ResultCategory::Dictionary),
        },
        ResultCategory::Window | ResultCategory::BrowserTab => SectionInfo {
            id: "windows",
            title: "Windows & Tabs",
            category: None,
        },
        ResultCategory::Other => SectionInfo {
            id: "other",
            title: "Other",
            category: Some(ResultCategory::Other),
        },
    }
}

fn filters_to_section(category: Option<ResultCategory>, facet_id: &str) -> &'static str {
    if let Some(category) = category {
        return section_for(category).id;
    }
    if let Some(category) = ResultCategory::parse(facet_id) {
        return section_for(category).id;
    }
    match facet_id {
        "pdf" | "document" | "text" | "code" | "spreadsheet" | "presentation" => "documents",
        "folder" => "files",
        "image" | "movie" | "archive" | "font" | "bookmark" | "other" => "files",
        "music" => "music",
        "email" => "email",
        _ => "files",
    }
}

fn build_sections(page: &[ResultItem], facets: &[SearchFacet]) -> Vec<SearchSection> {
    let mut order: Vec<&'static str> = Vec::new();
    let mut by_id: HashMap<&'static str, SearchSection> = HashMap::new();
    for item in page {
        let info = section_for(item.category);
        if !by_id.contains_key(info.id) {
            order.push(info.id);
        }
        let entry = by_id.entry(info.id).or_insert_with(|| SearchSection {
            id: info.id.to_string(),
            title: info.title.to_string(),
            category: info.category,
            total: 0,
            shown: 0,
            has_more: false,
            item_ids: Vec::new(),
        });
        entry.shown += 1;
        entry.item_ids.push(item.id.clone());
    }
    for section in by_id.values_mut() {
        let facet_total: usize = facets
            .iter()
            .filter(|f| filters_to_section(f.category, &f.id) == section.id)
            .map(|f| f.count)
            .sum();
        section.total = facet_total.max(section.shown);
        section.has_more = section.total > section.shown;
    }
    order
        .into_iter()
        .filter_map(|id| by_id.remove(id))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Item-level query evaluation (for providers that don't filter themselves)
// ---------------------------------------------------------------------------------------------

/// Providers own text matching for their items (natural-language queries such as
/// "time in Tokyo" or "10 km in miles" rarely appear verbatim in the result title). For
/// providers that do not evaluate the query AST themselves, the engine re-applies only the
/// filter constraints (kind/ext/scope/date/size/tag/metadata) through the boolean tree and
/// treats text-term atoms as already satisfied.
fn item_matches_provider_expr(expr: &QueryExpr, item: &ResultItem) -> bool {
    match expr {
        QueryExpr::Atom(QueryAtom::Term(_)) | QueryExpr::Atom(QueryAtom::Phrase(_)) => true,
        QueryExpr::Atom(QueryAtom::Filter(filter)) => item_matches_filter(filter, item),
        QueryExpr::Not(inner) => {
            if expr_has_filters(inner) {
                !item_matches_provider_expr(inner, item)
            } else {
                true
            }
        }
        QueryExpr::And(parts) => parts.iter().all(|p| item_matches_provider_expr(p, item)),
        QueryExpr::Or(parts) => {
            parts.is_empty() || parts.iter().any(|p| item_matches_provider_expr(p, item))
        }
    }
}

fn expr_has_filters(expr: &QueryExpr) -> bool {
    match expr {
        QueryExpr::Atom(QueryAtom::Filter(_)) => true,
        QueryExpr::Atom(_) => false,
        QueryExpr::Not(inner) => expr_has_filters(inner),
        QueryExpr::And(parts) | QueryExpr::Or(parts) => parts.iter().any(expr_has_filters),
    }
}

fn item_matches_filter(filter: &QueryFilter, item: &ResultItem) -> bool {
    match filter {
        QueryFilter::Category(category) => item.category == *category,
        QueryFilter::Extension(ext) => {
            let ext_hit = item.metadata.get("ext").is_some_and(|value| {
                value
                    .split(',')
                    .any(|candidate| candidate.trim().eq_ignore_ascii_case(ext))
            });
            let kind_hit = item
                .metadata
                .get("kind")
                .is_some_and(|value| value.eq_ignore_ascii_case(ext) || kind_matches(ext, value));
            ext_hit || kind_hit
        }
        QueryFilter::Kind(kind) => item
            .metadata
            .get("kind")
            .is_some_and(|value| kind_matches(kind, value))
            || item.category.as_str() == kind,
        QueryFilter::Scope(scope) => item_matches_scope(scope, item),
        QueryFilter::Tag(tag) => item.metadata.get("tags").is_some_and(|tags| {
            tags.split(',').any(|candidate| fold(candidate.trim()) == fold(tag))
        }),
        QueryFilter::Name(name) => text_contains(&fold(&item.title), name),
        QueryFilter::Content(term) => {
            let hay = fold(&format!(
                "{} {} {}",
                item.title,
                item.subtitle.as_deref().unwrap_or(""),
                item.snippet.as_deref().unwrap_or("")
            ));
            text_contains(&hay, term)
        }
        QueryFilter::Date { field, range } => {
            let key = match field {
                DateField::Modified => "modifiedMs",
                DateField::Created => "createdMs",
                DateField::Opened => "openedMs",
            };
            item.metadata
                .get(key)
                .and_then(|v| v.parse::<i64>().ok())
                .is_some_and(|ms| range.contains(ms))
        }
        QueryFilter::Size(range) => item_matches_size(range, item),
        QueryFilter::Meta { field, value } => {
            let aliases: &[&str] = match field.as_str() {
                "author" => &["author", "creator", "artist"],
                "keywords" => &["keywords", "tags"],
                "title" => &["title"],
                "from" => &["from", "sender"],
                "to" => &["to", "recipient"],
                _ => &[],
            };
            if field == "title" && text_contains(&fold(&item.title), value) {
                return true;
            }
            for (k, v) in &item.metadata {
                let key_match = k.eq_ignore_ascii_case(field)
                    || aliases.iter().any(|a| a.eq_ignore_ascii_case(k));
                if key_match && text_contains(&fold(v), value) {
                    return true;
                }
            }
            false
        }
    }
}

fn item_matches_size(range: &SizeRange, item: &ResultItem) -> bool {
    let bytes = item
        .metadata
        .get("sizeBytes")
        .and_then(|v| v.parse::<u64>().ok())
        .or_else(|| match &item.preview {
            crate::model::PreviewData::File { size_bytes, .. } => *size_bytes,
            _ => None,
        });
    bytes.is_some_and(|b| range.contains(b))
}

fn item_matches_scope(scope: &str, item: &ResultItem) -> bool {
    if item
        .metadata
        .get("scope")
        .is_some_and(|value| value.eq_ignore_ascii_case(scope))
    {
        return true;
    }
    let Some(path) = item.metadata.get("path") else {
        return false;
    };
    let key = path.replace('/', "\\").to_ascii_lowercase();
    if let Some(prefix) = known_scope_prefix(scope) {
        return key == prefix
            || key.starts_with(&format!("{prefix}\\"))
            || key.starts_with(&format!("{prefix}/"));
    }
    let scope_lower = scope.to_ascii_lowercase().replace('/', "\\");
    if scope_lower.contains('\\') || scope_lower.contains(':') {
        let prefix = scope_lower.trim_end_matches('\\');
        return key == prefix || key.starts_with(&format!("{prefix}\\"));
    }
    key.split('\\').any(|component| component == scope_lower.trim())
}

fn item_matches_category_option(item: &ResultItem, category: &str) -> bool {
    if let Some(metadata_category) = item.metadata.get("category") {
        if metadata_category.eq_ignore_ascii_case(category) {
            return true;
        }
    }
    if let Some(kind) = item.metadata.get("kind") {
        if kind.eq_ignore_ascii_case(category) || kind_matches(category, kind) {
            return true;
        }
    }
    if let Some(ext) = item.metadata.get("ext") {
        if ext
            .split(',')
            .any(|candidate| candidate.trim().eq_ignore_ascii_case(category))
        {
            return true;
        }
    }
    if let Some(result_category) = ResultCategory::parse(category) {
        return item.category == result_category;
    }
    // Allow lowercase category strings such as "application" or "systemsetting".
    item.category
        .as_str()
        .eq_ignore_ascii_case(&category.replace(['_', '-'], ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IconRef, ResultCategory};
    use crate::provider::ProviderContext;

    struct MockProvider {
        id: &'static str,
        items: Vec<ResultItem>,
    }

    impl ResultProvider for MockProvider {
        fn id(&self) -> &str {
            self.id
        }

        fn categories(&self) -> &[ResultCategory] {
            &[ResultCategory::Application, ResultCategory::File]
        }

        fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
            self.items
                .iter()
                .filter(|item| query.text.is_empty() || query.matches_text(&item.title))
                .cloned()
                .collect()
        }
    }

    fn item(id: &str, title: &str, category: ResultCategory, score: f32, provider: &str) -> ResultItem {
        ResultItem::new(id, title, category, IconRef::Symbol { name: "doc".into() }, score, provider)
    }

    fn engine_with_mocks() -> SearchEngine {
        let mut engine = SearchEngine::new();
        engine.register(Box::new(MockProvider {
            id: "apps",
            items: vec![
                item("app.safari", "Safari", ResultCategory::Application, 0.40, "apps"),
                item("app.settings", "Settings", ResultCategory::Application, 0.90, "apps"),
            ],
        }));
        engine.register(Box::new(MockProvider {
            id: "files",
            items: vec![
                item("file.report", "Quarterly Report.pdf", ResultCategory::File, 0.70, "files")
                    .with_metadata("ext", "pdf")
                    .with_metadata("scope", "downloads"),
                item("file.photo", "Holiday Photo.png", ResultCategory::File, 0.30, "files")
                    .with_metadata("ext", "png"),
            ],
        }));
        engine
    }

    #[test]
    fn empty_query_returns_no_items_and_no_candidates() {
        let engine = engine_with_mocks();
        let response = engine.search(7, "   ", &AppConfig::default());
        assert_eq!(response.request_id, 7);
        assert!(response.items.is_empty());
        assert_eq!(response.total_candidates, 0);
        assert!(!response.is_partial);
    }

    #[test]
    fn results_are_ranked_by_score_and_limited() {
        let engine = engine_with_mocks();
        let mut config = AppConfig::default();
        config.search.max_results = 2;
        let response = engine.search(1, "a", &config);
        // Titles containing "a": Safari 0.40, Quarterly Report.pdf 0.70, Holiday Photo.png 0.30
        assert_eq!(response.total_candidates, 3);
        assert_eq!(response.items.len(), 2);
        assert_eq!(response.items[0].id, "file.report");
        assert_eq!(response.items[1].id, "app.safari");
    }

    #[test]
    fn kind_and_extension_and_scope_filters_apply() {
        let engine = engine_with_mocks();
        let config = AppConfig::default();

        let apps = engine.search(1, "kind:app s", &config);
        assert_eq!(apps.items.len(), 2);
        assert!(apps.items.iter().all(|i| i.category == ResultCategory::Application));

        let pdfs = engine.search(2, "kind:pdf report", &config);
        assert_eq!(pdfs.items.len(), 1);
        assert_eq!(pdfs.items[0].id, "file.report");

        let downloads = engine.search(3, "in:downloads report", &config);
        assert_eq!(downloads.items.len(), 1);
        assert_eq!(downloads.items[0].id, "file.report");

        let none = engine.search(4, "in:desktop report", &config);
        assert!(none.items.is_empty());
    }

    #[test]
    fn duplicate_provider_ids_are_ignored() {
        let mut engine = engine_with_mocks();
        engine.register(Box::new(MockProvider {
            id: "apps",
            items: vec![item("dup", "Duplicate", ResultCategory::Application, 1.0, "apps")],
        }));
        assert_eq!(engine.provider_ids(), vec!["apps", "files"]);
    }

    #[test]
    fn request_id_and_elapsed_are_reported() {
        let engine = engine_with_mocks();
        let response = engine.search(42, "report", &AppConfig::default());
        assert_eq!(response.request_id, 42);
        assert_eq!(response.query, "report");
        assert!(response.elapsed_ms >= 0.0);
        assert_eq!(response.items.len(), 1);
    }

    #[test]
    fn exclusion_and_or_apply_to_provider_items() {
        let engine = engine_with_mocks();
        let config = AppConfig::default();
        let excluded = engine.search(1, "report -quarterly", &config);
        assert!(excluded.items.is_empty());
        let or_query = engine.search(2, "report OR photo", &config);
        assert_eq!(or_query.items.len(), 2);
    }

    #[test]
    fn top_hit_badge_and_id_are_set_for_strong_local_match() {
        let engine = engine_with_mocks();
        let config = AppConfig::default();
        let response = engine.search(1, "report", &config);
        assert_eq!(response.items[0].id, "file.report");
        assert_eq!(response.items[0].badge.as_deref(), Some("Top Hit"));
        assert_eq!(response.top_hit_id.as_deref(), Some("file.report"));
        assert!(!response.sections.is_empty());
        assert!(response.facets.iter().any(|f| f.id == "pdf" && f.count == 1));
    }

    #[test]
    fn paging_offset_limit_and_category_option() {
        let engine = engine_with_mocks();
        let config = AppConfig::default();
        let page1 = engine.search_with_options(
            1,
            "a",
            &config,
            &SearchOptions { limit: Some(1), offset: 0, category: None },
            None,
        );
        assert_eq!(page1.items.len(), 1);
        let page2 = engine.search_with_options(
            2,
            "a",
            &config,
            &SearchOptions { limit: Some(1), offset: 1, category: None },
            None,
        );
        assert_eq!(page2.items.len(), 1);
        assert_ne!(page1.items[0].id, page2.items[0].id);

        let only_png = engine.search_with_options(
            3,
            "a",
            &config,
            &SearchOptions { limit: None, offset: 0, category: Some("png".into()) },
            None,
        );
        assert_eq!(only_png.items.len(), 1);
        assert_eq!(only_png.items[0].id, "file.photo");
    }

    #[test]
    fn cancellation_marks_response_cancelled() {
        let engine = engine_with_mocks();
        let config = AppConfig::default();
        let cancel = || true;
        let response = engine.search_with_options(
            9,
            "report",
            &config,
            &SearchOptions::default(),
            Some(&cancel),
        );
        assert!(response.cancelled);
        assert!(response.items.is_empty());
    }
}
