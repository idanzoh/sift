//! Plugin manifest (`plugin.json`) parsing, validation and discovery.
//!
//! A plugin is a folder containing a `plugin.json` manifest plus the executable/assets the
//! `entry` field points at. Discovery scans every immediate sub-directory of each discovery root
//! for a `plugin.json`; invalid manifests are reported as diagnostics (never fatal) so the app
//! keeps running and Settings can surface the problem.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use sift_core::search_engines::{
    is_reserved_keyword, is_valid_color, is_valid_keyword, is_valid_url_template,
    normalize_keyword, BUILTIN_ENGINES,
};

use crate::error::PluginError;

/// Protocol/manifest schema version this host supports.
pub const MANIFEST_VERSION: u32 = 1;

/// Default per-request timeout (milliseconds) when a manifest omits `timeoutMs`.
pub const DEFAULT_TIMEOUT_MS: u64 = 1500;
/// Hard bounds `timeoutMs` is clamped into.
pub const TIMEOUT_MIN_MS: u64 = 100;
pub const TIMEOUT_MAX_MS: u64 = 5000;

const MANIFEST_FILE_NAME: &str = "plugin.json";
/// Environment variable listing extra/override discovery roots, `;`-separated on Windows.
pub const PLUGINS_DIR_ENV: &str = "SIFT_PLUGINS_DIR";

/// Optional `searchEngine` manifest block: registers a keyword-scoped search engine provider in
/// the same catalog as Sift's built-in and custom engines. Manifests without it behave
/// exactly as before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSearchEngine {
    /// Leading keyword / bang (`mdn` or `!mdn`).
    pub keyword: String,
    /// Search URL template with a `{query}` (or `%s`) placeholder.
    pub url_template: String,
    /// Optional JSON/OpenSearch-style autocomplete endpoint (`{query}` placeholder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion_url: Option<String>,
    /// Optional brand tint for the monogram tile (`#RGB` / `#RRGGBB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The parsed `plugin.json`. Field names are camelCase on disk; unknown fields are ignored so
/// newer manifests keep loading against older hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PluginManifest {
    #[serde(default = "default_manifest_version")]
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub entry: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    /// Optional search engine contributed by this plugin (manifest v1, additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_engine: Option<PluginSearchEngine>,
}

