//! File/content search over the SQLite FTS5 index: candidate retrieval, boolean evaluation,
//! deterministic ranking, facets and paged results (parity §4.2, F-RES-*, F-FILE-02/03/04).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

use crate::config::AppConfig;
use crate::error::CoreResult;
use crate::kind::{category_for_kind, kind_label, kind_matches, resolve_kind_group};
use crate::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem, SearchFacet,
};
use crate::paths::{known_scope_for_path, known_scope_prefix};
use crate::provider::{ProviderContext, ProviderQueryOptions, ProviderResult, ResultProvider};
use crate::query::{
    DateField, QueryAtom, QueryExpr, QueryFilter, SearchQuery, SizeRange,
};
use crate::rank::{
    classify_name_match, combine_score, make_snippet, stem_folded, MatchClass, CONTENT_MATCH_BASE,
    FILTER_ONLY_BASE,
};
use crate::store::{display_path, EntryRow, IndexStore};
use crate::text::{
    fold, fts_match_all, fts_match_phrase, query_fts_tokens, text_contains, trigram_or_expr,
    trigram_substring_expr,
};

pub const FILE_PROVIDER_ID: &str = "files";

const FTS_PER_TERM_LIMIT: usize = 350;
const CANDIDATE_CAP: usize = 1200;
const FILTER_SCAN_CAP: usize = 3000;
const MAX_PAGE_RESULTS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum AtomKey {
    Term { text: String, phrase: bool },
    Content(String),
}

