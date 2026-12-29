//! Tauri IPC commands. The TypeScript frontend calls these via `invoke` (see `src/lib/ipc.ts`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use std::process::{Command, Stdio};

use sift_core::model::{ActionKind, ActionOutcome, PreviewData, ResultItem, SearchResponse};
use sift_core::search_engines::{
    PluginEngineSpec, SearchEngineCatalog, SearchEnginesConfig,
};
use sift_core::provider::IndexStatus;
use sift_core::{AppConfig, FileIndexProvider, HotkeyBinding, IndexingConfig, OpenAt, SearchEngine, SearchOptions};
use sift_platform::icons::{AppIconRequest, FileIconRequest};
use sift_platform::startup;
use sift_plugins::{PluginInfo, PluginManager};
use tauri::{AppHandle, Manager, State};

use crate::overlay;
use crate::state::{lock, AppState, RuntimeStatus};

/// Event emitted whenever the indexer state/counts change. Payload: `IndexStatus` (camelCase).
pub const EVENT_INDEX_STATUS: &str = "sift://index-status";

fn run_search_blocking(
    engine: &Arc<Mutex<SearchEngine>>,
    latest: &Arc<std::sync::atomic::AtomicU64>,
    config: &AppConfig,
    query: String,
    request_id: u64,
    options: SearchOptions,
) -> SearchResponse {
    latest.store(request_id, Ordering::SeqCst);
    let latest = latest.clone();
    let cancel = move || latest.load(Ordering::SeqCst) != request_id;
    let engine = lock(engine);
    engine.search_with_options(request_id, &query, config, &options, Some(&cancel))
}

fn cancelled_search_response(request_id: u64) -> SearchResponse {
    SearchResponse {
        request_id,
        query: String::new(),
        items: Vec::new(),
        elapsed_ms: 0.0,
        is_partial: false,
        total_candidates: 0,
        facets: Vec::new(),
        sections: Vec::new(),
        top_hit_id: None,
        cancelled: true,
        warnings: Vec::new(),
    }
}

/// Run a search through the registered providers on a blocking thread so a slow plugin can never
/// stall the UI event loop. The frontend `invoke` contract is unchanged.
#[tauri::command]
pub async fn search(state: State<'_, AppState>, query: String, request_id: u64) -> Result<SearchResponse, String> {
    let engine = state.engine.clone();
    let latest = state.latest_request_id.clone();
    let config = lock(&state.config).clone();
    let response = tauri::async_runtime::spawn_blocking(move || {
        run_search_blocking(
            &engine,
            &latest,
            &config,
            query,
            request_id,
            SearchOptions::default(),
        )
    })
    .await
    .unwrap_or_else(|err| {
        log::error!("search task panicked: {err}");
        cancelled_search_response(request_id)
    });
    Ok(response)
}

/// Extended search with paging/facet options (`limit`, `offset`, `category`). A newer
/// `request_id` cancels an older in-flight request (response `cancelled: true`, no items).
#[tauri::command]
pub async fn search_page(
    state: State<'_, AppState>,
    query: String,
    request_id: u64,
    options: Option<SearchOptions>,
) -> Result<SearchResponse, String> {
    let engine = state.engine.clone();
    let latest = state.latest_request_id.clone();
    let config = lock(&state.config).clone();
    let options = options.unwrap_or_default();
    let response = tauri::async_runtime::spawn_blocking(move || {
        run_search_blocking(&engine, &latest, &config, query, request_id, options)
    })
    .await
    .unwrap_or_else(|err| {
        log::error!("search_page task panicked: {err}");
        cancelled_search_response(request_id)
    });
    Ok(response)
}

fn record_usage(index: &sift_core::IndexService, source_id: &str, action: &str, weight: f64) {
    if let Err(err) = index.store().record_usage(
        source_id,
        Some(action),
        weight,
        sift_core::store::now_ms(),
    ) {
        log::warn!("could not record usage for '{source_id}': {err}");
    }
}

