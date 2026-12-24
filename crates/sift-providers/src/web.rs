//! Web search fallback rows, keyword-scoped search engines, direct URL/domain detection, cached
//! Wikipedia summary/opensearch cards and optional per-engine suggestions.
//!
//! Engines come from the data-driven catalog in `sift_core::search_engines` (built-ins,
//! user custom engines and plugin-contributed engines). A leading keyword or bang (`g rust`,
//! `!g rust`, `yt lofi`, `gh sift-kit`) produces that engine's search row first plus live
//! suggestions from its own endpoint; keyword-only input shows a short hint row. All network
//! work happens on background workers with time-boxed HTTP and on-disk caches; the search path
//! only reads memory. No telemetry, no cookies, no identifiers, and no result-page scraping.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sift_core::model::{
    ActionKind, EngineSwitchOption, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::search_engines::{
    build_engine_url, PluginEngineSpec, ResolvedEngines, SearchEngineInfo, SearchEngineSource,
    SearchEnginesConfig, BUILTIN_ENGINES,
};
use sift_core::SearchQuery;

use crate::net::HttpClient;
use crate::util::{
    encode_payload, format_number, html_decode, json_string_array, normalize, now_unix,
    offline_enabled, read_json_file, url_encode_component, url_encode_query, write_json_file,
};

pub const PROVIDER_ID: &str = "web";

const WIKI_TTL_SECS: u64 = 24 * 3600;
const SUGGEST_TTL_SECS: u64 = 10 * 60;
const FALLBACK_SCORE: f32 = 0.12;
const SUGGEST_SCORE: f32 = 0.20;
const KEYWORD_ROW_SCORE: f32 = 0.24;
const KEYWORD_HINT_SCORE: f32 = 0.24;
const MAX_WIKI_CACHE: usize = 200;
const MAX_SUGGEST_CACHE: usize = 200;
const MAX_SUGGESTIONS: usize = 6;
const MAX_SWITCH_ENGINES: usize = 4;

/// Legacy engine enum kept for backward-compatible `web.json` parsing, `SIFT_SEARCH_ENGINE`
/// and existing tests. URLs are resolved through the data-driven built-in catalog.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebEngine {
    Google,
    Bing,
    DuckDuckGo,
    Brave,
}

impl Default for WebEngine {
    fn default() -> Self {
        WebEngine::Bing
    }
}

impl WebEngine {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "google" | "g" => Some(WebEngine::Google),
            "bing" => Some(WebEngine::Bing),
            "duckduckgo" | "ddg" | "duck" => Some(WebEngine::DuckDuckGo),
            "brave" => Some(WebEngine::Brave),
            _ => None,
        }
    }

    /// Catalog id of this legacy engine (`google`, `bing`, `duckduckgo`, `brave`).
    pub fn engine_id(self) -> &'static str {
        match self {
            WebEngine::Google => "google",
            WebEngine::Bing => "bing",
            WebEngine::DuckDuckGo => "duckduckgo",
            WebEngine::Brave => "brave",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "google" => Some(WebEngine::Google),
            "bing" => Some(WebEngine::Bing),
            "duckduckgo" => Some(WebEngine::DuckDuckGo),
            "brave" => Some(WebEngine::Brave),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        builtin_template(self.engine_id()).map(|e| e.label).unwrap_or("Bing")
    }

    pub fn search_url(self, query: &str) -> String {
        let template = builtin_template(self.engine_id())
            .map(|e| e.search_url)
            .unwrap_or("https://www.bing.com/search?q={query}");
        build_engine_url(template, query)
    }

    pub fn suggest_url(self, query: &str) -> String {
        let template = builtin_template(self.engine_id())
            .and_then(|e| e.suggest_url)
            .unwrap_or("https://api.bing.com/osjson.aspx?query={query}");
        build_engine_url(template, query)
    }
}

fn builtin_template(id: &str) -> Option<&'static sift_core::search_engines::BuiltinEngine> {
    BUILTIN_ENGINES.iter().find(|e| e.id == id)
}

/// Legacy pre-v4 provider settings (`web.json` shape). Still loaded by [`WebSettings::load`] and
/// used by older tests/embedders; new code reads `AppConfig::search_engines` and legacy values are
/// migrated into it on config load.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSettings {
    pub engine: WebEngine,
    pub suggestions: bool,
    pub wikipedia: bool,
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            engine: WebEngine::Bing,
            suggestions: false,
            wikipedia: true,
        }
    }
}

impl WebSettings {
    /// Load optional provider settings: `SIFT_SEARCH_ENGINE` env override (the pre-rename
    /// variable name is a fallback), then `%APPDATA%\Sift\web.json`
    /// (`{"engine":"duckduckgo","suggestions":true,...}`).
    pub fn load() -> Self {
        let mut settings = read_json_file::<WebSettings>(&crate::util::data_dir().join("web.json"))
            .unwrap_or_default();
        if let Some(engine) = sift_core::env::var("SEARCH_ENGINE") {
            if let Some(parsed) = WebEngine::parse(&engine) {
                settings.engine = parsed;
            }
        }
        if let Some(flag) = sift_core::env::var("WEB_SUGGESTIONS") {
            settings.suggestions = matches!(
                flag.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            );
        }
        settings
    }

    /// Map legacy settings to the v4 engine configuration (used by tests/adapters).
    pub fn to_search_engines(&self) -> SearchEnginesConfig {
        let mut config = SearchEnginesConfig::default();
        config.default_engine = self.engine.engine_id().to_string();
        config.suggestions = self.suggestions;
        config.wikipedia = self.wikipedia;
        config
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlDetection {
    Safe(String),
    Blocked { scheme: String, raw: String },
}

const SAFE_SCHEMES: &[&str] = &[
    "http",
    "https",
    "mailto",
    "ms-settings",
    "ms-screenclip",
    "tel",
    "sms",
    "msteams",
];
const BLOCKED_SCHEMES: &[&str] = &[
    "file",
    "javascript",
    "vbscript",
    "data",
    "cmd",
    "shell",
    "powershell",
    "ms-msdt",
    "search-ms",
];

fn looks_like_tld(tld: &str) -> bool {
    if tld.len() == 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    matches!(
        tld,
        "com"
            | "org"
            | "net"
            | "edu"
            | "gov"
            | "mil"
            | "int"
            | "io"
            | "dev"
            | "app"
            | "ai"
            | "co"
            | "me"
            | "tv"
            | "info"
            | "biz"
            | "xyz"
            | "online"
            | "site"
            | "tech"
            | "store"
            | "blog"
            | "cloud"
            | "design"
            | "news"
            | "wiki"
            | "world"
            | "today"
            | "life"
            | "live"
            | "pro"
            | "studio"
            | "software"
            | "systems"
            | "solutions"
            | "agency"
            | "digital"
            | "media"
            | "email"
            | "link"
            | "page"
            | "website"
            | "space"
            | "fun"
            | "art"
            | "game"
            | "games"
            | "social"
            | "team"
            | "tools"
            | "zone"
            | "one"
            | "top"
            | "local"
            | "localhost"
            | "internal"
            | "test"
            | "example"
            | "invalid"
    )
}

fn ipv4_like(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.chars().all(|c| c.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|v| v <= 255)
        })
}

/// Detect a typed URL/domain. Returns `Blocked` for dangerous schemes.
pub fn detect_url(query: &str) -> Option<UrlDetection> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    if trimmed.contains("://") || trimmed.starts_with("mailto:") {
        if let Some(idx) = trimmed.find(':') {
            let scheme = trimmed[..idx].to_ascii_lowercase();
            if BLOCKED_SCHEMES.contains(&scheme.as_str()) {
                return Some(UrlDetection::Blocked {
                    scheme,
                    raw: trimmed.to_string(),
                });
            }
            if SAFE_SCHEMES.contains(&scheme.as_str()) {
                return Some(UrlDetection::Safe(trimmed.to_string()));
            }
            return None;
        }
    }
    // Other `scheme:payload` forms without `//` (mailto:, ms-settings:, javascript:, …).
    if let Some(idx) = trimmed.find(':') {
        let scheme = trimmed[..idx].to_ascii_lowercase();
        let rest = &trimmed[idx + 1..];
        if scheme.len() >= 2
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            && !rest.is_empty()
            && (SAFE_SCHEMES.contains(&scheme.as_str())
                || BLOCKED_SCHEMES.contains(&scheme.as_str()))
        {
            // Avoid treating `foo.com:8080` (port) as a scheme: require non-numeric payload for
            // unknown-looking schemes, and allow known schemes.
            if BLOCKED_SCHEMES.contains(&scheme.as_str()) {
                return Some(UrlDetection::Blocked {
                    scheme,
                    raw: trimmed.to_string(),
                });
            }
            if SAFE_SCHEMES.contains(&scheme.as_str()) && !rest.chars().all(|c| c.is_ascii_digit())
            {
                return Some(UrlDetection::Safe(trimmed.to_string()));
            }
        }
    }
    // Bare host / domain / IPv4 / localhost, optionally with port, path, query or fragment.
    let host_end = trimmed
        .find(|c| matches!(c, '/' | '?' | '#'))
        .unwrap_or(trimmed.len());
    let authority = &trimmed[..host_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host_raw, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, Some(p)),
        Some(_) => return None,
        None => (authority, None),
    };
    let host = host_raw.to_lowercase();
    if host_raw.ends_with('.') {
        return None;
    }
    let rest = &trimmed[host_end..];
    if host == "localhost" {
        return Some(UrlDetection::Safe(format!("http://{trimmed}")));
    }
    if ipv4_like(host_raw) {
        return Some(UrlDetection::Safe(format!("http://{trimmed}")));
    }
    let host_no_www = host.strip_prefix("www.").unwrap_or(&host);
    let labels: Vec<&str> = host_no_www.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    let valid_label = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if !labels.iter().all(|l| valid_label(l)) {
        return None;
    }
    let tld = *labels.last().unwrap_or(&"");
    if !looks_like_tld(tld) {
        return None;
    }
    if !host_raw.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let _ = port;
    let _ = rest;
    Some(UrlDetection::Safe(format!("https://{trimmed}")))
}

