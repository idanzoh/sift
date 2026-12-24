//! Shared application state managed by Tauri (`app.state::<AppState>()`).

use std::sync::atomic::{AtomicIsize, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde::Serialize;
use sift_core::{AppConfig, ConfigStore, IndexService, SearchEngine};
use sift_platform::hotkey::HotkeyRegistration;
use sift_platform::icons::IconResolver;
use sift_plugins::PluginManager;

/// Lock a mutex, recovering the value if another thread panicked while holding it. A poisoned
/// config/search lock must not take the shell down.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyAttempt {
    pub binding: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub configured: String,
    pub active: Option<String>,
    pub attempts: Vec<HotkeyAttempt>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackdropInfo {
    pub width: u32,
    pub height: u32,
    pub capture_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub version: String,
    pub configured_hotkey: String,
    pub active_hotkey: Option<String>,
    pub hotkey_attempts: Vec<HotkeyAttempt>,
    pub start_with_windows: bool,
    pub start_with_windows_registered: bool,
    pub data_dir: String,
    pub config_path: String,
    pub log_path: Option<String>,
    pub overlay_visible: bool,
    pub providers: Vec<String>,
    pub last_backdrop: Option<BackdropInfo>,
    pub warnings: Vec<String>,
}

pub struct AppState {
    pub config_store: ConfigStore,
    pub config: Arc<Mutex<AppConfig>>,
    pub engine: Arc<Mutex<SearchEngine>>,
    /// Filesystem indexer + SQLite FTS5 store shared by the `files` provider and IPC commands.
    pub index: Arc<IndexService>,
    /// Highest `request_id` issued by the frontend; older in-flight searches are cancelled.
    pub latest_request_id: Arc<AtomicU64>,
    /// Third-party provider plugin host (discovery, processes, lifecycle).
    pub plugins: Arc<PluginManager>,
    /// In-memory Windows shell icon resolver (extension + bounded path cache).
    pub icons: Arc<IconResolver>,
    pub hotkey: Mutex<Option<HotkeyRegistration>>,
    pub hotkey_status: Mutex<HotkeyStatus>,
    pub previous_foreground: Mutex<Option<isize>>,
    pub overlay_hwnd: AtomicIsize,
    /// Logical height of the glass panel, reported by the frontend as content changes.
    pub overlay_panel_height: Mutex<f32>,
    /// DPI scale of the monitor the overlay was last summoned on.
    pub overlay_scale: Mutex<f64>,
    pub last_backdrop: Mutex<Option<BackdropInfo>>,
    pub warnings: Mutex<Vec<String>>,
    #[allow(dead_code)]
    pub started_at: Instant,
}

impl AppState {
    pub fn push_warning(&self, warning: impl Into<String>) {
        lock(&self.warnings).push(warning.into());
    }
}
