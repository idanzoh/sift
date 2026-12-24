//! Background indexer service: root resolution, crawl + reconcile, extraction pool, live
//! ReadDirectoryChangesW watchers with debounced apply, pause/resume/rebuild, and status events.
//!
//! Runs on dedicated background threads inside the app process; search never blocks on crawl
//! writes because SQLite WAL readers are independent of the single writer connection.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::IndexingConfig;
use crate::error::{CoreError, CoreResult};
use crate::extract::{self, limits, ExtractOptions, ExtractStatus};
use crate::paths;
use crate::provider::{IndexState, IndexStatus};
use crate::store::{display_path, path_key, EntryRecord, IndexStore};

use super::debounce::{Debouncer, Flush, PendingOp};
use super::exclusions::Exclusions;
use super::walk::{self, FsEntry};
use super::watch::{self, RawWatchEvent, WatcherHandle};

const BATCH_SIZE: usize = 500;
const WATCH_CHANNEL_CAPACITY: usize = 2048;
const EXTRACTION_QUEUE_CAP: usize = 512;
const DEBOUNCE_MAX_ENTRIES: usize = 20_000;
const EMIT_THROTTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy)]
enum Control {
    Stop,
    Pause(bool),
    Rebuild,
    Rescan,
}

#[derive(Debug, Clone)]
struct ExtractJob {
    id: i64,
    path: PathBuf,
    ext: String,
    size: u64,
    options: ExtractOptions,
}

struct PoolInner {
    queue: VecDeque<ExtractJob>,
    active: usize,
    closed: bool,
    completed: u64,
    errors: u64,
}

struct ExtractionPool {
    shared: Arc<(Mutex<PoolInner>, Condvar)>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    cap: usize,
}

impl ExtractionPool {
    fn new(store: Arc<IndexStore>, workers: usize) -> Self {
        let shared = Arc::new((
            Mutex::new(PoolInner {
                queue: VecDeque::new(),
                active: 0,
                closed: false,
                completed: 0,
                errors: 0,
            }),
            Condvar::new(),
        ));
        let mut threads = Vec::new();
        for i in 0..workers.max(1) {
            let shared = shared.clone();
            let store = store.clone();
            let handle = thread::Builder::new()
                .name(format!("sift-extract-{i}"))
                .spawn(move || extraction_worker(shared, store))
                .expect("spawn extraction worker");
            threads.push(handle);
        }
        Self {
            shared,
            threads: Mutex::new(threads),
            cap: EXTRACTION_QUEUE_CAP,
        }
    }

    fn submit(&self, job: ExtractJob) {
        let (lock, cv) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        while guard.queue.len() >= self.cap && !guard.closed {
            guard = cv.wait_timeout(guard, Duration::from_millis(50)).unwrap_or_else(|p| p.into_inner()).0;
        }
        if guard.closed {
            return;
        }
        guard.queue.push_back(job);
        cv.notify_all();
    }

    fn pending(&self) -> usize {
        let (lock, _) = &*self.shared;
        let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.queue.len() + guard.active
    }

    fn stats(&self) -> (u64, u64) {
        let (lock, _) = &*self.shared;
        let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        (guard.completed, guard.errors)
    }