// ── Wikipedia cache & parsing ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct WikiEntry {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub extract: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub fetched_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CachedWiki {
    #[serde(default)]
    pub fetched_at: u64,
    #[serde(default)]
    pub results: Vec<WikiEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct WikiCache {
    #[serde(default)]
    pub entries: BTreeMap<String, CachedWiki>,
}

pub fn wiki_cache_path() -> std::path::PathBuf {
    crate::util::cache_dir("web-wiki.json")
}

fn load_wiki_cache() -> WikiCache {
    read_json_file::<WikiCache>(&wiki_cache_path()).unwrap_or_default()
}

fn save_wiki_cache(cache: &WikiCache) {
    write_json_file(&wiki_cache_path(), cache);
}

/// Parse Wikipedia's `action=opensearch` response into `(title, description, url)` rows.
pub fn parse_opensearch(value: &serde_json::Value) -> Vec<(String, String, String)> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    let titles = arr.get(1).and_then(|v| v.as_array());
    let descriptions = arr.get(2).and_then(|v| v.as_array());
    let urls = arr.get(3).and_then(|v| v.as_array());
    let Some(titles) = titles else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, title) in titles.iter().enumerate() {
        let Some(title) = title.as_str() else {
            continue;
        };
        let title = html_decode(title);
        let description = descriptions
            .and_then(|d| d.get(idx))
            .and_then(|v| v.as_str())
            .map(html_decode)
            .unwrap_or_default();
        let url = urls
            .and_then(|u| u.get(idx))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                format!(
                    "https://en.wikipedia.org/wiki/{}",
                    url_encode_component(&title.replace(' ', "_"))
                )
            });
        out.push((title, description, url));
    }
    out
}

/// Parse a Wikipedia REST summary response.
pub fn parse_wiki_summary(value: &serde_json::Value, query: &str, now: u64) -> Option<WikiEntry> {
    let title = value
        .get("title")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if title.is_empty() {
        return None;
    }
    let page_type = value
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("standard");
    if matches!(
        page_type,
        "https://mediawiki.org/wiki/HyperSwitch/errors/not_found" | "no-extract"
    ) {
        return None;
    }
    let description = value
        .get("description")
        .and_then(|v| v.as_str())
        .map(html_decode)
        .unwrap_or_default();
    let extract = value
        .get("extract")
        .and_then(|v| v.as_str())
        .map(html_decode)
        .unwrap_or_default();
    let thumbnail = value
        .get("thumbnail")
        .and_then(|t| t.get("source"))
        .and_then(|v| v.as_str())
        .filter(|s| s.starts_with("https://"))
        .map(|s| s.to_string());
    let url = value
        .get("content_urls")
        .and_then(|c| c.get("desktop"))
        .and_then(|d| d.get("page"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            format!(
                "https://en.wikipedia.org/wiki/{}",
                url_encode_component(&title.replace(' ', "_"))
            )
        });
    if description.is_empty() && extract.is_empty() && query.is_empty() {
        return None;
    }
    Some(WikiEntry {
        title,
        description,
        extract,
        thumbnail,
        url,
        fetched_at: now,
    })
}

fn fetch_wiki(client: &HttpClient, query: &str) -> Vec<WikiEntry> {
    let now = now_unix();
    let search_url = format!(
        "https://en.wikipedia.org/w/api.php?action=opensearch&search={}&limit=3&format=json&origin=*",
        url_encode_query(query)
    );
    let mut results = Vec::new();
    let mut title_for_summary: Option<(String, String, String)> = None;
    if let Ok(json) = client.get_json(&search_url) {
        let rows = parse_opensearch(&json);
        if let Some(first) = rows.first() {
            title_for_summary = Some(first.clone());
        }
        for row in rows.into_iter().skip(1).take(2) {
            results.push(WikiEntry {
                title: row.0,
                description: row.1,
                url: row.2,
                fetched_at: now,
                ..Default::default()
            });
        }
    }
    let (title, _desc, _url) = match title_for_summary {
        Some(t) => Some(t),
        None => Some((query.to_string(), String::new(), String::new())),
    }
    .unwrap();
    let summary_url = format!(
        "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
        url_encode_component(&title.replace(' ', "_"))
    );
    if let Ok(summary_json) = client.get_json(&summary_url) {
        if let Some(entry) = parse_wiki_summary(&summary_json, query, now) {
            results.insert(0, entry);
        }
    }
    results.truncate(3);
    results
}

// ── Suggestions cache & parsing ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SuggestEntry {
    #[serde(default)]
    pub fetched_at: u64,
    #[serde(default)]
    pub suggestions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SuggestCache {
    #[serde(default)]
    pub entries: BTreeMap<String, SuggestEntry>,
}

pub fn suggest_cache_path() -> std::path::PathBuf {
    crate::util::cache_dir("web-suggest.json")
}

fn load_suggest_cache() -> SuggestCache {
    read_json_file::<SuggestCache>(&suggest_cache_path()).unwrap_or_default()
}

fn save_suggest_cache(cache: &SuggestCache) {
    write_json_file(&suggest_cache_path(), cache);
}

/// Parse autocomplete JSON (JSON array / OpenSearch `["q",[titles],…]` / DuckDuckGo object
/// array) capped to `limit`. Engine-agnostic; `engine` is kept for API compatibility.
pub fn parse_suggestions(engine: WebEngine, body: &str, limit: usize) -> Vec<String> {
    let _ = engine;
    parse_suggestion_body(body, limit)
}

/// Parse an engine's suggestion response body. Handles the Google/Bing/YouTube/Wikipedia
/// `["query", ["s1", "s2", …]]` shape, DuckDuckGo's `["q", [{"phrase": "…"}]]`, and plain arrays.
pub fn parse_suggestion_body(body: &str, limit: usize) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let mut values: Vec<String> = if let Some(second) = value.get(1) {
        if second.is_array() {
            json_string_array(second)
        } else {
            json_string_array(&value)
        }
    } else if let Some(suggestions) = value.get("suggestions") {
        json_string_array(suggestions)
    } else {
        json_string_array(&value)
    };
    values.retain(|s| !s.trim().is_empty());
    let mut seen = std::collections::HashSet::new();
    values.retain(|s| seen.insert(s.to_lowercase()));
    values.truncate(limit);
    values
}

fn suggest_cache_key(engine_id: &str, normalized_query: &str) -> String {
    format!("{engine_id}|{normalized_query}")
}

fn fetch_suggestions(client: &HttpClient, engine: &SearchEngineInfo, query: &str) -> Vec<String> {
    let Some(template) = engine.suggest_url.as_deref() else {
        return Vec::new();
    };
    let url = build_engine_url(template, query);
    match client.get_text(&url) {
        Ok(body) => parse_suggestion_body(&body, MAX_SUGGESTIONS),
        Err(_) => Vec::new(),
    }
}

// ── Keyword / bang parsing ──────────────────────────────────────────────────────────────────

/// A leading engine keyword (`g rust async`) or bang (`!g rust async`) matched against the
/// enabled catalog. `query` is the trimmed remainder after the keyword (empty for keyword-only
/// input).
#[derive(Debug, Clone, PartialEq)]
pub struct KeywordMatch<'a> {
    pub engine: &'a SearchEngineInfo,
    pub query: String,
    pub bang: bool,
}

/// Detect a leading engine keyword/bang in `raw`. Only the first whitespace-delimited token can
/// match; quoted first tokens (e.g. `"g force"`) are plain queries. Disabled engines never match.
pub fn parse_keyword<'a>(raw: &str, resolved: &'a ResolvedEngines) -> Option<KeywordMatch<'a>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('"') {
        return None;
    }
    let (first, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((first, rest)) => (first, rest.trim()),
        None => (trimmed, ""),
    };
    let (bang, token) = match first.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, first),
    };
    if token.is_empty() {
        return None;
    }
    let engine = resolved.match_keyword(&token.to_ascii_lowercase())?;
    Some(KeywordMatch {
        engine,
        query: rest.to_string(),
        bang,
    })
}

/// Resolve the effective engine catalog for one query: AppConfig `search_engines` (normalised),
/// legacy `WebSettings` adapter when present (tests/old embedders), env overrides, then plugin
/// engines from the shared handle.
fn resolve_engines(
    settings: &SearchEnginesConfig,
    legacy: Option<&WebSettings>,
    plugin_engines: &[PluginEngineSpec],
) -> ResolvedEngines {
    let mut config = settings.clone();
    if let Some(legacy) = legacy {
        config.default_engine = legacy.engine.engine_id().to_string();
        config.suggestions = legacy.suggestions;
        config.wikipedia = legacy.wikipedia;
    }
    let effective = config.effective();
    effective.resolve(plugin_engines)
}