fn default_manifest_version() -> u32 {
    MANIFEST_VERSION
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

impl Default for PluginManifest {
    fn default() -> Self {
        Self {
            manifest_version: MANIFEST_VERSION,
            id: String::new(),
            name: String::new(),
            version: String::new(),
            description: None,
            author: None,
            entry: String::new(),
            args: Vec::new(),
            categories: Vec::new(),
            permissions: Vec::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            search_engine: None,
        }
    }
}

impl PluginManifest {
    /// Normalise the effective timeout: `timeoutMs` clamped into `[100, 5000]`.
    pub fn effective_timeout_ms(&self) -> u64 {
        self.timeout_ms.clamp(TIMEOUT_MIN_MS, TIMEOUT_MAX_MS)
    }

    /// Fully validate a manifest against its plugin folder (checks `entry` exists and stays
    /// inside the folder). Returns the first validation error, or `Ok(())`.
    pub fn validate(&self, plugin_dir: &Path) -> Result<(), PluginError> {
        if self.manifest_version != MANIFEST_VERSION {
            return Err(PluginError::Manifest(format!(
                "unsupported manifestVersion {} (expected {MANIFEST_VERSION})",
                self.manifest_version
            )));
        }
        if !is_valid_id(&self.id) {
            return Err(PluginError::Manifest(format!(
                "invalid id {:?}: must match [a-z0-9][a-z0-9-_]*",
                self.id
            )));
        }
        if self.name.trim().is_empty() {
            return Err(PluginError::Manifest("name must not be empty".into()));
        }
        if !is_semverish(&self.version) {
            return Err(PluginError::Manifest(format!(
                "invalid version {:?}: expected a semver-like `major.minor[.patch]`",
                self.version
            )));
        }
        if self.entry.trim().is_empty() {
            return Err(PluginError::Manifest("entry must not be empty".into()));
        }
        let entry = plugin_dir.join(&self.entry);
        if !entry_path_is_inside(&self.entry) {
            return Err(PluginError::Manifest(format!(
                "entry {:?} escapes the plugin folder",
                self.entry
            )));
        }
        if !entry.is_file() {
            return Err(PluginError::Manifest(format!(
                "entry {:?} does not exist inside {}",
                self.entry,
                plugin_dir.display()
            )));
        }
        if let Some(engine) = &self.search_engine {
            validate_search_engine(engine)?;
        }
        Ok(())
    }
}

/// Validate the optional `searchEngine` manifest block.
fn validate_search_engine(engine: &PluginSearchEngine) -> Result<(), PluginError> {
    let keyword = normalize_keyword(&engine.keyword);
    if !is_valid_keyword(&keyword) {
        return Err(PluginError::Manifest(format!(
            "invalid searchEngine.keyword {:?}: must be 1-16 lowercase letters or digits, starting with a letter",
            engine.keyword
        )));
    }
    if is_reserved_keyword(&keyword) {
        return Err(PluginError::Manifest(format!(
            "searchEngine.keyword {:?} is reserved by Sift's query syntax",
            keyword
        )));
    }
    if let Some(builtin) = BUILTIN_ENGINES
        .iter()
        .find(|b| b.keywords.iter().any(|k| *k == keyword))
    {
        return Err(PluginError::Manifest(format!(
            "searchEngine.keyword {:?} is already used by the built-in {} engine",
            keyword, builtin.label
        )));
    }
    if !is_valid_url_template(&engine.url_template) {
        return Err(PluginError::Manifest(
            "searchEngine.urlTemplate must start with http:// or https:// and contain {query} or %s"
                .into(),
        ));
    }
    if let Some(url) = engine.suggestion_url.as_deref() {
        if !is_valid_url_template(url) {
            return Err(PluginError::Manifest(
                "searchEngine.suggestionUrl must start with http:// or https:// and contain {query} or %s"
                    .into(),
            ));
        }
    }
    if let Some(color) = engine.color.as_deref() {
        if !is_valid_color(color) {
            return Err(PluginError::Manifest(format!(
                "searchEngine.color {color:?} must be a hex colour like #4285F4"
            )));
        }
    }
    Ok(())
}

/// A discovered, validated plugin folder.
#[derive(Debug, Clone)]
pub struct DiscoveredPlugin {
    pub manifest: PluginManifest,
    /// The plugin folder that contained `plugin.json` and `entry`.
    pub dir: PathBuf,
}

/// A discovery problem surfaced in Settings (invalid manifest, unreadable folder, duplicate id).
#[derive(Debug, Clone)]
pub struct PluginDiagnostic {
    /// Plugin folder or manifest path that had the problem.
    pub path: String,
    pub error: String,
}

/// Resolve the discovery roots: `SIFT_PLUGINS_DIR` (semicolon-separated; the pre-rename variable
/// name is also accepted) when set, otherwise `<data_dir>/plugins`. The default
/// root is always created if missing so `open_plugins_folder` has somewhere to land. Env dirs are
/// scanned first and win on duplicate ids.
pub fn discovery_roots(data_dir: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(env) = sift_core::env::var_os("PLUGINS_DIR").filter(|v| !v.is_empty()) {
        let value = env.to_string_lossy();
        for part in value.split(';') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                roots.push(PathBuf::from(trimmed));
            }
        }
    }
    let default_root = data_dir.join("plugins");
    let _ = fs::create_dir_all(&default_root);
    roots.push(default_root);
    dedupe_paths(roots)
}

/// The default install root: `<data_dir>/plugins`.
pub fn default_plugins_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

fn dedupe_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !out.iter().any(|p| p == &path) {
            out.push(path);
        }
    }
    out
}

/// Scan the configured discovery roots for `<root>/<folder>/plugin.json` and validate each.
pub fn discover(data_dir: &Path) -> (Vec<DiscoveredPlugin>, Vec<PluginDiagnostic>) {
    discover_in_roots(&discovery_roots(data_dir))
}

