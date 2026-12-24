//! Extension points every Sift capability plugs into.
//!
//! Implementations live in `sift-providers` (providers, actions, previews) and
//! `sift-core` / provider crates (indexers). The shell only talks to these traits.

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::error::CoreResult;
use crate::model::{
    ActionOutcome, PreviewData, ResultAction, ResultCategory, ResultItem, SearchFacet,
};
use crate::query::SearchQuery;

/// Per-request context handed to providers. Carries configuration and request metadata, never
/// UI handles, so providers stay testable and thread-agnostic.
pub struct ProviderContext<'a> {
    pub config: &'a AppConfig,
    pub request_id: u64,
}

/// A synchronous, fast source of results for a query. Providers must return quickly (target:
/// well under 10 ms each) and must never block on network or disk I/O on the search path;
/// asynchronous sources push updates through the shell's later streaming API.
pub trait ResultProvider: Send + Sync {
    /// Stable machine identifier, e.g. `applications`, `calculator`, `web`.
    fn id(&self) -> &str;

    /// Human-readable name shown in settings and badges.
    fn name(&self) -> &str {
        self.id()
    }

    /// Categories this provider can emit (used for routing and settings).
    fn categories(&self) -> &[ResultCategory];

    /// Produce candidate results for `query`. Return an empty `Vec` when not applicable.
    /// Scoring is provider-owned; the engine sorts and truncates.
    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem>;

    /// Optional warm-up called once at startup / after config changes (open caches, load
    /// app lists). Must not block the UI thread.
    fn warm_up(&self) -> CoreResult<()> {
        Ok(())
    }

    /// True when the provider evaluates the full query AST (boolean terms + all filters) itself
    /// against its own store, so the engine must not re-filter its items (only UI options like
    /// category paging are re-applied).
    fn filters_itself(&self) -> bool {
        false
    }

    /// Extended query entry point used by the engine: supports paging (Show More / Show All) and
    /// returns facet counts + total matches when the provider can compute them. Providers that
    /// only implement [`Self::query`] keep working through the default implementation.
    fn query_with_options(
        &self,
        ctx: &ProviderContext<'_>,
        query: &SearchQuery,
        options: &ProviderQueryOptions,
    ) -> ProviderResult {
        let _ = options;
        ProviderResult {
            items: self.query(ctx, query),
            ..ProviderResult::default()
        }
    }
}

/// Per-request paging/filter options passed by the engine to providers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderQueryOptions {
    /// Number of ranked results to skip (Show More paging).
    pub offset: usize,
    /// Override the result count for this request (None = `SearchConfig.maxResults`).
    pub limit: Option<usize>,
    /// Optional UI facet/category filter id (canonical kind such as `pdf` or a `ResultCategory`
    /// name such as `document`).
    pub category: Option<String>,
}

/// Provider results plus optional stats used for section counts and filter chips.
#[derive(Debug, Clone, Default)]
pub struct ProviderResult {
    pub items: Vec<ResultItem>,
    /// Total matches the provider found before offset/limit, when known.
    pub total_matches: Option<usize>,
    /// Per-kind/category counts before paging (filter chips).
    pub facets: Vec<SearchFacet>,
    pub is_partial: bool,
}

/// Request to execute one action on one result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequest {
    pub item_id: String,
    pub action_id: String,
}

/// Executes actions emitted by providers (open, reveal, copy, run command, Quick Key macros…).
pub trait ActionExecutor: Send + Sync {
    fn id(&self) -> &str;

    /// `item` may be `None` when the action id alone identifies the operation (e.g. app-level
    /// commands); providers that need the item should keep a short-lived lookup keyed by id.
    fn execute(
        &self,
        ctx: &ProviderContext<'_>,
        item: Option<&ResultItem>,
        action: &ResultAction,
    ) -> ActionOutcome;
}

/// Produces content for the preview pane (Sift preview + Quick Look).
pub trait PreviewProvider: Send + Sync {
    fn id(&self) -> &str;

    /// Called for the highlighted result when the preview pane opens or the selection changes.
    fn preview(&self, ctx: &ProviderContext<'_>, item: &ResultItem) -> PreviewData;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IndexState {
    Stopped,
    Starting,
    Scanning,
    Ready,
    Degraded,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    pub state: IndexState,
    pub indexed_documents: u64,
    pub pending_documents: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_updated_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Entries with extracted content (`extract_status = ok`).
    #[serde(default)]
    pub content_documents: u64,
    /// Filesystem entries examined during the current/last crawl.
    #[serde(default)]
    pub scanned_documents: u64,
    /// Non-fatal errors (unreadable paths, failed extractions) in the current/last crawl.
    #[serde(default)]
    pub errors: u64,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub root_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_root: Option<String>,
    #[serde(default)]
    pub db_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_full_scan_unix: Option<u64>,
    #[serde(default)]
    pub watcher_active: bool,
    #[serde(default)]
    pub content_indexing: bool,
}

impl Default for IndexStatus {
    fn default() -> Self {
        Self {
            state: IndexState::Stopped,
            indexed_documents: 0,
            pending_documents: 0,
            last_updated_unix: None,
            message: None,
            content_documents: 0,
            scanned_documents: 0,
            errors: 0,
            paused: false,
            root_count: 0,
            current_root: None,
            db_size_bytes: 0,
            last_full_scan_unix: None,
            watcher_active: false,
            content_indexing: false,
        }
    }
}

/// Background metadata + content indexer (files, apps, settings, mail, contacts, notes…).
/// One indexer per data domain keeps rebuilds isolated and lets providers query independent
/// indexes in parallel. Implementations own their threads and persistence (`%APPDATA%\Sift\index`).
pub trait Indexer: Send + Sync {
    fn id(&self) -> &str;

    fn status(&self) -> IndexStatus;

    /// Start (or resume) background indexing.
    fn start(&self) -> CoreResult<()>;

    /// Ask the indexer to stop; returns once it has acknowledged shutdown.
    fn stop(&self);

    /// Drop persisted state and re-index from scratch.
    fn rebuild(&self) -> CoreResult<()>;

    /// Query the index. Must be non-blocking and safe to call from the search thread.
    fn search(&self, query: &SearchQuery, limit: usize) -> Vec<ResultItem>;
}