impl AtomKey {
    fn for_atom(atom: &QueryAtom) -> Option<Self> {
        match atom {
            QueryAtom::Term(t) => Some(AtomKey::Term { text: t.clone(), phrase: false }),
            QueryAtom::Phrase(p) => Some(AtomKey::Term { text: p.clone(), phrase: true }),
            QueryAtom::Filter(QueryFilter::Content(c)) => Some(AtomKey::Content(c.clone())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FileSearchOutput {
    pub items: Vec<ResultItem>,
    pub total_matches: usize,
    pub facets: Vec<SearchFacet>,
}

pub struct FileIndexProvider {
    store: Arc<IndexStore>,
}

impl FileIndexProvider {
    pub fn new(store: Arc<IndexStore>) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &Arc<IndexStore> {
        &self.store
    }

    /// Execute a search against the index. Returns ranked items for the requested page plus
    /// totals/facets over all matched candidates (bounded by [`CANDIDATE_CAP`]).
    pub fn search(
        &self,
        query: &SearchQuery,
        config: &AppConfig,
        options: &ProviderQueryOptions,
    ) -> CoreResult<FileSearchOutput> {
        let started = Instant::now();
        let now = crate::store::now_ms();
        let expr = &query.expr;
        if expr.is_empty() && query.terms.is_empty() && query.filters.is_empty() {
            return Ok(FileSearchOutput::default());
        }
        let effective_expr = if expr.is_empty() {
            // Defensive: allow callers that built SearchQuery manually without `expr`.
            let mut parts: Vec<QueryExpr> = query
                .terms
                .iter()
                .map(|t| QueryExpr::Atom(QueryAtom::Term(t.clone())))
                .collect();
            for f in &query.filters {
                parts.push(QueryExpr::Atom(QueryAtom::Filter(f.clone())));
            }
            match parts.len() {
                0 => QueryExpr::And(Vec::new()),
                1 => parts.pop().unwrap(),
                _ => QueryExpr::And(parts),
            }
        } else {
            expr.clone()
        };

        let limit = options
            .limit
            .unwrap_or(config.search.max_results as usize)
            .clamp(1, MAX_PAGE_RESULTS);
        let offset = options.offset.min(MAX_PAGE_RESULTS);

        let mut all_atoms: Vec<(&QueryAtom, bool)> = Vec::new();
        effective_expr.collect_atoms(false, &mut all_atoms);

        // Distinct content-query atoms (terms, phrases, contains: filters) in all polarities;
        // candidate retrieval uses only non-negated atoms.
        let mut content_keys: Vec<AtomKey> = Vec::new();
        let mut positive_atom_keys: Vec<AtomKey> = Vec::new();
        for (atom, negated) in all_atoms {
            if let Some(key) = AtomKey::for_atom(atom) {
                if !content_keys.contains(&key) {
                    content_keys.push(key.clone());
                }
                if !negated && !positive_atom_keys.contains(&key) {
                    positive_atom_keys.push(key);
                }
            }
        }

        let mut hard_filters: Vec<QueryFilter> = Vec::new();
        collect_hard_filters(&effective_expr, &mut hard_filters);
        if let Some(category) = options.category.as_deref() {
            hard_filters.push(category_option_filter(category));
        }
        let sql_filter = build_sql_filter(&hard_filters);

        let store = self.store.clone();
        let (rows, content_hits) = store.with_reader(|conn| {
            let mut content_hits: HashMap<AtomKey, HashSet<i64>> = HashMap::new();
            for key in &content_keys {
                let ids = query_content_hits(conn, key, config, &sql_filter)?;
                content_hits.insert(key.clone(), ids.into_iter().collect());
            }

            let mut name_ids: Vec<i64> = Vec::new();
            let mut content_ids: Vec<i64> = Vec::new();
            for key in &positive_atom_keys {
                match key {
                    AtomKey::Term { text, phrase } => {
                        let ids = query_name_candidates(conn, text, *phrase, config, &sql_filter)?;
                        name_ids.extend(ids);
                    }
                    AtomKey::Content(text) => {
                        let key = AtomKey::Content(text.clone());
                        if let Some(set) = content_hits.get(&key) {
                            content_ids.extend(set.iter().copied());
                        }
                    }
                }
            }
            // Content matches of positive terms also become candidates.
            for key in &positive_atom_keys {
                if let AtomKey::Term { .. } = key {
                    if let Some(set) = content_hits.get(key) {
                        content_ids.extend(set.iter().copied());
                    }
                }
            }

            let mut seen: HashSet<i64> = HashSet::new();
            let mut ordered_ids: Vec<i64> = Vec::new();
            for id in name_ids.into_iter().chain(content_ids) {
                if ordered_ids.len() >= CANDIDATE_CAP {
                    break;
                }
                if seen.insert(id) {
                    ordered_ids.push(id);
                }
            }

            if ordered_ids.is_empty() && positive_atom_keys.is_empty() {
                // Filter-only or purely negated query: bounded scan of entries matching SQL filters.
                let scanned = scan_filtered_ids(conn, &sql_filter, FILTER_SCAN_CAP)?;
                ordered_ids.extend(scanned);
            }
            if ordered_ids.is_empty() {
                return Ok((Vec::new(), content_hits));
            }
            let rows = fetch_rows(conn, &ordered_ids)?;
            Ok((rows, content_hits))
        })?;

        let usage = self.store.all_usage().unwrap_or_default();
        let row_by_id: HashMap<i64, EntryRow> = rows.into_iter().map(|r| (r.id, r)).collect();

        // Evaluate the full boolean expression + filters in Rust.
        let mut matched: Vec<ScoredRow> = Vec::new();
        let eval_ctx = EvalContext {
            content_hits: &content_hits,
            config,
        };
        for row in row_by_id.into_values() {
            if let Some(category) = options.category.as_deref() {
                if !row_matches_category_option(&row, category) {
                    continue;
                }
            }
            let Some(quality) = eval_expr(&effective_expr, &row, &eval_ctx) else {
                continue;
            };
            let (usage_score_val, usage_last) = usage
                .get(&row.source_id)
                .map(|(s, l, _)| (*s, *l))
                .unwrap_or((0.0, None));
            let (match_base, content_bonus) = if quality.has_text_atom {
                let name_base = quality.name_class.score();
                let content_base = if quality.content_matched { CONTENT_MATCH_BASE } else { 0.0 };
                (
                    name_base.max(content_base).max(0.0001),
                    quality.name_class != MatchClass::None && quality.content_matched,
                )
            } else {
                (FILTER_ONLY_BASE, false)
            };
            let score = combine_score(
                match_base,
                &row.kind,
                row.modified_ms,
                usage_score_val,
                usage_last,
                content_bonus,
                now,
            );
            if score <= 0.0 {
                continue;
            }
            matched.push(ScoredRow {
                row,
                score,
                name_class: quality.name_class,
                content_matched: quality.content_matched || quality.content_only,
            });
        }

        // Deterministic ordering: score desc, modified desc, name folded asc, id asc.
        matched.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.row.modified_ms.unwrap_or(0).cmp(&a.row.modified_ms.unwrap_or(0)))
                .then_with(|| a.row.name_folded.cmp(&b.row.name_folded))
                .then_with(|| a.row.id.cmp(&b.row.id))
        });

        let total_matches = matched.len();
        let facets = compute_facets(&matched);
        let page: Vec<ScoredRow> = matched.into_iter().skip(offset).take(limit).collect();

        // Snippets for content-matched page items only (fetch extracted_text lazily).
        let page_ids: Vec<i64> = page.iter().map(|s| s.row.id).collect();
        let texts = if page.iter().any(|s| s.content_matched) {
            self.store.with_reader(|conn| fetch_texts(conn, &page_ids))?
        } else {
            HashMap::new()
        };
        let terms: Vec<String> = query
            .terms
            .iter()
            .filter(|t| !t.contains('*'))
            .cloned()
            .collect();
        let snippet_terms: Vec<String> = if terms.is_empty() {
            query
                .filters
                .iter()
                .filter_map(|f| match f {
                    QueryFilter::Content(c) => Some(c.clone()),
                    _ => None,
                })
                .collect()
        } else {
            terms
        };

        let items: Vec<ResultItem> = page
            .into_iter()
            .map(|scored| {
                let snippet = if scored.content_matched {
                    texts
                        .get(&scored.row.id)
                        .and_then(|text| make_snippet(text, &snippet_terms, 140))
                } else {
                    None
                };
                build_result_item(&scored, snippet, config)
            })
            .collect();

        log::debug!(
            "index search {:.2} ms ({} matches, {} page, {} candidates)",
            started.elapsed().as_secs_f64() * 1000.0,
            total_matches,
            items.len(),
            content_hits.len()
        );

        Ok(FileSearchOutput {
            items,
            total_matches,
            facets,
        })
    }

    /// Recent items for the empty-state Files view / recents shelf.
    pub fn recent(&self, limit: usize) -> CoreResult<Vec<ResultItem>> {
        let entries = self.store.recent_entries(limit)?;
        let now = crate::store::now_ms();
        Ok(entries
            .into_iter()
            .map(|entry| {
                let modified_ms = entry.modified_ms;
                let last_used = entry.last_used_ms;
                let score = 0.4
                    + crate::rank::recency_score(modified_ms, now) * 0.25
                    + if last_used.is_some() { 0.15 } else { 0.0 };
                let path = entry.path.clone();
                let (title, type_label) = file_display(&entry.name, &entry.kind, None, &path);
                let mut item = ResultItem::new(
                    format!("file:{}", entry.source_id),
                    title,
                    category_for_kind(&entry.kind),
                    IconRef::File { path: path.clone() },
                    score.min(1.0),
                    FILE_PROVIDER_ID,
                )
                .with_subtitle(format!("{} · {}", parent_display(&path), type_label));
                item.actions = file_actions(&path);
                item.preview = PreviewData::File {
                    path: path.clone(),
                    kind: entry.kind.clone(),
                    size_bytes: entry.size,
                    modified_unix: modified_ms.map(|ms| (ms / 1000) as u64),
                };
                item.metadata.insert("kind".into(), entry.kind);
                item.metadata.insert("path".into(), path);
                if let Some(scope) = known_scope_for_path(&entry.path) {
                    item.metadata.insert("scope".into(), scope.into());
                }
                if let Some(size) = entry.size {
                    item.metadata.insert("sizeBytes".into(), size.to_string());
                }
                if let Some(modified) = modified_ms {
                    item.metadata.insert("modifiedMs".into(), modified.to_string());
                }
                item
            })
            .collect())
    }
}

impl ResultProvider for FileIndexProvider {
    fn id(&self) -> &str {
        FILE_PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Files & Content Index"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[
            ResultCategory::File,
            ResultCategory::Folder,
            ResultCategory::Document,
            ResultCategory::Music,
            ResultCategory::Email,
            ResultCategory::Contact,
            ResultCategory::CalendarEvent,
            ResultCategory::Reminder,
            ResultCategory::Application,
        ]
    }

    fn filters_itself(&self) -> bool {
        true
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let options = ProviderQueryOptions {
            limit: Some(query.limit),
            ..ProviderQueryOptions::default()
        };
        self.search(query, ctx.config, &options)
            .map(|out| out.items)
            .unwrap_or_else(|err| {
                log::warn!("index search failed: {err}");
                Vec::new()
            })
    }

    fn query_with_options(
        &self,
        ctx: &ProviderContext<'_>,
        query: &SearchQuery,
        options: &ProviderQueryOptions,
    ) -> ProviderResult {
        match self.search(query, ctx.config, options) {
            Ok(out) => ProviderResult {
                items: out.items,
                total_matches: Some(out.total_matches),
                facets: out.facets,
                is_partial: false,
            },
            Err(err) => {
                log::warn!("index search failed: {err}");
                ProviderResult::default()
            }
        }
    }
}

struct ScoredRow {
    row: EntryRow,
    score: f32,
    name_class: MatchClass,
    content_matched: bool,
}

