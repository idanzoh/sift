//! The in-process [`ResultProvider`] the engine sees for one enabled plugin. It owns no process
//! state itself — it forwards `query` to the [`PluginManager`], which routes to the plugin's
//! [`PluginRuntime`] and remembers the returned items for later action/preview routing.

use std::sync::Arc;

use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::query::SearchQuery;
use sift_core::model::{ResultCategory, ResultItem};

use crate::manager::PluginManager;
use crate::runtime::PluginRuntime;

/// Id prefix for plugin providers registered into the engine: `plugin:<plugin-id>`.
pub fn plugin_provider_id(plugin_id: &str) -> String {
    format!("plugin:{plugin_id}")
}

/// A `ResultProvider` bridging one plugin into the engine.
pub struct PluginProvider {
    manager: Arc<PluginManager>,
    runtime: Arc<PluginRuntime>,
    provider_id: String,
    name: String,
    categories: Vec<ResultCategory>,
}

impl PluginProvider {
    pub fn new(manager: Arc<PluginManager>, runtime: Arc<PluginRuntime>) -> Self {
        let mut categories: Vec<ResultCategory> = runtime
            .manifest
            .categories
            .iter()
            .filter_map(|c| ResultCategory::parse(c))
            .collect();
        if categories.is_empty() {
            categories.push(ResultCategory::Other);
        }
        Self {
            provider_id: plugin_provider_id(&runtime.id),
            name: runtime.manifest.name.clone(),
            manager,
            runtime,
            categories,
        }
    }

    pub fn runtime(&self) -> &Arc<PluginRuntime> {
        &self.runtime
    }
}

impl ResultProvider for PluginProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn categories(&self) -> &[ResultCategory] {
        &self.categories
    }

    /// Plugin providers evaluate the full raw query themselves (they decide whether the query
    /// applies, e.g. a `$NVDA` lookup whose raw text never appears in the result title). The
    /// engine must not re-filter their items by text terms.
    fn filters_itself(&self) -> bool {
        true
    }

    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        self.manager
            .query(&self.runtime.id, &query.raw, query.limit, ctx.request_id)
    }
}
