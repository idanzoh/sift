//! Data-driven catalog of web search engines ("search engine providers").
//!
//! Engines are first-class providers: shipped built-ins, user-defined custom engines and engines
//! contributed by plugins all resolve into one ordered catalog. Each entry carries a stable id,
//! display label, keyword/bang aliases (`g`, `!g`, `yt`, `gh`, …), a search URL template with a
//! `{query}` or `%s` placeholder, an optional suggestion endpoint (JSON/OpenSearch-style), a brand
//! tint for monogram tiles and a short description.
//!
//! Persistence lives in [`crate::config::AppConfig`] (`searchEngines`, config version 4). The
//! legacy [`crate::config`] migration reads the pre-v4 `web.json` file best-effort; environment
//! overrides (`SIFT_SEARCH_ENGINE`, `SIFT_WEB_SUGGESTIONS`; pre-rename `SIFT_*` -> earlier
//! variable names are also accepted) still win at runtime.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::query::is_known_keyword;

pub const DEFAULT_ENGINE_ID: &str = "bing";
pub const MAX_CUSTOM_ENGINES: usize = 40;
pub const MAX_KEYWORD_LEN: usize = 16;
pub const DEFAULT_CUSTOM_COLOR: &str = "#5B8DEF";
pub const DEFAULT_PLUGIN_COLOR: &str = "#5B5BD6";

/// One shipped search engine. Static data only — the runtime catalog is built from these plus
/// user custom engines and plugin engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinEngine {
    pub id: &'static str,
    pub label: &'static str,
    /// Primary keyword first; additional entries are aliases. Any keyword also works as `!kw`.
    pub keywords: &'static [&'static str],
    /// Search URL template containing `{query}` (or `%s`).
    pub search_url: &'static str,
    /// Optional JSON/OpenSearch-style autocomplete endpoint (`{query}` placeholder).
    pub suggest_url: Option<&'static str>,
    /// Brand tint for the monogram tile (never a trademarked logo image).
    pub color: &'static str,
    pub description: &'static str,
}

/// Shipped engines in their default catalog order.
pub const BUILTIN_ENGINES: &[BuiltinEngine] = &[
    BuiltinEngine {
        id: "google",
        label: "Google",
        keywords: &["g", "google"],
        search_url: "https://www.google.com/search?q={query}",
        suggest_url: Some("https://suggestqueries.google.com/complete/search?client=firefox&q={query}"),
        color: "#4285F4",
        description: "Google Web Search",
    },
    BuiltinEngine {
        id: "bing",
        label: "Bing",
        keywords: &["bing"],
        search_url: "https://www.bing.com/search?q={query}",
        suggest_url: Some("https://api.bing.com/osjson.aspx?query={query}"),
        color: "#008373",
        description: "Microsoft Bing web search",
    },
    BuiltinEngine {
        id: "duckduckgo",
        label: "DuckDuckGo",
        keywords: &["ddg", "duckduckgo", "duck"],
        search_url: "https://duckduckgo.com/?q={query}",
        suggest_url: Some("https://duckduckgo.com/ac/?q={query}&type=list"),
        color: "#DE5833",
        description: "Private search from DuckDuckGo",
    },
    BuiltinEngine {
        id: "brave",
        label: "Brave",
        keywords: &["brave"],
        search_url: "https://search.brave.com/search?q={query}",
        suggest_url: Some("https://search.brave.com/api/suggest?q={query}"),
        color: "#FB542B",
        description: "Independent Brave Search index",
    },
    BuiltinEngine {
        id: "startpage",
        label: "Startpage",
        keywords: &["startpage"],
        search_url: "https://www.startpage.com/sp/search?query={query}",
        suggest_url: None,
        color: "#4B6FF5",
        description: "Private Google results via Startpage",
    },
    BuiltinEngine {
        id: "ecosia",
        label: "Ecosia",
        keywords: &["ecosia"],
        search_url: "https://www.ecosia.org/search?q={query}",
        suggest_url: None,
        color: "#00A82D",
        description: "Search that plants trees — Ecosia",
    },
    BuiltinEngine {
        id: "yahoo",
        label: "Yahoo",
        keywords: &["yahoo"],
        search_url: "https://search.yahoo.com/search?p={query}",
        suggest_url: None,
        color: "#6001D2",
        description: "Yahoo Search",
    },
    BuiltinEngine {
        id: "yandex",
        label: "Yandex",
        keywords: &["yandex"],
        search_url: "https://yandex.com/search/?text={query}",
        suggest_url: None,
        color: "#FC3F1D",
        description: "Yandex Search",
    },
    BuiltinEngine {
        id: "wikipedia",
        label: "Wikipedia",
        keywords: &["w", "wiki", "wikipedia"],
        search_url: "https://en.wikipedia.org/w/index.php?search={query}",
        suggest_url: Some(
            "https://en.wikipedia.org/w/api.php?action=opensearch&limit=6&format=json&origin=*&search={query}",
        ),
        color: "#54595D",
        description: "English Wikipedia articles",
    },
    BuiltinEngine {
        id: "youtube",
        label: "YouTube",
        keywords: &["yt", "youtube"],
        search_url: "https://www.youtube.com/results?search_query={query}",
        suggest_url: Some("https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&q={query}"),
        color: "#FF0033",
        description: "Search videos on YouTube",
    },
    BuiltinEngine {
        id: "github",
        label: "GitHub",
        keywords: &["gh", "github"],
        search_url: "https://github.com/search?q={query}",
        suggest_url: None,
        color: "#24292F",
        description: "Search repositories and code on GitHub",
    },
    BuiltinEngine {
        id: "stackoverflow",
        label: "Stack Overflow",
        keywords: &["so", "stackoverflow"],
        search_url: "https://stackoverflow.com/search?q={query}",
        suggest_url: None,
        color: "#F48024",
        description: "Programming answers on Stack Overflow",
    },
];