struct EvalContext<'a> {
    content_hits: &'a HashMap<AtomKey, HashSet<i64>>,
    config: &'a AppConfig,
}

#[derive(Debug, Clone, Copy, Default)]
struct Quality {
    name_class: MatchClass,
    content_matched: bool,
    content_only: bool,
    has_text_atom: bool,
}

impl Default for MatchClass {
    fn default() -> Self {
        MatchClass::None
    }
}

impl Quality {
    fn neutral() -> Self {
        Self::default()
    }

    fn combine(self, other: Self) -> Self {
        Self {
            name_class: self.name_class.max(other.name_class),
            content_matched: self.content_matched || other.content_matched,
            content_only: self.content_only || other.content_only,
            has_text_atom: self.has_text_atom || other.has_text_atom,
        }
    }

    fn relevance(&self) -> f32 {
        let name = self.name_class.score();
        let content = if self.content_matched || self.content_only {
            CONTENT_MATCH_BASE
        } else {
            0.0
        };
        let base = name.max(content);
        if self.has_text_atom {
            base
        } else {
            FILTER_ONLY_BASE
        }
    }
}

fn eval_expr(expr: &QueryExpr, row: &EntryRow, ctx: &EvalContext<'_>) -> Option<Quality> {
    match expr {
        QueryExpr::Atom(atom) => eval_atom(atom, row, ctx),
        QueryExpr::Not(inner) => match eval_expr(inner, row, ctx) {
            Some(_) => None,
            None => Some(Quality::neutral()),
        },
        QueryExpr::And(parts) => {
            if parts.is_empty() {
                return Some(Quality::neutral());
            }
            let mut acc = Quality::neutral();
            for part in parts {
                let q = eval_expr(part, row, ctx)?;
                acc = acc.combine(q);
            }
            Some(acc)
        }
        QueryExpr::Or(parts) => {
            if parts.is_empty() {
                return Some(Quality::neutral());
            }
            let mut best: Option<Quality> = None;
            for part in parts {
                if let Some(q) = eval_expr(part, row, ctx) {
                    best = Some(match best {
                        Some(current) if current.relevance() >= q.relevance() => current,
                        Some(_) => q,
                        None => q,
                    });
                }
            }
            best
        }
    }
}

fn eval_atom(atom: &QueryAtom, row: &EntryRow, ctx: &EvalContext<'_>) -> Option<Quality> {
    match atom {
        QueryAtom::Term(term) => eval_text_atom(term, false, row, ctx),
        QueryAtom::Phrase(phrase) => eval_text_atom(phrase, true, row, ctx),
        QueryAtom::Filter(filter) => match filter {
            QueryFilter::Content(term) => {
                let key = AtomKey::Content(term.clone());
                let hit = ctx
                    .content_hits
                    .get(&key)
                    .is_some_and(|set| set.contains(&row.id));
                if hit {
                    Some(Quality {
                        name_class: MatchClass::None,
                        content_matched: true,
                        content_only: true,
                        has_text_atom: true,
                    })
                } else {
                    None
                }
            }
            other => eval_filter(other, row, ctx).then(Quality::neutral),
        },
    }
}

fn eval_text_atom(
    term: &str,
    phrase: bool,
    row: &EntryRow,
    ctx: &EvalContext<'_>,
) -> Option<Quality> {
    let name_class = classify_name_for_row(term, row, ctx.config);
    let key = AtomKey::Term { text: term.to_string(), phrase };
    let content_matched = ctx
        .content_hits
        .get(&key)
        .is_some_and(|set| set.contains(&row.id));
    if name_class == MatchClass::None && !content_matched {
        return None;
    }
    Some(Quality {
        name_class,
        content_matched,
        content_only: name_class == MatchClass::None,
        has_text_atom: true,
    })
}

fn classify_name_for_row(term: &str, row: &EntryRow, config: &AppConfig) -> MatchClass {
    let tokens: Vec<String> = row.name_tokens.split_whitespace().map(str::to_string).collect();
    let stem = stem_folded(&row.name);
    classify_name_match(
        term,
        &row.name_folded,
        &stem,
        &tokens,
        config.search.prefix_matching,
        config.search.substring_matching,
        config.search.fuzzy_matching,
    )
}

fn eval_filter(filter: &QueryFilter, row: &EntryRow, _ctx: &EvalContext<'_>) -> bool {
    match filter {
        QueryFilter::Category(category) => row.result_category() == *category,
        QueryFilter::Extension(ext) => {
            row.ext.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(ext))
                || row.kind.eq_ignore_ascii_case(ext)
        }
        QueryFilter::Kind(kind) => kind_matches(kind, &row.kind),
        QueryFilter::Scope(scope) => scope_matches_row(scope, row),
        QueryFilter::Tag(tag) => tags_for_row(row).iter().any(|t| t == tag || fold(t) == fold(tag)),
        QueryFilter::Name(name) => text_contains(&row.name_folded, name),
        QueryFilter::Content(_) => true, // handled via content_hits in eval_atom
        QueryFilter::Date { field, range } => {
            let value = match field {
                DateField::Modified => row.modified_ms,
                DateField::Created => row.created_ms,
                DateField::Opened => row.opened_ms,
            };
            value.is_some_and(|v| range.contains(v))
        }
        QueryFilter::Size(range) => row.size.is_some_and(|size| range.contains(size)),
        QueryFilter::Meta { field, value } => meta_matches_row(field, value, row),
    }
}

fn scope_matches_row(scope: &str, row: &EntryRow) -> bool {
    let Some(path) = row.path.as_deref() else {
        return false;
    };
    let key = row.source_id.as_str();
    if let Some(prefix) = known_scope_prefix(scope) {
        if key == prefix
            || key.starts_with(&format!("{prefix}\\"))
            || key.starts_with(&format!("{prefix}/"))
        {
            return true;
        }
        return false;
    }
    let scope_lower = scope.to_ascii_lowercase().replace('/', "\\");
    if scope_lower.contains('\\') || scope_lower.contains(':') {
        let prefix = scope_lower.trim_end_matches('\\');
        return key == prefix
            || key.starts_with(&format!("{prefix}\\"))
            || key.starts_with(&format!("{prefix}/"));
    }
    // Folder-name scope: match any path component equal to the scope.
    let normalized_path = path.replace('/', "\\").to_ascii_lowercase();
    normalized_path
        .split('\\')
        .any(|component| component == scope_lower.trim())
}