#[cfg(windows)]
fn shell_open(path: &str, select: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("explorer.exe");
    if select {
        cmd.raw_arg(format!("/select,\"{}\"", path.replace('"', "")));
    } else {
        cmd.arg(path);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn shell_open(_path: &str, _select: bool) -> Result<(), String> {
    Err("file actions are only supported on Windows".into())
}

#[cfg(windows)]
fn copy_to_clipboard(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    {
        let stdin = child.stdin.as_mut().ok_or_else(|| "clip.exe stdin unavailable".to_string())?;
        stdin.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("clip.exe exited with an error".into())
    }
}

#[cfg(not(windows))]
fn copy_to_clipboard(_text: &str) -> Result<(), String> {
    Err("clipboard copy is only supported on Windows".into())
}

fn perform_file_action(index: &sift_core::IndexService, source_id: &str, action_id: &str) -> ActionOutcome {
    let meta = match index.store().source_meta(source_id) {
        Ok(Some(meta)) => meta,
        Ok(None) => return ActionOutcome::failed("That file is no longer in the index"),
        Err(err) => return ActionOutcome::failed(format!("Index lookup failed: {err}")),
    };
    let (path, _kind, _size, _modified) = meta;
    match action_id {
        "file.open" => {
            if !Path::new(&path).exists() {
                return ActionOutcome::failed("The file no longer exists at that location");
            }
            match shell_open(&path, false) {
                Ok(()) => {
                    record_usage(index, source_id, "open", 1.0);
                    ActionOutcome::executed("Opened", true)
                }
                Err(err) => ActionOutcome::failed(format!("Could not open the file: {err}")),
            }
        }
        "file.reveal" => {
            if !Path::new(&path).exists() {
                return ActionOutcome::failed("The file no longer exists at that location");
            }
            match shell_open(&path, true) {
                Ok(()) => {
                    record_usage(index, source_id, "reveal", 0.6);
                    ActionOutcome::executed("Revealed in File Explorer", true)
                }
                Err(err) => ActionOutcome::failed(format!("Could not reveal the file: {err}")),
            }
        }
        "file.copy-path" => match copy_to_clipboard(&path) {
            Ok(()) => {
                record_usage(index, source_id, "copy", 0.5);
                ActionOutcome::executed("Copied path to clipboard", false)
            }
            Err(err) => ActionOutcome::failed(format!("Could not copy the path: {err}")),
        },
        other => ActionOutcome::failed(format!("Unknown file action '{other}'")),
    }
}

/// Execute the selected result action. Plugin-owned items route to the owning plugin (Custom
/// actions via the `action` RPC, native kinds via the host); built-in actions use the existing
/// dispatch. Runs on a blocking thread so a slow plugin action can't stall the UI.
#[tauri::command]
pub async fn perform_action(
    app: AppHandle,
    state: State<'_, AppState>,
    item_id: String,
    action_id: String,
    input: Option<serde_json::Value>,
) -> Result<ActionOutcome, String> {
    let plugins = state.plugins.clone();
    let index = state.index.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        perform_action_blocking(&app, &plugins, &index, &item_id, &action_id, input)
    })
    .await
    .unwrap_or_else(|err| {
        log::error!("perform_action task panicked: {err}");
        ActionOutcome::failed("Action failed")
    });
    Ok(outcome)
}

fn perform_action_blocking(
    app: &AppHandle,
    plugins: &PluginManager,
    index: &sift_core::IndexService,
    item_id: &str,
    action_id: &str,
    input: Option<serde_json::Value>,
) -> ActionOutcome {
    // Plugin-owned items route through the plugin host first.
    if plugins.is_plugin_item(item_id) {
        return plugin_action(plugins, item_id, action_id, input);
    }
    if let Some(outcome) = sift_providers::actions::dispatch_opt(item_id, action_id) {
        return outcome;
    }
    if let Some(source_id) = item_id.strip_prefix("file:") {
        return perform_file_action(index, source_id, action_id);
    }
    match action_id {
        sift_providers::placeholder::ACTION_OPEN_SETTINGS => {
            overlay::open_settings(app);
            ActionOutcome::executed("Opened Settings", true)
        }
        sift_providers::placeholder::ACTION_WEB_SEARCH => ActionOutcome::stub(
            "Web search opens once the providers milestone lands — nothing was launched.",
        ),
        other => {
            log::warn!("unknown action '{other}' requested for item '{item_id}'");
            ActionOutcome::failed(format!("Unknown action '{other}'"))
        }
    }
}

