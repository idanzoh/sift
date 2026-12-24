//! Typed, versioned configuration stored as JSON in `%APPDATA%\Sift\config.json`.
//!
//! Schema rules:
//! - `version` is always present in files we write (`CONFIG_VERSION`).
//! - New fields are additive: missing fields fall back to [`Default`], unknown fields are ignored
//!   so configs written by newer builds still load (best effort).
//! - Older files are migrated forward in [`migrate_value`]; corrupt files are backed up next to
//!   the original and replaced with defaults instead of blocking startup.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{CoreError, CoreResult};
use crate::hotkey::HotkeyBinding;
use crate::search_engines::{resolve_engine_alias, SearchEnginesConfig};

pub const CONFIG_VERSION: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Where the Sift panel opens on summon (`appearance.openAt`, config v5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OpenAt {
    /// Centered near the top of the display with the active window (macOS-like default).
    #[default]
    ActiveDisplay,
    /// On the display under the pointer, right beside it.
    NearPointer,
    /// Where the panel was last dismissed.
    LastPosition,
}

impl OpenAt {
    pub fn as_str(self) -> &'static str {
        match self {
            OpenAt::ActiveDisplay => "activeDisplay",
            OpenAt::NearPointer => "nearPointer",
            OpenAt::LastPosition => "lastPosition",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "nearpointer" | "near pointer" | "near_pointer" | "near" => OpenAt::NearPointer,
            "lastposition" | "last position" | "last_position" | "last" => OpenAt::LastPosition,
            _ => OpenAt::ActiveDisplay,
        }
    }
}

/// Tolerant deserialization: unknown or malformed values fall back to `ActiveDisplay` instead of
/// failing the whole config (an edited config.json must never brick startup).
impl<'de> Deserialize<'de> for OpenAt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(value.as_str().map(OpenAt::parse).unwrap_or_default())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StartupConfig {
    pub start_with_windows: bool,
}