fn tags_for_row(row: &EntryRow) -> Vec<String> {
    let trimmed = row.tags.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    match serde_json::from_str::<Vec<String>>(trimmed) {
        Ok(tags) => tags,
        Err(_) => trimmed
            .trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

fn meta_matches_row(field: &str, value: &str, row: &EntryRow) -> bool {
    if field == "title" && text_contains(&row.name_folded, value) {
        return true;
    }
    if field == "keywords" && tags_for_row(row).iter().any(|t| text_contains(&fold(t), value)) {
        return true;
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&row.metadata) else {
        return false;
    };
    let candidate_keys: &[&str] = match field {
        "author" => &["author", "creator", "artist", "albumArtist"],
        "keywords" => &["keywords"],
        "from" => &["from", "sender"],
        "to" => &["to", "recipient"],
        "title" => &["title"],
        "album" => &["album"],
        "genre" => &["genre"],
        _ => &[],
    };
    for (k, v) in &map {
        let key_matches = k.eq_ignore_ascii_case(field)
            || candidate_keys.iter().any(|c| c.eq_ignore_ascii_case(k));
        if !key_matches {
            continue;
        }
        match v {
            serde_json::Value::String(s) => {
                if text_contains(&fold(s), value) {
                    return true;
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    if let Some(s) = item.as_str() {
                        if text_contains(&fold(s), value) {
                            return true;
                        }
                    }
                }
            }
            serde_json::Value::Number(n) => {
                if text_contains(&n.to_string(), value) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn category_option_filter(category: &str) -> QueryFilter {
    if let Some(result_category) = ResultCategory::parse(category) {
        return QueryFilter::Category(result_category);
    }
    QueryFilter::Kind(category.to_string())
}

fn row_matches_category_option(row: &EntryRow, category: &str) -> bool {
    if let Some(result_category) = ResultCategory::parse(category) {
        return row.result_category() == result_category;
    }
    kind_matches(category, &row.kind)
}

// ---------------------------------------------------------------------------------------------
// SQL helpers
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct SqlFilter {
    clauses: Vec<String>,
    params: Vec<Value>,
}

impl SqlFilter {
    fn sql(&self) -> String {
        if self.clauses.is_empty() {
            "1=1".to_string()
        } else {
            self.clauses.join(" AND ")
        }
    }

    fn push_param(&mut self, value: Value) -> String {
        self.params.push(value);
        "?".to_string()
    }
}

fn collect_hard_filters(expr: &QueryExpr, out: &mut Vec<QueryFilter>) {
    match expr {
        QueryExpr::Atom(QueryAtom::Filter(filter)) => out.push(filter.clone()),
        QueryExpr::And(parts) => {
            for part in parts {
                collect_hard_filters(part, out);
            }
        }
        _ => {}
    }
}

fn build_sql_filter(filters: &[QueryFilter]) -> SqlFilter {
    let mut out = SqlFilter::default();
    for filter in filters {
        match filter {
            QueryFilter::Category(category) => {
                let p = out.push_param(Value::Text(category.as_str().to_string()));
                out.clauses.push(format!("e.category = {p}"));
            }
            QueryFilter::Extension(ext) => {
                let lower = ext.to_ascii_lowercase();
                let p1 = out.push_param(Value::Text(lower.clone()));
                let p2 = out.push_param(Value::Text(lower));
                out.clauses.push(format!("(lower(COALESCE(e.ext, '')) = {p1} OR lower(e.kind) = {p2})"));
            }
            QueryFilter::Kind(kind) => {
                if let Some(group) = resolve_kind_group(kind) {
                    let placeholders: Vec<String> = group
                        .iter()
                        .map(|k| out.push_param(Value::Text(k.to_string())))
                        .collect();
                    out.clauses.push(format!("lower(e.kind) IN ({})", placeholders.join(", ")));
                } else {
                    let p = out.push_param(Value::Text(kind.to_ascii_lowercase()));
                    out.clauses.push(format!("lower(e.kind) = {p}"));
                }
            }
            QueryFilter::Tag(tag) => {
                let p = out.push_param(Value::Text(fold(tag)));
                out.clauses.push(format!(
                    "EXISTS (SELECT 1 FROM json_each(e.tags) je WHERE lower(CAST(je.value AS TEXT)) = {p})"
                ));
            }
            QueryFilter::Name(name) => {
                let pattern = like_pattern(name);
                let p = out.push_param(Value::Text(pattern));
                out.clauses.push(format!("e.name_folded LIKE {p} ESCAPE '\\'"));
            }
            QueryFilter::Scope(scope) => {
                if let Some(prefix) = known_scope_prefix(scope) {
                    let exact = out.push_param(Value::Text(prefix.clone()));
                    let pattern = format!("{}\\\\%", escape_like(&prefix));
                    let like = out.push_param(Value::Text(pattern));
                    out.clauses.push(format!(
                        "(e.source_id = {exact} OR e.source_id LIKE {like} ESCAPE '\\')"
                    ));
                } else {
                    let scope_lower = scope.to_ascii_lowercase().replace('/', "\\");
                    if scope_lower.contains('\\') || scope_lower.contains(':') {
                        let trimmed = scope_lower.trim_end_matches('\\').to_string();
                        let exact = out.push_param(Value::Text(trimmed.clone()));
                        let pattern = format!("{}\\\\%", escape_like(&trimmed));
                        let like = out.push_param(Value::Text(pattern));
                        out.clauses.push(format!(
                            "(e.source_id = {exact} OR e.source_id LIKE {like} ESCAPE '\\')"
                        ));
                    } else {
                        let component = scope_lower.trim().to_string();
                        let p1 = out.push_param(Value::Text(format!(
                            "%\\\\{}\\\\%",
                            escape_like(&component)
                        )));
                        let p2 = out.push_param(Value::Text(format!(
                            "%\\\\{}",
                            escape_like(&component)
                        )));
                        let p3 = out.push_param(Value::Text(component));
                        out.clauses.push(format!(
                            "(e.source_id LIKE {p1} ESCAPE '\\' OR e.source_id LIKE {p2} ESCAPE '\\' OR e.name_folded = {p3})"
                        ));
                    }
                }
            }
            QueryFilter::Date { field, range } => {
                let column = match field {
                    DateField::Modified => "e.modified_ms",
                    DateField::Created => "e.created_ms",
                    DateField::Opened => "e.opened_ms",
                };
                if let Some(start) = range.start_ms {
                    let p = out.push_param(Value::Integer(start));
                    out.clauses.push(format!("{column} IS NOT NULL AND {column} >= {p}"));
                }
                if let Some(end) = range.end_ms {
                    let p = out.push_param(Value::Integer(end));
                    out.clauses.push(format!("{column} IS NOT NULL AND {column} < {p}"));
                }
            }
            QueryFilter::Size(range) => push_size_clauses(range, &mut out),
            QueryFilter::Content(_) | QueryFilter::Meta { .. } => {
                // Evaluated in Rust (content via content_fts sets, metadata via folded JSON).
            }
        }
    }
    out
}

fn push_size_clauses(range: &SizeRange, out: &mut SqlFilter) {
    if let Some(min) = range.min_bytes {
        let p = out.push_param(Value::Integer(min.min(i64::MAX as u64) as i64));
        let op = if range.min_exclusive { ">" } else { ">=" };
        out.clauses.push(format!("e.size IS NOT NULL AND e.size {op} {p}"));
    }
    if let Some(max) = range.max_bytes {
        let p = out.push_param(Value::Integer(max.min(i64::MAX as u64) as i64));
        let op = if range.max_exclusive { "<" } else { "<=" };
        out.clauses.push(format!("e.size IS NOT NULL AND e.size {op} {p}"));
    }
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn like_pattern(name: &str) -> String {
    let folded = fold(name);
    let mut converted = String::new();
    for ch in folded.chars() {
        match ch {
            '*' => converted.push('%'),
            '\\' | '%' | '_' => {
                converted.push('\\');
                converted.push(ch);
            }
            _ => converted.push(ch),
        }
    }
    format!("%{converted}%")
}

fn content_match_expr(key: &AtomKey, config: &AppConfig) -> Option<String> {
    match key {
        AtomKey::Term { text, phrase } => {
            if *phrase {
                fts_match_phrase(text, config.search.prefix_matching)
            } else if text.contains('*') {
                wildcard_match_expr(text)
            } else {
                fts_match_phrase(text, config.search.prefix_matching)
            }
        }
        AtomKey::Content(text) => {
            if text.contains('*') {
                wildcard_match_expr(text)
            } else {
                fts_match_phrase(text, config.search.prefix_matching)
            }
        }
    }
}

fn wildcard_match_expr(term: &str) -> Option<String> {
    let tokens = query_fts_tokens(term);
    if tokens.is_empty() {
        return None;
    }
    let parts: Vec<String> = tokens
        .iter()
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    Some(parts.join(" AND "))
}

fn query_content_hits(
    conn: &Connection,
    key: &AtomKey,
    config: &AppConfig,
    sql_filter: &SqlFilter,
) -> CoreResult<Vec<i64>> {
    let Some(expr) = content_match_expr(key, config) else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT e.id FROM content_fts JOIN entries e ON e.id = content_fts.rowid
         WHERE content_fts MATCH ? AND ({})
         ORDER BY bm25(content_fts) LIMIT ?",
        sql_filter.sql()
    );
    let mut params: Vec<Value> = vec![Value::Text(expr)];
    params.extend(sql_filter.params.iter().cloned());
    params.push(Value::Integer(FTS_PER_TERM_LIMIT as i64));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn query_name_candidates(
    conn: &Connection,
    term: &str,
    _phrase: bool,
    config: &AppConfig,
    sql_filter: &SqlFilter,
) -> CoreResult<Vec<i64>> {
    let mut ids: Vec<i64> = Vec::new();
    let tokens = query_fts_tokens(term);
    let fts_expr = if term.contains('*') {
        wildcard_match_expr(term)
    } else {
        fts_match_all(&tokens, config.search.prefix_matching)
    };
    if let Some(expr) = fts_expr {
        let sql = format!(
            "SELECT e.id FROM names_fts JOIN entries e ON e.id = names_fts.rowid
             WHERE names_fts MATCH ? AND ({})
             ORDER BY bm25(names_fts) LIMIT ?",
            sql_filter.sql()
        );
        let mut params: Vec<Value> = vec![Value::Text(expr)];
        params.extend(sql_filter.params.iter().cloned());
        params.push(Value::Integer(FTS_PER_TERM_LIMIT as i64));
        if let Ok(mut stmt) = conn.prepare(&sql) {
            let rows = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0))?;
            for row in rows {
                ids.push(row?);
            }
        }
    }
    // Trigram substring retrieval for >= 3 chars (config.substring_matching).
    if config.search.substring_matching && !term.contains('*') {
        if let Some(expr) = trigram_substring_expr(term) {
            let sql = format!(
                "SELECT e.id FROM names_trgm JOIN entries e ON e.id = names_trgm.rowid
                 WHERE names_trgm MATCH ? AND ({})
                 ORDER BY bm25(names_trgm) LIMIT ?",
                sql_filter.sql()
            );
            let mut params: Vec<Value> = vec![Value::Text(expr)];
            params.extend(sql_filter.params.iter().cloned());
            params.push(Value::Integer((FTS_PER_TERM_LIMIT / 2) as i64));
            if let Ok(mut stmt) = conn.prepare(&sql) {
                // Trigram MATCH can reject very short/special strings; ignore query errors.
                if let Ok(rows) = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0)) {
                    for row in rows {
                        if let Ok(id) = row {
                            ids.push(id);
                        }
                    }
                }
            }
        }
    }
    // Fuzzy candidate retrieval (bounded): shared trigrams OR + first-two-chars prefix LIKE to
    // catch transpositions that share no trigram ("chorme" vs "chrome").
    let threshold = crate::text::fuzzy_threshold(term);
    if config.search.fuzzy_matching && !term.contains('*') && threshold > 0 {
        if let Some(expr) = trigram_or_expr(term) {
            let sql = format!(
                "SELECT e.id FROM names_trgm JOIN entries e ON e.id = names_trgm.rowid
                 WHERE names_trgm MATCH ? AND ({})
                 LIMIT ?",
                sql_filter.sql()
            );
            let mut params: Vec<Value> = vec![Value::Text(expr)];
            params.extend(sql_filter.params.iter().cloned());
            params.push(Value::Integer(120));
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0)) {
                    for row in rows {
                        if let Ok(id) = row {
                            ids.push(id);
                        }
                    }
                }
            }
        }
        let folded = fold(term);
        let prefix_chars: String = folded.chars().take(2).collect();
        if !prefix_chars.is_empty() {
            let pattern = format!("{}%", escape_like(&prefix_chars));
            let sql = format!(
                "SELECT e.id FROM entries e WHERE e.name_folded LIKE ? ESCAPE '\\' AND ({})
                 ORDER BY COALESCE(e.modified_ms, 0) DESC LIMIT ?",
                sql_filter.sql()
            );
            let mut params: Vec<Value> = vec![Value::Text(pattern)];
            params.extend(sql_filter.params.iter().cloned());
            params.push(Value::Integer(120));
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0)) {
                    for row in rows {
                        if let Ok(id) = row {
                            ids.push(id);
                        }
                    }
                }
            }
        }
    }
    Ok(ids)
}