/// Route one action on a plugin-owned item.
fn plugin_action(
    plugins: &PluginManager,
    item_id: &str,
    action_id: &str,
    input: Option<serde_json::Value>,
) -> ActionOutcome {
    let Some(item) = plugins.find_item(item_id) else {
        return ActionOutcome::failed("Plugin result is no longer available — run the search again");
    };
    let Some(action) = item.actions.iter().find(|a| a.id == action_id) else {
        return ActionOutcome::failed(format!("Unknown plugin action '{action_id}'"));
    };
    match &action.kind {
        ActionKind::Custom { .. } => {
            let Some(plugin_id) = plugins.owner_of(item_id) else {
                return ActionOutcome::failed("Plugin owner not found");
            };
            match plugins.action(&plugin_id, item_id, action_id, &item, input) {
                Ok(outcome) => outcome,
                Err(err) => ActionOutcome::failed(format!("Plugin action failed: {err}")),
            }
        }
        native => execute_plugin_native_action(native, &item),
    }
}

/// Execute a native [`ActionKind`] emitted by a plugin. `open`/`openWith`/`revealInExplorer`
/// require the item to be file-backed (a `path` metadata entry); `runCommand` is refused for
/// plugin items in v1 (see `docs/plugin-development.md`).
fn execute_plugin_native_action(kind: &ActionKind, item: &ResultItem) -> ActionOutcome {
    let file_path = item.metadata.get("path").filter(|p| !p.is_empty());
    match kind {
        ActionKind::OpenUrl { url } => match shell_open(url, false) {
            Ok(()) => ActionOutcome::executed("Opened link", true),
            Err(err) => ActionOutcome::failed(format!("Could not open the link: {err}")),
        },
        ActionKind::CopyText { text } => match copy_to_clipboard(text) {
            Ok(()) => ActionOutcome::executed("Copied to clipboard", false),
            Err(err) => ActionOutcome::failed(err),
        },
        ActionKind::Open => match file_path {
            Some(path) => match shell_open(path, false) {
                Ok(()) => ActionOutcome::executed("Opened", true),
                Err(err) => ActionOutcome::failed(format!("Could not open the file: {err}")),
            },
            None => ActionOutcome::failed("This plugin action requires a file-backed result"),
        },
        ActionKind::RevealInExplorer => match file_path {
            Some(path) => match shell_open(path, true) {
                Ok(()) => ActionOutcome::executed("Revealed in File Explorer", true),
                Err(err) => ActionOutcome::failed(format!("Could not reveal the file: {err}")),
            },
            None => ActionOutcome::failed("This plugin action requires a file-backed result"),
        },
        ActionKind::OpenWith { application } => match file_path {
            Some(path) => {
                let result = Command::new(application).arg(path).spawn();
                match result {
                    Ok(_) => ActionOutcome::executed("Opened", true),
                    Err(err) => ActionOutcome::failed(format!("Could not open with {application}: {err}")),
                }
            }
            None => ActionOutcome::failed("This plugin action requires a file-backed result"),
        },
        ActionKind::RunCommand { .. } => {
            ActionOutcome::failed("Run-command actions are not allowed for plugins in v1")
        }
        ActionKind::Custom { .. } => ActionOutcome::failed("Custom action routed without a handler"),
    }
}

/// Preview data for a result (Sift preview pane / Quick Look). Plugin items use their inline
/// preview; `deferred`/`none` previews are resolved through the plugin's `preview` RPC.
#[tauri::command]
pub async fn get_preview(state: State<'_, AppState>, item_id: String) -> Result<PreviewData, String> {
    let plugins = state.plugins.clone();
    let index = state.index.clone();
    let preview = tauri::async_runtime::spawn_blocking(move || get_preview_blocking(&plugins, &index, &item_id))
        .await
        .unwrap_or_else(|err| {
            log::error!("get_preview task panicked: {err}");
            PreviewData::Error {
                message: "Preview failed".into(),
            }
        });
    Ok(preview)
}