impl Default for StartupConfig {
    fn default() -> Self {
        Self {
            start_with_windows: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceConfig {
    pub theme: ThemePreference,
    /// Logical width of the Sift panel in CSS pixels (per-monitor DPI scaled at summon).
    pub panel_width: u32,
    /// Vertical anchor of the panel inside the monitor work area, as a percentage of its height.
    pub vertical_anchor_percent: f32,
    /// Glass intensity, 0.0 (most transparent) ..= 1.0 (most opaque).
    pub glass_intensity: f32,
    /// Accessibility fallback: solid panel, no backdrop blur or refraction.
    pub reduce_transparency: bool,
    /// Optional accent colour override (CSS colour); `None` uses the design system accent.
    pub accent: Option<String>,
    /// Where the overlay opens on summon. Added in config v5, default `activeDisplay`.
    pub open_at: OpenAt,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            panel_width: 680,
            vertical_anchor_percent: 18.0,
            glass_intensity: 0.72,
            reduce_transparency: false,
            accent: None,
            open_at: OpenAt::ActiveDisplay,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SearchConfig {
    pub max_results: u32,
    /// Debounce applied to keystrokes before querying providers, in milliseconds.
    pub debounce_ms: u32,
    pub show_web_fallback: bool,
    pub fuzzy_matching: bool,
    pub include_clipboard_history: bool,
    /// Allow FTS token-prefix matching (search-as-you-type: "invo" matches "invoice").
    pub prefix_matching: bool,
    /// Allow trigram substring matching inside filenames ("port" matches "report").
    pub substring_matching: bool,
    /// Rows added per "Show More" step.
    pub page_size: u32,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            max_results: 12,
            debounce_ms: 30,
            show_web_fallback: true,
            fuzzy_matching: true,
            include_clipboard_history: false,
            prefix_matching: true,
            substring_matching: true,
            page_size: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IndexingConfig {
    pub enabled: bool,
    pub index_applications: bool,
    pub index_content: bool,
    pub include_hidden_files: bool,
    /// Extra roots to index. Empty means "use the platform defaults" (user profile folders).
    pub roots: Vec<String>,
    /// Paths (prefix match) excluded from indexing.
    pub excluded_paths: Vec<String>,
    /// Live ReadDirectoryChangesW watcher over the indexed roots.
    pub watch_changes: bool,
    /// Follow directory symlinks/junctions while crawling (off by default to avoid loops).
    pub follow_links: bool,
    /// Coalescing window for filesystem events, in milliseconds.
    pub debounce_ms: u32,
    /// Periodic full reconcile interval in seconds (0 disables periodic reconcile).
    pub reconcile_interval_secs: u32,
    /// Files larger than this are not content-read (metadata only).
    pub max_content_file_mb: u32,
    /// Per-file extracted text cap stored in the index, in KiB.
    pub max_text_kb: u32,
}

impl Default for IndexingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            index_applications: true,
            index_content: false,
            include_hidden_files: false,
            roots: Vec::new(),
            excluded_paths: Vec::new(),
            watch_changes: true,
            follow_links: false,
            debounce_ms: 350,
            reconcile_interval_secs: 900,
            max_content_file_mb: 64,
            max_text_kb: 4096,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreviewConfig {
    pub quick_look_enabled: bool,
    pub preview_delay_ms: u32,
}

impl Default for PreviewConfig {
    fn default() -> Self {
        Self {
            quick_look_enabled: true,
            preview_delay_ms: 180,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClipboardConfig {
    pub history_enabled: bool,
    pub max_items: u32,
    pub capture_images: bool,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            history_enabled: false,
            max_items: 200,
            capture_images: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuickKeysConfig {
    pub enabled: bool,
}

impl Default for QuickKeysConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Third-party provider plugins (see `docs/plugin-development.md`). Plugins are discovered as
/// folders under the data dir's `plugins/` directory and speak NDJSON JSON-RPC over stdio; the
/// shell loads them out of process. `enabled` is the global kill switch, `disabled` lists
/// plugin ids the user turned off individually.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PluginsConfig {
    pub enabled: bool,
    pub disabled: Vec<String>,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub version: u32,
    pub hotkey: HotkeyBinding,
    pub startup: StartupConfig,
    pub appearance: AppearanceConfig,
    pub search: SearchConfig,
    pub indexing: IndexingConfig,
    pub preview: PreviewConfig,
    pub clipboard: ClipboardConfig,
    pub quick_keys: QuickKeysConfig,
    pub plugins: PluginsConfig,
    /// Search engine providers (default engine, suggestions/Wikipedia toggles, enable/disable,
    /// ordering and custom engines). Added in config v4, migrated from `web.json`.
    pub search_engines: SearchEnginesConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            hotkey: HotkeyBinding::alt_space(),
            startup: StartupConfig::default(),
            appearance: AppearanceConfig::default(),
            search: SearchConfig::default(),
            indexing: IndexingConfig::default(),
            preview: PreviewConfig::default(),
            clipboard: ClipboardConfig::default(),
            quick_keys: QuickKeysConfig::default(),
            plugins: PluginsConfig::default(),
            search_engines: SearchEnginesConfig::default(),
        }
    }
}

impl AppConfig {
    /// Clamp numeric ranges and stamp the current schema version. Always call before persisting.
    pub fn sanitize(&mut self) {
        self.version = CONFIG_VERSION;
        self.appearance.panel_width = self.appearance.panel_width.clamp(520, 960);
        self.appearance.vertical_anchor_percent =
            self.appearance.vertical_anchor_percent.clamp(4.0, 60.0);
        self.appearance.glass_intensity = self.appearance.glass_intensity.clamp(0.0, 1.0);
        self.search.max_results = self.search.max_results.clamp(1, 50);
        self.search.debounce_ms = self.search.debounce_ms.clamp(0, 500);
        self.search.page_size = self.search.page_size.clamp(1, 200);
        self.indexing.debounce_ms = self.indexing.debounce_ms.clamp(50, 5000);
        self.indexing.reconcile_interval_secs = self.indexing.reconcile_interval_secs.clamp(0, 86_400);
        self.indexing.max_content_file_mb = self.indexing.max_content_file_mb.clamp(1, 1024);
        self.indexing.max_text_kb = self.indexing.max_text_kb.clamp(32, 16_384);
        self.preview.preview_delay_ms = self.preview.preview_delay_ms.clamp(0, 2000);
        self.clipboard.max_items = self.clipboard.max_items.clamp(10, 2000);
        self.search_engines.normalize();
    }

    pub fn sanitized(mut self) -> Self {
        self.sanitize();
        self
    }
}

/// Where a loaded config came from, for logging and diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadSource {
    /// Read from disk successfully at the current schema version.
    Loaded,
    /// No config file existed; defaults were created and written.
    CreatedDefault,
    /// An older file was migrated forward; the upgraded file has been written back.
    Migrated { from_version: Option<u32> },
    /// The file was unreadable or invalid; it was backed up and defaults were written.
    Recovered { backup_path: Option<PathBuf>, reason: String },
    /// I/O prevented reading or writing; defaults are used in memory only.
    DefaultAfterError { reason: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigLoad {
    pub config: AppConfig,
    pub source: LoadSource,
}

/// Legacy `%APPDATA%\Sift\web.json` written by the pre-v4 web provider.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LegacyWebSettings {
    /// Raw engine string (`google`, `g`, `bing`, `duckduckgo`, `ddg`, `duck`, `brave`).
    pub engine: Option<String>,
    pub suggestions: Option<bool>,
    pub wikipedia: Option<bool>,
}

impl LegacyWebSettings {
    fn from_json(value: &Value) -> Self {
        Self {
            engine: value
                .get("engine")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            suggestions: value.get("suggestions").and_then(Value::as_bool),
            wikipedia: value.get("wikipedia").and_then(Value::as_bool),
        }
    }

    fn to_search_engines(&self) -> SearchEnginesConfig {
        let mut engines = SearchEnginesConfig::default();
        if let Some(raw) = self.engine.as_deref() {
            if let Some(id) = resolve_engine_alias(raw) {
                engines.default_engine = id;
            }
        }
        if let Some(suggestions) = self.suggestions {
            engines.suggestions = suggestions;
        }
        if let Some(wikipedia) = self.wikipedia {
            engines.wikipedia = wikipedia;
        }
        engines.normalize();
        engines
    }
}

/// Migrate a parsed JSON document to the current [`AppConfig`].
///
/// Returns the config plus the schema version found in the file (if any). `legacy_web` is the
/// contents of a pre-v4 `web.json` (same folder as `config.json`), read best-effort during the
/// v3 -> v4 migration so an existing engine choice/suggestion toggle survives.
pub fn migrate_value_with_legacy(
    mut value: Value,
    legacy_web: Option<&LegacyWebSettings>,
) -> CoreResult<(AppConfig, Option<u32>)> {
    let object = value.as_object_mut().ok_or_else(|| {
        CoreError::Config("config root must be a JSON object".into())
    })?;
    let original_version = object
        .get("version")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let had_version = object.contains_key("version");
    if !had_version {
        object.insert("version".into(), json!(CONFIG_VERSION));
    }
    if original_version.is_none_or(|v| v < CONFIG_VERSION) {
        // v0 -> v1 was a schema stamp; v1 -> v2 added search/indexing knobs with defaults;
        // v2 -> v3 added the `plugins` section (enabled + disabled list) with defaults;
        // v3 -> v4 added the `searchEngines` section (engine registry + custom engines). An
        // existing `web.json` engine choice/suggestions/Wikipedia flags migrate best-effort;
        // v4 -> v5 added `appearance.openAt` (default "activeDisplay" = prior behavior), with an
        // existing appearance object preserved. Missing fields keep their defaults.
        // Environment overrides are applied at runtime.
        if object.get("searchEngines").is_none() {
            let engines = legacy_web
                .map(LegacyWebSettings::to_search_engines)
                .unwrap_or_default();
            object.insert(
                "searchEngines".into(),
                serde_json::to_value(engines)?,
            );
        }
        if original_version.is_none_or(|v| v < 5) {
            match object.get_mut("appearance") {
                Some(Value::Object(appearance)) => {
                    if !appearance.contains_key("openAt") {
                        appearance.insert("openAt".into(), json!("activeDisplay"));
                    }
                }
                None => {
                    object.insert(
                        "appearance".into(),
                        json!({ "openAt": "activeDisplay" }),
                    );
                }
                Some(_) => {
                    // Non-object appearance: leave it for serde to report/recover.
                }
            }
        }
        object.insert("version".into(), json!(CONFIG_VERSION));
    }

    let mut config: AppConfig = serde_json::from_value(value)?;
    config.version = CONFIG_VERSION;
    config.sanitize();
    Ok((config, original_version))
}

/// Migrate a parsed JSON document to the current [`AppConfig`] without legacy `web.json` input.
///
/// Returns the config plus the schema version found in the file (if any).
pub fn migrate_value(value: Value) -> CoreResult<(AppConfig, Option<u32>)> {
    migrate_value_with_legacy(value, None)
}

/// File-backed config store with atomic writes and corrupt-file recovery.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the config, migrating or recovering as needed. Never returns `Err`: a desktop app
    /// must start even when its settings file is broken.
    pub fn load(&self) -> ConfigLoad {
        let raw = match fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let config = AppConfig::default();
                if let Err(io_err) = self.save(&config) {
                    log::warn!("could not persist default config: {io_err}");
                }
                return ConfigLoad {
                    config,
                    source: LoadSource::CreatedDefault,
                };
            }
            Err(e) => {
                return ConfigLoad {
                    config: AppConfig::default(),
                    source: LoadSource::DefaultAfterError {
                        reason: format!("could not read {}: {e}", self.path.display()),
                    },
                };
            }
        };

        let parsed: Result<Value, _> = serde_json::from_str(&raw);
        let outcome = match parsed {
            Ok(value) => {
                let legacy = self.legacy_web_settings(&value);
                migrate_value_with_legacy(value, legacy.as_ref()).map_err(CoreError::from)
            }
            Err(e) => Err(CoreError::from(e)),
        };

        match outcome {
            Ok((config, original_version)) => {
                if original_version == Some(CONFIG_VERSION) {
                    ConfigLoad {
                        config,
                        source: LoadSource::Loaded,
                    }
                } else {
                    if let Err(e) = self.save(&config) {
                        log::warn!("could not write migrated config: {e}");
                    }
                    ConfigLoad {
                        config,
                        source: LoadSource::Migrated {
                            from_version: original_version,
                        },
                    }
                }
            }
            Err(error) => {
                let reason = error.to_string();
                let backup_path = self.back_up_corrupt(&raw);
                let config = AppConfig::default();
                if let Err(e) = self.save(&config) {
                    log::warn!("could not write default config after recovery: {e}");
                }
                ConfigLoad {
                    config,
                    source: LoadSource::Recovered {
                        backup_path,
                        reason,
                    },
                }
            }
        }
    }

    /// Persist `config` atomically (write temp file in the same directory, then rename).
    pub fn save(&self, config: &AppConfig) -> CoreResult<()> {
        let mut sanitized = config.clone();
        sanitized.sanitize();
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut json = serde_json::to_string_pretty(&sanitized)?;
        json.push('\n');
        let tmp_path = self.tmp_path();
        fs::write(&tmp_path, json)?;
        if let Err(e) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Io(e));
        }
        Ok(())
    }

    /// Read the pre-v4 `web.json` next to the config file when migrating an older config.
    fn legacy_web_settings(&self, config_value: &Value) -> Option<LegacyWebSettings> {
        let version = config_value
            .get("version")
            .and_then(Value::as_u64)
            .map(|v| v as u32);
        if version.is_some_and(|v| v >= 4) || config_value.get("searchEngines").is_some() {
            return None;
        }
        let web_path = self.path.with_file_name("web.json");
        let raw = fs::read_to_string(web_path).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        Some(LegacyWebSettings::from_json(&value))
    }

    fn tmp_path(&self) -> PathBuf {
        let mut name = self
            .path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| "config.json".into());
        name.push(".tmp");
        self.path.with_file_name(name)
    }

