//! The plugin host: discovery, registration into the search engine, per-plugin lifecycle,
//! enable/disable/reload, and the item cache used to route actions and previews back to the
//! owning plugin.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::Serialize;

use sift_core::model::{ActionOutcome, PreviewData, ResultItem};
use sift_core::search_engines::{
    normalize_color, normalize_keyword, PluginEngineSpec, DEFAULT_PLUGIN_COLOR,
};
use sift_core::{PluginsConfig, SearchEngine};

use crate::error::{PluginError, PluginResult};
use crate::manifest::{discover, PluginDiagnostic, PluginSearchEngine};
use crate::provider::{plugin_provider_id, PluginProvider};
use crate::runtime::{PluginRuntime, PluginStatus};

const RECENT_ITEMS_CAP: usize = 512;

/// Serializable view of one plugin (or one invalid manifest) for the Settings Plugins tab.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub status: PluginStatus,
    pub error: Option<String>,
    pub categories: Vec<String>,
    pub permissions: Vec<String>,
    pub timeout_ms: u64,
    pub enabled: bool,
    pub path: String,
    pub entry: String,
    /// Optional keyword-scoped search engine declared by the plugin's manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_engine: Option<PluginSearchEngine>,
}

/// Bounded cache of items produced by plugins, used to resolve `perform_action`/`get_preview`
/// for plugin items (which need the full `ResultItem`, not just its id).
#[derive(Default)]
struct RecentItems {
    order: VecDeque<String>,
    map: HashMap<String, ResultItem>,
}

impl RecentItems {
    fn insert(&mut self, item: ResultItem) {
        if self.map.contains_key(&item.id) {
            self.order.retain(|id| id != &item.id);
        }
        self.order.push_back(item.id.clone());
        self.map.insert(item.id.clone(), item);
        while self.order.len() > RECENT_ITEMS_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
    }

    fn get(&self, id: &str) -> Option<ResultItem> {
        self.map.get(id).cloned()
    }
}

struct ManagerInner {
    runtimes: Vec<Arc<PluginRuntime>>,
    diagnostics: Vec<PluginDiagnostic>,
    recent: RecentItems,
}

/// Discovers, spawns and supervises third-party provider plugins.
pub struct PluginManager {
    data_dir: PathBuf,
    inner: Mutex<ManagerInner>,
    /// Search engines declared by enabled plugins (shared with the web provider so plugin
    /// engines resolve in the same catalog without restarting the provider).
    engines: Arc<RwLock<Vec<PluginEngineSpec>>>,
}

impl PluginManager {
    /// Discover plugins under the configured roots and build runtimes (all enabled by default;
    /// call [`PluginManager::apply_config`] to apply the user's enable/disable list).
    pub fn new(data_dir: &Path) -> Arc<Self> {
        let (discovered, diagnostics) = discover(data_dir);
        let runtimes = discovered
            .into_iter()
            .map(|d| {
                let per_plugin_dir = data_dir.join("plugin-data").join(&d.manifest.id);
                PluginRuntime::new(d.manifest.id.clone(), d.manifest, d.dir, per_plugin_dir)
            })
            .collect();
        let manager = Arc::new(Self {
            data_dir: data_dir.to_path_buf(),
            inner: Mutex::new(ManagerInner {
                runtimes,
                diagnostics,
                recent: RecentItems::default(),
            }),
            engines: Arc::new(RwLock::new(Vec::new())),
        });
        manager.refresh_engines();
        manager
    }

    /// Shared handle to the enabled plugins' search engines (read by the web provider).
    pub fn engine_handle(&self) -> Arc<RwLock<Vec<PluginEngineSpec>>> {
        self.engines.clone()
    }