fn get_preview_blocking(
    plugins: &PluginManager,
    index: &sift_core::IndexService,
    item_id: &str,
) -> PreviewData {
    if let Some(item) = plugins.find_item(item_id) {
        let preview = match item.preview.clone() {
            PreviewData::None | PreviewData::Deferred { .. } => {
                let Some(plugin_id) = plugins.owner_of(item_id) else {
                    return item.preview.clone();
                };
                plugins
                    .preview(&plugin_id, item_id, &item)
                    .unwrap_or_else(|err| PreviewData::Error {
                        message: format!("Preview failed: {err}"),
                    })
            }
            other => other,
        };
        return preview;
    }
    if let Some(source_id) = item_id.strip_prefix("file:") {
        return match index.store().source_meta(source_id) {
            Ok(Some((path, kind, size_bytes, modified_ms))) => PreviewData::File {
                path,
                kind,
                size_bytes,
                modified_unix: modified_ms.map(|ms| (ms / 1000).max(0) as u64),
            },
            _ => PreviewData::None,
        };
    }
    match item_id {
        "placeholder.open-settings" => PreviewData::Text {
            title: "Open Sift Settings".into(),
            body: "Opens the Sift Settings window. This preview comes from the placeholder provider in the foundation scaffold.".into(),
            language: None,
        },
        "placeholder.web-search" => PreviewData::Text {
            title: "Web search".into(),
            body: "Placeholder result. Real web search, previews and Quick Look arrive with the providers and preview milestones.".into(),
            language: None,
        },
        _ => PreviewData::None,
    }
}

/// Signed-in Windows user for the Settings account row (display name + account name, no email).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentUser {
    pub display_name: Option<String>,
    pub user_name: Option<String>,
    pub domain: Option<String>,
}

#[tauri::command]
pub fn get_current_user() -> CurrentUser {
    let user = sift_platform::system::current_user();
    CurrentUser {
        display_name: user.display_name,
        user_name: user.user_name,
        domain: user.domain,
    }
}

// ---------------------------------------------------------------------------------------------
// Provider plugins IPC (Settings → Plugins tab)
// ---------------------------------------------------------------------------------------------

/// Discovered plugins plus their live status (and invalid manifests with an error).
#[tauri::command]
pub fn list_plugins(state: State<'_, AppState>) -> Vec<PluginInfo> {
    state.plugins.list()
}

/// Enable or disable one plugin: persists the setting, starts/stops the process, and updates the
/// engine's provider set. Returns the refreshed plugin list.
#[tauri::command]
pub async fn set_plugin_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<Vec<PluginInfo>, String> {
    let plugins = state.plugins.clone();
    let engine = state.engine.clone();
    let config = state.config.clone();
    let config_store = state.config_store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut cfg = lock(&config).clone();
        if enabled {
            cfg.plugins.disabled.retain(|d| d != &id);
        } else if !cfg.plugins.disabled.contains(&id) {
            cfg.plugins.disabled.push(id.clone());
        }
        cfg.sanitize();
        config_store
            .save(&cfg)
            .map_err(|e| format!("Could not save settings: {e}"))?;
        *lock(&config) = cfg;
        {
            let mut engine = lock(&engine);
            plugins
                .set_enabled(&id, enabled, &mut engine)
                .map_err(|e| e.to_string())?;
        }
        Ok(plugins.list())
    })
    .await
    .unwrap_or_else(|err| Err(format!("set_plugin_enabled task panicked: {err}")))
}

/// Re-discover plugins (installs/removals/manifest edits) and rebuild the plugin provider set.
#[tauri::command]
pub async fn reload_plugins(state: State<'_, AppState>) -> Result<Vec<PluginInfo>, String> {
    let plugins = state.plugins.clone();
    let engine = state.engine.clone();
    let config = state.config.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let cfg = lock(&config).clone();
        let mut engine = lock(&engine);
        plugins.reload(&cfg.plugins, &mut engine);
        Ok(plugins.list())
    })
    .await
    .unwrap_or_else(|err| Err(format!("reload_plugins task panicked: {err}")))
}

/// Create (if missing) and open the plugins install folder in Explorer. Returns its path.
#[tauri::command]
pub fn open_plugins_folder(state: State<'_, AppState>) -> Result<String, String> {
    let dir = state.plugins.plugins_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create plugins folder: {e}"))?;
    shell_open(&dir.display().to_string(), false)
        .map_err(|e| format!("Could not open plugins folder: {e}"))?;
    Ok(dir.display().to_string())
}