    fn back_up_corrupt(&self, raw: &str) -> Option<PathBuf> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup_name = format!("config.corrupt-{stamp}.json");
        let backup_path = match self.path.parent() {
            Some(parent) => parent.join(backup_name),
            None => PathBuf::from(backup_name),
        };
        match fs::write(&backup_path, raw) {
            Ok(()) => Some(backup_path),
            Err(e) => {
                log::warn!("could not back up corrupt config to {}: {e}", backup_path.display());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let id = COUNTER.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "sift-core-config-test-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn config_path(&self) -> PathBuf {
            self.0.join("config.json")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn defaults_are_sensible_and_valid() {
        let config = AppConfig::default();
        assert_eq!(config.version, CONFIG_VERSION);
        assert_eq!(config.hotkey.to_string(), "Alt+Space");
        assert!(!config.startup.start_with_windows);
        assert_eq!(config.appearance.panel_width, 680);
        assert_eq!(config.appearance.open_at, OpenAt::ActiveDisplay);
        assert_eq!(config.search.max_results, 12);
        let mut copy = config.clone();
        copy.sanitize();
        assert_eq!(copy, config, "defaults must already satisfy sanitize()");
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let mut config = AppConfig::default();
        config.hotkey = "Ctrl+Alt+Space".parse().unwrap();
        config.startup.start_with_windows = true;
        config.appearance.theme = ThemePreference::Dark;
        config.search.max_results = 20;
        config.indexing.excluded_paths.push("C:\\Temp".into());

        store.save(&config).unwrap();
        assert!(!dir.0.join("config.json.tmp").exists(), "temp file must be renamed away");

        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded);
        assert_eq!(loaded.config, config);
    }

    #[test]
    fn first_load_creates_file_with_defaults() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::CreatedDefault);
        assert_eq!(loaded.config, AppConfig::default());
        assert!(dir.config_path().exists());
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(CONFIG_VERSION));
        assert_eq!(on_disk["hotkey"], json!("Alt+Space"));
    }

    #[test]
    fn unversioned_config_is_migrated_and_preserves_known_fields() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            r#"{
                "hotkey": "Ctrl+Shift+Space",
                "startup": { "startWithWindows": true },
                "appearance": { "panelWidth": 700 }
            }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: None });
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.hotkey.to_string(), "Ctrl+Shift+Space");
        assert!(loaded.config.startup.start_with_windows);
        assert_eq!(loaded.config.appearance.panel_width, 700);
        assert_eq!(loaded.config.search, SearchConfig::default());
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(CONFIG_VERSION));
    }

    #[test]
    fn version_one_config_migrates_to_v2_preserving_existing_values() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            r#"{
                "version": 1,
                "hotkey": "Ctrl+Alt+Space",
                "search": { "maxResults": 18, "fuzzyMatching": false, "includeClipboardHistory": false },
                "indexing": { "enabled": true, "indexContent": true, "roots": ["C:\\Data"] }
            }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(1) });
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.search.max_results, 18);
        assert!(!loaded.config.search.fuzzy_matching);
        assert!(loaded.config.search.prefix_matching);
        assert!(loaded.config.search.substring_matching);
        assert_eq!(loaded.config.search.page_size, 20);
        assert!(loaded.config.indexing.index_content);
        assert_eq!(loaded.config.indexing.roots, vec!["C:\\Data"]);
        assert!(loaded.config.indexing.watch_changes);
        assert_eq!(loaded.config.indexing.reconcile_interval_secs, 900);
        assert!(!loaded.config.clipboard.history_enabled, "clipboard stays opt-in/off");
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(CONFIG_VERSION));
    }

    #[test]
    fn new_indexing_and_search_knobs_are_clamped() {
        let mut config = AppConfig::default();
        config.search.page_size = 0;
        config.indexing.debounce_ms = 1;
        config.indexing.reconcile_interval_secs = 999_999;
        config.indexing.max_content_file_mb = 0;
        config.indexing.max_text_kb = 1;
        config.sanitize();
        assert_eq!(config.search.page_size, 1);
        assert_eq!(config.indexing.debounce_ms, 50);
        assert_eq!(config.indexing.reconcile_interval_secs, 86_400);
        assert_eq!(config.indexing.max_content_file_mb, 1);
        assert_eq!(config.indexing.max_text_kb, 32);
    }

    #[test]
    fn version_zero_is_migrated() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(dir.config_path(), r#"{ "version": 0, "hotkey": "Win+Space" }"#).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(0) });
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.hotkey.to_string(), "Win+Space");
    }

    #[test]
    fn missing_fields_and_unknown_fields_are_tolerated() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            format!(
                r#"{{ "version": {}, "futureSection": {{ "x": 1 }}, "search": {{ "maxResults": 7, "unknown": true }} }}"#,
                CONFIG_VERSION
            ),
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded);
        assert_eq!(loaded.config.search.max_results, 7);
        assert_eq!(loaded.config.search.debounce_ms, 30);
        assert_eq!(loaded.config.hotkey.to_string(), "Alt+Space");
    }

    #[test]
    fn corrupt_config_is_backed_up_and_replaced_with_defaults() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let corrupt = "{ this is not json";
        fs::write(dir.config_path(), corrupt).unwrap();
        let loaded = store.load();
        match loaded.source {
            LoadSource::Recovered { backup_path, reason } => {
                let backup = backup_path.expect("backup should be created");
                assert!(reason.contains("error"));
                assert_eq!(fs::read_to_string(&backup).unwrap(), corrupt);
            }
            other => panic!("expected Recovered, got {other:?}"),
        }
        assert_eq!(loaded.config, AppConfig::default());
        let recovered: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(recovered["version"], json!(CONFIG_VERSION));
    }

    #[test]
    fn invalid_hotkey_in_file_triggers_recovery_not_panic() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(dir.config_path(), r#"{ "version": 1, "hotkey": "Space" }"#).unwrap();
        let loaded = store.load();
        assert!(matches!(loaded.source, LoadSource::Recovered { .. }));
        assert_eq!(loaded.config.hotkey.to_string(), "Alt+Space");
    }

    #[test]
    fn sanitize_clamps_out_of_range_values() {
        let mut config = AppConfig::default();
        config.appearance.panel_width = 10;
        config.appearance.vertical_anchor_percent = 99.0;
        config.appearance.glass_intensity = 4.0;
        config.search.max_results = 500;
        config.search.debounce_ms = 10_000;
        config.clipboard.max_items = 1;
        config.preview.preview_delay_ms = 99_999;
        config.sanitize();
        assert_eq!(config.appearance.panel_width, 520);
        assert_eq!(config.appearance.vertical_anchor_percent, 60.0);
        assert_eq!(config.appearance.glass_intensity, 1.0);
        assert_eq!(config.search.max_results, 50);
        assert_eq!(config.search.debounce_ms, 500);
        assert_eq!(config.clipboard.max_items, 10);
        assert_eq!(config.preview.preview_delay_ms, 2000);
    }

    #[test]
    fn save_sanitizes_before_writing() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let mut config = AppConfig::default();
        config.search.max_results = 0;
        config.version = 0;
        store.save(&config).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded);
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.search.max_results, 1);
    }

    #[test]
    fn non_object_or_non_utf8_like_garbage_recovers() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(dir.config_path(), "[1, 2, 3]").unwrap();
        let loaded = store.load();
        assert!(matches!(loaded.source, LoadSource::Recovered { .. }));
        assert_eq!(loaded.config, AppConfig::default());
    }

    #[test]
    fn version_three_config_migrates_with_search_engines_and_open_at_defaults() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            r#"{
                "version": 3,
                "hotkey": "Alt+Space",
                "plugins": { "enabled": true, "disabled": ["hello"] }
            }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(3) });
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.plugins.disabled, vec!["hello"]);
        assert_eq!(loaded.config.appearance.open_at, OpenAt::ActiveDisplay);
        let engines = &loaded.config.search_engines;
        assert_eq!(engines.default_engine, "bing");
        assert!(!engines.suggestions);
        assert!(engines.wikipedia);
        assert!(engines.custom.is_empty());
        assert_eq!(engines.order.len(), crate::search_engines::BUILTIN_ENGINES.len());
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(CONFIG_VERSION));
        assert_eq!(on_disk["searchEngines"]["defaultEngine"], json!("bing"));
        assert_eq!(on_disk["searchEngines"]["wikipedia"], json!(true));
        assert_eq!(on_disk["appearance"]["openAt"], json!("activeDisplay"));
    }

    #[test]
    fn version_three_migration_reads_legacy_web_json_best_effort() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(dir.config_path(), r#"{ "version": 3, "hotkey": "Alt+Space" }"#).unwrap();
        fs::write(
            dir.0.join("web.json"),
            r#"{ "engine": "ddg", "suggestions": true, "wikipedia": false }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(3) });
        let engines = &loaded.config.search_engines;
        assert_eq!(engines.default_engine, "duckduckgo");
        assert!(engines.suggestions);
        assert!(!engines.wikipedia);
        let mapped = LegacyWebSettings {
            engine: Some("g".into()),
            suggestions: None,
            wikipedia: None,
        }
        .to_search_engines();
        assert_eq!(mapped.default_engine, "google");
        assert!(!mapped.suggestions, "keeps default false when web.json omits it");
        assert!(mapped.wikipedia);

        let dir2 = TestDir::new();
        let store2 = ConfigStore::new(dir2.config_path());
        fs::write(dir2.config_path(), r#"{ "version": 3 }"#).unwrap();
        fs::write(dir2.0.join("web.json"), "{ not json").unwrap();
        let loaded = store2.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(3) });
        assert_eq!(loaded.config.search_engines.default_engine, "bing");

        let ignored = LegacyWebSettings {
            engine: Some("askjeeves".into()),
            suggestions: Some(true),
            wikipedia: Some(false),
        }
        .to_search_engines();
        assert_eq!(ignored.default_engine, "bing");
        assert!(ignored.suggestions);
        assert!(!ignored.wikipedia);
    }

    #[test]
    fn search_engines_config_round_trips_and_is_sanitized() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let mut config = AppConfig::default();
        config.search_engines.default_engine = "google".into();
        config.search_engines.suggestions = true;
        config.search_engines.disabled.push("bing".into());
        config.search_engines.custom.push(crate::search_engines::CustomSearchEngine {
            id: String::new(),
            name: "MDN".into(),
            keyword: "!MDN".into(),
            search_url: "https://developer.mozilla.org/en-US/search?q=%s".into(),
            suggest_url: None,
            color: "#336699".into(),
            initial: None,
        });
        store.save(&config).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded);
        let engines = &loaded.config.search_engines;
        assert_eq!(engines.default_engine, "google");
        assert!(engines.suggestions);
        assert!(engines.disabled.contains(&"bing".to_string()));
        assert_eq!(engines.custom.len(), 1);
        assert_eq!(engines.custom[0].id, "custom:mdn");
        assert_eq!(engines.custom[0].keyword, "mdn");
        assert!(engines.order.contains(&"custom:mdn".to_string()));
        assert_eq!(loaded.config.version, CONFIG_VERSION);
    }

    #[test]
    fn version_four_config_migrates_to_v5_preserving_settings() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            r#"{
                "version": 4,
                "hotkey": "Ctrl+Space",
                "appearance": { "theme": "dark", "panelWidth": 720, "glassIntensity": 0.4 },
                "searchEngines": { "defaultEngine": "google", "suggestions": true },
                "plugins": { "enabled": true, "disabled": ["stocks"] }
            }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Migrated { from_version: Some(4) });
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert_eq!(loaded.config.hotkey.to_string(), "Ctrl+Space");
        assert_eq!(loaded.config.appearance.theme, ThemePreference::Dark);
        assert_eq!(loaded.config.appearance.panel_width, 720);
        assert!((loaded.config.appearance.glass_intensity - 0.4).abs() < 1e-6);
        assert_eq!(loaded.config.appearance.open_at, OpenAt::ActiveDisplay);
        assert_eq!(loaded.config.search_engines.default_engine, "google");
        assert!(loaded.config.search_engines.suggestions);
        assert_eq!(loaded.config.plugins.disabled, vec!["stocks"]);
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(CONFIG_VERSION));
        assert_eq!(on_disk["appearance"]["theme"], json!("dark"));
        assert_eq!(on_disk["appearance"]["panelWidth"], json!(720));
        assert_eq!(on_disk["appearance"]["openAt"], json!("activeDisplay"));
        assert_eq!(on_disk["searchEngines"]["defaultEngine"], json!("google"));
    }

    #[test]
    fn open_at_round_trips_and_tolerates_invalid_values() {
        for (mode, raw) in [
            (OpenAt::ActiveDisplay, "activeDisplay"),
            (OpenAt::NearPointer, "nearPointer"),
            (OpenAt::LastPosition, "lastPosition"),
        ] {
            let encoded = serde_json::to_value(mode).unwrap();
            assert_eq!(encoded, json!(raw));
            let decoded: OpenAt = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, mode);
        }
        assert_eq!(OpenAt::parse("Center of active display"), OpenAt::ActiveDisplay);
        assert_eq!(OpenAt::parse("Near pointer"), OpenAt::NearPointer);
        assert_eq!(OpenAt::parse("Last position"), OpenAt::LastPosition);
        assert_eq!(OpenAt::parse("some-future-mode"), OpenAt::ActiveDisplay);
        assert_eq!(serde_json::from_value::<OpenAt>(json!("nonsense")).unwrap(), OpenAt::ActiveDisplay);
        assert_eq!(serde_json::from_value::<OpenAt>(json!(7)).unwrap(), OpenAt::ActiveDisplay);
        assert_eq!(serde_json::from_value::<OpenAt>(json!(null)).unwrap(), OpenAt::ActiveDisplay);

        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        fs::write(
            dir.config_path(),
            format!(
                r#"{{"version": {}, "appearance": {{"openAt": "bogusMode", "panelWidth": 680}}}}"#,
                CONFIG_VERSION
            ),
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded, "invalid openAt must not corrupt/recover the config");
        assert_eq!(loaded.config.appearance.open_at, OpenAt::ActiveDisplay);
    }

    #[test]
    fn saved_open_at_survives_reload() {
        let dir = TestDir::new();
        let store = ConfigStore::new(dir.config_path());
        let mut config = AppConfig::default();
        config.appearance.open_at = OpenAt::NearPointer;
        store.save(&config).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.source, LoadSource::Loaded);
        assert_eq!(loaded.config.appearance.open_at, OpenAt::NearPointer);
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(dir.config_path()).unwrap()).unwrap();
        assert_eq!(on_disk["version"], json!(5));
        assert_eq!(on_disk["appearance"]["openAt"], json!("nearPointer"));

        let mut config = AppConfig::default();
        config.appearance.open_at = OpenAt::LastPosition;
        store.save(&config).unwrap();
        assert_eq!(store.load().config.appearance.open_at, OpenAt::LastPosition);
    }
}