fn insert_engine_metadata(item: &mut ResultItem, engine: &SearchEngineInfo) {
    item.metadata.insert("engine".into(), engine.label.clone());
    item.metadata
        .insert("engineId".into(), engine.id.clone());
    item.metadata
        .insert("engineLabel".into(), engine.label.clone());
    item.metadata
        .insert("engineKeyword".into(), engine.keyword.clone());
    item.metadata
        .insert("engineColor".into(), engine.color.clone());
    item.metadata
        .insert("engineInitial".into(), engine.initial.clone());
}

fn switch_options(
    resolved: &ResolvedEngines,
    current: &SearchEngineInfo,
    query: &str,
) -> Vec<EngineSwitchOption> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    resolved
        .switch_targets(&current.id, MAX_SWITCH_ENGINES)
        .into_iter()
        .map(|engine| EngineSwitchOption {
            id: engine.id.clone(),
            label: engine.label.clone(),
            keyword: engine.keyword.clone(),
            color: engine.color.clone(),
            initial: engine.initial.clone(),
            url: build_engine_url(&engine.search_url, query),
        })
        .collect()
}

fn engine_preview(
    resolved: &ResolvedEngines,
    engine: &SearchEngineInfo,
    query: &str,
    url: &str,
    kind: &str,
) -> PreviewData {
    PreviewData::SearchEngine {
        engine_id: engine.id.clone(),
        engine_label: engine.label.clone(),
        keyword: engine.keyword.clone(),
        color: engine.color.clone(),
        initial: engine.initial.clone(),
        query: query.trim().to_string(),
        url: url.to_string(),
        kind: kind.to_string(),
        switches: if kind == "hint" {
            Vec::new()
        } else {
            switch_options(resolved, engine, query)
        },
    }
}

// ── Provider ─────────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct SuggestJob {
    engine: SearchEngineInfo,
    query: String,
}

pub struct WebProvider {
    legacy: Option<WebSettings>,
    online: bool,
    plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
    wiki_cache: Arc<RwLock<WikiCache>>,
    suggest_cache: Arc<RwLock<SuggestCache>>,
    wiki_tx: Option<Sender<String>>,
    suggest_tx: Option<Sender<SuggestJob>>,
}

impl Default for WebProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl WebProvider {
    /// Production constructor: reads settings per query from `AppConfig::search_engines`;
    /// starts background cache workers when online.
    pub fn new() -> Self {
        let online = !offline_enabled();
        let plugin_engines = Arc::new(RwLock::new(Vec::new()));
        let (wiki, suggest) = if online {
            (load_wiki_cache(), load_suggest_cache())
        } else {
            (WikiCache::default(), SuggestCache::default())
        };
        Self::with_inner(None, online, plugin_engines, wiki, suggest)
    }

    /// Production constructor sharing the plugin engine handle with `PluginManager`.
    pub fn new_with_plugin_engines(
        plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
    ) -> Self {
        let online = !offline_enabled();
        let (wiki, suggest) = if online {
            (load_wiki_cache(), load_suggest_cache())
        } else {
            (WikiCache::default(), SuggestCache::default())
        };
        Self::with_inner(None, online, plugin_engines, wiki, suggest)
    }

    /// Offline constructor with default settings and no network workers (tests/offline mode).
    pub fn offline() -> Self {
        Self::with_inner(
            None,
            false,
            Arc::new(RwLock::new(Vec::new())),
            WikiCache::default(),
            SuggestCache::default(),
        )
    }

    /// Offline constructor that still resolves plugin-contributed engines from a shared handle.
    pub fn offline_with_plugin_engines(
        plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
    ) -> Self {
        Self::with_inner(
            None,
            false,
            plugin_engines,
            WikiCache::default(),
            SuggestCache::default(),
        )
    }

    pub fn with_settings(settings: WebSettings, online: bool) -> Self {
        let online = online && !offline_enabled();
        let (wiki, suggest) = if online {
            (load_wiki_cache(), load_suggest_cache())
        } else {
            (WikiCache::default(), SuggestCache::default())
        };
        Self::with_inner(
            Some(settings),
            online,
            Arc::new(RwLock::new(Vec::new())),
            wiki,
            suggest,
        )
    }

    /// Deterministic constructor with pre-seeded caches (tests). Legacy settings override the
    /// default engine, suggestions and Wikipedia toggles from `AppConfig`.
    pub fn for_tests(settings: WebSettings, wiki: WikiCache, suggest: SuggestCache) -> Self {
        Self::with_inner(
            Some(settings),
            false,
            Arc::new(RwLock::new(Vec::new())),
            wiki,
            suggest,
        )
    }

    /// Deterministic constructor with plugin engines (tests).
    pub fn for_tests_with_plugins(
        settings: Option<WebSettings>,
        wiki: WikiCache,
        suggest: SuggestCache,
        plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
    ) -> Self {
        Self::with_inner(settings, false, plugin_engines, wiki, suggest)
    }

    /// Legacy constructor signature kept for existing tests: uses `settings` as the legacy
    /// override and an empty plugin engine handle.
    pub fn with_parts(
        settings: WebSettings,
        online: bool,
        wiki: WikiCache,
        suggest: SuggestCache,
    ) -> Self {
        Self::with_inner(
            Some(settings),
            online,
            Arc::new(RwLock::new(Vec::new())),
            wiki,
            suggest,
        )
    }

    fn with_inner(
        legacy: Option<WebSettings>,
        online: bool,
        plugin_engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
        wiki: WikiCache,
        suggest: SuggestCache,
    ) -> Self {
        let wiki_cache = Arc::new(RwLock::new(wiki));
        let suggest_cache = Arc::new(RwLock::new(suggest));
        let mut wiki_tx = None;
        let mut suggest_tx = None;
        if online {
            let (tx, rx) = mpsc::channel::<String>();
            let cache = Arc::clone(&wiki_cache);
            let _ = std::thread::Builder::new()
                .name("sift-web-wiki".into())
                .spawn(move || {
                    let client = HttpClient::new(Duration::from_secs(4));
                    while let Ok(mut query) = rx.recv() {
                        std::thread::sleep(Duration::from_millis(250));
                        while let Ok(newer) = rx.try_recv() {
                            query = newer;
                        }
                        let normalized = normalize(&query);
                        let results = fetch_wiki(&client, &query);
                        if !results.is_empty() {
                            let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
                            guard.entries.insert(
                                normalized,
                                CachedWiki {
                                    fetched_at: now_unix(),
                                    results,
                                },
                            );
                            if guard.entries.len() > MAX_WIKI_CACHE {
                                let mut keys: Vec<(String, u64)> = guard
                                    .entries
                                    .iter()
                                    .map(|(k, v)| (k.clone(), v.fetched_at))
                                    .collect();
                                keys.sort_by_key(|(_, at)| *at);
                                for (key, _) in
                                    keys.into_iter().take(guard.entries.len() - MAX_WIKI_CACHE)
                                {
                                    guard.entries.remove(&key);
                                }
                            }
                            let snapshot = guard.clone();
                            drop(guard);
                            save_wiki_cache(&snapshot);
                        }
                    }
                });
            wiki_tx = Some(tx);

            let (tx, rx) = mpsc::channel::<SuggestJob>();
            let cache = Arc::clone(&suggest_cache);
            let _ = std::thread::Builder::new()
                .name("sift-web-suggest".into())
                .spawn(move || {
                    let client = HttpClient::new(Duration::from_secs(3));
                    while let Ok(mut job) = rx.recv() {
                        std::thread::sleep(Duration::from_millis(200));
                        while let Ok(newer) = rx.try_recv() {
                            job = newer;
                        }
                        let suggestions = fetch_suggestions(&client, &job.engine, &job.query);
                        let key = suggest_cache_key(&job.engine.id, &normalize(&job.query));
                        let mut guard = cache.write().unwrap_or_else(|p| p.into_inner());
                        guard.entries.insert(
                            key,
                            SuggestEntry {
                                fetched_at: now_unix(),
                                suggestions,
                            },
                        );
                        if guard.entries.len() > MAX_SUGGEST_CACHE {
                            let mut keys: Vec<(String, u64)> = guard
                                .entries
                                .iter()
                                .map(|(k, v)| (k.clone(), v.fetched_at))
                                .collect();
                            keys.sort_by_key(|(_, at)| *at);
                            for (key, _) in keys
                                .into_iter()
                                .take(guard.entries.len() - MAX_SUGGEST_CACHE)
                            {
                                guard.entries.remove(&key);
                            }
                        }
                        let snapshot = guard.clone();
                        drop(guard);
                        save_suggest_cache(&snapshot);
                    }
                });
            suggest_tx = Some(tx);
        }
        Self {
            legacy,
            online,
            plugin_engines,
            wiki_cache,
            suggest_cache,
            wiki_tx,
            suggest_tx,
        }
    }