fn scan_filtered_ids(conn: &Connection, sql_filter: &SqlFilter, limit: usize) -> CoreResult<Vec<i64>> {
    let sql = format!(
        "SELECT e.id FROM entries e WHERE ({})
         ORDER BY COALESCE(e.modified_ms, 0) DESC, e.id LIMIT ?",
        sql_filter.sql()
    );
    let mut params: Vec<Value> = sql_filter.params.clone();
    params.push(Value::Integer(limit as i64));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| r.get::<_, i64>(0))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

const ENTRY_COLUMNS: &str = "e.id, e.kind, e.category, e.source, e.source_id, e.path, e.name, e.name_folded,
    e.name_tokens, e.alias_tokens, e.ext, e.size, e.created_ms, e.modified_ms, e.opened_ms,
    e.metadata, e.tags, e.extract_status";

fn map_entry_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EntryRow> {
    Ok(EntryRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        category: row.get(2)?,
        source: row.get(3)?,
        source_id: row.get(4)?,
        path: row.get(5)?,
        name: row.get(6)?,
        name_folded: row.get(7)?,
        name_tokens: row.get(8)?,
        alias_tokens: row.get(9)?,
        ext: row.get(10)?,
        size: row.get::<_, Option<i64>>(11)?.map(|v| v.max(0) as u64),
        created_ms: row.get(12)?,
        modified_ms: row.get(13)?,
        opened_ms: row.get(14)?,
        metadata: row.get(15)?,
        tags: row.get(16)?,
        extract_status: row.get(17)?,
    })
}