    fn wait_idle(&self, abort: &dyn Fn() -> bool) -> bool {
        let (lock, cv) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if guard.queue.is_empty() && guard.active == 0 {
                return true;
            }
            if guard.closed || abort() {
                return false;
            }
            let (next, _) = cv
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap_or_else(|p| p.into_inner());
            guard = next;
        }
    }

    fn close_and_join(&self) {
        {
            let (lock, cv) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            guard.closed = true;
            guard.queue.clear();
            cv.notify_all();
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self.threads.lock().unwrap_or_else(|p| p.into_inner());
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

fn extraction_worker(shared: Arc<(Mutex<PoolInner>, Condvar)>, store: Arc<IndexStore>) {
    let (lock, cv) = &*shared;
    loop {
        let job = {
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if guard.closed {
                    return;
                }
                if let Some(job) = guard.queue.pop_front() {
                    guard.active += 1;
                    cv.notify_all();
                    break job;
                }
                let (next, _) = cv
                    .wait_timeout(guard, Duration::from_millis(100))
                    .unwrap_or_else(|p| p.into_inner());
                guard = next;
            }
        };
        let extraction = extract::extract_path(&job.path, &job.ext, job.size, &job.options);
        let status = extraction.status;
        let metadata_json = extraction.metadata_json();
        let tags_json = extraction.tags_json();
        let alias_tokens = extraction.alias_tokens();
        let text_opt = if status == ExtractStatus::Ok {
            Some(extraction.text.as_str())
        } else {
            None
        };
        let mut failed = false;
        if let Err(err) = store.update_content(
            job.id,
            text_opt,
            status.as_str(),
            Some(&metadata_json),
            Some(&tags_json),
            Some(&alias_tokens),
        ) {
            log::warn!("failed to store extraction for {}: {err}", job.path.display());
            failed = true;
        }
        if matches!(status, ExtractStatus::Error | ExtractStatus::Timeout) {
            failed = true;
        }
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.active = guard.active.saturating_sub(1);
        guard.completed += 1;
        if failed {
            guard.errors += 1;
        }
        cv.notify_all();
    }
}

pub struct IndexService {
    store: Arc<IndexStore>,
    data_dir: Option<PathBuf>,
    config: RwLock<IndexingConfig>,
    exclusions: RwLock<Arc<Exclusions>>,
    status: Mutex<IndexStatus>,
    status_listener: Mutex<Option<Arc<dyn Fn(IndexStatus) + Send + Sync>>>,
    control: Mutex<Option<Sender<Control>>>,
    coordinator: Mutex<Option<JoinHandle<()>>>,
    running: AtomicBool,
    paused: AtomicBool,
    stop: AtomicBool,
    last_emit: Mutex<Instant>,
    generation: AtomicI64,
}

impl IndexService {
    pub fn new(store: Arc<IndexStore>, config: IndexingConfig, data_dir: Option<PathBuf>) -> Arc<Self> {
        let exclusions = Arc::new(Exclusions::new(&config.excluded_paths, data_dir.as_deref()));
        let mut status = IndexStatus::default();
        status.content_indexing = config.index_content;
        Arc::new(Self {
            store,
            data_dir,
            config: RwLock::new(config),
            exclusions: RwLock::new(exclusions),
            status: Mutex::new(status),
            status_listener: Mutex::new(None),
            control: Mutex::new(None),
            coordinator: Mutex::new(None),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            last_emit: Mutex::new(Instant::now() - Duration::from_secs(10)),
            generation: AtomicI64::new(1),
        })
    }

    /// Convenience constructor opening `store_path` under the data dir.
    pub fn open(store_path: &Path, config: IndexingConfig, data_dir: Option<PathBuf>) -> CoreResult<Arc<Self>> {
        let store = Arc::new(IndexStore::open(store_path)?);
        Ok(Self::new(store, config, data_dir))
    }

    pub fn store(&self) -> &Arc<IndexStore> {
        &self.store
    }

    pub fn config_snapshot(&self) -> IndexingConfig {
        self.config.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn status(&self) -> IndexStatus {
        self.status.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn set_status_listener(&self, listener: Arc<dyn Fn(IndexStatus) + Send + Sync>) {
        *self.status_listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    fn update_status(&self, force_emit: bool, f: impl FnOnce(&mut IndexStatus)) {
        let snapshot = {
            let mut guard = self.status.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut guard);
            guard.clone()
        };
        let emit = if force_emit {
            true
        } else {
            let mut last = self.last_emit.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            if now.saturating_duration_since(*last) >= EMIT_THROTTLE {
                *last = now;
                true
            } else {
                false
            }
        };
        if emit {
            if let Some(listener) = self.status_listener.lock().unwrap_or_else(|p| p.into_inner()).clone() {
                listener(snapshot);
            }
        }
    }

    pub fn set_config(&self, config: IndexingConfig) {
        let changed = {
            let mut current = self.config.write().unwrap_or_else(|p| p.into_inner());
            let changed = current.roots != config.roots
                || current.excluded_paths != config.excluded_paths
                || current.include_hidden_files != config.include_hidden_files
                || current.index_content != config.index_content
                || current.watch_changes != config.watch_changes
                || current.follow_links != config.follow_links
                || current.max_content_file_mb != config.max_content_file_mb
                || current.max_text_kb != config.max_text_kb;
            *current = config.clone();
            changed
        };
        let exclusions = Arc::new(Exclusions::new(&config.excluded_paths, self.data_dir.as_deref()));
        *self.exclusions.write().unwrap_or_else(|p| p.into_inner()) = exclusions;
        let _ = self.store.replace_exclusions(&config.excluded_paths);
        self.update_status(false, |s| s.content_indexing = config.index_content);
        if changed {
            if config.enabled && self.is_running() {
                let _ = self.send_control(Control::Rescan);
            } else if !config.enabled && self.is_running() {
                self.stop();
            }
        }
    }

    fn send_control(&self, control: Control) -> CoreResult<()> {
        let guard = self.control.lock().unwrap_or_else(|p| p.into_inner());
        guard
            .as_ref()
            .ok_or_else(|| CoreError::Config("indexer is not running".into()))?
            .send(control)
            .map_err(|_| CoreError::Config("indexer thread has stopped".into()))
    }

    pub fn start(self: &Arc<Self>) -> CoreResult<()> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.stop.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<Control>();
        *self.control.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        self.update_status(true, |s| {
            s.state = IndexState::Starting;
            s.paused = false;
            s.message = Some("Starting indexer".into());
        });
        let service = self.clone();
        let handle = thread::Builder::new()
            .name("sift-index-coordinator".into())
            .spawn(move || service.coordinator_loop(rx))
            .map_err(|e| CoreError::Io(e))?;
        *self.coordinator.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
        Ok(())
    }

    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::SeqCst) {
            return;
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(tx) = self.control.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = tx.send(Control::Stop);
        }
        let handle = self.coordinator.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(handle) = handle {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
        *self.control.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.update_status(true, |s| {
            s.state = IndexState::Stopped;
            s.paused = false;
            s.watcher_active = false;
            s.pending_documents = 0;
            s.current_root = None;
            s.message = None;
        });
    }

    pub fn pause(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if self.is_running() {
            if paused {
                self.update_status(true, |s| {
                    s.state = IndexState::Paused;
                    s.paused = true;
                    s.message = Some("Indexing paused".into());
                });
            } else {
                self.update_status(true, |s| {
                    s.state = IndexState::Scanning;
                    s.paused = false;
                    s.message = None;
                });
            }
            let _ = self.send_control(Control::Pause(paused));
        } else {
            self.update_status(true, |s| {
                s.paused = paused;
                s.state = if paused { IndexState::Paused } else { IndexState::Stopped };
            });
        }
    }

    pub fn request_rebuild(&self) -> CoreResult<()> {
        if !self.is_running() {
            return Err(CoreError::Config("indexer is not running".into()));
        }
        self.update_status(true, |s| {
            s.state = IndexState::Scanning;
            s.message = Some("Rebuilding index".into());
        });
        self.send_control(Control::Rebuild)
    }

    pub fn request_rescan(&self) -> CoreResult<()> {
        if !self.is_running() {
            return Err(CoreError::Config("indexer is not running".into()));
        }
        self.update_status(true, |s| {
            s.state = IndexState::Scanning;
            s.message = None;
        });
        self.send_control(Control::Rescan)
    }

    fn coordinator_loop(self: Arc<Self>, rx: Receiver<Control>) {
        let workers = thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4);
        let pool = Arc::new(ExtractionPool::new(self.store.clone(), workers));
        let mut watchers: Vec<WatcherHandle> = Vec::new();
        let mut debounce_thread: Option<JoinHandle<()>> = None;
        let mut event_tx: Option<SyncSender<RawWatchEvent>> = None;

        self.sync_all(&pool, false, &mut watchers, &mut debounce_thread, &mut event_tx);

        loop {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let interval = self.config_snapshot().reconcile_interval_secs as u64;
            let wait = if interval == 0 {
                Duration::from_secs(3600)
            } else {
                Duration::from_secs(interval.max(5))
            };
            match rx.recv_timeout(wait) {
                Ok(Control::Stop) => break,
                Ok(Control::Pause(paused)) => {
                    self.paused.store(paused, Ordering::SeqCst);
                    if paused {
                        self.update_status(true, |s| {
                            s.paused = true;
                            s.state = IndexState::Paused;
                            s.message = Some("Indexing paused".into());
                        });
                    } else {
                        self.update_status(true, |s| {
                            s.paused = false;
                            s.state = IndexState::Scanning;
                            s.message = None;
                        });
                        self.sync_all(&pool, false, &mut watchers, &mut debounce_thread, &mut event_tx);
                    }
                }
                Ok(Control::Rebuild) => {
                    self.update_status(true, |s| {
                        s.state = IndexState::Scanning;
                        s.message = Some("Rebuilding index".into());
                    });
                    if let Err(err) = self.store.clear_entries() {
                        log::warn!("failed to clear index for rebuild: {err}");
                    }
                    self.sync_all(&pool, true, &mut watchers, &mut debounce_thread, &mut event_tx);
                }
                Ok(Control::Rescan) => {
                    if !self.paused.load(Ordering::SeqCst) {
                        self.sync_all(&pool, false, &mut watchers, &mut debounce_thread, &mut event_tx);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if interval > 0 && !self.paused.load(Ordering::SeqCst) {
                        self.sync_all(&pool, false, &mut watchers, &mut debounce_thread, &mut event_tx);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }

        for mut watcher in watchers {
            watcher.stop();
        }
        self.stop.store(true, Ordering::SeqCst);
        event_tx.take();
        if let Some(handle) = debounce_thread.take() {
            let _ = handle.join();
        }
        let (completed, errors) = pool.stats();
        pool.close_and_join();
        let _ = (completed, errors);
        self.update_status(true, |s| {
            s.state = IndexState::Stopped;
            s.paused = false;
            s.watcher_active = false;
            s.pending_documents = 0;
            s.current_root = None;
            s.message = None;
            s.db_size_bytes = self.store.disk_size_bytes();
        });
    }

    /// Full sync of all configured roots: start watchers, crawl/prune, wait for extractions,
    /// then publish Ready status. Rebuild uses `rebuild = true` only for status messaging.
    fn sync_all(
        self: &Arc<Self>,
        pool: &Arc<ExtractionPool>,
        rebuild: bool,
        watchers: &mut Vec<WatcherHandle>,
        debounce_thread: &mut Option<JoinHandle<()>>,
        event_tx: &mut Option<SyncSender<RawWatchEvent>>,
    ) {
        let config = self.config_snapshot();
        if self.stop.load(Ordering::SeqCst) {
            return;
        }
        let roots = resolved_roots(&config);
        let exclusions = Arc::new(Exclusions::new(&config.excluded_paths, self.data_dir.as_deref()));
        *self.exclusions.write().unwrap_or_else(|p| p.into_inner()) = exclusions.clone();
        let root_strings: Vec<String> = roots.iter().map(|r| display_path(r)).collect();
        let _ = self.store.replace_watched_roots(&root_strings);
        let _ = self.store.replace_exclusions(&config.excluded_paths);

        // Restart watchers for the current root set.
        for watcher in watchers.drain(..) {
            // Drop stops the watcher thread.
            drop(watcher);
        }
        if config.watch_changes && !roots.is_empty() {
            if debounce_thread.is_none() {
                let (tx, rx) = mpsc::sync_channel::<RawWatchEvent>(WATCH_CHANNEL_CAPACITY);
                let service = self.clone();
                let pool_clone = pool.clone();
                let handle = thread::Builder::new()
                    .name("sift-watch-debounce".into())
                    .spawn(move || service.debounce_loop(rx, pool_clone))
                    .ok();
                if handle.is_some() {
                    *debounce_thread = handle;
                    *event_tx = Some(tx);
                }
            }
            if let Some(tx) = event_tx.as_ref() {
                for root in &roots {
                    match watch::start_watcher(root, tx.clone()) {
                        Ok(handle) => watchers.push(handle),
                        Err(err) => {
                            log::warn!("could not watch {}: {err}", root.display());
                        }
                    }
                }
            }
        }
        let watcher_active = !watchers.is_empty();

        self.update_status(true, |s| {
            s.state = IndexState::Scanning;
            s.paused = false;
            s.root_count = roots.len() as u32;
            s.watcher_active = watcher_active;
            s.content_indexing = config.index_content;
            s.scanned_documents = 0;
            s.pending_documents = pool.pending() as u64;
            s.current_root = None;
            s.message = if roots.is_empty() {
                Some("No indexable folders configured or found".into())
            } else if rebuild {
                Some("Rebuilding index".into())
            } else {
                None
            };
        });

        let generation = self.generation.fetch_add(1, Ordering::SeqCst);
        let mut total_errors: u64 = 0;
        let mut aborted = false;
        for root in &roots {
            if self.stop.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst) {
                aborted = true;
                break;
            }
            let display = display_path(root);
            self.update_status(false, |s| s.current_root = Some(display.clone()));
            let summary = self.crawl_tree(
                root,
                &config,
                &exclusions,
                pool,
                generation,
                false,
                true,
            );
            total_errors += summary.errors;
            if summary.aborted {
                aborted = true;
                break;
            }
            self.update_status(false, |s| {
                s.scanned_documents = s.scanned_documents.saturating_add(summary.scanned);
                s.pending_documents = pool.pending() as u64;
            });
        }
        if !aborted {
            let stop_ref = &self.stop;
            pool.wait_idle(&|| stop_ref.load(Ordering::SeqCst));
        }
        let (_completed, extraction_errors) = pool.stats();
        total_errors += extraction_errors;
        let now_secs = (crate::store::now_ms() / 1000).max(0) as u64;
        let stopped = self.stop.load(Ordering::SeqCst);
        let paused = self.paused.load(Ordering::SeqCst);
        let indexed = self.store.count_entries().unwrap_or(0);
        let content = self.store.count_content_entries().unwrap_or(0);
        let db_size = self.store.disk_size_bytes();
        if stopped {
            return;
        }
        self.update_status(true, |s| {
            s.state = if paused {
                IndexState::Paused
            } else {
                IndexState::Ready
            };
            s.paused = paused;
            s.indexed_documents = indexed;
            s.content_documents = content;
            s.pending_documents = pool.pending() as u64;
            s.errors = total_errors;
            s.db_size_bytes = db_size;
            s.last_updated_unix = Some(now_secs);
            if !aborted {
                s.last_full_scan_unix = Some(now_secs);
            }
            s.current_root = None;
            s.watcher_active = watcher_active;
            s.message = None;
        });
    }

    /// Crawl one root's subtree, upserting changed/new entries, pruning entries no longer present,
    /// and submitting extraction jobs. Returns counts.
    #[allow(clippy::too_many_arguments)]
    fn crawl_tree(
        self: &Arc<Self>,
        root: &Path,
        config: &IndexingConfig,
        exclusions: &Exclusions,
        pool: &Arc<ExtractionPool>,
        generation: i64,
        include_root_entry: bool,
        report_status: bool,
    ) -> CrawlSummary {
        let mut summary = CrawlSummary::default();
        let root_key = path_key(root);
        let mut existing: HashMap<String, crate::store::EntryState> =
            match self.store.states_under_root(&root_key) {
                Ok(map) => map,
                Err(err) => {
                    log::warn!("could not load existing state for {}: {err}", root.display());
                    summary.errors += 1;
                    return summary;
                }
            };
        existing.remove(&root_key);
        let options = ExtractOptions::from_indexing(config);
        let mut batch: Vec<(EntryRecord, Option<(PathBuf, String, u64)>)> = Vec::new();
        let mut scanned: u64 = 0;
        let mut changed: u64 = 0;
        let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
        let mut visited: HashSet<String> = HashSet::new();

        if include_root_entry {
            if let Some(stat) = walk::stat_path(root) {
                let rec = build_record(&stat, generation, config, 0);
                batch.push((rec, None));
                changed += 1;
            }
        }

        let flush_batch = |batch: &mut Vec<(EntryRecord, Option<(PathBuf, String, u64)>)>,
                           changed: &mut u64|
         -> u64 {
            if batch.is_empty() {
                return 0;
            }
            let records: Vec<EntryRecord> = batch.iter().map(|(r, _)| r.clone()).collect();
            let jobs: Vec<Option<(PathBuf, String, u64)>> = batch.iter().map(|(_, j)| j.clone()).collect();
            batch.clear();
            match self.store.upsert_batch(&records) {
                Ok(ids) => {
                    for (id, job) in ids.into_iter().zip(jobs.into_iter()) {
                        if let Some((path, ext, size)) = job {
                            pool.submit(ExtractJob { id, path, ext, size, options: options.clone() });
                        }
                    }
                    *changed += records_len(&records);
                    0
                }
                Err(err) => {
                    log::warn!("index batch write failed: {err}");
                    1
                }
            }
        };

        while let Some(dir) = stack.pop() {
            if self.stop.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst) {
                summary.aborted = true;
                break;
            }
            let entries = match walk::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => {
                    summary.errors += 1;
                    continue;
                }
            };
            for entry in entries {
                if self.stop.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst) {
                    summary.aborted = true;
                    break;
                }
                scanned += 1;
                if (entry.hidden || entry.system) && !config.include_hidden_files {
                    continue;
                }
                if exclusions.is_excluded(&entry.path, &entry.name, entry.is_dir) {
                    continue;
                }
                if entry.reparse && !config.follow_links {
                    continue;
                }
                if entry.is_dir && entry.reparse {
                    if let Ok(canon) = std::fs::canonicalize(&entry.path) {
                        if !visited.insert(path_key(&canon)) {
                            continue;
                        }
                    }
                }
                let source_id = path_key(&entry.path);
                let state = existing.remove(&source_id);
                if entry.is_dir {
                    let unchanged = state.as_ref().is_some_and(|s| {
                        s.modified_ms == entry.modified_ms && s.size == Some(0)
                    });
                    if !unchanged {
                        let rec = build_record(&entry, generation, config, 0);
                        batch.push((rec, None));
                        changed += 1;
                    }
                    stack.push(entry.path.clone());
                    continue;
                }
                // File
                let unchanged = state.as_ref().is_some_and(|s| {
                    s.modified_ms == entry.modified_ms
                        && s.size == Some(entry.size)
                        && s.extract_status.as_deref() != Some("pending")
                });
                if unchanged {
                    continue;
                }
                let ext = entry
                    .path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                let flags = flags_for(&entry);
                let mut rec = build_record(&entry, generation, config, flags);
                let (status, job) = extraction_plan(&entry, &ext, config, &options);
                rec.extract_status = Some(status.to_string());
                let job = job.map(|_| (entry.path.clone(), ext, entry.size));
                batch.push((rec, job));
                changed += 1;
                if batch.len() >= BATCH_SIZE {
                    summary.errors += flush_batch(&mut batch, &mut changed);
                    if report_status {
                        self.update_status(false, |s| {
                            s.scanned_documents = s.scanned_documents.saturating_add(scanned);
                            s.pending_documents = pool.pending() as u64;
                        });
                        scanned = 0;
                    }
                }
            }
            if summary.aborted {
                break;
            }
            // If a previous run left an entry pending (e.g. app shut down mid-extraction),
            // re-enqueue it when the file is unchanged.
            if report_status && batch.len() >= BATCH_SIZE {
                // already flushed in loop
            }
        }
        if batch.len() < BATCH_SIZE && !batch.is_empty() {
            summary.errors += flush_batch(&mut batch, &mut changed);
        }
        if !summary.aborted {
            // Prune entries that disappeared from disk.
            for (source_id, _state) in existing.into_iter() {
                match self.store.delete_by_source_id(&source_id) {
                    Ok(true) => summary.pruned += 1,
                    Ok(false) => {}
                    Err(err) => {
                        log::warn!("failed to prune {source_id}: {err}");
                        summary.errors += 1;
                    }
                }
            }
        }
        summary.scanned = scanned;
        summary.changed = changed;
        summary
    }

    fn debounce_loop(self: Arc<Self>, rx: Receiver<RawWatchEvent>, pool: Arc<ExtractionPool>) {
        let config = self.config_snapshot();
        let mut debounce_ms = config.debounce_ms as u64;
        let mut debouncer = Debouncer::new(debounce_ms, DEBOUNCE_MAX_ENTRIES);
        let mut reconcile_needed = false;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => {
                    if self.paused.load(Ordering::SeqCst) {
                        debouncer.reset_with_reconcile();
                        reconcile_needed = true;
                        continue;
                    }
                    if let Some(flush) = debouncer.push(event, Instant::now()) {
                        self.apply_flush(&flush, &pool);
                        if flush.reconcile_all {
                            reconcile_needed = true;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    let latest_ms = self.config_snapshot().debounce_ms as u64;
                    if latest_ms != debounce_ms {
                        debounce_ms = latest_ms;
                        debouncer = Debouncer::new(debounce_ms, DEBOUNCE_MAX_ENTRIES);
                        reconcile_needed = true;
                    }
                    if self.paused.load(Ordering::SeqCst) {
                        let _ = debouncer.reset_with_reconcile();
                        reconcile_needed = true;
                        continue;
                    }
                    if let Some(flush) = debouncer.poll_due(Instant::now()) {
                        self.apply_flush(&flush, &pool);
                        if flush.reconcile_all {
                            reconcile_needed = true;
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if reconcile_needed && !self.paused.load(Ordering::SeqCst) {
                reconcile_needed = false;
                let _ = self.send_control(Control::Rescan);
            }
        }
    }

    fn apply_flush(self: &Arc<Self>, flush: &Flush, pool: &Arc<ExtractionPool>) {
        if flush.ops.is_empty() && !flush.reconcile_all {
            return;
        }
        let config = self.config_snapshot();
        let exclusions = self.exclusions.read().unwrap_or_else(|p| p.into_inner()).clone();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst);
        let mut dirty = false;
        for (path, op) in &flush.ops {
            if self.stop.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst) {
                break;
            }
            match op {
                PendingOp::Remove => {
                    if let Err(err) = self.store.delete_subtree(&path_key(path)) {
                        log::warn!("watch delete failed for {}: {err}", path.display());
                    }
                    dirty = true;
                }
                PendingOp::Upsert => {
                    let Some(stat) = walk::stat_path(path) else {
                        let _ = self.store.delete_subtree(&path_key(path));
                        dirty = true;
                        continue;
                    };
                    if (stat.hidden || stat.system) && !config.include_hidden_files {
                        let _ = self.store.delete_subtree(&path_key(&stat.path));
                        dirty = true;
                        continue;
                    }
                    if exclusions.is_excluded(&stat.path, &stat.name, stat.is_dir) {
                        let _ = self.store.delete_subtree(&path_key(&stat.path));
                        dirty = true;
                        continue;
                    }
                    if stat.reparse && !config.follow_links {
                        continue;
                    }
                    if stat.is_dir {
                        let _ = self.crawl_tree(
                            &stat.path,
                            &config,
                            &exclusions,
                            pool,
                            generation,
                            true,
                            false,
                        );
                        dirty = true;
                    } else {
                        self.upsert_single_file(&stat, &config, &exclusions, pool, generation);
                        dirty = true;
                    }
                }
            }
        }
        if dirty || flush.reconcile_all {
            let indexed = self.store.count_entries().unwrap_or(0);
            let content = self.store.count_content_entries().unwrap_or(0);
            let now_secs = (crate::store::now_ms() / 1000).max(0) as u64;
            self.update_status(false, |s| {
                s.indexed_documents = indexed;
                s.content_documents = content;
                s.pending_documents = pool.pending() as u64;
                s.last_updated_unix = Some(now_secs);
                s.db_size_bytes = self.store.disk_size_bytes();
                if s.state == IndexState::Ready {
                    s.message = None;
                }
            });
        }
    }

    fn upsert_single_file(
        &self,
        stat: &FsEntry,
        config: &IndexingConfig,
        exclusions: &Exclusions,
        pool: &Arc<ExtractionPool>,
        generation: i64,
    ) {
        if exclusions.is_excluded(&stat.path, &stat.name, false) {
            return;
        }
        let source_id = path_key(&stat.path);
        let state = self.store.lookup_state(&source_id).ok().flatten();
        let unchanged = state.as_ref().is_some_and(|s| {
            s.modified_ms == stat.modified_ms
                && s.size == Some(stat.size)
                && s.extract_status.as_deref() != Some("pending")
        });
        if unchanged {
            return;
        }
        let ext = stat
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let options = ExtractOptions::from_indexing(config);
        let flags = flags_for(stat);
        let mut rec = build_record(stat, generation, config, flags);
        let (status, job) = extraction_plan(stat, &ext, config, &options);
        rec.extract_status = Some(status.to_string());
        match self.store.upsert_entry(&rec) {
            Ok(id) => {
                if job.is_some() {
                    pool.submit(ExtractJob {
                        id,
                        path: stat.path.clone(),
                        ext,
                        size: stat.size,
                        options,
                    });
                }
            }
            Err(err) => log::warn!("watch upsert failed for {}: {err}", stat.path.display()),
        }
    }

    // -------------------------------------------------------------------------------------
    // Test / tooling helpers
    // -------------------------------------------------------------------------------------

    pub fn wait_for_state(&self, state: IndexState, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.status().state == state {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait_until_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.status();
            if status.state == IndexState::Ready && status.pending_documents == 0 {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

struct CrawlSummary {
    scanned: u64,
    changed: u64,
    pruned: usize,
    errors: u64,
    aborted: bool,
}

impl Default for CrawlSummary {
    fn default() -> Self {
        Self {
            scanned: 0,
            changed: 0,
            pruned: 0,
            errors: 0,
            aborted: false,
        }
    }
}

fn records_len(records: &[EntryRecord]) -> u64 {
    records.len() as u64
}

fn flags_for(entry: &FsEntry) -> i64 {
    let mut flags = 0i64;
    if entry.hidden {
        flags |= 1;
    }
    if entry.system {
        flags |= 2;
    }
    if entry.cloud_placeholder {
        flags |= 4;
    }
    if entry.reparse {
        flags |= 8;
    }
    flags
}

fn build_record(
    entry: &FsEntry,
    generation: i64,
    _config: &IndexingConfig,
    flags: i64,
) -> EntryRecord {
    let path = display_path(&entry.path);
    let source_id = path_key(&entry.path);
    EntryRecord::filesystem(
        &path,
        source_id,
        &entry.name,
        entry.is_dir,
        entry.size,
        entry.created_ms,
        entry.modified_ms,
        flags,
        Some(generation),
    )
}

fn extraction_plan(
    entry: &FsEntry,
    ext: &str,
    config: &IndexingConfig,
    options: &ExtractOptions,
) -> (&'static str, Option<()>) {
    if !config.index_content {
        return ("skipped", None);
    }
    if entry.is_dir || !extract::can_extract_ext(ext) {
        return ("unsupported", None);
    }
    if entry.cloud_placeholder {
        // Never hydrate cloud-only placeholders during indexing (parity §4.3).
        return ("skipped", None);
    }
    if entry.size > options.max_file_bytes {
        return ("too_large", None);
    }
    ("pending", Some(()))
}

/// Resolve the roots to index: configured non-empty list (existing dirs only) or the user's
/// profile folders. Deduplicated case-insensitively.
pub fn resolved_roots(config: &IndexingConfig) -> Vec<PathBuf> {
    let candidates: Vec<PathBuf> = if config.roots.iter().any(|r| !r.trim().is_empty()) {
        config
            .roots
            .iter()
            .map(|r| r.trim())
            .filter(|r| !r.is_empty())
            .map(expand_env_path)
            .collect()
    } else {
        paths::default_index_roots()
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for path in candidates {
        if !path.is_dir() {
            continue;
        }
        let key = path_key(&path);
        if seen.insert(key) {
            out.push(path);
        }
    }
    out
}

fn expand_env_path(raw: &str) -> PathBuf {
    let mut expanded = raw.to_string();
    if let Some(rest) = expanded.strip_prefix("~/").or_else(|| expanded.strip_prefix("~\\")) {
        if let Some(profile) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            expanded = format!("{}\\{}", profile.to_string_lossy(), rest);
        }
    }
    for var in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "OneDrive"] {
        if let Some(value) = std::env::var_os(var) {
            let token = format!("%{var}%");
            if expanded.to_ascii_uppercase().contains(&token) {
                let replacement = value.to_string_lossy();
                let idx = expanded.to_ascii_uppercase().find(&token).unwrap_or(0);
                expanded.replace_range(idx..idx + token.len(), &replacement);
            }
        }
    }
    PathBuf::from(expanded)
}

/// Limits constants re-exported for tests/docs.
pub const _LIMITS_CHECK: usize = limits::PDF_MAX_PAGES;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::searcher::FileIndexProvider;
    use crate::query::ParsedQuery;
    use crate::provider::ProviderQueryOptions;
    use std::fs;

    fn test_config(root: &Path, content: bool) -> IndexingConfig {
        IndexingConfig {
            enabled: true,
            index_content: content,
            roots: vec![root.to_string_lossy().to_string()],
            watch_changes: true,
            reconcile_interval_secs: 0,
            ..IndexingConfig::default()
        }
    }

    fn wait_search<F: Fn(&FileIndexProvider) -> bool>(provider: &FileIndexProvider, timeout: Duration, check: F) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if check(provider) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn search(provider: &FileIndexProvider, config: &crate::config::AppConfig, query: &str) -> Vec<crate::model::ResultItem> {
        let parsed = ParsedQuery::parse(query);
        let sq = crate::engine::search_query_from_parsed(&parsed, 20);
        provider
            .search(&sq, config, &ProviderQueryOptions { limit: Some(20), ..Default::default() })
            .unwrap()
            .items
    }

    #[test]
    fn crawl_indexes_files_folders_metadata_and_content() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("report.txt"), "quarterly budget notes").unwrap();
        fs::write(root.join("sub").join("data.csv"), "a,b\n1,2\n").unwrap();
        fs::write(root.join("img.png"), [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        fs::write(root.join("nodename.txt"), "secret").unwrap();
        let mut cfg = test_config(&root, true);
        cfg.excluded_paths = vec![root.join("nodename.txt").to_string_lossy().to_string()];

        let store_dir = tempfile::tempdir().unwrap();
        let store = Arc::new(IndexStore::open(store_dir.path().join("index.db")).unwrap());
        let service = IndexService::new(store.clone(), cfg.clone(), Some(store_dir.path().to_path_buf()));
        service.start().unwrap();
        assert!(service.wait_until_idle(Duration::from_secs(10)), "status: {:?}", service.status());

        let status = service.status();
        assert_eq!(status.state, IndexState::Ready);
        assert!(status.indexed_documents >= 4, "status {status:?}");
        assert!(status.watcher_active);
        assert_eq!(status.root_count, 1);
        assert!(status.last_full_scan_unix.is_some());

        let provider = FileIndexProvider::new(store.clone());
        let app_config = crate::config::AppConfig::default();
        let hits = search(&provider, &app_config, "budget");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "report.txt");
        assert!(hits[0].snippet.as_deref().unwrap_or("").contains("budget"));
        assert!(!search(&provider, &app_config, "secret").iter().any(|i| i.title == "nodename.txt"));
        let folder = search(&provider, &app_config, "kind:folder sub");
        assert_eq!(folder.len(), 1);
        let csv = search(&provider, &app_config, "kind:spreadsheet data");
        assert_eq!(csv.len(), 1);
        service.stop();
        assert_eq!(service.status().state, IndexState::Stopped);
    }

    #[test]
    fn watch_changes_apply_upserts_modifies_renames_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("watched");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("existing.txt"), "initial").unwrap();
        let cfg = test_config(&root, true);
        let store_dir = tempfile::tempdir().unwrap();
        let store = Arc::new(IndexStore::open(store_dir.path().join("index.db")).unwrap());
        let service = IndexService::new(store.clone(), cfg, Some(store_dir.path().to_path_buf()));
        service.start().unwrap();
        assert!(service.wait_until_idle(Duration::from_secs(10)));
        let provider = FileIndexProvider::new(store.clone());
        let app_config = crate::config::AppConfig::default();
        assert_eq!(search(&provider, &app_config, "existing").len(), 1);

        fs::write(root.join("fresh.txt"), "brand new controlled token").unwrap();
        assert!(
            wait_search(&provider, Duration::from_secs(8), |p| {
                search(p, &app_config, "controlled").iter().any(|i| i.title == "fresh.txt")
            }),
            "watcher did not index new file"
        );

        fs::write(root.join("fresh.txt"), "updated mention zebracorn").unwrap();
        assert!(
            wait_search(&provider, Duration::from_secs(8), |p| {
                search(p, &app_config, "zebracorn").iter().any(|i| i.title == "fresh.txt")
            }),
            "watcher did not re-extract modified file"
        );

        fs::rename(root.join("fresh.txt"), root.join("moved.txt")).unwrap();
        assert!(
            wait_search(&provider, Duration::from_secs(8), |p| {
                let hits = search(p, &app_config, "zebracorn");
                hits.len() == 1 && hits[0].title == "moved.txt"
            }),
            "watcher did not handle rename"
        );

        fs::remove_file(root.join("moved.txt")).unwrap();
        assert!(
            wait_search(&provider, Duration::from_secs(8), |p| {
                search(p, &app_config, "zebracorn").is_empty()
            }),
            "watcher did not remove deleted file"
        );
        service.stop();
    }

    #[test]
    fn engine_end_to_end_with_files_provider() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("budget.txt"), "quarterly budget report body").unwrap();
        fs::write(root.join("report.pdf"), b"%PDF-1.4 not a real pdf").unwrap();
        let cfg = test_config(&root, true);
        let store_dir = tempfile::tempdir().unwrap();
        let store = Arc::new(IndexStore::open(store_dir.path().join("index.db")).unwrap());
        let service = IndexService::new(store.clone(), cfg, Some(store_dir.path().to_path_buf()));
        service.start().unwrap();
        assert!(service.wait_until_idle(Duration::from_secs(10)), "status: {:?}", service.status());
        service.stop();

        let mut engine = crate::engine::SearchEngine::new();
        engine.register(Box::new(FileIndexProvider::new(store.clone())));
        let app_config = crate::config::AppConfig::default();
        let resp = engine.search(7, "budget", &app_config);
        assert_eq!(resp.request_id, 7);
        assert!(resp.items.iter().any(|i| i.title == "budget.txt"));
        assert!(resp.top_hit_id.is_some());
        assert_eq!(resp.items[0].badge.as_deref(), Some("Top Hit"));
        assert!(!resp.facets.is_empty());
        assert!(!resp.sections.is_empty());
        assert!(resp.items.iter().any(|i| i.snippet.is_some() || i.metadata.contains_key("path")));

        let pdf = engine.search(8, "kind:pdf", &app_config);
        assert_eq!(pdf.items.len(), 1);
        assert_eq!(pdf.items[0].title, "report.pdf");
        assert_eq!(pdf.items[0].metadata.get("kind").map(String::as_str), Some("pdf"));

        let warned = engine.search(9, "date:not-a-date budget", &app_config);
        assert!(!warned.warnings.is_empty(), "expected diagnostics for invalid date");
        assert!(warned.items.iter().any(|i| i.title == "budget.txt"));
    }

    #[test]
    fn pause_resume_and_rebuild_work() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("one.txt"), "alpha").unwrap();
        let cfg = test_config(&root, true);
        let store_dir = tempfile::tempdir().unwrap();
        let store = Arc::new(IndexStore::open(store_dir.path().join("index.db")).unwrap());
        let service = IndexService::new(store.clone(), cfg, Some(store_dir.path().to_path_buf()));
        service.start().unwrap();
        assert!(service.wait_until_idle(Duration::from_secs(10)));

        service.pause(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while service.status().state != IndexState::Paused && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(service.status().state, IndexState::Paused);
        assert!(service.status().paused);

        service.pause(false);
        assert!(service.wait_until_idle(Duration::from_secs(10)), "status {:?}", service.status());
        assert_eq!(service.status().state, IndexState::Ready);

        fs::write(root.join("two.txt"), "beta").unwrap();
        service.request_rebuild().unwrap();
        assert!(service.wait_until_idle(Duration::from_secs(10)));
        let provider = FileIndexProvider::new(store.clone());
        let app_config = crate::config::AppConfig::default();
        assert_eq!(search(&provider, &app_config, "alpha").len(), 1);
        assert_eq!(search(&provider, &app_config, "beta").len(), 1);
        service.stop();
    }
}