    fn plugin_engine_snapshot(&self) -> Vec<PluginEngineSpec> {
        self.plugin_engines
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn resolved_for(&self, config: &sift_core::config::AppConfig) -> ResolvedEngines {
        let plugins = self.plugin_engine_snapshot();
        resolve_engines(&config.search_engines, self.legacy.as_ref(), &plugins)
    }

    /// Cached suggestions for `engine_id` + normalised query, if present. Returns
    /// `(suggestions, fresh)`.
    fn cached_suggestions(&self, engine_id: &str, normalized: &str) -> Option<(Vec<String>, bool)> {
        let key = suggest_cache_key(engine_id, normalized);
        let guard = self.suggest_cache.read().unwrap_or_else(|p| p.into_inner());
        let entry = guard.entries.get(&key)?;
        let fresh = now_unix().saturating_sub(entry.fetched_at) <= SUGGEST_TTL_SECS;
        Some((entry.suggestions.clone(), fresh))
    }

    fn schedule_suggestions(&self, engine: &SearchEngineInfo, query: &str) {
        if let Some(tx) = &self.suggest_tx {
            let _ = tx.send(SuggestJob {
                engine: engine.clone(),
                query: query.to_string(),
            });
        }
    }

    fn engine_suggestion_items(
        &self,
        resolved: &ResolvedEngines,
        engine: &SearchEngineInfo,
        query: &str,
        can_fetch: bool,
    ) -> Vec<ResultItem> {
        if engine.suggest_url.is_none() || !query_can_trigger_online(query) {
            return Vec::new();
        }
        let normalized = normalize(query);
        let mut items = Vec::new();
        let mut fresh = false;
        if let Some((suggestions, is_fresh)) = self.cached_suggestions(&engine.id, &normalized) {
            fresh = is_fresh;
            for suggestion in suggestions.iter().take(MAX_SUGGESTIONS) {
                items.push(suggestion_item(resolved, engine, query, suggestion));
            }
        }
        if !fresh && can_fetch {
            self.schedule_suggestions(engine, query);
        }
        items
    }
}

fn open_url_action(url: &str, title: &str, primary: bool) -> ResultAction {
    let action_id = format!("sp.open-url:{}", encode_payload(url));
    ResultAction {
        id: action_id,
        title: title.to_string(),
        kind: ActionKind::OpenUrl {
            url: url.to_string(),
        },
        shortcut: if primary { Some("Enter".into()) } else { None },
        is_primary: primary,
    }
}

fn copy_action(text: &str, title: &str) -> ResultAction {
    let action_id = format!("sp.copy:{}", encode_payload(text));
    ResultAction {
        id: action_id,
        title: title.to_string(),
        kind: ActionKind::CopyText {
            text: text.to_string(),
        },
        shortcut: None,
        is_primary: false,
    }
}

fn fallback_item(
    resolved: &ResolvedEngines,
    engine: &SearchEngineInfo,
    query_text: &str,
) -> ResultItem {
    let shown = query_text.trim();
    let url = build_engine_url(&engine.search_url, shown);
    let id = format!("web:search:{}", encode_payload(&url));
    let mut item = ResultItem::new(
        id,
        format!("Search the web for \u{201c}{shown}\u{201d}"),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "globe".into(),
        },
        FALLBACK_SCORE,
        PROVIDER_ID,
    )
    .with_subtitle(format!("Search with {}", engine.label))
    .with_action(open_url_action(
        &url,
        &format!("Open in {}", engine.label),
        true,
    ))
    .with_action(copy_action(&url, "Copy search link"))
    .with_metadata("kind", "web")
    .with_metadata("scope", "web")
    .with_metadata("query", shown)
    .with_metadata("url", url.clone());
    insert_engine_metadata(&mut item, engine);
    item.badge = Some(engine.label.clone());
    item.preview = engine_preview(resolved, engine, shown, &url, "search");
    item
}

fn keyword_search_item(
    resolved: &ResolvedEngines,
    engine: &SearchEngineInfo,
    query_text: &str,
    bang: bool,
) -> ResultItem {
    let shown = query_text.trim();
    let url = build_engine_url(&engine.search_url, shown);
    let id = format!("web:engine:{}", encode_payload(&url));
    let sigil = if bang {
        format!("!{}", engine.keyword)
    } else {
        engine.keyword.clone()
    };
    let mut item = ResultItem::new(
        id,
        format!("Search {} for \u{201c}{shown}\u{201d}", engine.label),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "globe".into(),
        },
        KEYWORD_ROW_SCORE,
        PROVIDER_ID,
    )
    .with_subtitle(format!("{} · keyword {}", engine.label, sigil))
    .with_action(open_url_action(
        &url,
        &format!("Open in {}", engine.label),
        true,
    ))
    .with_action(copy_action(&url, "Copy search link"))
    .with_metadata("kind", "webKeyword")
    .with_metadata("scope", "web")
    .with_metadata("query", shown)
    .with_metadata("url", url.clone())
    .with_metadata("bang", if bang { "1" } else { "0" });
    insert_engine_metadata(&mut item, engine);
    item.badge = Some(engine.label.clone());
    item.preview = engine_preview(resolved, engine, shown, &url, "search");
    item
}

fn keyword_hint_item(engine: &SearchEngineInfo, bang: bool) -> ResultItem {
    let sigil = if bang {
        format!("!{}", engine.keyword)
    } else {
        engine.keyword.clone()
    };
    let id = format!("web:engine-hint:{}", engine.id);
    let mut item = ResultItem::new(
        id,
        format!("{} \u{2014} type to search", engine.label),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "globe".into(),
        },
        KEYWORD_HINT_SCORE,
        PROVIDER_ID,
    )
    .with_subtitle(format!(
        "Type a query after {} to search {}",
        sigil, engine.label
    ))
    .with_metadata("kind", "webKeywordHint")
    .with_metadata("scope", "web")
    .with_metadata("query", "")
    .with_metadata("url", "")
    .with_metadata("keyword", sigil);
    insert_engine_metadata(&mut item, engine);
    item.badge = Some(engine.label.clone());
    item.preview = PreviewData::SearchEngine {
        engine_id: engine.id.clone(),
        engine_label: engine.label.clone(),
        keyword: engine.keyword.clone(),
        color: engine.color.clone(),
        initial: engine.initial.clone(),
        query: String::new(),
        url: String::new(),
        kind: "hint".into(),
        switches: Vec::new(),
    };
    item
}

fn url_item(url: &str) -> ResultItem {
    let id = format!("web:url:{}", encode_payload(url));
    let mut item = ResultItem::new(
        id,
        format!("Open {url}"),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "globe".into(),
        },
        0.94,
        PROVIDER_ID,
    )
    .with_subtitle("Open link in the default browser")
    .with_action(open_url_action(url, "Open URL", true))
    .with_action(copy_action(url, "Copy Link"))
    .with_metadata("kind", "url")
    .with_metadata("url", url.to_string());
    item.badge = Some("Link".into());
    item.preview = PreviewData::Url {
        url: url.to_string(),
        title: None,
    };
    item
}

fn blocked_item(scheme: &str, raw: &str) -> ResultItem {
    let id = format!("web:blocked:{}", encode_payload(raw));
    let mut item = ResultItem::new(
        id,
        format!("Blocked: {raw}"),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "shield".into(),
        },
        0.85,
        PROVIDER_ID,
    )
    .with_subtitle(format!(
        "The '{scheme}:' scheme is blocked for safety and was not opened"
    ))
    .with_metadata("kind", "webBlocked")
    .with_metadata("scheme", scheme);
    item.badge = Some("Blocked".into());
    item.preview = PreviewData::Error {
        message: format!(
            "Sift refuses to open '{raw}'. The '{scheme}:' scheme can run local commands or scripts, so it is never launched from a typed or pasted query."
        ),
    };
    item
}

fn wiki_item(entry: &WikiEntry, exact: bool, cached: bool) -> ResultItem {
    let score = if exact { 0.78 } else { 0.66 };
    let id = format!("web:wiki:{}", encode_payload(&entry.url));
    let subtitle = if !entry.description.is_empty() {
        entry.description.clone()
    } else if !entry.extract.is_empty() {
        let snippet: String = entry.extract.chars().take(120).collect();
        if entry.extract.chars().count() > 120 {
            format!("{snippet}…")
        } else {
            snippet
        }
    } else {
        "Wikipedia".into()
    };
    let mut item = ResultItem::new(
        id,
        entry.title.clone(),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "book".into(),
        },
        score,
        PROVIDER_ID,
    )
    .with_subtitle(subtitle)
    .with_action(open_url_action(&entry.url, "Open on Wikipedia", true))
    .with_action(copy_action(&entry.url, "Copy Link"))
    .with_metadata("kind", "wikipedia")
    .with_metadata("source", "wikipedia")
    .with_metadata("url", entry.url.clone())
    .with_metadata("title", entry.title.clone())
    .with_metadata("description", entry.description.clone())
    .with_metadata("extract", entry.extract.clone())
    .with_metadata("cache", if cached { "cached" } else { "fresh" });
    if let Some(thumb) = &entry.thumbnail {
        item.metadata.insert("thumbnail".into(), thumb.clone());
    }
    item.badge = Some("Wikipedia".into());
    let body = if entry.extract.is_empty() {
        format!(
            "{}\n\n{}\n\nWikipedia · CC BY-SA",
            entry.description, entry.url
        )
    } else {
        format!("{}\n\n{}\n\nWikipedia · CC BY-SA", entry.extract, entry.url)
    };
    item.preview = PreviewData::Text {
        title: entry.title.clone(),
        body,
        language: None,
    };
    item
}