pub fn builtin_engine(id: &str) -> Option<&'static BuiltinEngine> {
    let key = id.trim().to_ascii_lowercase();
    BUILTIN_ENGINES.iter().find(|e| e.id == key)
}

pub fn builtin_ids() -> Vec<&'static str> {
    BUILTIN_ENGINES.iter().map(|e| e.id).collect()
}

/// Resolve a legacy engine name or keyword (`google`, `g`, `ddg`, `duckduckgo`, `bing`, `brave`,
/// new built-in keywords, or a `custom:`/`plugin:` id) to an engine id.
pub fn resolve_engine_alias(raw: &str) -> Option<String> {
    let token = raw.trim().trim_start_matches('!').to_ascii_lowercase();
    if token.is_empty() {
        return None;
    }
    if token.starts_with("custom:") || token.starts_with("plugin:") {
        return Some(token);
    }
    for engine in BUILTIN_ENGINES {
        if engine.id == token || engine.keywords.contains(&token.as_str()) {
            return Some(engine.id.to_string());
        }
    }
    None
}

/// Lowercase and strip a leading bang from a typed keyword.
pub fn normalize_keyword(raw: &str) -> String {
    raw.trim().trim_start_matches('!').trim().to_ascii_lowercase()
}

/// Custom/plugin keywords: 1–16 lowercase ASCII letters/digits, starting with a letter.
pub fn is_valid_keyword(keyword: &str) -> bool {
    let mut chars = keyword.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    keyword.len() <= MAX_KEYWORD_LEN
        && first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Keywords owned by Sift's query syntax / providers (filters like `kind:`, boolean words).
pub fn is_reserved_keyword(keyword: &str) -> bool {
    let key = keyword.trim().to_ascii_lowercase();
    is_known_keyword(&key) || matches!(key.as_str(), "and" | "or" | "not")
}

/// A search/suggestion URL template: http(s) URL with a `{query}` or `%s` placeholder.
pub fn is_valid_url_template(template: &str) -> bool {
    let t = template.trim();
    if t.is_empty() || t.len() > 2048 || t.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return false;
    }
    t.contains("{query}") || t.contains("%s")
}

/// Normalise a `#RGB` / `#RRGGBB` colour to uppercase `#RRGGBB`, or fall back.
pub fn normalize_color(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    let is_hex = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
    match hex.len() {
        3 if is_hex(hex) => {
            let expanded: String = hex.chars().flat_map(|c| [c, c]).collect();
            format!("#{}", expanded.to_ascii_uppercase())
        }
        6 if is_hex(hex) => format!("#{}", hex.to_ascii_uppercase()),
        _ => fallback.to_string(),
    }
}