fn fetch_rows(conn: &Connection, ids: &[i64]) -> CoreResult<Vec<EntryRow>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT {ENTRY_COLUMNS} FROM entries e WHERE e.id IN ({placeholders})"
    );
    let mut stmt = conn.prepare(&sql)?;
    let params: Vec<Value> = ids.iter().map(|id| Value::Integer(*id)).collect();
    let rows = stmt.query_map(params_from_iter(params), map_entry_row)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn fetch_texts(conn: &Connection, ids: &[i64]) -> CoreResult<HashMap<i64, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT id, extracted_text FROM entries WHERE id IN ({placeholders}) AND extracted_text IS NOT NULL"
    );
    let mut stmt = conn.prepare(&sql)?;
    let params: Vec<Value> = ids.iter().map(|id| Value::Integer(*id)).collect();
    let rows = stmt.query_map(params_from_iter(params), |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut map = HashMap::new();
    for row in rows {
        let (id, text) = row?;
        map.insert(id, text);
    }
    Ok(map)
}

fn compute_facets(matched: &[ScoredRow]) -> Vec<SearchFacet> {
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    for scored in matched {
        *counts
            .entry((scored.row.kind.clone(), scored.row.category.clone()))
            .or_insert(0) += 1;
    }
    let mut facets: Vec<SearchFacet> = counts
        .into_iter()
        .map(|((kind, category), count)| SearchFacet {
            label: kind_label(&kind).to_string(),
            id: kind.clone(),
            count,
            category: ResultCategory::parse(&category),
        })
        .collect();
    facets.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    facets
}

fn file_actions(path: &str) -> Vec<ResultAction> {
    vec![
        ResultAction {
            id: "file.open".into(),
            title: "Open".into(),
            kind: ActionKind::Open,
            shortcut: Some("Enter".into()),
            is_primary: true,
        },
        ResultAction {
            id: "file.reveal".into(),
            title: "Show in File Explorer".into(),
            kind: ActionKind::RevealInExplorer,
            shortcut: None,
            is_primary: false,
        },
        ResultAction {
            id: "file.copy-path".into(),
            title: "Copy Path".into(),
            kind: ActionKind::CopyText { text: path.to_string() },
            shortcut: None,
            is_primary: false,
        },
    ]
}

