//! Sift for Windows — Tauri application shell.
//!
//! Responsibilities (foundation thread): tray + single instance, global hotkey with fallback,
//! frameless overlay summon/dismiss/positioning, settings window, typed config persistence,
//! IPC commands and backdrop snapshot for the glass material. Search providers and indexing live in
//! `crates/sift-providers` and `crates/sift-core`.

mod commands;
mod logging;
mod overlay;
mod placement;
mod state;
mod tray;

use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sift_core::config::LoadSource;
use sift_core::paths;
use sift_core::{
    ConfigStore, FileIndexProvider, IndexService, IndexStore, SearchEngine, CONFIG_VERSION,
};
use sift_platform::{startup, windowing};
use sift_plugins::PluginManager;
use state::{AppState, HotkeyStatus};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

fn legacy_identifier() -> String {
    sift_core::legacy_names::identifier()
}
const IDENTIFIER: &str = "com.idanzoh.sift";

fn migrate_webview_data_dir() -> Option<paths::MigrationReport> {
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    let base = std::path::PathBuf::from(local);
    paths::migrate_dir_into(&base.join(legacy_identifier()), &base.join(IDENTIFIER))
}

fn log_migration(label: &str, report: Option<&paths::MigrationReport>) {
    let Some(report) = report else { return };
    if report.migrated_any() || !report.errors.is_empty() {
        if report.errors.is_empty() {
            log::info!("{label}: {}", report.summary());
        } else {
            log::warn!("{label}: {}", report.summary());
        }
    } else {
        log::debug!(
            "{label}: pre-rename folder {} has nothing new to migrate ({} entries already present)",
            report.from.display(),
            report.present.len()
        );
    }
}