pub fn is_valid_color(raw: &str) -> bool {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    (hex.len() == 3 || hex.len() == 6) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// Monogram shown on the engine tile: explicit initial, else the first letter of the label.
pub fn normalize_initial(raw: Option<&str>, label: &str) -> String {
    if let Some(value) = raw {
        let trimmed = value.trim();
        if !trimmed.is_empty() && trimmed.chars().count() <= 2 {
            return trimmed.to_uppercase();
        }
    }
    label
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

/// Percent-encode a query string (spaces become `+`, matching the existing web provider).
pub fn encode_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for byte in query.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Single-pass substitution of every `{query}` / `%s` placeholder with the encoded query.
pub fn substitute_template(template: &str, query: &str) -> String {
    let encoded = encode_query(query);
    let mut out = String::with_capacity(template.len() + encoded.len());
    let mut rest = template;
    while !rest.is_empty() {
        let next_braced = rest.find("{query}");
        let next_percent = rest.find("%s");
        let next = match (next_braced, next_percent) {
            (Some(a), Some(b)) => Some((a.min(b), a <= b)),
            (Some(a), None) => Some((a, true)),
            (None, Some(b)) => Some((b, false)),
            (None, None) => None,
        };
        match next {
            Some((idx, braced)) => {
                out.push_str(&rest[..idx]);
                out.push_str(&encoded);
                rest = &rest[idx + if braced { "{query}".len() } else { "%s".len() }..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// Search URL for `query` using an engine's template.
pub fn build_engine_url(template: &str, query: &str) -> String {
    substitute_template(template, query)
}

fn parse_bool_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// User-defined engine stored in config (id `custom:<slug>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomSearchEngine {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub search_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest_url: Option<String>,
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial: Option<String>,
}

/// Persisted search-engine configuration (AppConfig `searchEngines`, config v4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchEnginesConfig {
    /// Default engine id used for plain-query search rows/suggestions.
    pub default_engine: String,
    /// Fetch autocomplete suggestions from the active engine.
    pub suggestions: bool,
    /// Show cached Wikipedia summary/article cards for plain queries.
    pub wikipedia: bool,
    /// Engine ids turned off (built-in and custom).
    pub disabled: Vec<String>,
    /// Catalog order for built-in and custom engine ids (plugin engines follow).
    pub order: Vec<String>,
    pub custom: Vec<CustomSearchEngine>,
}

impl Default for SearchEnginesConfig {
    fn default() -> Self {
        Self {
            default_engine: DEFAULT_ENGINE_ID.to_string(),
            suggestions: false,
            wikipedia: true,
            disabled: Vec::new(),
            order: builtin_ids().into_iter().map(str::to_string).collect(),
            custom: Vec::new(),
        }
    }
}

/// Resolved engine shown in Settings and used by the web provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchEngineInfo {
    pub id: String,
    pub label: String,
    /// Primary keyword (first entry of [`Self::keywords`]).
    pub keyword: String,
    pub keywords: Vec<String>,
    /// Search URL template with `{query}` / `%s`.
    pub search_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest_url: Option<String>,
    pub color: String,
    pub description: String,
    pub initial: String,
    pub source: SearchEngineSource,
    pub enabled: bool,
    pub is_default: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngineSource {
    Builtin,
    Custom,
    Plugin,
}

/// A search engine contributed by a plugin manifest's optional `searchEngine` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEngineSpec {
    pub plugin_id: String,
    pub label: String,
    pub keyword: String,
    pub url_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion_url: Option<String>,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub description: String,
}

/// Snapshot returned to Settings: the ordered catalog plus effective behavior toggles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchEngineCatalog {
    pub engines: Vec<SearchEngineInfo>,
    /// Effective default engine id (`""` when every engine is disabled).
    pub default_engine: String,
    pub suggestions: bool,
    pub wikipedia: bool,
    /// Persisted normalised configuration used for editing.
    pub config: SearchEnginesConfig,
}

/// Resolution result used by the web provider on the search path.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedEngines {
    pub engines: Vec<SearchEngineInfo>,
    pub default_engine_id: Option<String>,
    pub suggestions: bool,
    pub wikipedia: bool,
}

impl ResolvedEngines {
    /// First enabled engine whose keywords contain `token` (already lowercased, no `!`).
    pub fn match_keyword(&self, token: &str) -> Option<&SearchEngineInfo> {
        let token = token.trim().trim_start_matches('!').to_ascii_lowercase();
        if token.is_empty() {
            return None;
        }
        self.engines
            .iter()
            .filter(|e| e.enabled)
            .find(|e| e.keywords.iter().any(|k| k == &token))
    }

    pub fn by_id(&self, id: &str) -> Option<&SearchEngineInfo> {
        self.engines.iter().find(|e| e.id == id)
    }

    pub fn default_engine(&self) -> Option<&SearchEngineInfo> {
        self.default_engine_id
            .as_deref()
            .and_then(|id| self.by_id(id))
    }

    pub fn enabled(&self) -> impl Iterator<Item = &SearchEngineInfo> {
        self.engines.iter().filter(|e| e.enabled)
    }

    /// Other enabled engines in catalog order, for the preview card quick-switch row.
    pub fn switch_targets(&self, exclude_id: &str, limit: usize) -> Vec<&SearchEngineInfo> {
        self.engines
            .iter()
            .filter(|e| e.enabled && e.id != exclude_id)
            .take(limit)
            .collect()
    }
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "engine".to_string()
    } else {
        trimmed.chars().take(24).collect()
    }
}

impl SearchEnginesConfig {
    /// Normalise in place: trim/lowercase keywords, assign ids/colours/initials, keep `order`
    /// covering the built-in + custom engines in a stable order, and prune unknown ids.
    pub fn normalize(&mut self) {
        self.default_engine = self.default_engine.trim().to_ascii_lowercase();
        if self.default_engine.is_empty() {
            self.default_engine = DEFAULT_ENGINE_ID.to_string();
        }
        if self.custom.len() > MAX_CUSTOM_ENGINES {
            self.custom.truncate(MAX_CUSTOM_ENGINES);
        }
        let mut used_ids: HashSet<String> = builtin_ids().into_iter().map(str::to_string).collect();
        for custom in &mut self.custom {
            custom.name = custom.name.split_whitespace().collect::<Vec<_>>().join(" ");
            custom.keyword = normalize_keyword(&custom.keyword);
            custom.search_url = custom.search_url.trim().to_string();
            custom.suggest_url = custom
                .suggest_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            custom.color = normalize_color(&custom.color, DEFAULT_CUSTOM_COLOR);
            custom.initial = custom
                .initial
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_uppercase());
            let mut id = custom.id.trim().to_ascii_lowercase();
            if id.is_empty() {
                let basis = if custom.keyword.is_empty() {
                    &custom.name
                } else {
                    &custom.keyword
                };
                id = format!("custom:{}", slugify(basis));
            } else if !id.starts_with("custom:") {
                id = format!("custom:{}", slugify(id.trim_start_matches("custom:")));
            }
            if used_ids.contains(&id) {
                let base = id.clone();
                let mut n = 2;
                loop {
                    let candidate = format!("{base}-{n}");
                    if !used_ids.contains(&candidate) {
                        id = candidate;
                        break;
                    }
                    n += 1;
                }
            }
            used_ids.insert(id.clone());
            custom.id = id;
        }
        let custom_ids: Vec<String> = self.custom.iter().map(|c| c.id.clone()).collect();
        let mut order: Vec<String> = Vec::new();
        for id in self.order.iter() {
            let key = id.trim().to_ascii_lowercase();
            let known = builtin_engine(&key).is_some() || custom_ids.contains(&key);
            if known && !order.contains(&key) {
                order.push(key);
            }
        }
        for id in builtin_ids() {
            let id = id.to_string();
            if !order.contains(&id) {
                order.push(id);
            }
        }
        for id in &custom_ids {
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        self.order = order;
        let mut disabled: Vec<String> = Vec::new();
        for id in self.disabled.iter() {
            let key = id.trim().to_ascii_lowercase();
            if self.order.contains(&key) && !disabled.contains(&key) {
                disabled.push(key);
            }
        }
        self.disabled = disabled;
    }

    /// Apply env overrides from explicit values (testable core of [`Self::apply_env_overrides`]).
    pub fn apply_overrides(&mut self, engine_env: Option<&str>, suggestions_env: Option<&str>) {
        if let Some(value) = engine_env {
            if let Some(id) = resolve_engine_alias(value) {
                self.default_engine = id;
            }
        }
        if let Some(flag) = suggestions_env {
            self.suggestions = parse_bool_flag(flag);
        }
    }

    /// Runtime overrides: `SIFT_SEARCH_ENGINE` and `SIFT_WEB_SUGGESTIONS` (pre-rename variable
    /// names are accepted as fallbacks).
    pub fn apply_env_overrides(&mut self) {
        let engine = crate::env::var("SEARCH_ENGINE");
        let suggestions = crate::env::var("WEB_SUGGESTIONS");
        self.apply_overrides(engine.as_deref(), suggestions.as_deref());
    }

    /// Normalised copy with env overrides applied (the effective runtime configuration).
    pub fn effective(&self) -> Self {
        let mut config = self.clone();
        config.normalize();
        config.apply_env_overrides();
        config
    }

    /// Validate custom engines and keyword ownership. Plugin engines contribute their keywords
    /// and default-engine ids (custom keywords may not collide with them or built-ins).
    pub fn validate(&self, plugin_engines: &[PluginEngineSpec]) -> Result<(), String> {
        if self.custom.len() > MAX_CUSTOM_ENGINES {
            return Err(format!(
                "At most {MAX_CUSTOM_ENGINES} custom engines can be added."
            ));
        }
        let mut reserved: Vec<(String, String)> = Vec::new();
        for builtin in BUILTIN_ENGINES {
            for keyword in builtin.keywords {
                reserved.push(((*keyword).to_string(), builtin.label.to_string()));
            }
        }
        for plugin in plugin_engines {
            reserved.push((
                normalize_keyword(&plugin.keyword),
                format!("the {} plugin", plugin.label),
            ));
        }
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut seen_keywords: HashSet<String> = HashSet::new();
        for custom in &self.custom {
            let name = custom.name.trim();
            if name.is_empty() {
                return Err("Custom engine name is required.".into());
            }
            if name.chars().count() > 60 {
                return Err(format!(
                    "Custom engine name “{}” is too long (max 60 characters).",
                    name.chars().take(20).collect::<String>()
                ));
            }
            let keyword = normalize_keyword(&custom.keyword);
            if !is_valid_keyword(&keyword) {
                return Err(format!(
                    "Keyword for {name} must be 1–{MAX_KEYWORD_LEN} lowercase letters or digits, starting with a letter."
                ));
            }
            if is_reserved_keyword(&keyword) {
                return Err(format!(
                    "Keyword “{keyword}” for {name} is reserved by Sift's search syntax."
                ));
            }
            if let Some((_, owner)) = reserved.iter().find(|(kw, _)| kw == &keyword) {
                return Err(format!(
                    "Keyword “{keyword}” for {name} is already used by {owner}."
                ));
            }
            if !seen_keywords.insert(keyword.clone()) {
                return Err(format!(
                    "Keyword “{keyword}” is used by more than one custom engine."
                ));
            }
            if !custom.id.starts_with("custom:") || custom.id.len() <= "custom:".len() {
                return Err(format!("Engine id for {name} is invalid."));
            }
            if !seen_ids.insert(custom.id.clone()) {
                return Err(format!("Engine id “{}” is duplicated.", custom.id));
            }
            if !is_valid_url_template(&custom.search_url) {
                return Err(format!(
                    "Search URL for {name} must start with http:// or https:// and contain {{query}} or %s."
                ));
            }
            if let Some(url) = custom.suggest_url.as_deref() {
                if !is_valid_url_template(url) {
                    return Err(format!(
                        "Suggestion URL for {name} must start with http:// or https:// and contain {{query}} or %s."
                    ));
                }
            }
            if !is_valid_color(&custom.color) {
                return Err(format!(
                    "Tile color for {name} must be a hex colour like #4285F4."
                ));
            }
            if let Some(initial) = custom.initial.as_deref() {
                let trimmed = initial.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > 2
                    || !trimmed.chars().all(|c| c.is_ascii_alphanumeric())
                {
                    return Err(format!("Initial for {name} must be 1–2 letters or digits."));
                }
            }
        }
        Ok(())
    }

    /// Resolve the full ordered catalog (built-ins + custom + plugin engines) using this config
    /// as-is (callers apply env overrides via [`Self::effective`] when needed).
    pub fn resolve(&self, plugin_engines: &[PluginEngineSpec]) -> ResolvedEngines {
        let mut config = self.clone();
        config.normalize();
        let disabled: HashSet<&str> = config.disabled.iter().map(String::as_str).collect();
        let custom_by_id: std::collections::HashMap<&str, &CustomSearchEngine> = config
            .custom
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect();

        // Claim keywords in catalog order so duplicates or reserved words can never hijack a query.
        let mut claimed: HashSet<String> = HashSet::new();
        let mut engines: Vec<SearchEngineInfo> = Vec::new();

        for id in &config.order {
            if let Some(builtin) = builtin_engine(id) {
                let keywords: Vec<String> = builtin
                    .keywords
                    .iter()
                    .map(|k| (*k).to_string())
                    .filter(|k| claimed.insert(k.clone()))
                    .collect();
                if keywords.is_empty() {
                    continue;
                }
                engines.push(SearchEngineInfo {
                    id: builtin.id.to_string(),
                    label: builtin.label.to_string(),
                    keyword: keywords[0].clone(),
                    keywords,
                    search_url: builtin.search_url.to_string(),
                    suggest_url: builtin.suggest_url.map(str::to_string),
                    color: builtin.color.to_string(),
                    description: builtin.description.to_string(),
                    initial: normalize_initial(None, builtin.label),
                    source: SearchEngineSource::Builtin,
                    enabled: !disabled.contains(builtin.id),
                    is_default: false,
                    read_only: true,
                    plugin_id: None,
                });
            } else if let Some(custom) = custom_by_id.get(id.as_str()) {
                let keyword = normalize_keyword(&custom.keyword);
                let keywords: Vec<String> = if is_valid_keyword(&keyword)
                    && !is_reserved_keyword(&keyword)
                    && claimed.insert(keyword.clone())
                {
                    vec![keyword]
                } else {
                    Vec::new()
                };
                if keywords.is_empty() {
                    continue;
                }
                engines.push(SearchEngineInfo {
                    id: custom.id.clone(),
                    label: custom.name.trim().to_string(),
                    keyword: keywords[0].clone(),
                    keywords,
                    search_url: custom.search_url.trim().to_string(),
                    suggest_url: custom.suggest_url.clone(),
                    color: normalize_color(&custom.color, DEFAULT_CUSTOM_COLOR),
                    description: format!("Custom engine · {}", custom.search_url.trim()),
                    initial: normalize_initial(custom.initial.as_deref(), &custom.name),
                    source: SearchEngineSource::Custom,
                    enabled: !disabled.contains(custom.id.as_str()),
                    is_default: false,
                    read_only: false,
                    plugin_id: None,
                });
            }
        }

        // Plugin engines follow the built-in/custom catalog; collisions are skipped (logged).
        let mut plugin_specs: Vec<&PluginEngineSpec> = plugin_engines.iter().collect();
        plugin_specs.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id));
        for spec in plugin_specs {
            let keyword = normalize_keyword(&spec.keyword);
            if !is_valid_keyword(&keyword) || is_reserved_keyword(&keyword) || !claimed.insert(keyword.clone()) {
                log::warn!(
                    "search engine plugin '{}' skipped: keyword '{}' is invalid or already in use",
                    spec.plugin_id,
                    keyword
                );
                continue;
            }
            if !is_valid_url_template(&spec.url_template) {
                log::warn!(
                    "search engine plugin '{}' skipped: invalid url template",
                    spec.plugin_id
                );
                continue;
            }
            let id = format!("plugin:{}", spec.plugin_id);
            let label = if spec.label.trim().is_empty() {
                spec.plugin_id.clone()
            } else {
                spec.label.trim().to_string()
            };
            let color = normalize_color(&spec.color, DEFAULT_PLUGIN_COLOR);
            engines.push(SearchEngineInfo {
                id: id.clone(),
                label: label.clone(),
                keyword: keyword.clone(),
                keywords: vec![keyword],
                search_url: spec.url_template.trim().to_string(),
                suggest_url: spec
                    .suggestion_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && is_valid_url_template(s))
                    .map(str::to_string),
                color,
                description: if spec.description.trim().is_empty() {
                    format!("Search engine from the {label} plugin")
                } else {
                    spec.description.trim().to_string()
                },
                initial: normalize_initial(None, &label),
                source: SearchEngineSource::Plugin,
                enabled: true,
                is_default: false,
                read_only: true,
                plugin_id: Some(spec.plugin_id.clone()),
            });
        }

        let default_engine_id = engines
            .iter()
            .find(|e| e.enabled && e.id == config.default_engine)
            .or_else(|| engines.iter().find(|e| e.enabled))
            .map(|e| e.id.clone());
        if let Some(default_id) = &default_engine_id {
            for engine in &mut engines {
                engine.is_default = &engine.id == default_id;
            }
        }
        ResolvedEngines {
            engines,
            default_engine_id,
            suggestions: config.suggestions,
            wikipedia: config.wikipedia,
        }
    }

    /// Settings snapshot: persisted config + ordered catalog + effective toggles (env applied).
    pub fn catalog(&self, plugin_engines: &[PluginEngineSpec]) -> SearchEngineCatalog {
        let mut persisted = self.clone();
        persisted.normalize();
        let mut effective = persisted.clone();
        effective.apply_env_overrides();
        let resolved = effective.resolve(plugin_engines);
        SearchEngineCatalog {
            engines: resolved.engines,
            default_engine: resolved.default_engine_id.unwrap_or_default(),
            suggestions: resolved.suggestions,
            wikipedia: resolved.wikipedia,
            config: persisted,
        }
    }

    /// If the configured default engine is missing/disabled, point it at the effective fallback.
    pub fn normalize_default(&mut self, plugin_engines: &[PluginEngineSpec]) {
        let resolved = self.resolve(plugin_engines);
        self.default_engine = resolved
            .default_engine_id
            .unwrap_or_else(|| DEFAULT_ENGINE_ID.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_spec(plugin_id: &str, label: &str, keyword: &str) -> PluginEngineSpec {
        PluginEngineSpec {
            plugin_id: plugin_id.to_string(),
            label: label.to_string(),
            keyword: keyword.to_string(),
            url_template: format!("https://example.com/{plugin_id}?q={{query}}"),
            suggestion_url: Some(format!("https://example.com/{plugin_id}/suggest?q={{query}}")),
            color: "#123456".to_string(),
            description: "Docs lookup".to_string(),
        }
    }

    #[test]
    fn builtin_catalog_covers_required_engines_and_keywords() {
        let expected = [
            ("google", "g"),
            ("bing", "bing"),
            ("duckduckgo", "ddg"),
            ("brave", "brave"),
            ("startpage", "startpage"),
            ("ecosia", "ecosia"),
            ("yahoo", "yahoo"),
            ("yandex", "yandex"),
            ("wikipedia", "w"),
            ("youtube", "yt"),
            ("github", "gh"),
            ("stackoverflow", "so"),
        ];
        assert_eq!(BUILTIN_ENGINES.len(), expected.len());
        for (id, keyword) in expected {
            let engine = builtin_engine(id).unwrap_or_else(|| panic!("missing built-in {id}"));
            assert_eq!(engine.keywords[0], keyword, "{id} primary keyword");
            assert!(is_valid_url_template(engine.search_url), "{id} search template");
            assert!(is_valid_color(engine.color), "{id} colour");
            assert!(!engine.label.is_empty());
            assert!(!engine.description.is_empty());
        }
        let config = SearchEnginesConfig::default();
        let resolved = config.resolve(&[]);
        assert_eq!(resolved.engines.len(), BUILTIN_ENGINES.len());
        assert_eq!(resolved.default_engine_id.as_deref(), Some("bing"));
        // Every built-in keyword resolves to its engine and is not a reserved query keyword.
        for builtin in BUILTIN_ENGINES {
            for keyword in builtin.keywords {
                assert!(!is_reserved_keyword(keyword), "{keyword} must not be reserved");
                assert_eq!(
                    resolve_engine_alias(keyword).as_deref(),
                    Some(builtin.id),
                    "alias {keyword}"
                );
                let found = resolved.match_keyword(keyword).unwrap();
                assert_eq!(found.id, builtin.id);
            }
        }
    }

    #[test]
    fn builtin_search_and_suggest_urls_are_encoded() {
        assert_eq!(
            build_engine_url(builtin_engine("bing").unwrap().search_url, "weather tel aviv"),
            "https://www.bing.com/search?q=weather+tel+aviv"
        );
        assert_eq!(
            build_engine_url(builtin_engine("google").unwrap().search_url, "rust lang"),
            "https://www.google.com/search?q=rust+lang"
        );
        assert_eq!(
            build_engine_url(builtin_engine("duckduckgo").unwrap().search_url, "a&b"),
            "https://duckduckgo.com/?q=a%26b"
        );
        assert_eq!(
            build_engine_url(builtin_engine("brave").unwrap().search_url, "x"),
            "https://search.brave.com/search?q=x"
        );
        assert_eq!(
            build_engine_url(builtin_engine("youtube").unwrap().search_url, "lofi beats"),
            "https://www.youtube.com/results?search_query=lofi+beats"
        );
        assert_eq!(
            build_engine_url(builtin_engine("github").unwrap().search_url, "sift-kit"),
            "https://github.com/search?q=sift-kit"
        );
        assert_eq!(
            build_engine_url(builtin_engine("stackoverflow").unwrap().search_url, "rust async fn"),
            "https://stackoverflow.com/search?q=rust+async+fn"
        );
        assert_eq!(
            build_engine_url(builtin_engine("wikipedia").unwrap().search_url, "Rust (programming language)"),
            "https://en.wikipedia.org/w/index.php?search=Rust+%28programming+language%29"
        );
    }

    #[test]
    fn template_substitution_supports_percent_s_and_encodes_specials() {
        assert_eq!(
            substitute_template("https://example.com/search?q=%s", "a&b=c d"),
            "https://example.com/search?q=a%26b%3Dc+d"
        );
        assert_eq!(
            substitute_template("https://example.com/s/{query}/more?x={query}", "a/b"),
            "https://example.com/s/a%2Fb/more?x=a%2Fb"
        );
        assert_eq!(
            substitute_template("https://example.com/?q={query}", "café"),
            "https://example.com/?q=caf%C3%A9"
        );
        // Placeholder-like text inside the query is encoded, never re-substituted.
        assert_eq!(
            substitute_template("https://example.com/?q={query}", "{query}%s"),
            "https://example.com/?q=%7Bquery%7D%25s"
        );
        assert!(is_valid_url_template("https://example.com/?q={query}"));
        assert!(is_valid_url_template("https://example.com/?q=%s"));
        assert!(!is_valid_url_template("ftp://example.com/?q={query}"));
        assert!(!is_valid_url_template("https://example.com/search"));
        assert!(!is_valid_url_template("https://example.com/?q={query} with space"));
    }

    #[test]
    fn keyword_format_and_reserved_words() {
        for good in ["g", "mdn", "so", "rustdocs2"] {
            assert!(is_valid_keyword(good), "{good} should be valid");
        }
        for bad in ["", "G", "1g", "too-long-keyword-x", "with space", "a-b", "g!"] {
            assert!(!is_valid_keyword(bad), "{bad:?} should be invalid");
        }
        for reserved in ["kind", "date", "size", "in", "and", "or", "not"] {
            assert!(is_reserved_keyword(reserved), "{reserved} should be reserved");
        }
        assert_eq!(normalize_keyword("  !MDN "), "mdn");
    }

    #[test]
    fn default_config_round_trips_and_normalizes_idempotently() {
        let config = SearchEnginesConfig::default();
        let mut copy = config.clone();
        copy.normalize();
        assert_eq!(copy, config);
        assert_eq!(copy.order.len(), BUILTIN_ENGINES.len());
        assert_eq!(copy.default_engine, "bing");
        assert!(!copy.suggestions);
        assert!(copy.wikipedia);
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(json["defaultEngine"], "bing");
        assert!(json["custom"].is_array());
    }

    #[test]
    fn enable_disable_and_ordering_are_respected() {
        let mut config = SearchEnginesConfig::default();
        // Disable Google and move YouTube to the front.
        config.disabled.push("google".into());
        config.order.retain(|id| id != "youtube");
        config.order.insert(0, "youtube".into());
        let resolved = config.resolve(&[]);
        assert!(!resolved.by_id("google").unwrap().enabled);
        assert!(resolved.match_keyword("g").is_none());
        assert_eq!(resolved.match_keyword("yt").unwrap().id, "youtube");
        assert_eq!(resolved.engines[0].id, "youtube");
        // Disabling the default engine falls back to the first enabled engine in order.
        config.disabled.push("bing".into());
        let resolved = config.resolve(&[]);
        assert_eq!(resolved.default_engine_id.as_deref(), Some("youtube"));
        assert!(resolved.by_id("youtube").unwrap().is_default);

        let mut all_off = SearchEnginesConfig::default();
        all_off.disabled = builtin_ids().into_iter().map(str::to_string).collect();
        let resolved = all_off.resolve(&[]);
        assert!(resolved.default_engine_id.is_none());
        assert_eq!(resolved.enabled().count(), 0);
    }

    #[test]
    fn custom_engine_validation_catches_collisions_and_bad_templates() {
        let mut config = SearchEnginesConfig::default();
        config.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "MDN".into(),
            keyword: "MDN".into(),
            search_url: "https://developer.mozilla.org/en-US/search?q=%s".into(),
            suggest_url: None,
            color: "#1b1b1b".into(),
            initial: None,
        });
        config.normalize();
        assert_eq!(config.custom[0].id, "custom:mdn");
        assert_eq!(config.custom[0].keyword, "mdn");
        assert_eq!(config.custom[0].color, "#1B1B1B");
        assert!(config.order.contains(&"custom:mdn".to_string()));
        assert!(config.validate(&[]).is_ok());

        let resolved = config.resolve(&[]);
        let custom = resolved.match_keyword("mdn").unwrap();
        assert_eq!(custom.label, "MDN");
        assert_eq!(custom.source, SearchEngineSource::Custom);
        assert_eq!(custom.initial, "M");
        assert!(!custom.read_only);
        assert_eq!(
            build_engine_url(&custom.search_url, "fetch api"),
            "https://developer.mozilla.org/en-US/search?q=fetch+api"
        );

        // Duplicate custom keyword.
        let mut dup = config.clone();
        dup.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "Other".into(),
            keyword: "mdn".into(),
            search_url: "https://example.com/?q={query}".into(),
            suggest_url: None,
            color: "#333333".into(),
            initial: None,
        });
        dup.normalize();
        let err = dup.validate(&[]).unwrap_err();
        assert!(err.contains("more than one custom"), "{err}");

        // Collides with a built-in engine keyword.
        let mut builtin_clash = config.clone();
        builtin_clash.custom[0].keyword = "g".into();
        let err = builtin_clash.validate(&[]).unwrap_err();
        assert!(err.contains("already used by Google"), "{err}");

        // Collides with a parser keyword / boolean word.
        let mut reserved = config.clone();
        reserved.custom[0].keyword = "kind".into();
        assert!(reserved.validate(&[]).unwrap_err().contains("reserved"));
        reserved.custom[0].keyword = "or".into();
        assert!(reserved.validate(&[]).unwrap_err().contains("reserved"));

        // Collides with a plugin engine keyword.
        let plugin = plugin_spec("docs", "Docs", "mdn");
        let err = config.validate(&[plugin]).unwrap_err();
        assert!(err.contains("Docs plugin"), "{err}");

        // Bad URL templates / colours / initials / names.
        let mut bad_url = config.clone();
        bad_url.custom[0].search_url = "https://example.com/search".into();
        assert!(bad_url.validate(&[]).unwrap_err().contains("contain {query} or %s"));
        let mut bad_scheme = config.clone();
        bad_scheme.custom[0].search_url = "javascript:{query}".into();
        assert!(bad_scheme.validate(&[]).is_err());
        let mut bad_suggest = config.clone();
        bad_suggest.custom[0].suggest_url = Some("https://example.com/suggest".into());
        assert!(bad_suggest.validate(&[]).unwrap_err().contains("Suggestion URL"));
        let mut bad_color = config.clone();
        bad_color.custom[0].color = "blue".into();
        assert!(bad_color.validate(&[]).unwrap_err().contains("hex colour"));
        let mut bad_initial = config.clone();
        bad_initial.custom[0].initial = Some("ABC".into());
        assert!(bad_initial.validate(&[]).unwrap_err().contains("Initial"));
        let mut bad_name = config.clone();
        bad_name.custom[0].name = "  ".into();
        assert!(bad_name.validate(&[]).unwrap_err().contains("name is required"));
    }

    #[test]
    fn plugin_engines_register_and_follow_collision_precedence() {
        let plugin = plugin_spec("mdn", "MDN", "mdn");
        let mut config = SearchEnginesConfig::default();
        let resolved = config.resolve(&[plugin.clone()]);
        let engine = resolved.match_keyword("mdn").unwrap();
        assert_eq!(engine.id, "plugin:mdn");
        assert_eq!(engine.source, SearchEngineSource::Plugin);
        assert!(engine.read_only);
        assert_eq!(engine.plugin_id.as_deref(), Some("mdn"));
        assert_eq!(engine.color, "#123456");
        assert_eq!(
            build_engine_url(&engine.search_url, "fetch"),
            "https://example.com/mdn?q=fetch"
        );
        // Plugin engines are appended after built-ins and cannot override a built-in keyword.
        assert_eq!(resolved.engines.last().unwrap().id, "plugin:mdn");
        let clashing = plugin_spec("google-plugin", "Google Plugin", "g");
        let resolved = config.resolve(&[clashing]);
        assert_eq!(resolved.match_keyword("g").unwrap().id, "google");
        assert!(resolved.by_id("plugin:google-plugin").is_none());

        // A custom engine claiming the same keyword wins over a plugin engine.
        config.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "MDN Custom".into(),
            keyword: "mdn".into(),
            search_url: "https://custom.example/?q={query}".into(),
            suggest_url: None,
            color: "#00AA88".into(),
            initial: Some("m".into()),
        });
        config.normalize();
        let err = config.validate(&[plugin.clone()]).unwrap_err();
        assert!(err.contains("already used"), "validation flags plugin collision: {err}");
        let resolved = config.resolve(&[plugin]);
        assert_eq!(resolved.match_keyword("mdn").unwrap().source, SearchEngineSource::Custom);
        assert!(resolved.by_id("plugin:mdn").is_none());
    }

    #[test]
    fn catalog_exposes_ordered_engines_and_effective_default() {
        let mut config = SearchEnginesConfig::default();
        config.suggestions = true;
        config.disabled.push("bing".into());
        config.default_engine = "yt".into(); // alias; normalize keeps unknown ids as-is
        config.normalize();
        let resolved = config.resolve(&[]);
        // "yt" is not an id, so resolution falls back to the first enabled engine (google).
        assert_eq!(resolved.default_engine_id.as_deref(), Some("google"));

        config.default_engine = "youtube".into();
        let catalog = config.catalog(&[plugin_spec("mdn", "MDN", "mdn")]);
        assert_eq!(catalog.default_engine, "youtube");
        assert!(catalog.suggestions);
        assert!(catalog.engines.iter().any(|e| e.id == "youtube" && e.is_default));
        assert!(catalog.engines.iter().any(|e| e.id == "plugin:mdn" && !e.is_default));
        assert_eq!(catalog.config.default_engine, "youtube");
        assert_eq!(catalog.config.custom.len(), 0);
    }

    #[test]
    fn env_overrides_apply_on_top_of_config() {
        let mut config = SearchEnginesConfig::default();
        config.apply_overrides(Some("ddg"), Some("yes"));
        assert_eq!(config.default_engine, "duckduckgo");
        assert!(config.suggestions);
        config.apply_overrides(Some("!Google"), Some("0"));
        assert_eq!(config.default_engine, "google");
        assert!(!config.suggestions);
        // Unknown values are ignored.
        config.default_engine = "brave".into();
        config.apply_overrides(Some("nope"), Some("off"));
        assert_eq!(config.default_engine, "brave");
        assert!(!config.suggestions);
    }

    #[test]
    fn switch_targets_lists_other_enabled_engines_in_order() {
        let mut config = SearchEnginesConfig::default();
        config.disabled.push("brave".into());
        let resolved = config.resolve(&[]);
        let targets = resolved.switch_targets("google", 4);
        assert_eq!(targets.len(), 4);
        assert!(targets.iter().all(|e| e.id != "google" && e.enabled));
        assert!(targets.iter().all(|e| e.id != "brave"));
        assert_eq!(targets[0].id, "bing");
    }
}