// ---------------------------------------------------------------------------------------------
// Search engine providers IPC (Settings -> Search engines tab)
// ---------------------------------------------------------------------------------------------

/// Ordered search engine catalog (built-ins + custom + plugin engines) with effective toggles.
#[tauri::command]
pub fn list_search_engines(state: State<'_, AppState>) -> SearchEngineCatalog {
    let config = lock(&state.config).search_engines.clone();
    let plugins = state.plugins.engine_specs();
    config.catalog(&plugins)
}

/// Validate and persist the search engine configuration (default engine, suggestions/Wikipedia
/// toggles, enable/disable list, order, custom engines), broadcast config and return the refreshed
/// catalog. The web provider reads `AppConfig` on every query, so changes apply immediately.
#[tauri::command]
pub fn set_search_engines(
    app: AppHandle,
    state: State<'_, AppState>,
    config: SearchEnginesConfig,
) -> Result<SearchEngineCatalog, String> {
    let plugins = state.plugins.engine_specs();
    let mut cfg = lock(&state.config).clone();
    let catalog = update_search_engines_config(&mut cfg, config, &plugins)?;
    state
        .config_store
        .save(&cfg)
        .map_err(|e| format!("Could not save settings: {e}"))?;
    *lock(&state.config) = cfg.clone();
    overlay::emit_config_changed(&app, &cfg);
    log::info!(
        "search engines updated: default={} enabled={}/{} custom={} suggestions={} wikipedia={}",
        catalog.default_engine,
        catalog.engines.iter().filter(|e| e.enabled).count(),
        catalog.engines.len(),
        catalog.engines.iter().filter(|e| e.source == sift_core::search_engines::SearchEngineSource::Custom).count(),
        catalog.suggestions,
        catalog.wikipedia,
    );
    Ok(catalog)
}

/// Apply a search engine configuration update to `config` (normalise, validate, resolve the
/// default engine fallback). Shared with tests; the command persists the result.
fn update_search_engines_config(
    config: &mut AppConfig,
    candidate: SearchEnginesConfig,
    plugins: &[PluginEngineSpec],
) -> Result<SearchEngineCatalog, String> {
    let mut next = candidate;
    next.normalize();
    next.validate(plugins)?;
    next.normalize_default(plugins);
    config.search_engines = next;
    config.sanitize();
    Ok(config.search_engines.catalog(plugins))
}

