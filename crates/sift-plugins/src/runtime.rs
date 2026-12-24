//! Per-plugin runtime: owns the child process connection, tracks lifecycle status, initialises
//! the plugin and restarts it with bounded exponential backoff after a crash. All methods are
//! synchronous; the caller (the search path) is responsible for running them off the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use sift_core::model::{ActionOutcome, PreviewData, ResultItem};

use crate::client::PluginClient;
use crate::error::{PluginError, PluginResult};
use crate::manifest::PluginManifest;
use crate::protocol::{
    ActionResult, InitializeResult, PreviewResult, QueryResult, HOST_VERSION, PROTOCOL_VERSION,
};

/// Coarse lifecycle state surfaced in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginStatus {
    Disabled,
    Starting,
    Running,
    Stopped,
    Failed,
    /// Manifest failed validation; never spawned.
    Invalid,
}

const INIT_TIMEOUT_MS: u64 = 3000;
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const BASE_BACKOFF: Duration = Duration::from_millis(250);

struct RuntimeInner {
    client: Option<PluginClient>,
    init: Option<InitializeResult>,
    crash_count: u32,
    next_start_ok_at: Option<Instant>,
}

#[derive(Debug, Clone)]
struct StatusState {
    status: PluginStatus,
    error: Option<String>,
}

/// A discovered plugin plus its live process/status. Wrapped in an `Arc` so providers and the
/// manager can share it.
pub struct PluginRuntime {
    pub id: String,
    pub manifest: PluginManifest,
    pub dir: PathBuf,
    /// Per-plugin writable data directory (`<data_dir>/plugin-data/<id>`).
    pub data_dir: PathBuf,
    disabled: AtomicBool,
    inner: Mutex<RuntimeInner>,
    status: Mutex<StatusState>,
}

