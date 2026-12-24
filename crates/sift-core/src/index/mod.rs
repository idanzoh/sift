//! Filesystem indexing: crawl, live watcher, debounce, exclusions, extraction pool and the
//! background [`IndexService`] coordinator.

pub mod debounce;
pub mod exclusions;
pub mod service;
pub mod walk;
pub mod watch;

pub use exclusions::Exclusions;
pub use service::{resolved_roots, IndexService};
pub use walk::FsEntry;