/// Open an http(s)/mailto URL in the user's default browser (search engine quick-switch buttons).
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("That link is not valid".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err("Only http(s) and mailto links can be opened".into());
    }
    shell_open(trimmed, false).map_err(|e| format!("Could not open the link: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Indexer IPC
// ---------------------------------------------------------------------------------------------

#[tauri::command]
pub fn get_index_status(state: State<'_, AppState>) -> IndexStatus {
    state.index.status()
}

#[tauri::command]
pub fn start_indexing(state: State<'_, AppState>) -> Result<IndexStatus, String> {
    state.index.start().map_err(|e| e.to_string())?;
    Ok(state.index.status())
}

#[tauri::command]
pub fn stop_indexing(state: State<'_, AppState>) -> IndexStatus {
    state.index.stop();
    state.index.status()
}

#[tauri::command]
pub fn pause_indexing(state: State<'_, AppState>, paused: bool) -> IndexStatus {
    state.index.pause(paused);
    state.index.status()
}

#[tauri::command]
pub fn rescan_index(state: State<'_, AppState>) -> Result<IndexStatus, String> {
    state.index.request_rescan().map_err(|e| e.to_string())?;
    Ok(state.index.status())
}

#[tauri::command]
pub fn rebuild_index(state: State<'_, AppState>) -> Result<IndexStatus, String> {
    state.index.request_rebuild().map_err(|e| e.to_string())?;
    Ok(state.index.status())
}

/// Recently modified/used indexed files for the empty-query Sift state.
#[tauri::command]
pub fn get_recent_items(state: State<'_, AppState>, limit: Option<usize>) -> Vec<ResultItem> {
    let provider = FileIndexProvider::new(state.index.store().clone());
    provider
        .recent(limit.unwrap_or(10).clamp(1, 100))
        .unwrap_or_default()
}

/// Update indexing settings, persist config, reconfigure the indexer and broadcast config.
#[tauri::command]
pub fn set_indexing_config(
    app: AppHandle,
    state: State<'_, AppState>,
    indexing: IndexingConfig,
) -> Result<IndexStatus, String> {
    let mut config = lock(&state.config).clone();
    config.indexing = indexing;
    config.sanitize();
    state
        .config_store
        .save(&config)
        .map_err(|e| format!("Could not save settings: {e}"))?;
    *lock(&state.config) = config.clone();
    state.index.set_config(config.indexing.clone());
    if config.indexing.enabled {
        if !state.index.is_running() {
            state.index.start().map_err(|e| e.to_string())?;
        }
    } else if state.index.is_running() {
        state.index.stop();
    }
    overlay::emit_config_changed(&app, &config);
    Ok(state.index.status())
}

// ---------------------------------------------------------------------------------------------
// Usage / history IPC (frecency ranking + search history suggestions)
// ---------------------------------------------------------------------------------------------

#[tauri::command]
pub fn record_item_usage(
    state: State<'_, AppState>,
    item_id: String,
    action: Option<String>,
) -> Result<(), String> {
    let source_id = item_id.strip_prefix("file:").unwrap_or(&item_id);
    let action = action.unwrap_or_else(|| "open".into());
    let weight = match action.as_str() {
        "open" => 1.0,
        "reveal" => 0.6,
        "preview" => 0.4,
        "copy" => 0.5,
        _ => 0.5,
    };
    state
        .index
        .store()
        .record_usage(source_id, Some(&action), weight, sift_core::store::now_ms())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn record_search_history(state: State<'_, AppState>, query: String) -> Result<(), String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    state
        .index
        .store()
        .add_query_history(trimmed, sift_core::store::now_ms())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_search_history(state: State<'_, AppState>, limit: Option<usize>) -> Vec<String> {
    state
        .index
        .store()
        .query_history(limit.unwrap_or(20).clamp(1, 100))
        .unwrap_or_default()
}

#[tauri::command]
pub fn clear_search_history(state: State<'_, AppState>) -> Result<(), String> {
    state
        .index
        .store()
        .clear_query_history()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> AppConfig {
    lock(&state.config).clone()
}

#[tauri::command]
pub fn get_runtime_status(app: AppHandle, state: State<'_, AppState>) -> RuntimeStatus {
    build_status(&app, &state)
}

/// Change the global hotkey. Parses the binding, re-registers, persists and broadcasts config.
#[tauri::command]
pub fn set_hotkey(
    app: AppHandle,
    state: State<'_, AppState>,
    binding: String,
) -> Result<RuntimeStatus, String> {
    let parsed: HotkeyBinding = binding
        .trim()
        .parse()
        .map_err(|err: sift_core::HotkeyParseError| format!("Invalid hotkey: {err}"))?;
    overlay::change_hotkey(&app, parsed)?;
    Ok(build_status(&app, &state))
}

/// Toggle start-with-Windows: updates the per-user `Run` registry value and persists the setting.
#[tauri::command]
pub fn set_start_with_windows(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<RuntimeStatus, String> {
    let exe_path = std::env::current_exe().map_err(|e| format!("Could not resolve executable path: {e}"))?;
    startup::set_enabled(&exe_path, "--autostart", enabled).map_err(|e| e.to_string())?;

    let mut config = lock(&state.config).clone();
    let previous = config.startup.start_with_windows;
    config.startup.start_with_windows = enabled;
    if let Err(err) = state.config_store.save(&config) {
        let _ = startup::set_enabled(&exe_path, "--autostart", previous);
        return Err(format!("Could not save settings: {err}"));
    }
    *lock(&state.config) = config.clone();
    overlay::emit_config_changed(&app, &config);
    log::info!("start with Windows set to {enabled} ({})", exe_path.display());
    Ok(build_status(&app, &state))
}

/// Batch-resolve Windows shell icons for the file/folder results currently shown.
///
/// Runs on a blocking worker so extraction never stalls search or the UI thread. The resolver
/// caches extension icons for the process lifetime and per-path icons in a bounded cache; failed
/// or missing items are omitted so the frontend keeps its drawn fallback badge.
#[tauri::command]
pub async fn get_file_icons(
    state: State<'_, AppState>,
    items: Vec<FileIconRequest>,
    size: u32,
) -> Result<HashMap<String, String>, String> {
    let resolver = state.icons.clone();
    let items: Vec<FileIconRequest> = items.into_iter().take(200).collect();
    tauri::async_runtime::spawn_blocking(move || resolver.resolve_batch(&items, size))
        .await
        .map_err(|err| format!("file icon task failed: {err}"))
}

/// Batch-resolve Windows shell icons for the application results currently shown
/// (`IconRef::App { path }`: `.lnk` shortcuts, `.exe`/icon containers, packaged AUMIDs).
///
/// Runs on a blocking worker so shortcut/shell extraction never stalls search or the UI thread.
/// The resolver caches resolved app icons (and misses) in a bounded cache; unresolvable items
/// are omitted so the frontend keeps its drawn application tile.
#[tauri::command]
pub async fn get_app_icons(
    state: State<'_, AppState>,
    items: Vec<AppIconRequest>,
    size: u32,
) -> Result<HashMap<String, String>, String> {
    let resolver = state.icons.clone();
    let items: Vec<AppIconRequest> = items.into_iter().take(200).collect();
    tauri::async_runtime::spawn_blocking(move || resolver.resolve_app_batch(&items, size))
        .await
        .map_err(|err| format!("app icon task failed: {err}"))
}

/// Change where Sift opens (`activeDisplay` | `nearPointer` | `lastPosition`): persists the
/// setting into config.json, broadcasts `config://changed` and returns the updated config.
#[tauri::command]
pub fn set_open_at(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: OpenAt,
) -> Result<AppConfig, String> {
    let mut config = lock(&state.config).clone();
    config.appearance.open_at = mode;
    config.sanitize();
    state
        .config_store
        .save(&config)
        .map_err(|e| format!("Could not save settings: {e}"))?;
    *lock(&state.config) = config.clone();
    overlay::emit_config_changed(&app, &config);
    log::info!("open-at setting set to {}", mode.as_str());
    Ok(config)
}

#[tauri::command]
pub fn dismiss_overlay(app: AppHandle) {
    overlay::dismiss(&app);
}

/// Resize the glass window to the panel height reported by the frontend (logical CSS pixels).
#[tauri::command]
pub fn set_overlay_panel_height(app: AppHandle, height: f32) {
    overlay::set_overlay_panel_height(&app, height);
}

#[tauri::command]
pub fn open_settings(app: AppHandle) {
    overlay::open_settings(&app);
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    log::info!("quit requested from frontend");
    app.exit(0);
}

pub fn build_status(app: &AppHandle, state: &AppState) -> RuntimeStatus {
    let config = lock(&state.config).clone();
    let hotkey_status = lock(&state.hotkey_status).clone();
    let startup_registered = startup::is_enabled().unwrap_or(false);
    let overlay_visible = app
        .get_webview_window(overlay::OVERLAY_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    let providers = lock(&state.engine)
        .provider_ids()
        .into_iter()
        .map(str::to_string)
        .collect();
    RuntimeStatus {
        version: env!("CARGO_PKG_VERSION").to_string(),
        configured_hotkey: hotkey_status.configured,
        active_hotkey: hotkey_status.active,
        hotkey_attempts: hotkey_status.attempts,
        start_with_windows: config.startup.start_with_windows,
        start_with_windows_registered: startup_registered,
        data_dir: sift_core::paths::data_dir().display().to_string(),
        config_path: state.config_store.path().display().to_string(),
        log_path: crate::logging::log_file_path().map(|p| p.display().to_string()),
        overlay_visible,
        providers,
        last_backdrop: lock(&state.last_backdrop).clone(),
        warnings: lock(&state.warnings).clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::model::{ActionStatus, IconRef, ResultCategory};

    fn item() -> ResultItem {
        ResultItem::new(
            "echo:test",
            "Echo",
            ResultCategory::Other,
            IconRef::Symbol {
                name: "sparkle".into(),
            },
            1.0,
            "echo",
        )
    }

    #[test]
    fn search_engine_updates_validate_persist_shape_and_fall_back_default() {
        use sift_core::search_engines::{CustomSearchEngine, PluginEngineSpec, SearchEngineSource};

        let plugins = vec![PluginEngineSpec {
            plugin_id: "docs".into(),
            label: "Docs".into(),
            keyword: "docs".into(),
            url_template: "https://docs.example.com/?q={query}".into(),
            suggestion_url: None,
            color: "#336699".into(),
            description: "Docs search".into(),
        }];
        let mut config = AppConfig::default();
        let mut candidate = config.search_engines.clone();
        candidate.default_engine = "google".into();
        candidate.suggestions = true;
        candidate.disabled.push("bing".into());
        candidate.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "MDN".into(),
            keyword: "MDN".into(),
            search_url: "https://developer.mozilla.org/en-US/search?q=%s".into(),
            suggest_url: None,
            color: "#1b1b1b".into(),
            initial: Some("m".into()),
        });
        let catalog = update_search_engines_config(&mut config, candidate, &plugins).unwrap();
        assert_eq!(catalog.default_engine, "google");
        assert!(catalog.suggestions);
        assert_eq!(catalog.config.custom[0].id, "custom:mdn");
        assert_eq!(catalog.config.custom[0].keyword, "mdn");
        assert!(catalog.engines.iter().any(|e| e.id == "custom:mdn"
            && e.source == SearchEngineSource::Custom
            && e.keyword == "mdn"));
        assert!(catalog.engines.iter().any(|e| e.id == "plugin:docs"
            && e.source == SearchEngineSource::Plugin
            && e.read_only));
        assert!(config.search_engines.disabled.contains(&"bing".to_string()));

        // Duplicate/colliding keywords are rejected without touching the current config.
        let before = config.clone();
        let mut bad = config.search_engines.clone();
        bad.custom.push(CustomSearchEngine {
            id: String::new(),
            name: "Clash".into(),
            keyword: "g".into(),
            search_url: "https://example.com/?q={query}".into(),
            suggest_url: None,
            color: "#222222".into(),
            initial: None,
        });
        let err = update_search_engines_config(&mut config, bad, &plugins).unwrap_err();
        assert!(err.contains("already used by Google"), "{err}");
        assert_eq!(config, before);

        // Keyword colliding with a plugin engine is rejected too.
        let mut plugin_clash = config.search_engines.clone();
        plugin_clash.custom[0].keyword = "docs".into();
        let err = update_search_engines_config(&mut config, plugin_clash, &plugins).unwrap_err();
        assert!(err.contains("Docs plugin"), "{err}");

        // Disabling the configured default engine falls back to the first enabled engine.
        let mut disable_default = config.search_engines.clone();
        disable_default.disabled.push("google".into());
        let catalog = update_search_engines_config(&mut config, disable_default, &plugins).unwrap();
        assert_eq!(catalog.default_engine, "duckduckgo");
        assert_eq!(config.search_engines.default_engine, "duckduckgo");

        // A stale default engine (plugin removed / unknown id) resolves to an enabled engine.
        let mut stale = config.search_engines.clone();
        stale.default_engine = "plugin:gone".into();
        let catalog = update_search_engines_config(&mut config, stale, &plugins).unwrap();
        assert_eq!(catalog.default_engine, "duckduckgo");
    }

    #[test]
    fn non_file_backed_and_forbidden_plugin_actions_are_rejected() {
        let item = item();

        // `runCommand` is refused for plugin items in v1.
        let run = execute_plugin_native_action(
            &ActionKind::RunCommand {
                program: "cmd.exe".into(),
                args: vec![],
            },
            &item,
        );
        assert_eq!(run.status, ActionStatus::Failed);

        // `open`/`reveal`/`openWith` need a file-backed result.
        let open = execute_plugin_native_action(&ActionKind::Open, &item);
        assert_eq!(open.status, ActionStatus::Failed);
        let reveal = execute_plugin_native_action(&ActionKind::RevealInExplorer, &item);
        assert_eq!(reveal.status, ActionStatus::Failed);

        // A custom kind reaching the native dispatcher is a bug, reported as failure.
        let custom = execute_plugin_native_action(
            &ActionKind::Custom {
                handler: "x".into(),
            },
            &item,
        );
        assert_eq!(custom.status, ActionStatus::Failed);
    }
}