impl PluginRuntime {
    pub fn new(id: String, manifest: PluginManifest, dir: PathBuf, data_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            id,
            manifest,
            dir,
            data_dir,
            disabled: AtomicBool::new(false),
            inner: Mutex::new(RuntimeInner {
                client: None,
                init: None,
                crash_count: 0,
                next_start_ok_at: None,
            }),
            status: Mutex::new(StatusState {
                status: PluginStatus::Stopped,
                error: None,
            }),
        })
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled.load(Ordering::SeqCst)
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.disabled.store(disabled, Ordering::SeqCst);
        if disabled {
            self.shutdown();
            self.set_status(PluginStatus::Disabled, None);
        } else {
            self.set_status(PluginStatus::Stopped, None);
        }
    }

    pub fn status(&self) -> (PluginStatus, Option<String>) {
        let s = self.status.lock().unwrap_or_else(|p| p.into_inner()).clone();
        (s.status, s.error)
    }

    fn set_status(&self, status: PluginStatus, error: Option<String>) {
        let mut s = self.status.lock().unwrap_or_else(|p| p.into_inner());
        s.status = status;
        s.error = error;
    }

    fn set_failed(&self, error: String) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.crash_count += 1;
        let shift = inner.crash_count.min(8);
        let delay = (BASE_BACKOFF * 2u32.pow(shift)).min(MAX_BACKOFF);
        inner.next_start_ok_at = Some(Instant::now() + delay);
        drop(inner);
        self.set_status(PluginStatus::Failed, Some(error));
    }

    /// Ensure a live, initialised client exists. Returns the cached [`InitializeResult`].
    pub fn ensure_started(&self) -> PluginResult<()> {
        if self.is_disabled() {
            return Err(PluginError::Disabled(self.id.clone()));
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(client) = &inner.client {
                if client.is_alive() && inner.init.is_some() {
                    return Ok(());
                }
                // Process died since last use: drop the stale connection and restart below.
                inner.client = None;
                inner.init = None;
            }
            if let Some(at) = inner.next_start_ok_at {
                if Instant::now() < at {
                    let wait = at.duration_since(Instant::now());
                    return Err(PluginError::Exited {
                        id: self.id.clone(),
                        message: format!("restarting in {:.1}s", wait.as_secs_f32()),
                    });
                }
                inner.next_start_ok_at = None;
            }
        }

        self.set_status(PluginStatus::Starting, None);
        let client = PluginClient::spawn(&self.id, &self.dir, &self.manifest.entry, &self.manifest.args)?;
        let timeout = self.manifest.effective_timeout_ms().min(INIT_TIMEOUT_MS);
        let init: InitializeResult = serde_json::from_value(client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "pluginId": self.id,
                "hostVersion": HOST_VERSION,
                "dataDir": self.data_dir.display().to_string(),
            }),
            timeout,
        )?)
        .map_err(|e| PluginError::Protocol {
            id: self.id.clone(),
            message: format!("initialize result: {e}"),
        })?;

        if !init.ok {
            let message = "initialize reported ok: false".to_string();
            self.set_failed(message.clone());
            client.shutdown(Duration::from_millis(200));
            return Err(PluginError::Protocol {
                id: self.id.clone(),
                message,
            });
        }

        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.client = Some(client);
            inner.init = Some(init);
            inner.crash_count = 0;
            inner.next_start_ok_at = None;
        }
        self.set_status(PluginStatus::Running, None);
        log::info!(target: "sift_plugins", "{}: running (v{})", self.id, self.manifest.version);
        Ok(())
    }

    fn request(&self, method: &str, params: Value) -> PluginResult<Value> {
        self.ensure_started()?;
        let client = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .client
            .clone()
            .ok_or_else(|| PluginError::Unknown(self.id.clone()))?;
        let timeout = self.manifest.effective_timeout_ms();
        match client.request(method, params, timeout) {
            Ok(value) => Ok(value),
            Err(e @ (PluginError::Exited { .. } | PluginError::Timeout { .. })) => {
                // Crash/timeout: drop the connection (killing the process tree) so the next call
                // restarts after backoff.
                let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(client) = inner.client.take() {
                    client.kill();
                }
                inner.init = None;
                drop(inner);
                let message = e.to_string();
                self.set_failed(message.clone());
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// Run a `query` RPC and return sanitised items. A failed/timed-out plugin yields `Ok(vec![])`
    /// (so one plugin never blocks the others) after logging; transport errors surface as `Err`.
    pub fn query(&self, raw: &str, limit: usize, request_id: u64) -> Vec<ResultItem> {
        match self.request(
            "query",
            json!({ "requestId": request_id, "raw": raw, "limit": limit }),
        ) {
            Ok(value) => {
                let result: QueryResult = match serde_json::from_value(value) {
                    Ok(r) => r,
                    Err(e) => {
                        log::warn!(target: "sift_plugins", "{}: bad query result: {e}", self.id);
                        return Vec::new();
                    }
                };
                let mut items = Vec::new();
                for item in result.items {
                    match crate::protocol::sanitize_item(item, &self.id) {
                        Ok(item) => items.push(item),
                        Err(e) => log::warn!(target: "sift_plugins", "{}: {e}", self.id),
                    }
                }
                items
            }
            Err(e) => {
                log::warn!(target: "sift_plugins", "{}: query failed: {e}", self.id);
                Vec::new()
            }
        }
    }

    /// Resolve a `deferred` preview via the `preview` RPC.
    pub fn preview(&self, item_id: &str, item: &ResultItem) -> PluginResult<PreviewData> {
        let value = self.request(
            "preview",
            json!({ "itemId": item_id, "item": item }),
        )?;
        let result: PreviewResult = serde_json::from_value(value).map_err(|e| PluginError::Protocol {
            id: self.id.clone(),
            message: format!("preview result: {e}"),
        })?;
        Ok(result.preview)
    }

    /// Run a plugin-owned `Custom` action via the `action` RPC, optionally forwarding
    /// parameter JSON `input` (e.g. an inline editor's form values).
    pub fn action(
        &self,
        item_id: &str,
        action_id: &str,
        item: &ResultItem,
        input: Option<Value>,
    ) -> PluginResult<ActionOutcome> {
        let mut params = json!({ "itemId": item_id, "actionId": action_id, "item": item });
        if let Some(input) = input {
            params["input"] = input;
        }
        let value = self.request("action", params)?;
        let result: ActionResult = serde_json::from_value(value).map_err(|e| PluginError::Protocol {
            id: self.id.clone(),
            message: format!("action result: {e}"),
        })?;
        Ok(result.outcome)
    }

    /// Kill the child process (used on disable/reload/app exit).
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(client) = inner.client.take() {
            client.shutdown(Duration::from_millis(300));
        }
        inner.init = None;
        drop(inner);
        if !self.is_disabled() {
            self.set_status(PluginStatus::Stopped, None);
        }
    }
}