/// Scan explicit roots for `<root>/<folder>/plugin.json` and validate each. Returns validated
/// plugins plus diagnostics for anything invalid/duplicate. Duplicate ids resolve to the first
/// (earlier root) occurrence; the later one becomes a diagnostic.
pub fn discover_in_roots(roots: &[PathBuf]) -> (Vec<DiscoveredPlugin>, Vec<PluginDiagnostic>) {
    let mut plugins: Vec<DiscoveredPlugin> = Vec::new();
    let mut diagnostics: Vec<PluginDiagnostic> = Vec::new();

    for root in roots {
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(err) => {
                log::warn!(
                    "sift_plugins: could not read plugin root {}: {err}",
                    root.display()
                );
                continue;
            }
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        folders.sort();

        for folder in folders {
            let manifest_path = folder.join(MANIFEST_FILE_NAME);
            let raw = match fs::read_to_string(&manifest_path) {
                Ok(raw) => raw,
                Err(_) => continue, // not a plugin folder; no plugin.json here
            };
            match load_manifest(&manifest_path, &raw, &folder) {
                Ok(manifest) => {
                    if plugins.iter().any(|p| p.manifest.id == manifest.id) {
                        diagnostics.push(PluginDiagnostic {
                            path: folder.display().to_string(),
                            error: format!("duplicate plugin id {:?}", manifest.id),
                        });
                        log::warn!(
                            "sift_plugins: ignoring duplicate plugin id {:?} at {}",
                            manifest.id,
                            folder.display()
                        );
                        continue;
                    }
                    plugins.push(DiscoveredPlugin {
                        manifest,
                        dir: folder,
                    });
                }
                Err(err) => {
                    let message = err.to_string();
                    log::warn!(
                        "sift_plugins: ignoring invalid manifest {}: {message}",
                        manifest_path.display()
                    );
                    diagnostics.push(PluginDiagnostic {
                        path: folder.display().to_string(),
                        error: message,
                    });
                }
            }
        }
    }

    (plugins, diagnostics)
}

/// Parse and validate a single `plugin.json` already read into memory.
fn load_manifest(
    path: &Path,
    raw: &str,
    plugin_dir: &Path,
) -> Result<PluginManifest, PluginError> {
    let manifest: PluginManifest = serde_json::from_str(raw)
        .map_err(|e| PluginError::Manifest(format!("{}: {e}", path.display())))?;
    manifest.validate(plugin_dir)?;
    Ok(manifest)
}

/// `[a-z0-9][a-z0-9-_]*` — lowercase ASCII start, then lowercase alphanumerics, `-` or `_`.
pub fn is_valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Lenient `major.minor` / `major.minor.patch` with optional `-pre` / `+build` suffixes.
pub fn is_semverish(version: &str) -> bool {
    let version = version.trim();
    if version.is_empty() || version.len() > 128 {
        return false;
    }
    let (core, _build) = match version.split_once('+') {
        Some((core, build)) => (core, Some(build)),
        None => (version, None),
    };
    let (core, pre) = match core.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (core, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return false;
    }
    if parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    let ident_ok = |s: &str| {
        !s.is_empty()
            && s.split('.')
                .all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    };
    if let Some(pre) = pre {
        if !ident_ok(pre) {
            return false;
        }
    }
    if let Some(build) = _build {
        if !ident_ok(build) {
            return false;
        }
    }
    true
}