fn parent_display(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn strip_lnk_suffix(name: &str) -> Option<&str> {
    let lower = name.to_ascii_lowercase();
    let stem_len = lower.strip_suffix(".lnk")?.len();
    if stem_len == 0 {
        return None;
    }
    name.get(..stem_len)
}

fn is_shortcut_entry(name: &str, kind: &str, ext: Option<&str>, path: &str) -> bool {
    if kind.eq_ignore_ascii_case("folder") {
        return false;
    }
    ext.is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        || strip_lnk_suffix(name).is_some()
        || path.to_ascii_lowercase().ends_with(".lnk")
}

/// Visible title and type label for a file entry. Shortcut (`.lnk`) files hide the extension and
/// show a friendly type label, while the real path stays in metadata, preview, and actions.
fn file_display(name: &str, kind: &str, ext: Option<&str>, path: &str) -> (String, String) {
    if is_shortcut_entry(name, kind, ext, path) {
        let title = strip_lnk_suffix(name).unwrap_or(name);
        (title.to_string(), "Shortcut · Application".to_string())
    } else {
        (name.to_string(), kind_label(kind).to_string())
    }
}

fn build_result_item(scored: &ScoredRow, snippet: Option<String>, _config: &AppConfig) -> ResultItem {
    let row = &scored.row;
    let path = row
        .path
        .clone()
        .unwrap_or_else(|| display_path(Path::new(&row.source_id)));
    let (title, type_label) = file_display(&row.name, &row.kind, row.ext.as_deref(), &path);
    let parent = parent_display(&path);
    let size_part = row.size.map(crate::rank::format_size);
    let subtitle = match size_part {
        Some(size) => format!("{parent} · {type_label} · {size}"),
        None => format!("{parent} · {type_label}"),
    };
    let category = row.result_category();
    let mut item = ResultItem::new(
        format!("file:{}", row.source_id),
        title,
        category,
        IconRef::File { path: path.clone() },
        scored.score,
        FILE_PROVIDER_ID,
    )
    .with_subtitle(subtitle);
    item.actions = file_actions(&path);
    item.preview = PreviewData::File {
        path: path.clone(),
        kind: row.kind.clone(),
        size_bytes: row.size,
        modified_unix: row.modified_ms.map(|ms| (ms / 1000).max(0) as u64),
    };
    item.metadata.insert("kind".into(), row.kind.clone());
    item.metadata.insert("category".into(), row.category.clone());
    item.metadata.insert("path".into(), path.clone());
    if let Some(ext) = &row.ext {
        item.metadata.insert("ext".into(), ext.clone());
    }
    if let Some(scope) = known_scope_for_path(&path) {
        item.metadata.insert("scope".into(), scope.into());
    }
    if let Some(size) = row.size {
        item.metadata.insert("sizeBytes".into(), size.to_string());
    }
    if let Some(modified) = row.modified_ms {
        item.metadata.insert("modifiedMs".into(), modified.to_string());
    }
    if let Some(created) = row.created_ms {
        item.metadata.insert("createdMs".into(), created.to_string());
    }
    if row.extract_status.as_deref() == Some("ok") {
        item.metadata.insert("indexed".into(), "content".into());
    }
    let tags = tags_for_row(row);
    if !tags.is_empty() {
        item.metadata.insert("tags".into(), tags.join(","));
    }
    item.metadata.insert(
        "matchField".into(),
        if scored.name_class != MatchClass::None { "name" } else { "content" }.into(),
    );
    if scored.content_matched {
        item.metadata.insert("contentMatched".into(), "true".into());
    }
    if let Some(snippet) = snippet {
        item.snippet = Some(snippet);
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::provider::ProviderQueryOptions;
    use crate::query::ParsedQuery;
    use crate::store::EntryRecord;

    fn setup() -> (tempfile::TempDir, Arc<IndexStore>, FileIndexProvider) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(IndexStore::open(dir.path().join("index.db")).unwrap());
        let provider = FileIndexProvider::new(store.clone());
        (dir, store, provider)
    }

    fn add_file(
        store: &IndexStore,
        root: &Path,
        rel: &str,
        content: Option<&str>,
        modified_ms: i64,
    ) -> i64 {
        let path = root.join(rel);
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let path_display = path.to_string_lossy().replace('/', "\\");
        let source_id = crate::store::path_key(&path);
        let is_dir = content.is_none() && rel.ends_with('/');
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
        let kind = if is_dir { "folder" } else { crate::kind::kind_or_other(ext.as_deref()) };
        let mut rec = EntryRecord::filesystem(
            &path_display,
            source_id,
            &name,
            is_dir,
            if content.is_some() { 1024 } else { 128 },
            Some(modified_ms - 10_000),
            Some(modified_ms),
            0,
            None,
        );
        rec.kind = kind.to_string();
        rec.category = category_for_kind(kind).as_str().to_string();
        rec.ext = ext;
        rec.extracted_text = content.map(|s| s.to_string());
        rec.extract_status = Some(if content.is_some() { "ok".into() } else { "skipped".into() });
        store.upsert_entry(&rec).unwrap()
    }

    fn run(
        provider: &FileIndexProvider,
        query: &str,
        config: &AppConfig,
    ) -> FileSearchOutput {
        let parsed = ParsedQuery::parse(query);
        let sq = crate::engine::search_query_from_parsed(&parsed, 12);
        provider
            .search(&sq, config, &ProviderQueryOptions { limit: Some(20), ..Default::default() })
            .unwrap()
    }

    fn content_config() -> AppConfig {
        let mut config = AppConfig::default();
        config.indexing.index_content = true;
        config.search.max_results = 20;
        config
    }

    #[test]
    fn exact_prefix_substring_and_content_ranking() {
        let (dir, store, provider) = setup();
        let root = dir.path();
        let now = crate::store::now_ms();
        add_file(&store, root, "report.pdf", Some("quarterly budget"), now - 86_400_000);
        add_file(&store, root, "quarterly-report-2026.pdf", Some("final numbers"), now - 86_400_000);
        add_file(&store, root, "my_report_notes.txt", Some("meeting notes"), now - 200 * 86_400_000);
        add_file(&store, root, "budget.xlsx", Some("invoice total"), now - 1000);

        let config = content_config();
        // Exact title beats prefix/token/substring.
        let out = run(&provider, "report.pdf", &config);
        assert_eq!(out.items[0].title, "report.pdf");
        assert_eq!(out.items[0].score, out.items[0].score.max(out.items[1].score));
        assert!(out.items[0].score > out.items[1].score);

        // Exact token beats substring; usage/recency shape the rest.
        let out = run(&provider, "report", &config);
        assert_eq!(out.items[0].title, "report.pdf");
        assert_eq!(out.items[0].id, format!("file:{}", crate::store::path_key(&root.join("report.pdf"))));

        // Substring "port" finds report.pdf via trigram.
        let out = run(&provider, "port", &config);
        assert!(out.items.iter().any(|i| i.title == "report.pdf"));

        // Content search finds body text.
        let out = run(&provider, "meeting", &config);
        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].title, "my_report_notes.txt");
        assert_eq!(out.items[0].metadata.get("matchField").map(String::as_str), Some("content"));
        assert!(out.items[0].snippet.as_deref().unwrap_or("").contains("meeting"));
    }

    #[test]
    fn filters_kind_ext_tag_date_size_scope_and_booleans() {
        let (dir, store, provider) = setup();
        let root = dir.path();
        let now = crate::store::now_ms();
        let day = 86_400_000i64;
        add_file(&store, root, "invoice.pdf", Some("total due"), now);
        add_file(&store, root, "invoice.docx", Some("total due"), now - day);
        add_file(&store, root, "old-invoice.pdf", Some("archive"), now - 60 * day);
        add_file(&store, root, "receipt.txt", Some("paid"), now);
        let tagged_id = add_file(&store, root, "tagged.txt", Some("work notes"), now);
        // Set metadata/tags on the tagged file.
        store
            .update_content(
                tagged_id,
                Some("work notes"),
                "ok",
                Some(r#"{"title":"Tagged Work Notes","author":"Jane Doe","keywords":["alpha"]}"#),
                Some(r#"["work","finance"]"#),
                Some("tagged work notes jane doe alpha"),
            )
            .unwrap();
        let config = content_config();

        let pdfs = run(&provider, "kind:pdf invoice", &config);
        assert!(pdfs.items.iter().all(|i| i.metadata.get("kind").map(String::as_str) == Some("pdf")));
        assert_eq!(pdfs.items.len(), 2);

        let docs = run(&provider, "kind:document invoice", &config);
        // Parity F-FILE-05: `document` covers doc/docx/odt/rtf/text/code — not PDF.
        assert_eq!(docs.items.len(), 1);
        assert_eq!(docs.items[0].title, "invoice.docx");

        let ext_only = run(&provider, "ext:docx invoice", &config);
        assert_eq!(ext_only.items.len(), 1);
        assert_eq!(ext_only.items[0].title, "invoice.docx");

        let excluded = run(&provider, "invoice -kind:pdf", &config);
        assert!(excluded.items.iter().all(|i| i.title != "invoice.pdf" && i.title != "old-invoice.pdf"));
        assert!(excluded.items.iter().any(|i| i.title == "invoice.docx"));

        let or_query = run(&provider, "receipt OR tagged", &config);
        assert_eq!(or_query.items.len(), 2);

        let by_tag = run(&provider, "tag:work", &config);
        assert_eq!(by_tag.items.len(), 1);
        assert_eq!(by_tag.items[0].title, "tagged.txt");

        let by_author = run(&provider, "author:jane", &config);
        assert_eq!(by_author.items.len(), 1);

        let by_name = run(&provider, "name:invoice", &config);
        assert_eq!(by_name.items.len(), 3);

        let recent = run(&provider, "date:today invoice", &config);
        assert_eq!(recent.items.len(), 1, "only invoice.pdf created ~today (docx is yesterday)");

        let big = run(&provider, "size:>100B invoice", &config);
        assert_eq!(big.items.len(), 3);

        let small = run(&provider, "size:<10B invoice", &config);
        assert!(small.items.is_empty());

        // Folder scope: the temp root's final component.
        let folder_name = root.file_name().unwrap().to_string_lossy().to_string();
        let scoped = run(&provider, &format!("in:{folder_name} invoice"), &config);
        assert_eq!(scoped.items.len(), 3);
        let unscoped = run(&provider, "in:definitely-not-a-folder invoice", &config);
        assert!(unscoped.items.is_empty());
    }

    #[test]
    fn fuzzy_matching_and_toggle() {
        let (dir, store, provider) = setup();
        let root = dir.path();
        let now = crate::store::now_ms();
        add_file(&store, root, "quarterly.pdf", Some("numbers"), now);
        let mut config = content_config();
        let hit = run(&provider, "quartrly", &config);
        assert_eq!(hit.items.len(), 1, "typo distance 1 matches when fuzzy enabled");
        assert_eq!(hit.items[0].metadata.get("matchField").map(String::as_str), Some("name"));
        config.search.fuzzy_matching = false;
        let miss = run(&provider, "quartrly", &config);
        assert!(miss.items.is_empty(), "fuzzy disabled drops typo matches");
    }

    #[test]
    fn facets_total_and_pagination() {
        let (dir, store, provider) = setup();
        let root = dir.path();
        let now = crate::store::now_ms();
        for i in 0..7 {
            add_file(&store, root, &format!("note-{i}.txt"), Some("hello"), now - i * 1000);
        }
        add_file(&store, root, "pic.png", None, now);
        let config = content_config();
        let parsed = ParsedQuery::parse("note");
        let sq = crate::engine::search_query_from_parsed(&parsed, 12);
        let page = provider
            .search(
                &sq,
                &config,
                &ProviderQueryOptions { offset: 0, limit: Some(3), category: None },
            )
            .unwrap();
        assert_eq!(page.total_matches, 7);
        assert_eq!(page.items.len(), 3);
        assert!(page.facets.iter().any(|f| f.id == "text" && f.count == 7));
        let page2 = provider
            .search(
                &sq,
                &config,
                &ProviderQueryOptions { offset: 3, limit: Some(3), category: None },
            )
            .unwrap();
        assert_eq!(page2.items.len(), 3);
        assert_ne!(page.items[0].id, page2.items[0].id);
    }

    #[test]
    fn provider_trait_query_returns_items() {
        let (dir, store, provider) = setup();
        let now = crate::store::now_ms();
        add_file(&store, dir.path(), "alpha.txt", Some("body"), now);
        let config = content_config();
        let parsed = ParsedQuery::parse("alpha");
        let sq = crate::engine::search_query_from_parsed(&parsed, 12);
        let ctx = crate::provider::ProviderContext { config: &config, request_id: 1 };
        let items = provider.query(&ctx, &sq);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].provider, "files");
        assert_eq!(items[0].actions[0].kind, ActionKind::Open);
    }

    #[test]
    fn shortcut_files_hide_lnk_extension_in_title_and_type_label() {
        let (dir, store, provider) = setup();
        let root = dir.path();
        let now = crate::store::now_ms();
        add_file(&store, root, "rustyfiles.lnk", None, now);
        add_file(&store, root, "report.txt", Some("plain"), now - 1000);
        let config = content_config();

        // Searching the full filename, `.lnk` included, still finds the shortcut.
        let full = run(&provider, "rustyfiles.lnk", &config);
        assert_eq!(full.items.len(), 1);
        let item = &full.items[0];
        let real_path = root.join("rustyfiles.lnk").to_string_lossy().replace('/', "\\");
        assert_eq!(item.id, format!("file:{}", crate::store::path_key(&root.join("rustyfiles.lnk"))));
        assert_eq!(item.title, "rustyfiles");
        let subtitle = item.subtitle.clone().unwrap();
        assert!(subtitle.contains("Shortcut · Application"), "{subtitle}");
        assert!(!subtitle.to_ascii_lowercase().contains(".lnk"), "{subtitle}");
        assert_eq!(item.metadata.get("path").map(String::as_str), Some(real_path.as_str()));
        assert_eq!(item.metadata.get("ext").map(String::as_str), Some("lnk"));
        match &item.preview {
            PreviewData::File { path, .. } => assert_eq!(path, &real_path),
            other => panic!("expected file preview, got {other:?}"),
        }
        assert!(item
            .actions
            .iter()
            .any(|a| matches!(&a.kind, ActionKind::CopyText { text } if text == &real_path)));
        assert!(item.actions.iter().any(|a| a.kind == ActionKind::RevealInExplorer));

        // The stripped display name also matches.
        let stem = run(&provider, "rustyfiles", &config);
        assert_eq!(stem.items.len(), 1);
        assert_eq!(stem.items[0].title, "rustyfiles");

        // Regular files keep their full title and kind label.
        let plain = run(&provider, "report.txt", &config);
        assert_eq!(plain.items.len(), 1);
        assert_eq!(plain.items[0].title, "report.txt");
        let plain_sub = plain.items[0].subtitle.clone().unwrap();
        assert!(plain_sub.contains("Text"), "{plain_sub}");
        assert!(!plain_sub.contains("Shortcut"), "{plain_sub}");

        // The recents shelf uses the same display title/label and keeps the real path for actions.
        store
            .record_usage(
                &crate::store::path_key(&root.join("rustyfiles.lnk")),
                Some("file"),
                1.0,
                now,
            )
            .unwrap();
        let recent = provider.recent(10).unwrap();
        let lnk_recent = recent.iter().find(|i| i.id == item.id).cloned().unwrap();
        assert_eq!(lnk_recent.title, "rustyfiles");
        let recent_sub = lnk_recent.subtitle.clone().unwrap();
        assert!(recent_sub.contains("Shortcut · Application"), "{recent_sub}");
        assert!(!recent_sub.to_ascii_lowercase().contains(".lnk"), "{recent_sub}");
        assert!(lnk_recent
            .actions
            .iter()
            .any(|a| matches!(&a.kind, ActionKind::CopyText { text } if text == &real_path)));
    }

    #[test]
    fn lnk_display_helpers_are_case_insensitive_and_skip_folders() {
        assert_eq!(strip_lnk_suffix("RustyFiles.LNK"), Some("RustyFiles"));
        assert_eq!(strip_lnk_suffix("plain.txt"), None);
        assert_eq!(strip_lnk_suffix(".lnk"), None);
        let (title, label) = file_display("TOOL.LnK", "application", Some("lnk"), "C:\\x\\TOOL.LnK");
        assert_eq!(title, "TOOL");
        assert_eq!(label, "Shortcut · Application");
        let (title, label) = file_display("archive.lnk", "folder", Some("lnk"), "C:\\x\\archive.lnk");
        assert_eq!(title, "archive.lnk");
        assert_eq!(label, "Folder");
        let (title, label) = file_display("report.pdf", "pdf", Some("pdf"), "C:\\x\\report.pdf");
        assert_eq!(title, "report.pdf");
        assert_eq!(label, "PDF");
    }
}