fn suggestion_item(
    resolved: &ResolvedEngines,
    engine: &SearchEngineInfo,
    query_text: &str,
    suggestion: &str,
) -> ResultItem {
    let url = build_engine_url(&engine.search_url, suggestion);
    let id = format!("web:suggest:{}", encode_payload(&url));
    let mut item = ResultItem::new(
        id,
        suggestion.to_string(),
        ResultCategory::WebSearch,
        IconRef::Symbol {
            name: "search".into(),
        },
        SUGGEST_SCORE,
        PROVIDER_ID,
    )
    .with_subtitle(format!(
        "Search {} for \u{201c}{suggestion}\u{201d}",
        engine.label
    ))
    .with_action(open_url_action(
        &url,
        &format!("Open in {}", engine.label),
        true,
    ))
    .with_action(copy_action(&url, "Copy search link"))
    .with_metadata("kind", "webSuggest")
    .with_metadata("scope", "web")
    .with_metadata("query", query_text.trim())
    .with_metadata("suggestion", suggestion)
    .with_metadata("url", url.clone());
    insert_engine_metadata(&mut item, engine);
    item.badge = Some(engine.label.clone());
    item.preview = engine_preview(resolved, engine, suggestion, &url, "suggestion");
    item
}

fn query_can_trigger_online(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 80 {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() || words.len() > 8 {
        return false;
    }
    !trimmed.chars().any(|c| {
        matches!(
            c,
            ':' | '/'
                | '\\'
                | '@'
                | '+'
                | '='
                | '<'
                | '>'
                | '{'
                | '}'
                | '['
                | ']'
                | '('
                | ')'
                | '*'
                | '^'
                | '!'
                | '%'
                | '#'
                | '$'
                | '~'
                | '|'
                | '\n'
                | '\t'
        )
    }) && trimmed.chars().any(|c| c.is_alphabetic())
}

impl WebProvider {
    fn keyword_items(
        &self,
        resolved: &ResolvedEngines,
        matched: KeywordMatch<'_>,
    ) -> Vec<ResultItem> {
        let engine = matched.engine.clone();
        let query = matched.query.trim();
        if query.is_empty() {
            return vec![keyword_hint_item(&engine, matched.bang)];
        }
        let mut items = vec![keyword_search_item(
            resolved,
            &engine,
            query,
            matched.bang,
        )];
        if resolved.suggestions {
            let can_fetch = self.online && query_can_trigger_online(query);
            items.extend(self.engine_suggestion_items(resolved, &engine, query, can_fetch));
        }
        items
    }
}

impl ResultProvider for WebProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Web"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::WebSearch]
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() {
            return Vec::new();
        }
        let mut items = Vec::new();

        // 1) Direct URL/domain or blocked scheme.
        if let Some(detection) = detect_url(raw) {
            match detection {
                UrlDetection::Safe(url) => {
                    items.push(url_item(&url));
                    return items;
                }
                UrlDetection::Blocked { scheme, raw } => {
                    items.push(blocked_item(&scheme, &raw));
                    return items;
                }
            }
        }

        let resolved = self.resolved_for(ctx.config);

        // 2) Keyword/bang-scoped engine query: `g rust async`, `!g rust async`, `yt lofi`, `g`.
        if let Some(matched) = parse_keyword(raw, &resolved) {
            return self.keyword_items(&resolved, matched);
        }

        let text = query.text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let fallback_enabled = ctx.config.search.show_web_fallback;
        let normalized = normalize(text);

        // 3) Wikipedia (cached summary/opensearch; async refresh when missing or stale) — plain
        //    queries only; keyword-scoped queries stay on their engine.
        if resolved.wikipedia && query_can_trigger_online(text) {
            let cached = {
                let guard = self.wiki_cache.read().unwrap_or_else(|p| p.into_inner());
                guard.entries.get(&normalized).cloned()
            };
            let fresh = cached
                .as_ref()
                .is_some_and(|c| now_unix().saturating_sub(c.fetched_at) <= WIKI_TTL_SECS);
            if let Some(entry) = cached {
                for (idx, result) in entry.results.iter().take(3).enumerate() {
                    if result.title.is_empty() {
                        continue;
                    }
                    let exact = normalize(&result.title) == normalized;
                    let mut item = wiki_item(result, exact, !fresh);
                    item.score = (item.score - idx as f32 * 0.04).max(0.5);
                    items.push(item);
                }
            }
            if !fresh && self.online && query_can_trigger_online(text) {
                if let Some(tx) = &self.wiki_tx {
                    let _ = tx.send(text.to_string());
                }
            }
        }

        // 4) Default engine: suggestions (when enabled) + the "Search the web for …" row.
        let Some(engine) = resolved.default_engine().cloned() else {
            return items;
        };
        let can_fetch = self.online && query_can_trigger_online(text);
        if resolved.suggestions && fallback_enabled {
            items.extend(self.engine_suggestion_items(&resolved, &engine, text, can_fetch));
        }
        if fallback_enabled {
            items.push(fallback_item(&resolved, &engine, text));
        }
        items
    }
}

/// Default export for discoverability: the legacy search URL used for a query.
pub fn search_url_for(query: &str) -> String {
    WebSettings::load().engine.search_url(query)
}

/// Render the legacy default engine name (used in previews/diagnostics).
pub fn default_engine_label() -> &'static str {
    WebSettings::load().engine.label()
}