/// Reject absolute paths and any `..` component in a relative `entry` path.
fn entry_path_is_inside(entry: &str) -> bool {
    let path = Path::new(entry);
    if path.is_absolute() {
        return false;
    }
    !path.components().any(|c| matches!(c, std::path::Component::ParentDir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_plugin_dir(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let plugin = dir.path().join(name);
        fs::create_dir_all(&plugin).unwrap();
        (dir, plugin)
    }

    fn write_manifest(plugin_dir: &Path, json: &str, entry_name: &str) {
        fs::write(plugin_dir.join("plugin.json"), json).unwrap();
        fs::write(plugin_dir.join(entry_name), "fake").unwrap();
    }

    #[test]
    fn valid_manifest_round_trips_and_validates() {
        let (_dir, plugin) = tmp_plugin_dir("stocks");
        let json = r#"{
            "manifestVersion": 1,
            "id": "stocks",
            "name": "Stocks",
            "version": "0.1.0",
            "description": "Live stock quotes",
            "author": "Sift",
            "entry": "sift-plugin-stocks.exe",
            "args": [],
            "categories": ["stock"],
            "permissions": ["network"],
            "timeoutMs": 1500
        }"#;
        write_manifest(&plugin, json, "sift-plugin-stocks.exe");
        let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
        let manifest = load_manifest(&plugin.join("plugin.json"), &raw, &plugin).unwrap();
        assert_eq!(manifest.id, "stocks");
        assert_eq!(manifest.name, "Stocks");
        assert_eq!(manifest.categories, vec!["stock"]);
        assert_eq!(manifest.permissions, vec!["network"]);
        assert_eq!(manifest.effective_timeout_ms(), 1500);
    }

    #[test]
    fn timeout_is_clamped() {
        let mut m = PluginManifest::default();
        m.timeout_ms = 5;
        assert_eq!(m.effective_timeout_ms(), TIMEOUT_MIN_MS);
        m.timeout_ms = 999_999;
        assert_eq!(m.effective_timeout_ms(), TIMEOUT_MAX_MS);
    }

    #[test]
    fn invalid_ids_are_rejected() {
        for bad in ["", "UPPER", "-stocks", "_stocks", "stocks!", "stocks.extra", "a b"] {
            assert!(!is_valid_id(bad), "{bad:?} should be invalid");
        }
        for good in ["stocks", "s", "a0", "hello-world", "my_plugin2"] {
            assert!(is_valid_id(good), "{good:?} should be valid");
        }
    }

    #[test]
    fn semverish_checks() {
        for good in ["0.1.0", "1.0", "10.20.30", "0.1.0-beta.1", "0.1.0+build5", "0.1.0-rc1+meta"] {
            assert!(is_semverish(good), "{good:?} should be valid");
        }
        for bad in ["", "v1", "1", "1.x", "a.b.c", "1.2.3.4", "1.2-"] {
            assert!(!is_semverish(bad), "{bad:?} should be invalid");
        }
    }

    #[test]
    fn optional_search_engine_block_parses_and_validates() {
        let (_dir, plugin) = tmp_plugin_dir("mdn");
        let json = r##"{
            "manifestVersion": 1,
            "id": "mdn",
            "name": "MDN",
            "version": "0.1.0",
            "description": "MDN docs search",
            "entry": "mdn.exe",
            "searchEngine": {
                "keyword": "mdn",
                "urlTemplate": "https://developer.mozilla.org/en-US/search?q={query}",
                "suggestionUrl": "https://developer.mozilla.org/suggest?q={query}",
                "color": "#1b1b1b"
            }
        }"##;
        write_manifest(&plugin, json, "mdn.exe");
        let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
        let manifest = load_manifest(&plugin.join("plugin.json"), &raw, &plugin).unwrap();
        let engine = manifest.search_engine.expect("searchEngine block");
        assert_eq!(engine.keyword, "mdn");
        assert_eq!(
            engine.url_template,
            "https://developer.mozilla.org/en-US/search?q={query}"
        );
        assert_eq!(engine.suggestion_url.as_deref(), Some("https://developer.mozilla.org/suggest?q={query}"));
        assert_eq!(engine.color.as_deref(), Some("#1b1b1b"));

        // Optional fields may be omitted; `%s` templates work too.
        let minimal = r##"{
            "manifestVersion": 1,
            "id": "rustdoc",
            "name": "Rust Docs",
            "version": "1.0",
            "entry": "rustdoc.exe",
            "searchEngine": {
                "keyword": "rustdoc",
                "urlTemplate": "https://doc.rust-lang.org/std/?search=%s"
            }
        }"##;
        let (_dir2, plugin2) = tmp_plugin_dir("rustdoc");
        write_manifest(&plugin2, minimal, "rustdoc.exe");
        let raw = fs::read_to_string(plugin2.join("plugin.json")).unwrap();
        let manifest = load_manifest(&plugin2.join("plugin.json"), &raw, &plugin2).unwrap();
        let engine = manifest.search_engine.unwrap();
        assert!(engine.suggestion_url.is_none());
        assert!(engine.color.is_none());
    }

    #[test]
    fn manifests_without_search_engine_block_are_unchanged() {
        let (_dir, plugin) = tmp_plugin_dir("hello");
        let json = r##"{
            "manifestVersion": 1,
            "id": "hello",
            "name": "Hello",
            "version": "0.1.0",
            "entry": "hello.exe",
            "unknownFutureField": { "x": 1 }
        }"##;
        write_manifest(&plugin, json, "hello.exe");
        let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
        let manifest = load_manifest(&plugin.join("plugin.json"), &raw, &plugin).unwrap();
        assert!(manifest.search_engine.is_none());
        assert_eq!(manifest.id, "hello");
    }

    #[test]
    fn invalid_search_engine_blocks_are_rejected() {
        let cases = [
            (
                r##"{ "keyword": "BAD KEYWORD", "urlTemplate": "https://example.com/?q={query}" }"##,
                "invalid searchEngine.keyword",
            ),
            (
                r##"{ "keyword": "g", "urlTemplate": "https://example.com/?q={query}" }"##,
                "already used by the built-in Google engine",
            ),
            (
                r##"{ "keyword": "kind", "urlTemplate": "https://example.com/?q={query}" }"##,
                "reserved",
            ),
            (
                r##"{ "keyword": "docs", "urlTemplate": "https://example.com/search" }"##,
                "urlTemplate",
            ),
            (
                r##"{ "keyword": "docs", "urlTemplate": "https://example.com/?q={query}", "suggestionUrl": "not a url" }"##,
                "suggestionUrl",
            ),
            (
                r##"{ "keyword": "docs", "urlTemplate": "https://example.com/?q={query}", "color": "purple" }"##,
                "color",
            ),
        ];
        for (block, expected) in cases {
            let (_dir, plugin) = tmp_plugin_dir("p");
            let json = format!(
                r##"{{ "manifestVersion": 1, "id": "p", "name": "P", "version": "0.1.0", "entry": "p.exe", "searchEngine": {block} }}"##
            );
            write_manifest(&plugin, &json, "p.exe");
            let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
            let err = load_manifest(&plugin.join("plugin.json"), &raw, &plugin).unwrap_err();
            let message = err.to_string();
            assert!(
                message.contains(expected),
                "expected {expected:?} in {message:?}"
            );
        }
    }

    #[test]
    fn entry_must_exist_and_stay_inside() {
        let (_dir, plugin) = tmp_plugin_dir("p");
        fs::write(plugin.join("plugin.json"), r#"{ "id": "p", "name": "P", "version": "1.0.0", "entry": "../p.exe" }"#).unwrap();
        let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
        let manifest: PluginManifest = serde_json::from_str(&raw).unwrap();
        assert!(manifest.validate(&plugin).is_err());

        fs::write(
            plugin.join("plugin.json"),
            r#"{ "id": "p", "name": "P", "version": "1.0.0", "entry": "p.exe" }"#,
        )
        .unwrap();
        let raw = fs::read_to_string(plugin.join("plugin.json")).unwrap();
        let manifest: PluginManifest = serde_json::from_str(&raw).unwrap();
        assert!(manifest.validate(&plugin).is_err(), "missing entry file must fail");
        fs::write(plugin.join("p.exe"), "x").unwrap();
        assert!(manifest.validate(&plugin).is_ok());
    }

    #[test]
    fn discovery_finds_valid_and_reports_invalid() {
        let (_dir, plugin) = tmp_plugin_dir("good");
        write_manifest(
            &plugin,
            r#"{ "id": "good", "name": "Good", "version": "1.0.0", "entry": "g.exe" }"#,
            "g.exe",
        );
        let root = plugin.parent().unwrap().to_path_buf();
        let bad = root.join("bad");
        fs::create_dir_all(&bad).unwrap();
        fs::write(bad.join("plugin.json"), r#"{ "id": "UPPER", "name": "Bad", "version": "1.0.0", "entry": "b.exe" }"#).unwrap();
        fs::write(bad.join("b.exe"), "x").unwrap();

        let (found, diags) = discover_in_roots(&[root]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].manifest.id, "good");
        assert_eq!(diags.len(), 1);
        assert!(diags[0].error.contains("invalid id"));
    }
}