    /// Snapshot of the search engines currently contributed by enabled plugins.
    pub fn engine_specs(&self) -> Vec<PluginEngineSpec> {
        self.engines
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Rebuild the plugin search-engine catalog from enabled runtimes' manifests.
    fn refresh_engines(&self) {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut specs = Vec::new();
        for runtime in &inner.runtimes {
            if runtime.is_disabled() {
                continue;
            }
            let Some(engine) = runtime.manifest.search_engine.as_ref() else {
                continue;
            };
            let label = runtime.manifest.name.clone();
            specs.push(PluginEngineSpec {
                plugin_id: runtime.id.clone(),
                label: label.clone(),
                keyword: normalize_keyword(&engine.keyword),
                url_template: engine.url_template.trim().to_string(),
                suggestion_url: engine
                    .suggestion_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                color: normalize_color(
                    engine.color.as_deref().unwrap_or(DEFAULT_PLUGIN_COLOR),
                    DEFAULT_PLUGIN_COLOR,
                ),
                description: runtime
                    .manifest
                    .description
                    .clone()
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or_else(|| format!("Search engine from the {label} plugin")),
            });
        }
        *self.engines.write().unwrap_or_else(|p| p.into_inner()) = specs;
    }

    /// The `<data_dir>/plugins` install root (exists after construction).
    pub fn plugins_dir(&self) -> PathBuf {
        self.data_dir.join("plugins")
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Apply the persisted plugin settings: the global kill switch and per-id disable list.
    pub fn apply_config(&self, config: &PluginsConfig) {
        {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            for runtime in &inner.runtimes {
                let disabled = !config.enabled || config.disabled.iter().any(|id| id == &runtime.id);
                runtime.set_disabled(disabled);
            }
        }
        self.refresh_engines();
    }

    /// Prewarm every enabled plugin: spawn + `initialize` so the first query is warm and Settings
    /// shows an accurate Running/Failed status at startup. Failures are logged, never fatal.
    pub fn prewarm(&self) {
        let runtimes: Vec<Arc<PluginRuntime>> = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .runtimes
            .clone();
        for runtime in runtimes {
            if runtime.is_disabled() {
                continue;
            }
            if let Err(err) = runtime.ensure_started() {
                log::warn!(target: "sift_plugins", "{}: prewarm failed: {err}", runtime.id);
            }
        }
    }

    /// Register (or unregister) plugin providers into the engine to match the current runtime set.
    /// Providers for enabled plugins replace any previous registration; disabled or missing ones
    /// are removed.
    pub fn register_into(self: &Arc<Self>, engine: &mut SearchEngine) {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let known: Vec<String> = inner
            .runtimes
            .iter()
            .map(|rt| plugin_provider_id(&rt.id))
            .collect();
        for runtime in &inner.runtimes {
            let provider_id = plugin_provider_id(&runtime.id);
            if runtime.is_disabled() {
                engine.unregister(&provider_id);
            } else {
                engine.replace(Box::new(PluginProvider::new(self.clone(), runtime.clone())));
            }
        }
        // Drop any plugin providers from a previous discovery that no longer exist.
        let stale: Vec<String> = engine
            .provider_ids()
            .into_iter()
            .filter(|id| id.starts_with("plugin:") && !known.contains(&id.to_string()))
            .map(|id| id.to_string())
            .collect();
        for id in stale {
            engine.unregister(&id);
        }
        drop(inner);
        self.refresh_engines();
    }

    /// Live status snapshot for Settings.
    pub fn list(&self) -> Vec<PluginInfo> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut out: Vec<PluginInfo> = inner
            .runtimes
            .iter()
            .map(|rt| {
                let (mut status, error) = rt.status();
                if rt.is_disabled() {
                    status = PluginStatus::Disabled;
                }
                let m = &rt.manifest;
                PluginInfo {
                    id: rt.id.clone(),
                    name: m.name.clone(),
                    version: m.version.clone(),
                    author: m.author.clone(),
                    description: m.description.clone(),
                    status,
                    error,
                    categories: m.categories.clone(),
                    permissions: m.permissions.clone(),
                    timeout_ms: m.effective_timeout_ms(),
                    enabled: !rt.is_disabled(),
                    path: rt.dir.display().to_string(),
                    entry: m.entry.clone(),
                    search_engine: m.search_engine.clone(),
                }
            })
            .collect();
        for diag in &inner.diagnostics {
            let name = Path::new(&diag.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| diag.path.clone());
            out.push(PluginInfo {
                id: name.clone(),
                name,
                version: String::new(),
                author: None,
                description: None,
                status: PluginStatus::Invalid,
                error: Some(diag.error.clone()),
                categories: Vec::new(),
                permissions: Vec::new(),
                timeout_ms: 0,
                enabled: false,
                path: diag.path.clone(),
                entry: String::new(),
                search_engine: None,
            });
        }
        out
    }

    /// Enable or disable a single plugin and re-register its provider.
    pub fn set_enabled(
        self: &Arc<Self>,
        id: &str,
        enabled: bool,
        engine: &mut SearchEngine,
    ) -> PluginResult<()> {
        let runtime = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .runtimes
            .iter()
            .find(|rt| rt.id == id)
            .cloned()
            .ok_or_else(|| PluginError::Unknown(id.to_string()))?;
        runtime.set_disabled(!enabled);
        if enabled {
            // Warm the process now so Settings reflects Running immediately.
            if let Err(err) = runtime.ensure_started() {
                log::warn!(target: "sift_plugins", "{id}: enable/start failed: {err}");
            }
            engine.replace(Box::new(PluginProvider::new(self.clone(), runtime)));
        } else {
            engine.unregister(&plugin_provider_id(id));
        }
        self.refresh_engines();
        Ok(())
    }

    /// Re-discover plugins (picking up installs/removals/manifest edits) and rebuild the engine's
    /// plugin provider set. Existing processes are shut down first.
    pub fn reload(self: &Arc<Self>, config: &PluginsConfig, engine: &mut SearchEngine) {
        // Shut down the current processes.
        self.shutdown_all();
        // Re-discover and rebuild.
        let (discovered, diagnostics) = discover(&self.data_dir);
        let runtimes: Vec<Arc<PluginRuntime>> = discovered
            .into_iter()
            .map(|d| {
                let per_plugin_dir = self.data_dir.join("plugin-data").join(&d.manifest.id);
                PluginRuntime::new(d.manifest.id.clone(), d.manifest, d.dir, per_plugin_dir)
            })
            .collect();
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.runtimes = runtimes;
            inner.diagnostics = diagnostics;
        }
        self.apply_config(config);
        self.register_into(engine);
        self.prewarm();
    }