// Keep helpers referenced from tests/other crates without warnings.
#[allow(dead_code)]
fn _unused_helpers() {
    let _ = format_number(1.0);
    let _ = SearchEngineSource::Builtin;
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;
    use sift_core::search_engines::{CustomSearchEngine, PluginEngineSpec};

    fn make_query(raw: &str) -> SearchQuery {
        let parsed = sift_core::ParsedQuery::parse(raw);
        SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        }
    }

    fn run(provider: &WebProvider, raw: &str, config: &AppConfig) -> Vec<ResultItem> {
        let ctx = ProviderContext {
            config,
            request_id: 1,
        };
        provider.query(&ctx, &make_query(raw))
    }

    fn kind_of(item: &ResultItem) -> &str {
        item.metadata.get("kind").map(String::as_str).unwrap_or("")
    }

    fn open_url(item: &ResultItem) -> String {
        match &item.actions[0].kind {
            ActionKind::OpenUrl { url } => url.clone(),
            other => panic!("unexpected action {other:?}"),
        }
    }

    fn plugin_engine(plugin_id: &str, label: &str, keyword: &str, template: &str) -> PluginEngineSpec {
        PluginEngineSpec {
            plugin_id: plugin_id.to_string(),
            label: label.to_string(),
            keyword: keyword.to_string(),
            url_template: template.to_string(),
            suggestion_url: None,
            color: "#336699".to_string(),
            description: "Docs".to_string(),
        }
    }

    #[test]
    fn engine_urls_and_parsing() {
        assert_eq!(WebEngine::parse("duckduckgo"), Some(WebEngine::DuckDuckGo));
        assert_eq!(WebEngine::parse("ddg"), Some(WebEngine::DuckDuckGo));
        assert_eq!(WebEngine::parse("nope"), None);
        assert_eq!(WebEngine::Google.engine_id(), "google");
        assert_eq!(WebEngine::from_id("bing"), Some(WebEngine::Bing));
        assert_eq!(
            WebEngine::Bing.search_url("weather tel aviv"),
            "https://www.bing.com/search?q=weather+tel+aviv"
        );
        assert_eq!(
            WebEngine::Google.search_url("rust lang"),
            "https://www.google.com/search?q=rust+lang"
        );
        assert_eq!(
            WebEngine::DuckDuckGo.search_url("a&b"),
            "https://duckduckgo.com/?q=a%26b"
        );
        assert_eq!(
            WebEngine::Brave.search_url("x"),
            "https://search.brave.com/search?q=x"
        );
        assert!(WebEngine::Google
            .suggest_url("rust")
            .contains("client=firefox&q=rust"));
        assert!(WebEngine::Bing
            .suggest_url("rust")
            .contains("osjson.aspx?query=rust"));
        assert!(WebEngine::DuckDuckGo
            .suggest_url("rust")
            .contains("duckduckgo.com/ac/?q=rust"));
        assert!(WebEngine::Brave
            .suggest_url("rust")
            .contains("search.brave.com/api/suggest?q=rust"));
        // Serde stays backward compatible with old web.json files.
        let parsed: WebEngine = serde_json::from_str("\"duckduckgo\"").unwrap();
        assert_eq!(parsed, WebEngine::DuckDuckGo);
        assert_eq!(serde_json::to_string(&WebEngine::Bing).unwrap(), "\"bing\"");
    }

    #[test]
    fn suggestion_parsers_handle_engine_fixtures() {
        let google = r#"["rust",["rust", "rust lang", "rustup", "rust book"]]"#;
        assert_eq!(
            parse_suggestions(WebEngine::Google, google, 6),
            vec!["rust", "rust lang", "rustup", "rust book"]
        );
        let bing = r#"["hello",["hello world","hello kitty"]]"#;
        assert_eq!(
            parse_suggestions(WebEngine::Bing, bing, 1),
            vec!["hello world"]
        );
        let ddg = r#"["rust",[{"phrase":"rust"},{"phrase":"rust tutorial"}]]"#;
        assert_eq!(
            parse_suggestions(WebEngine::DuckDuckGo, ddg, 6),
            vec!["rust", "rust tutorial"]
        );
        let brave = r#"["rust",["rust programming language","rust compiler"]]"#;
        assert_eq!(parse_suggestions(WebEngine::Brave, brave, 6).len(), 2);
        // Wikipedia opensearch shape: titles are in position 1.
        let wiki = r#"["rust",["Rust","Rust (programming language)"],["",""],["",""]]"#;
        assert_eq!(
            parse_suggestion_body(wiki, 6),
            vec!["Rust", "Rust (programming language)"]
        );
        // Plain array and dedupe/cap.
        assert_eq!(
            parse_suggestion_body(r#"["a","b","a","c"]"#, 2),
            vec!["a", "b"]
        );
        assert!(parse_suggestions(WebEngine::Bing, "not json", 6).is_empty());
    }

    #[test]
    fn fallback_row_respects_config_and_engine_choice() {
        let provider = WebProvider::offline();
        let config = AppConfig::default();
        let items = run(&provider, "weather tel aviv", &config);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.category, ResultCategory::WebSearch);
        assert!(item.title.contains("weather tel aviv"));
        assert!(item.subtitle.as_ref().unwrap().contains("Bing"));
        assert_eq!(
            open_url(item),
            "https://www.bing.com/search?q=weather+tel+aviv"
        );
        assert_eq!(
            item.actions[1].title, "Copy search link",
            "secondary action copies the search link"
        );
        assert_eq!(item.metadata.get("scope").map(String::as_str), Some("web"));
        match &item.preview {
            PreviewData::SearchEngine {
                engine_id,
                engine_label,
                keyword,
                query,
                url,
                kind,
                switches,
                ..
            } => {
                assert_eq!(engine_id, "bing");
                assert_eq!(engine_label, "Bing");
                assert_eq!(keyword, "bing");
                assert_eq!(query, "weather tel aviv");
                assert_eq!(url, "https://www.bing.com/search?q=weather+tel+aviv");
                assert_eq!(kind, "search");
                assert!(!switches.is_empty());
                assert!(switches.iter().all(|s| s.id != "bing"));
                assert_eq!(switches[0].id, "google");
                assert_eq!(
                    switches[0].url,
                    "https://www.google.com/search?q=weather+tel+aviv"
                );
            }
            other => panic!("expected search engine preview, got {other:?}"),
        }

        let mut ddg = WebSettings::default();
        ddg.engine = WebEngine::DuckDuckGo;
        let ddg_provider =
            WebProvider::with_parts(ddg, false, WikiCache::default(), SuggestCache::default());
        let items = run(&ddg_provider, "rust", &config);
        assert_eq!(open_url(&items[0]), "https://duckduckgo.com/?q=rust");
        assert!(items[0].subtitle.as_ref().unwrap().contains("DuckDuckGo"));

        // Config-based default engine choice (no legacy override).
        let mut google_config = AppConfig::default();
        google_config.search_engines.default_engine = "google".into();
        let items = run(&provider, "rust lang", &google_config);
        assert_eq!(
            open_url(&items[0]),
            "https://www.google.com/search?q=rust+lang"
        );

        let mut no_fallback = AppConfig::default();
        no_fallback.search.show_web_fallback = false;
        assert!(run(&provider, "weather tel aviv", &no_fallback).is_empty());
    }

    #[test]
    fn direct_url_and_domain_detection() {
        assert_eq!(
            detect_url("example.com"),
            Some(UrlDetection::Safe("https://example.com".into()))
        );
        assert_eq!(
            detect_url("https://rust-lang.org/learn?q=1"),
            Some(UrlDetection::Safe("https://rust-lang.org/learn?q=1".into()))
        );
        assert_eq!(
            detect_url("www.google.com/search?q=rust"),
            Some(UrlDetection::Safe(
                "https://www.google.com/search?q=rust".into()
            ))
        );
        assert_eq!(
            detect_url("localhost:3000"),
            Some(UrlDetection::Safe("http://localhost:3000".into()))
        );
        assert_eq!(
            detect_url("192.168.1.1/admin"),
            Some(UrlDetection::Safe("http://192.168.1.1/admin".into()))
        );
        assert_eq!(
            detect_url("mailto:someone@example.com"),
            Some(UrlDetection::Safe("mailto:someone@example.com".into()))
        );
        assert!(matches!(
            detect_url("file:///C:/Windows"),
            Some(UrlDetection::Blocked { .. })
        ));
        assert!(matches!(
            detect_url("javascript:alert(1)"),
            Some(UrlDetection::Blocked { .. })
        ));
        assert!(matches!(
            detect_url("cmd:calc"),
            Some(UrlDetection::Blocked { .. })
        ));
        assert_eq!(detect_url("26.1.2"), None);
        assert_eq!(detect_url("hello world"), None);
        assert_eq!(detect_url("2+2"), None);
        assert_eq!(detect_url("C:\\Users\\Alex"), None);
        assert_eq!(detect_url("kind:pdf report"), None);

        let provider = WebProvider::offline();
        let config = AppConfig::default();
        let items = run(&provider, "example.com", &config);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Open https://example.com");
        assert_eq!(items[0].score, 0.94);
        assert!(matches!(items[0].preview, PreviewData::Url { .. }));

        let blocked = run(&provider, "file:///C:/Windows/System32", &config);
        assert_eq!(blocked.len(), 1);
        assert!(blocked[0].title.starts_with("Blocked:"));
        assert!(blocked[0].actions.is_empty());
        assert!(matches!(blocked[0].preview, PreviewData::Error { .. }));
    }

    #[test]
    fn wikipedia_parsing_and_cached_card() {
        let opensearch: serde_json::Value = serde_json::from_str(
            r#"["rust",["Rust","Rust (programming language)","Rust (color)"],["","Systems programming language","A reddish-brown color"],["https://en.wikipedia.org/wiki/Rust","https://en.wikipedia.org/wiki/Rust_(programming_language)","https://en.wikipedia.org/wiki/Rust_(color)"]]"#,
        )
        .unwrap();
        let rows = parse_opensearch(&opensearch);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].0, "Rust");
        assert_eq!(rows[1].0, "Rust (programming language)");

        let summary: serde_json::Value = serde_json::from_str(
            r#"{
                "type": "standard",
                "title": "Rust (programming language)",
                "description": "General-purpose programming language",
                "extract": "Rust is a general-purpose programming language emphasizing performance, type safety, and concurrency.",
                "thumbnail": {"source": "https://upload.wikimedia.org/thumb.png"},
                "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Rust_(programming_language)"}}
            }"#,
        )
        .unwrap();
        let entry = parse_wiki_summary(&summary, "rust", 1_700_000_000).unwrap();
        assert_eq!(entry.title, "Rust (programming language)");
        assert_eq!(
            entry.thumbnail.as_deref(),
            Some("https://upload.wikimedia.org/thumb.png")
        );
        assert!(entry.extract.contains("type safety"));

        let mut wiki = WikiCache::default();
        wiki.entries.insert(
            "rust".into(),
            CachedWiki {
                fetched_at: now_unix(),
                results: vec![entry],
            },
        );
        let provider = WebProvider::for_tests_with_plugins(
            None,
            wiki.clone(),
            SuggestCache::default(),
            Arc::new(RwLock::new(Vec::new())),
        );
        let config = AppConfig::default();
        let items = run(&provider, "rust", &config);
        let wiki_items: Vec<&ResultItem> = items
            .iter()
            .filter(|i| i.metadata.get("kind").map(String::as_str) == Some("wikipedia"))
            .collect();
        assert_eq!(wiki_items.len(), 1);
        let item = wiki_items[0];
        assert_eq!(item.title, "Rust (programming language)");
        assert_eq!(
            item.metadata.get("source").map(String::as_str),
            Some("wikipedia")
        );
        assert_eq!(
            item.metadata.get("thumbnail").map(String::as_str),
            Some("https://upload.wikimedia.org/thumb.png")
        );
        assert_eq!(
            item.metadata.get("cache").map(String::as_str),
            Some("fresh")
        );
        assert!(item.title.len() > 1);
        assert_eq!(item.actions[0].title, "Open on Wikipedia");
        assert_eq!(item.actions[1].title, "Copy Link");
        assert!(matches!(item.preview, PreviewData::Text { .. }));
        // Fallback row is still present but ranked below the Wikipedia card.
        assert!(items
            .iter()
            .any(|i| i.metadata.get("kind").map(String::as_str) == Some("web")));
        assert!(item.score > FALLBACK_SCORE);

        // Wikipedia toggle off hides the card for plain queries.
        let mut no_wiki = AppConfig::default();
        no_wiki.search_engines.wikipedia = false;
        let items = run(&provider, "rust", &no_wiki);
        assert!(!items.iter().any(|i| kind_of(i) == "wikipedia"));

        // Offline provider with no cache only yields the fallback row.
        let offline = WebProvider::offline();
        let items = run(&offline, "rust", &config);
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].metadata.get("kind").map(String::as_str),
            Some("web")
        );
    }

    #[test]
    fn cached_engine_suggestions_are_opt_in() {
        let mut suggest = SuggestCache::default();
        suggest.entries.insert(
            suggest_cache_key("google", "rust"),
            SuggestEntry {
                fetched_at: now_unix(),
                suggestions: vec!["rust lang".into(), "rustup".into(), "rust book".into()],
            },
        );
        let mut settings = WebSettings::default();
        settings.suggestions = true;
        settings.engine = WebEngine::Google;
        let provider =
            WebProvider::for_tests(settings.clone(), WikiCache::default(), suggest.clone());
        let config = AppConfig::default();
        let items = run(&provider, "rust", &config);
        let suggestions: Vec<&ResultItem> = items
            .iter()
            .filter(|i| i.metadata.get("kind").map(String::as_str) == Some("webSuggest"))
            .collect();
        assert_eq!(suggestions.len(), 3);
        assert_eq!(suggestions[0].title, "rust lang");
        assert_eq!(
            open_url(suggestions[0]),
            "https://www.google.com/search?q=rust+lang"
        );
        assert_eq!(suggestions[0].metadata.get("engineId").map(String::as_str), Some("google"));
        // The fallback row still comes last.
        assert_eq!(kind_of(items.last().unwrap()), "web");
        // Disabled by default.
        settings.suggestions = false;
        let provider = WebProvider::for_tests(settings, WikiCache::default(), suggest);
        let items = run(&provider, "rust", &config);
        assert!(!items
            .iter()
            .any(|i| i.metadata.get("kind").map(String::as_str) == Some("webSuggest")));

        // The v4 config toggle works without the legacy adapter.
        let mut cfg_suggest = AppConfig::default();
        cfg_suggest.search_engines.suggestions = true;
        cfg_suggest.search_engines.default_engine = "google".into();
        let mut cache = SuggestCache::default();
        cache.entries.insert(
            suggest_cache_key("google", "rust"),
            SuggestEntry {
                fetched_at: now_unix(),
                suggestions: vec!["rust lang".into()],
            },
        );
        let provider = WebProvider::for_tests_with_plugins(
            None,
            WikiCache::default(),
            cache,
            Arc::new(RwLock::new(Vec::new())),
        );
        let items = run(&provider, "rust", &cfg_suggest);
        assert!(items
            .iter()
            .any(|i| kind_of(i) == "webSuggest" && i.title == "rust lang"));
    }

    #[test]
    fn keyword_and_bang_queries_route_to_engines() {
        let provider = WebProvider::offline();
        let config = AppConfig::default();

        // `g rust async` → Google search row first, no default-engine duplicate row.
        let items = run(&provider, "g rust async", &config);
        assert_eq!(items.len(), 1, "keyword row only (no default-engine row): {items:?}");
        let item = &items[0];
        assert_eq!(kind_of(item), "webKeyword");
        assert_eq!(item.title, "Search Google for \u{201c}rust async\u{201d}");
        assert_eq!(item.subtitle.as_deref(), Some("Google · keyword g"));
        assert_eq!(item.badge.as_deref(), Some("Google"));
        assert_eq!(
            open_url(item),
            "https://www.google.com/search?q=rust+async"
        );
        assert!(item.id.starts_with("web:engine:"));
        assert_eq!(item.metadata.get("engineId").map(String::as_str), Some("google"));
        assert_eq!(item.metadata.get("engineColor").map(String::as_str), Some("#4285F4"));
        assert_eq!(item.actions[1].title, "Copy search link");
        match &item.preview {
            PreviewData::SearchEngine { engine_id, query, url, kind, switches, .. } => {
                assert_eq!(engine_id, "google");
                assert_eq!(query, "rust async");
                assert_eq!(url, "https://www.google.com/search?q=rust+async");
                assert_eq!(kind, "search");
                assert!(switches.iter().any(|s| s.id == "bing"));
            }
            other => panic!("expected engine preview, got {other:?}"),
        }

        // Bang form is equivalent, marks the subtitle with `!g`.
        let bang = run(&provider, "!g rust async", &config);
        assert_eq!(bang.len(), 1);
        assert_eq!(open_url(&bang[0]), "https://www.google.com/search?q=rust+async");
        assert_eq!(bang[0].subtitle.as_deref(), Some("Google · keyword !g"));
        assert_eq!(bang[0].metadata.get("bang").map(String::as_str), Some("1"));

        // Other engines: keyword and bang both work.
        let yt = run(&provider, "yt lofi", &config);
        assert_eq!(yt.len(), 1);
        assert_eq!(
            open_url(&yt[0]),
            "https://www.youtube.com/results?search_query=lofi"
        );
        assert_eq!(yt[0].badge.as_deref(), Some("YouTube"));
        let yt_bang = run(&provider, "!yt lofi hip hop", &config);
        assert_eq!(
            open_url(&yt_bang[0]),
            "https://www.youtube.com/results?search_query=lofi+hip+hop"
        );
        let gh = run(&provider, "gh sift-kit", &config);
        assert_eq!(open_url(&gh[0]), "https://github.com/search?q=sift-kit");
        let so = run(&provider, "so rust async fn", &config);
        assert_eq!(
            open_url(&so[0]),
            "https://stackoverflow.com/search?q=rust+async+fn"
        );
        let wiki = run(&provider, "w rust language", &config);
        assert_eq!(
            open_url(&wiki[0]),
            "https://en.wikipedia.org/w/index.php?search=rust+language"
        );
        let ddg = run(&provider, "duck rust", &config);
        assert_eq!(open_url(&ddg[0]), "https://duckduckgo.com/?q=rust");
        let sp = run(&provider, "startpage privacy", &config);
        assert_eq!(
            open_url(&sp[0]),
            "https://www.startpage.com/sp/search?query=privacy"
        );
        // Case-insensitive keyword; query text keeps its case.
        let upper = run(&provider, "G Rust Async", &config);
        assert_eq!(
            open_url(&upper[0]),
            "https://www.google.com/search?q=Rust+Async"
        );
        // Special characters are encoded.
        let encoded = run(&provider, "g a&b=c", &config);
        assert_eq!(open_url(&encoded[0]), "https://www.google.com/search?q=a%26b%3Dc");

        // Keyword == default engine still yields one row (never a duplicate fallback row).
        let bing = run(&provider, "bing weather", &config);
        assert_eq!(bing.len(), 1);
        assert_eq!(kind_of(&bing[0]), "webKeyword");
        assert_eq!(open_url(&bing[0]), "https://www.bing.com/search?q=weather");

        // Quoted first token is a plain query, not a keyword.
        let quoted = run(&provider, "\"g force\"", &config);
        assert_eq!(quoted.len(), 1);
        assert_eq!(kind_of(&quoted[0]), "web");
        // A keyword in a later position is plain text too.
        let mid = run(&provider, "weather g tel aviv", &config);
        assert_eq!(kind_of(&mid[0]), "web");

        // Explicit keyword rows bypass the plain fallback toggle.
        let mut no_fallback = AppConfig::default();
        no_fallback.search.show_web_fallback = false;
        let items = run(&provider, "g rust async", &no_fallback);
        assert_eq!(items.len(), 1);
        assert_eq!(kind_of(&items[0]), "webKeyword");
        assert!(run(&provider, "weather tel aviv", &no_fallback).is_empty());
    }

    #[test]
    fn keyword_only_shows_hint_row_without_acting() {
        let provider = WebProvider::offline();
        let config = AppConfig::default();
        for (raw, title, sigil) in [
            ("g", "Google \u{2014} type to search", "g"),
            ("!g", "Google \u{2014} type to search", "!g"),
            ("yt", "YouTube \u{2014} type to search", "yt"),
            ("!yt", "YouTube \u{2014} type to search", "!yt"),
            ("G ", "Google \u{2014} type to search", "g"),
        ] {
            let items = run(&provider, raw, &config);
            assert_eq!(items.len(), 1, "{raw}");
            let item = &items[0];
            assert_eq!(kind_of(item), "webKeywordHint");
            assert_eq!(item.title, title, "{raw}");
            assert!(
                item.subtitle.as_deref().unwrap().contains(sigil),
                "{raw}: {:?}",
                item.subtitle
            );
            assert!(item.actions.is_empty(), "hint row must not act on an empty query");
            assert!(item.id.starts_with("web:engine-hint:"));
            match &item.preview {
                PreviewData::SearchEngine { kind, query, url, switches, engine_id, .. } => {
                    assert_eq!(kind, "hint");
                    assert!(query.is_empty());
                    assert!(url.is_empty());
                    assert!(switches.is_empty());
                    assert!(!engine_id.is_empty());
                }
                other => panic!("expected hint preview, got {other:?}"),
            }
        }
        // A lone `!` is not a keyword.
        assert!(run(&provider, "!", &config).iter().all(|i| kind_of(i) == "web"));
    }

    #[test]
    fn disabled_engine_keyword_falls_back_to_plain_query() {
        let provider = WebProvider::offline();
        let mut config = AppConfig::default();
        config.search_engines.disabled.push("google".into());
        let items = run(&provider, "g rust async", &config);
        assert_eq!(items.len(), 1);
        assert_eq!(kind_of(&items[0]), "web");
        assert!(items[0].title.contains("g rust async"));
        assert_eq!(
            open_url(&items[0]),
            "https://www.bing.com/search?q=g+rust+async"
        );

        // Disabling the default engine promotes the next enabled engine in order.
        config.search_engines.disabled.push("bing".into());
        let items = run(&provider, "weather tel aviv", &config);
        assert_eq!(
            open_url(&items[0]),
            "https://duckduckgo.com/?q=weather+tel+aviv"
        );
        assert!(items[0].subtitle.as_ref().unwrap().contains("DuckDuckGo"));

        // Reordering controls the fallback (first enabled) and the preview switch order.
        let mut reordered = AppConfig::default();
        reordered.search_engines.order.retain(|id| id != "youtube");
        reordered.search_engines.order.insert(0, "youtube".into());
        reordered.search_engines.disabled.push("bing".into());
        let items = run(&provider, "lofi", &reordered);
        assert_eq!(
            open_url(&items[0]),
            "https://www.youtube.com/results?search_query=lofi"
        );
    }

    #[test]
    fn custom_and_plugin_engines_drive_keyword_queries_and_switches() {
        let plugins = Arc::new(RwLock::new(vec![
            plugin_engine(
                "docs",
                "Docs",
                "docs",
                "https://docs.example.com/search?q={query}",
            ),
            plugin_engine("mdn-plugin", "MDN Plugin", "mdnplugin", "https://plugin.example/?q=%s"),
        ]));
        let provider = WebProvider::for_tests_with_plugins(
            None,
            WikiCache::default(),
            SuggestCache::default(),
            plugins.clone(),
        );
        let mut config = AppConfig::default();
        config.search_engines.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "MDN".into(),
            keyword: "mdn".into(),
            search_url: "https://developer.mozilla.org/en-US/search?q=%s".into(),
            suggest_url: None,
            color: "#1b1b1b".into(),
            initial: None,
        });
        config.sanitize();
        assert_eq!(config.search_engines.custom[0].id, "custom:mdn");
        assert!(config.search_engines.validate(&provider.plugin_engine_snapshot()).is_ok());

        let items = run(&provider, "mdn fetch api", &config);
        assert_eq!(items.len(), 1);
        assert_eq!(kind_of(&items[0]), "webKeyword");
        assert_eq!(
            open_url(&items[0]),
            "https://developer.mozilla.org/en-US/search?q=fetch+api"
        );
        assert_eq!(items[0].metadata.get("engineId").map(String::as_str), Some("custom:mdn"));
        assert_eq!(items[0].metadata.get("engineColor").map(String::as_str), Some("#1B1B1B"));
        assert_eq!(items[0].metadata.get("engineInitial").map(String::as_str), Some("M"));

        // Plugin engine keyword works with bang and encodes special characters.
        let docs = run(&provider, "!docs a&b c", &config);
        assert_eq!(docs.len(), 1);
        assert_eq!(
            open_url(&docs[0]),
            "https://docs.example.com/search?q=a%26b+c"
        );
        assert_eq!(docs[0].badge.as_deref(), Some("Docs"));
        let plugin_engine_item = run(&provider, "mdnplugin rust", &config);
        assert_eq!(open_url(&plugin_engine_item[0]), "https://plugin.example/?q=rust");

        // Preview switch list follows catalog order and includes custom + plugin engines when
        // they are among the next enabled engines.
        let mut narrow = config.clone();
        narrow.search_engines.disabled = narrow
            .search_engines
            .order
            .iter()
            .filter(|id| *id != "google" && !id.starts_with("custom:"))
            .cloned()
            .collect();
        let google = run(&provider, "g docs", &narrow);
        match &google[0].preview {
            PreviewData::SearchEngine { switches, .. } => {
                let ids: Vec<&str> = switches.iter().map(|s| s.id.as_str()).collect();
                assert_eq!(ids, vec!["custom:mdn", "plugin:docs", "plugin:mdn-plugin"]);
                assert_eq!(
                    switches[0].url,
                    "https://developer.mozilla.org/en-US/search?q=docs"
                );
                assert_eq!(
                    switches[1].url,
                    "https://docs.example.com/search?q=docs"
                );
                assert_eq!(switches[1].color, "#336699");
                assert_eq!(switches[1].initial, "D");
                assert_eq!(switches[1].keyword, "docs");
            }
            other => panic!("unexpected preview {other:?}"),
        }

        // Plugin engine disappears when the plugin stops contributing it (disabled/removed).
        *plugins.write().unwrap() = Vec::new();
        let gone = run(&provider, "docs rust", &config);
        assert_eq!(kind_of(&gone[0]), "web", "keyword falls back to plain query");
    }

    #[test]
    fn keyword_suggestions_are_cached_per_engine_and_capped() {
        let mut suggest = SuggestCache::default();
        suggest.entries.insert(
            suggest_cache_key("google", "rust"),
            SuggestEntry {
                fetched_at: now_unix(),
                suggestions: (0..9).map(|i| format!("rust suggestion {i}")).collect(),
            },
        );
        suggest.entries.insert(
            suggest_cache_key("bing", "rust"),
            SuggestEntry {
                fetched_at: now_unix(),
                suggestions: vec!["bing only".into()],
            },
        );
        let provider = WebProvider::for_tests_with_plugins(
            None,
            WikiCache::default(),
            suggest,
            Arc::new(RwLock::new(Vec::new())),
        );
        let mut config = AppConfig::default();
        config.search_engines.suggestions = true;

        let items = run(&provider, "g rust", &config);
        assert_eq!(items.len(), 1 + MAX_SUGGESTIONS, "row + up to 6 suggestions");
        assert_eq!(kind_of(&items[0]), "webKeyword");
        assert_eq!(items[0].title, "Search Google for \u{201c}rust\u{201d}");
        let suggestions: Vec<&ResultItem> = items.iter().skip(1).collect();
        assert_eq!(suggestions[0].title, "rust suggestion 0");
        assert!(suggestions.iter().all(|i| kind_of(i) == "webSuggest"));
        assert!(suggestions.iter().all(|i| i.badge.as_deref() == Some("Google")));
        assert!(suggestions.iter().all(|i| i.metadata.get("engineId").map(String::as_str) == Some("google")));
        assert_eq!(
            open_url(suggestions[0]),
            "https://www.google.com/search?q=rust+suggestion+0"
        );
        assert_eq!(
            suggestions[0].metadata.get("query").map(String::as_str),
            Some("rust")
        );
        match &suggestions[0].preview {
            PreviewData::SearchEngine { kind, query, engine_id, .. } => {
                assert_eq!(kind, "suggestion");
                assert_eq!(query, "rust suggestion 0");
                assert_eq!(engine_id, "google");
            }
            other => panic!("unexpected preview {other:?}"),
        }
        // Suggestion rows rank below the keyword search row.
        assert!(items[0].score > suggestions[0].score);

        // Plain query uses the default engine's own cached suggestions (Bing), not Google's.
        let plain = run(&provider, "rust", &config);
        assert!(plain.iter().any(|i| kind_of(i) == "webSuggest" && i.title == "bing only"));
        assert!(!plain.iter().any(|i| i.title.starts_with("rust suggestion")));

        // The cache is stale → wrong engine key → no cross-engine leak.
        let yt = run(&provider, "yt rust", &config);
        assert_eq!(yt.len(), 1, "no cached suggestions for youtube");

        // Suggestions toggle off hides keyword suggestions too.
        config.search_engines.suggestions = false;
        let off = run(&provider, "g rust", &config);
        assert_eq!(off.len(), 1);
        assert_eq!(kind_of(&off[0]), "webKeyword");
    }

    #[test]
    fn preview_switches_list_other_enabled_engines_only() {
        let provider = WebProvider::offline();
        let mut config = AppConfig::default();
        config.search_engines.disabled.push("brave".into());
        config.search_engines.disabled.push("youtube".into());
        let items = run(&provider, "g rust a&b", &config);
        match &items[0].preview {
            PreviewData::SearchEngine { switches, .. } => {
                assert_eq!(switches.len(), MAX_SWITCH_ENGINES);
                assert!(switches.iter().all(|s| s.id != "google"));
                assert!(switches.iter().all(|s| s.id != "brave" && s.id != "youtube"));
                // Catalog order: bing, duckduckgo, startpage, ecosia (google excluded, brave/yt off).
                let ids: Vec<&str> = switches.iter().map(|s| s.id.as_str()).collect();
                assert_eq!(ids, vec!["bing", "duckduckgo", "startpage", "ecosia"]);
                assert_eq!(
                    switches[0].url,
                    "https://www.bing.com/search?q=rust+a%26b"
                );
                assert_eq!(switches[0].color, "#008373");
                assert_eq!(switches[0].initial, "B");
                assert_eq!(switches[0].keyword, "bing");
            }
            other => panic!("unexpected preview {other:?}"),
        }
    }

    #[test]
    fn legacy_web_settings_map_to_v4_engine_config() {
        let legacy = WebSettings {
            engine: WebEngine::DuckDuckGo,
            suggestions: true,
            wikipedia: false,
        };
        let config = legacy.to_search_engines();
        assert_eq!(config.default_engine, "duckduckgo");
        assert!(config.suggestions);
        assert!(!config.wikipedia);
        assert_eq!(config.order.len(), BUILTIN_ENGINES.len());
    }

    #[test]
    fn outdated_engine_check_does_not_trigger_for_symbols() {
        assert!(query_can_trigger_online("rust"));
        assert!(query_can_trigger_online("weather tel aviv"));
        assert!(!query_can_trigger_online("2+2"));
        assert!(!query_can_trigger_online("a/b"));
        assert!(!query_can_trigger_online("x"));
    }
}
