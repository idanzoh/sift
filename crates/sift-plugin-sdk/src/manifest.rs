//! `plugin.json` manifest shape for the SDK. This is a serde mirror of the manifest the host
//! validates; plugins rarely need to read their own manifest at runtime (the host passes the
//! plugin id, host version and a writable data dir in `initialize`), but this type documents the
//! schema and is handy for tooling.

use serde::{Deserialize, Serialize};

/// Optional `searchEngine` block: contributes a keyword-scoped search engine provider to
/// Sift's engine catalog (`mdn fetch` / `!mdn fetch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSearchEngine {
    pub keyword: String,
    pub url_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The `plugin.json` manifest fields. `manifestVersion`, `timeoutMs`, `args`, `categories`,
/// `permissions`, `description`, `author` and `searchEngine` are optional with defaults.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_engine: Option<PluginSearchEngine>,
}

fn default_manifest_version() -> u32 {
    1
}

fn default_timeout_ms() -> u64 {
    1500
}

impl Default for PluginManifest {
    fn default() -> Self {
        Self {
            manifest_version: default_manifest_version(),
            id: String::new(),
            name: String::new(),
            version: String::new(),
            description: None,
            author: None,
            entry: String::new(),
            args: Vec::new(),
            categories: Vec::new(),
            permissions: Vec::new(),
            timeout_ms: default_timeout_ms(),
            search_engine: None,
        }
    }
}
