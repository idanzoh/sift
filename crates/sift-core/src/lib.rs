//! Core domain types, config store, query parsing, search engine, SQLite FTS5 index store,
//! content extraction, provider contracts and hotkey bindings for Sift for Windows.
//!
//! Owned by the core/search-engine thread. No Win32 or UI dependencies belong in this crate
//! beyond the cfg(windows) filesystem enumeration/watcher module.

pub mod config;
pub mod engine;
pub mod env;
pub mod error;
pub mod extract;
pub mod hotkey;
pub mod index;
pub mod kind;
pub mod legacy_names;
pub mod model;
pub mod paths;
pub mod provider;
pub mod query;
pub mod rank;
pub mod search_engines;
pub mod searcher;
pub mod store;
pub mod text;

pub use config::{
    AppearanceConfig, AppConfig, ClipboardConfig, ConfigLoad, ConfigStore, IndexingConfig,
    LoadSource, OpenAt, PluginsConfig, PreviewConfig, QuickKeysConfig, SearchConfig,
    StartupConfig, ThemePreference, CONFIG_VERSION,
};
pub use engine::{search_query_from_parsed, SearchEngine, SearchOptions};
pub use index::{resolved_roots, IndexService};
pub use error::{CoreError, CoreResult};
pub use hotkey::{HotkeyBinding, HotkeyParseError, Key, Modifiers};
pub use model::{
    ActionKind, ActionOutcome, ActionStatus, IconRef, PreviewData, ResultAction, ResultCategory,
    ResultItem, SearchFacet, SearchResponse, SearchSection,
};
pub use provider::{
    ActionExecutor, IndexState, IndexStatus, Indexer, PreviewProvider, ProviderContext,
    ResultProvider,
};
pub use query::{
    DateField, DateRange, ParsedQuery, QueryAtom, QueryExpr, QueryFilter, SearchQuery, SizeRange,
};
pub use rank::MatchClass;
pub use search_engines::{
    build_engine_url, BuiltinEngine, CustomSearchEngine, PluginEngineSpec, ResolvedEngines,
    SearchEngineCatalog, SearchEngineInfo, SearchEngineSource, SearchEnginesConfig, BUILTIN_ENGINES,
};
pub use searcher::{FileIndexProvider, FileSearchOutput, FILE_PROVIDER_ID};
pub use store::{EntryRecord, EntryRow, EntryState, IndexStore, RecentEntry};
