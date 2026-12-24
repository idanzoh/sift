//! Out-of-process provider plugin host for Sift for Windows.
//!
//! Third-party providers are folders under `<data-dir>/plugins/<id>/` (see
//! `docs/plugin-development.md`) containing a `plugin.json` manifest and an executable that
//! speaks newline-delimited JSON-RPC 2.0 over stdio. This crate discovers them, spawns them as
//! child processes (no console window on Windows), enforces per-request timeouts, restarts
//! crashed plugins with bounded backoff, and bridges each enabled plugin into the search engine
//! as a `ResultProvider` with id `plugin:<id>`.

pub mod client;
pub mod error;
pub mod manager;
pub mod manifest;
pub mod protocol;
pub mod provider;
pub mod runtime;

pub use error::{PluginError, PluginResult};
pub use manager::{PluginInfo, PluginManager};
pub use manifest::{
    DiscoveredPlugin, PluginDiagnostic, PluginManifest, PluginSearchEngine, MANIFEST_VERSION,
    PLUGINS_DIR_ENV,
};
pub use provider::PluginProvider;
pub use runtime::{PluginRuntime, PluginStatus};