    /// Kill every plugin process (app exit).
    pub fn shutdown_all(&self) {
        let runtimes: Vec<Arc<PluginRuntime>> = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .runtimes
            .clone();
        for runtime in runtimes {
            runtime.shutdown();
        }
    }

    // ---------------------------------------------------------------------------------
    // Search / action / preview routing
    // ---------------------------------------------------------------------------------

    /// Query one plugin by id, remember the returned items, and return them.
    pub fn query(&self, plugin_id: &str, raw: &str, limit: usize, request_id: u64) -> Vec<ResultItem> {
        let runtime = match self.runtime(plugin_id) {
            Some(rt) => rt,
            None => return Vec::new(),
        };
        let items = runtime.query(raw, limit, request_id);
        if !items.is_empty() {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            for item in &items {
                inner.recent.insert(item.clone());
            }
        }
        items
    }

    /// Look up a recently produced plugin item by id (for action/preview routing).
    pub fn find_item(&self, item_id: &str) -> Option<ResultItem> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recent
            .get(item_id)
    }

    /// True when `item_id` was recently produced by a plugin.
    pub fn is_plugin_item(&self, item_id: &str) -> bool {
        self.find_item(item_id).is_some()
    }

    /// The plugin id that owns an item id (`"stocks:NVDA"` → `"stocks"`), if a known plugin.
    pub fn owner_of(&self, item_id: &str) -> Option<String> {
        let id = item_id.split(':').next()?;
        if id.is_empty() {
            return None;
        }
        self.runtime(id).map(|_| id.to_string())
    }

    /// Run a plugin-owned `Custom` action.
    pub fn action(
        &self,
        plugin_id: &str,
        item_id: &str,
        action_id: &str,
        item: &ResultItem,
        input: Option<serde_json::Value>,
    ) -> PluginResult<ActionOutcome> {
        self.runtime(plugin_id)
            .ok_or_else(|| PluginError::Unknown(plugin_id.to_string()))?
            .action(item_id, action_id, item, input)
    }

    /// Resolve a plugin `deferred` preview.
    pub fn preview(
        &self,
        plugin_id: &str,
        item_id: &str,
        item: &ResultItem,
    ) -> PluginResult<PreviewData> {
        self.runtime(plugin_id)
            .ok_or_else(|| PluginError::Unknown(plugin_id.to_string()))?
            .preview(item_id, item)
    }

    fn runtime(&self, plugin_id: &str) -> Option<Arc<PluginRuntime>> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .runtimes
            .iter()
            .find(|rt| rt.id == plugin_id)
            .cloned()
    }
}