pub fn run() {
    let data_migration = paths::migrate_legacy_data_dir();
    let webview_migration = migrate_webview_data_dir();
    let _ = std::fs::create_dir_all(paths::data_dir());
    logging::init(&paths::logs_dir());
    log::info!(
        "Sift shell starting (version {}, data dir {})",
        env!("CARGO_PKG_VERSION"),
        paths::data_dir().display()
    );
    log_migration("data migration", data_migration.as_ref());
    log_migration("webview data migration", webview_migration.as_ref());
    if std::env::args().any(|arg| arg == "--autostart") {
        log::info!("launched with --autostart (starts hidden in the tray)");
    }

    let store = ConfigStore::new(sift_core::paths::config_path());
    let load = store.load();
    let mut warnings: Vec<String> = Vec::new();
    match &load.source {
        LoadSource::Loaded => log::info!("loaded config from {}", store.path().display()),
        LoadSource::CreatedDefault => log::info!("created default config at {}", store.path().display()),
        LoadSource::Migrated { from_version } => {
            let message = format!(
                "migrated config from version {:?} to {CONFIG_VERSION}",
                from_version
            );
            log::info!("{message}");
        }
        LoadSource::Recovered { backup_path, reason } => {
            let backup = backup_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none".into());
            let message = format!("config was invalid ({reason}); defaults restored (backup: {backup})");
            log::error!("{message}");
            warnings.push(message);
        }
        LoadSource::DefaultAfterError { reason } => {
            let message = format!("config could not be loaded ({reason}); using in-memory defaults");
            log::error!("{message}");
            warnings.push(message);
        }
    }

    // Keep the Run registry entry pointed at this executable when the user enabled startup.
    let current_exe = std::env::current_exe();
    match startup::migrate_legacy_value(current_exe.as_ref().ok().map(|p| p.as_path())) {
        Ok(Some(_)) => log::info!("start-with-Windows value migrated to Sift"),
        Ok(None) => {}
        Err(err) => {
            let message = format!("could not migrate legacy start-with-Windows value: {err}");
            log::warn!("{message}");
            warnings.push(message);
        }
    }
    if load.config.startup.start_with_windows {
        match &current_exe {
            Ok(exe) => {
                if let Err(err) = startup::set_enabled(exe, "--autostart", true) {
                    let message = format!("could not refresh start-with-Windows entry: {err}");
                    log::warn!("{message}");
                    warnings.push(message);
                }
            }
            Err(err) => log::warn!("could not resolve current executable: {err}"),
        }
    }

    let data_dir = sift_core::paths::data_dir();
    let index_dir = sift_core::paths::index_dir();
    let _ = std::fs::create_dir_all(&index_dir);
    let db_path = index_dir.join("index.db");
    let index_store = match IndexStore::open(&db_path) {
        Ok(store) => Arc::new(store),
        Err(err) => {
            let message = format!("could not open the search index at {}: {err}", db_path.display());
            log::error!("{message} — falling back to an in-memory index");
            warnings.push(message);
            Arc::new(
                IndexStore::open(Path::new(":memory:"))
                    .expect("opening the in-memory search index failed"),
            )
        }
    };
    let index_service = IndexService::new(
        index_store.clone(),
        load.config.indexing.clone(),
        Some(data_dir.clone()),
    );

    let plugins_config = load.config.plugins.clone();

    // Discover plugins before building the provider set so plugin-contributed search engines
    // resolve in the web provider's engine catalog from the first query.
    let plugin_manager = PluginManager::new(&data_dir);
    plugin_manager.apply_config(&plugins_config);
    let plugin_engines = plugin_manager.engine_handle();

    let mut engine = SearchEngine::new();
    engine.register(Box::new(FileIndexProvider::new(index_store)));
    sift_providers::register_builtin_with_plugin_engines(&mut engine, plugin_engines);
    plugin_manager.register_into(&mut engine);
    log::info!(
        "registered providers: {:?} (plugin search engines: {:?})",
        engine.provider_ids(),
        plugin_manager
            .engine_specs()
            .iter()
            .map(|e| format!("{}:{}", e.keyword, e.label))
            .collect::<Vec<_>>()
    );

    let configured_hotkey = load.config.hotkey.to_string();
    let index_enabled = load.config.indexing.enabled;
    let state = AppState {
        config_store: store,
        config: Arc::new(Mutex::new(load.config)),
        engine: Arc::new(Mutex::new(engine)),
        index: index_service.clone(),
        latest_request_id: Arc::new(AtomicU64::new(0)),
        plugins: plugin_manager.clone(),
        icons: Arc::new(sift_platform::icons::IconResolver::new()),
        hotkey: Mutex::new(None),
        hotkey_status: Mutex::new(HotkeyStatus {
            configured: configured_hotkey,
            active: None,
            attempts: Vec::new(),
        }),
        previous_foreground: Mutex::new(None),
        overlay_hwnd: AtomicIsize::new(0),
        overlay_panel_height: Mutex::new(overlay::DEFAULT_PANEL_HEIGHT),
        overlay_scale: Mutex::new(1.0),
        last_backdrop: Mutex::new(None),
        warnings: Mutex::new(warnings),
        started_at: Instant::now(),
    };

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            log::info!(
                "second instance launch detected (argv: {argv:?}, cwd: {cwd}); summoning existing overlay"
            );
            overlay::toggle(app);
        }))
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::search,
            commands::search_page,
            commands::perform_action,
            commands::get_index_status,
            commands::start_indexing,
            commands::stop_indexing,
            commands::pause_indexing,
            commands::rescan_index,
            commands::rebuild_index,
            commands::get_recent_items,
            commands::set_indexing_config,
            commands::record_item_usage,
            commands::record_search_history,
            commands::get_search_history,
            commands::clear_search_history,
            commands::get_preview,
            commands::get_config,
            commands::get_runtime_status,
            commands::get_current_user,
            commands::set_hotkey,
            commands::set_start_with_windows,
            commands::set_open_at,
            commands::list_plugins,
            commands::set_plugin_enabled,
            commands::reload_plugins,
            commands::open_plugins_folder,
            commands::list_search_engines,
            commands::set_search_engines,
            commands::open_url,
            commands::get_file_icons,
            commands::get_app_icons,
            commands::dismiss_overlay,
            commands::set_overlay_panel_height,
            commands::open_settings,
            commands::quit_app,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            tray::create(&handle)?;
            overlay::prepare(&handle);
            if let Some(settings) = handle.get_webview_window(overlay::SETTINGS_LABEL) {
                let _ = settings.set_title("Settings");
            }
            let identifier = handle.config().identifier.clone();
            if windowing::hide_window_by_class_and_title(
                &format!("{identifier}-sic"),
                &format!("{identifier}-siw"),
            ) {
                log::debug!("hid single-instance helper window (identifier-titled)");
            }
            overlay::register_hotkey_from_config(&handle);
            let emit_handle = handle.clone();
            index_service.set_status_listener(Arc::new(move |status| {
                let _ = emit_handle.emit(commands::EVENT_INDEX_STATUS, status);
            }));
            if index_enabled {
                if let Err(err) = index_service.start() {
                    log::error!("could not start the background indexer: {err}");
                }
            } else {
                log::info!("background indexing is disabled in settings");
            }
            // Prewarm enabled plugins on a blocking thread so the first query is warm and
            // Settings shows an accurate Running/Failed status without delaying startup.
            let prewarm_manager = plugin_manager.clone();
            tauri::async_runtime::spawn_blocking(move || prewarm_manager.prewarm());
            log::info!("Sift shell ready");
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::Focused(true) if window.label() == overlay::OVERLAY_LABEL => {
                overlay::reassert_overlay_styles(window.app_handle());
            }
            WindowEvent::Focused(false) if window.label() == overlay::OVERLAY_LABEL => {
                overlay::on_overlay_blur(window.app_handle());
            }
            WindowEvent::CloseRequested { api, .. } if window.label() == overlay::SETTINGS_LABEL => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("failed to build the Sift application");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            let state = handle.state::<AppState>();
            state.index.stop();
            state.plugins.shutdown_all();
            let _ = state::lock(&state.hotkey).take();
            overlay::shutdown(handle);
            log::info!("Sift shell exited");
        }
    });
}
