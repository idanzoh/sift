//! SQLite FTS5 store for the local file/content index (parity §4.2).
//!
//! One writer connection is serialized behind a mutex; reads check out short-lived WAL
//! connections from a small pool so searches never block the indexer's writes. Schema migrations
//! are forward-only and transactional; `meta.schema_version` tracks the applied version.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::kind::{category_for_kind, kind_label, kind_or_other};
use crate::model::ResultCategory;
use crate::text::{fts_content_document, fts_name_document, fts_name_document as name_doc, fold};

pub const SCHEMA_VERSION: u32 = 1;
const MAX_READER_CONNECTIONS: usize = 4;
const FTS_CONTENT_DOC_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Forward-only migrations; index `i` upgrades schema version `i` to `i + 1`.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE entries (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    category TEXT NOT NULL,
    source TEXT NOT NULL,
    source_id TEXT NOT NULL,
    path TEXT,
    name TEXT NOT NULL,
    name_folded TEXT NOT NULL,
    name_tokens TEXT NOT NULL,
    alias_tokens TEXT NOT NULL DEFAULT '',
    ext TEXT,
    size INTEGER,
    created_ms INTEGER,
    modified_ms INTEGER,
    opened_ms INTEGER,
    volume_guid TEXT,
    file_id INTEGER,
    metadata TEXT NOT NULL DEFAULT '{}',
    tags TEXT NOT NULL DEFAULT '[]',
    ocr_text TEXT,
    extracted_text TEXT,
    extract_status TEXT,
    flags INTEGER NOT NULL DEFAULT 0,
    indexed_at_ms INTEGER,
    last_seen_gen INTEGER,
    UNIQUE(source, source_id)
);
CREATE INDEX idx_entries_kind ON entries(kind);
CREATE INDEX idx_entries_category ON entries(category);
CREATE INDEX idx_entries_ext ON entries(ext);
CREATE INDEX idx_entries_modified ON entries(modified_ms);
CREATE INDEX idx_entries_name_folded ON entries(name_folded);
CREATE INDEX idx_entries_source_id ON entries(source, source_id);

CREATE VIRTUAL TABLE names_fts USING fts5(
    name_tokens,
    aliases,
    content='',
    contentless_delete=1,
    tokenize="unicode61 remove_diacritics 2",
    prefix='2 3'
);
CREATE VIRTUAL TABLE names_trgm USING fts5(
    name_folded,
    content='',
    contentless_delete=1,
    tokenize="trigram"
);
CREATE VIRTUAL TABLE content_fts USING fts5(
    body_tokens,
    content='',
    contentless_delete=1,
    tokenize="unicode61 remove_diacritics 2"
);

CREATE TABLE usage (
    entry_key TEXT PRIMARY KEY,
    kind TEXT,
    open_count INTEGER NOT NULL DEFAULT 0,
    last_used_ms INTEGER,
    decayed_score REAL NOT NULL DEFAULT 0
);
CREATE INDEX idx_usage_last_used ON usage(last_used_ms);

CREATE TABLE query_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    text TEXT NOT NULL,
    submitted_at_ms INTEGER NOT NULL
);

CREATE TABLE exclusions (
    id INTEGER PRIMARY KEY,
    path TEXT UNIQUE NOT NULL,
    is_default INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE watched_roots (
    id INTEGER PRIMARY KEY,
    path TEXT UNIQUE NOT NULL,
    volume_guid TEXT,
    recursive INTEGER NOT NULL DEFAULT 1,
    enabled INTEGER NOT NULL DEFAULT 1
);
"#];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRecord {
    pub source: String,
    pub source_id: String,
    pub path: Option<String>,
    pub name: String,
    pub kind: String,
    pub category: String,
    pub ext: Option<String>,
    pub size: Option<u64>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
    pub opened_ms: Option<i64>,
    pub metadata: String,
    pub tags: String,
    pub extracted_text: Option<String>,
    pub extract_status: Option<String>,
    pub flags: i64,
    pub last_seen_gen: Option<i64>,
    pub name_tokens: String,
    pub alias_tokens: String,
}

impl EntryRecord {
    /// Build a filesystem entry record from crawl metadata. `name_tokens` is computed here.
    #[allow(clippy::too_many_arguments)]
    pub fn filesystem(
        path: &str,
        source_id: String,
        name: &str,
        is_dir: bool,
        size: u64,
        created_ms: Option<i64>,
        modified_ms: Option<i64>,
        flags: i64,
        last_seen_gen: Option<i64>,
    ) -> Self {
        let ext = if is_dir {
            None
        } else {
            Path::new(name)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .filter(|e| !e.is_empty())
        };
        let kind = if is_dir {
            "folder".to_string()
        } else {
            kind_or_other(ext.as_deref()).to_string()
        };
        let category = category_for_kind(&kind).as_str().to_string();
        let name_tokens = fts_name_document(name);
        Self {
            source: "filesystem".into(),
            source_id,
            path: Some(path.to_string()),
            name: name.to_string(),
            kind,
            category,
            ext,
            size: Some(size),
            created_ms,
            modified_ms,
            opened_ms: None,
            metadata: "{}".into(),
            tags: "[]".into(),
            extracted_text: None,
            extract_status: None,
            flags,
            last_seen_gen,
            name_tokens,
            alias_tokens: String::new(),
        }
    }

    /// Refresh kind/category/folded/token columns after extraction metadata changed.
    pub fn refresh_derived(&mut self) {
        self.name_tokens = name_doc(&self.name);
    }

    pub fn name_folded(&self) -> String {
        fold(&self.name)
    }
}

/// Lightweight row fetched during candidate retrieval (never includes `extracted_text`).
#[derive(Debug, Clone)]
pub struct EntryRow {
    pub id: i64,
    pub kind: String,
    pub category: String,
    pub source: String,
    pub source_id: String,
    pub path: Option<String>,
    pub name: String,
    pub name_folded: String,
    pub name_tokens: String,
    pub alias_tokens: String,
    pub ext: Option<String>,
    pub size: Option<u64>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
    pub opened_ms: Option<i64>,
    pub metadata: String,
    pub tags: String,
    pub extract_status: Option<String>,
}

impl EntryRow {
    pub fn result_category(&self) -> ResultCategory {
        ResultCategory::parse(&self.category).unwrap_or(ResultCategory::File)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryState {
    pub id: i64,
    pub source_id: String,
    pub modified_ms: Option<i64>,
    pub size: Option<u64>,
    pub extract_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    pub source_id: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub kind_label: String,
    pub size: Option<u64>,
    pub modified_ms: Option<i64>,
    pub last_used_ms: Option<i64>,
}

pub struct IndexStore {
    path: PathBuf,
    write: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
}

impl std::fmt::Debug for IndexStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexStore").field("path", &self.path).finish()
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn apply_pragmas(conn: &Connection) -> CoreResult<()> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(())
}

impl IndexStore {
    /// Open (creating if needed) the index database at `path` and run migrations.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(&path)?;
        apply_pragmas(&conn)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        migrate(&mut conn)?;
        Ok(Self {
            path,
            write: Mutex::new(conn),
            readers: Mutex::new(Vec::new()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn with_reader<R>(&self, f: impl FnOnce(&Connection) -> CoreResult<R>) -> CoreResult<R> {
        let conn = {
            let mut pool = self.readers.lock().unwrap_or_else(|p| p.into_inner());
            pool.pop()
        };
        let conn = match conn {
            Some(conn) => conn,
            None => {
                let conn = Connection::open(&self.path)?;
                apply_pragmas(&conn)?;
                conn.execute_batch("PRAGMA query_only = ON;")?;
                conn
            }
        };
        let result = f(&conn);
        // Return the connection to the pool only when still healthy. Read-only usage cannot
        // corrupt state, but discard after an error to stay safe.
        let healthy = result.is_ok();
        if healthy {
            let mut pool = self.readers.lock().unwrap_or_else(|p| p.into_inner());
            if pool.len() < MAX_READER_CONNECTIONS {
                pool.push(conn);
            }
        } else {
            let _ = conn.close();
        }
        result
    }

    pub fn with_writer<R>(&self, f: impl FnOnce(&mut Connection) -> CoreResult<R>) -> CoreResult<R> {
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut conn)
    }

    pub fn schema_version(&self) -> CoreResult<u32> {
        self.with_reader(|conn| {
            let version: Option<String> = conn
                .query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get(0))
                .optional()?;
            Ok(version.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0))
        })
    }

    pub fn sqlite_version(&self) -> CoreResult<String> {
        self.with_reader(|conn| Ok(conn.query_row("SELECT sqlite_version()", [], |r| r.get(0))?))
    }

    /// Insert or update one entry and its FTS rows. Returns the entry id.
    pub fn upsert_entry(&self, record: &EntryRecord) -> CoreResult<i64> {
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let id = write_entry(&tx, record, now_ms())?;
        tx.commit()?;
        Ok(id)
    }

    /// Batch upsert in a single transaction (crawl path).
    pub fn upsert_batch(&self, records: &[EntryRecord]) -> CoreResult<Vec<i64>> {
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let now = now_ms();
        let mut ids = Vec::with_capacity(records.len());
        for rec in records {
            ids.push(write_entry(&tx, rec, now)?);
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Update extracted content/metadata after an extraction worker finishes.
    pub fn update_content(
        &self,
        id: i64,
        extracted_text: Option<&str>,
        extract_status: &str,
        metadata_json: Option<&str>,
        tags_json: Option<&str>,
        alias_tokens: Option<&str>,
    ) -> CoreResult<()> {
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let name_tokens: Option<String> = tx
            .query_row("SELECT name_tokens FROM entries WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        let Some(name_tokens) = name_tokens else {
            return Ok(());
        };
        let capped_text: Option<String> = extracted_text.map(|t| t.to_string());
        tx.execute(
            "UPDATE entries SET extracted_text = ?1, extract_status = ?2,
                metadata = COALESCE(?3, metadata),
                tags = COALESCE(?4, tags),
                alias_tokens = COALESCE(?5, alias_tokens),
                indexed_at_ms = ?6
             WHERE id = ?7",
            params![capped_text, extract_status, metadata_json, tags_json, alias_tokens, now_ms(), id],
        )?;
        tx.execute("DELETE FROM content_fts WHERE rowid = ?1", params![id])?;
        if let Some(text) = capped_text.as_deref() {
            if !text.is_empty() {
                let tokens = fts_content_document(text, FTS_CONTENT_DOC_MAX_BYTES);
                if !tokens.is_empty() {
                    tx.execute(
                        "INSERT INTO content_fts(rowid, body_tokens) VALUES (?1, ?2)",
                        params![id, tokens],
                    )?;
                }
            }
        }
        if let Some(aliases) = alias_tokens {
            tx.execute("DELETE FROM names_fts WHERE rowid = ?1", params![id])?;
            tx.execute(
                "INSERT INTO names_fts(rowid, name_tokens, aliases) VALUES (?1, ?2, ?3)",
                params![id, name_tokens, aliases],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Look up an existing entry id by source id.
    pub fn id_for_source_id(&self, source_id: &str) -> CoreResult<Option<i64>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id FROM entries WHERE source = 'filesystem' AND source_id = ?1",
                    params![source_id],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    /// Existing crawl state for entries under `root_key` (source_id range scan).
    pub fn states_under_root(&self, root_key: &str) -> CoreResult<HashMap<String, EntryState>> {
        let bounds = source_range_bounds(root_key);
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, source_id, modified_ms, size, extract_status FROM entries
                 WHERE source = 'filesystem' AND source_id >= ?1 AND source_id < ?2",
            )?;
            let rows = stmt.query_map(params![bounds.0, bounds.1], |r| {
                Ok(EntryState {
                    id: r.get(0)?,
                    source_id: r.get(1)?,
                    modified_ms: r.get(2)?,
                    size: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    extract_status: r.get(4)?,
                })
            })?;
            let sep = std::path::MAIN_SEPARATOR;
            let mut map = HashMap::new();
            for row in rows {
                let row = row?;
                let in_root = row.source_id == root_key
                    || row.source_id.starts_with(&format!("{root_key}{sep}"))
                    || row.source_id.starts_with(&format!("{root_key}/"));
                if in_root {
                    map.insert(row.source_id.clone(), row);
                }
            }
            Ok(map)
        })
    }

    /// Display path + preview fields for an indexed filesystem entry.
    pub fn source_meta(
        &self,
        source_id: &str,
    ) -> CoreResult<Option<(String, String, Option<u64>, Option<i64>)>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT path, kind, size, modified_ms FROM entries
                     WHERE source = 'filesystem' AND source_id = ?1",
                    params![source_id],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?.unwrap_or_else(|| source_id.to_string()),
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                            r.get::<_, Option<i64>>(3)?,
                        ))
                    },
                )
                .optional()?)
        })
    }

    pub fn lookup_state(&self, source_id: &str) -> CoreResult<Option<EntryState>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id, source_id, modified_ms, size, extract_status FROM entries
                     WHERE source = 'filesystem' AND source_id = ?1",
                    params![source_id],
                    |r| {
                        Ok(EntryState {
                            id: r.get(0)?,
                            source_id: r.get(1)?,
                            modified_ms: r.get(2)?,
                            size: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                            extract_status: r.get(4)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    /// Delete one entry and its FTS/usage rows.
    pub fn delete_by_source_id(&self, source_id: &str) -> CoreResult<bool> {
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM entries WHERE source = 'filesystem' AND source_id = ?1")?;
            let rows = stmt.query_map(params![source_id], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut deleted = false;
        for id in ids {
            delete_entry_rows(&tx, id)?;
            tx.execute(
                "DELETE FROM entries WHERE id = ?1",
                params![id],
            )?;
            deleted = true;
        }
        tx.execute("DELETE FROM usage WHERE entry_key = ?1", params![source_id])?;
        tx.commit()?;
        Ok(deleted)
    }

    /// Delete an entry (and descendants when it was a folder) by source path key.
    pub fn delete_subtree(&self, root_key: &str) -> CoreResult<usize> {
        let bounds = source_range_bounds(root_key);
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, source_id FROM entries
                 WHERE source = 'filesystem' AND source_id >= ?1 AND source_id < ?2",
            )?;
            let rows = stmt.query_map(params![bounds.0, bounds.1], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let prefix = format!("{root_key}{}", std::path::MAIN_SEPARATOR);
        let prefix_fwd = format!("{root_key}/");
        let mut deleted = 0usize;
        for (id, source_id) in candidates {
            let is_subtree = source_id == root_key
                || source_id.starts_with(&prefix)
                || source_id.starts_with(&prefix_fwd);
            if !is_subtree {
                continue;
            }
            delete_entry_rows(&tx, id)?;
            tx.execute("DELETE FROM entries WHERE id = ?1", params![id])?;
            tx.execute("DELETE FROM usage WHERE entry_key = ?1", params![source_id])?;
            deleted += 1;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Delete entries under `root_key` not seen in `generation`.
    pub fn prune_stale_under_root(&self, root_key: &str, generation: i64) -> CoreResult<usize> {
        let bounds = source_range_bounds(root_key);
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, source_id FROM entries
                 WHERE source = 'filesystem' AND source_id >= ?1 AND source_id < ?2
                   AND (last_seen_gen IS NULL OR last_seen_gen != ?3)",
            )?;
            let rows = stmt.query_map(params![bounds.0, bounds.1, generation], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let prefix = format!("{root_key}{}", std::path::MAIN_SEPARATOR);
        let prefix_fwd = format!("{root_key}/");
        let mut deleted = 0usize;
        for (id, source_id) in candidates {
            let in_root = source_id == root_key
                || source_id.starts_with(&prefix)
                || source_id.starts_with(&prefix_fwd);
            if !in_root {
                continue;
            }
            delete_entry_rows(&tx, id)?;
            tx.execute("DELETE FROM entries WHERE id = ?1", params![id])?;
            tx.execute("DELETE FROM usage WHERE entry_key = ?1", params![source_id])?;
            deleted += 1;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Remove every indexed entry and FTS posting (rebuild). Usage/history are preserved.
    pub fn clear_entries(&self) -> CoreResult<()> {
        let mut conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM names_fts", [])?;
        tx.execute("DELETE FROM names_trgm", [])?;
        tx.execute("DELETE FROM content_fts", [])?;
        tx.execute("DELETE FROM entries", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn clear_all(&self) -> CoreResult<()> {
        self.clear_entries()?;
        let conn = self.write.lock().unwrap_or_else(|p| p.into_inner());
        conn.execute("DELETE FROM usage", [])?;
        conn.execute("DELETE FROM query_history", [])?;
        Ok(())
    }

    pub fn count_entries(&self) -> CoreResult<u64> {
        self.with_reader(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get::<_, i64>(0))? as u64)
        })
    }

    pub fn count_content_entries(&self) -> CoreResult<u64> {
        self.with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM entries WHERE extract_status = 'ok'",
                [],
                |r| r.get::<_, i64>(0),
            )? as u64)
        })
    }

    /// Total on-disk footprint of the index database (main file + WAL + shared memory).
    pub fn disk_size_bytes(&self) -> u64 {
        let mut total = 0u64;
        let db = self.path.as_os_str().to_string_lossy().to_string();
        for suffix in ["", "-wal", "-shm"] {
            let candidate = format!("{db}{suffix}");
            if let Ok(meta) = fs::metadata(&candidate) {
                total += meta.len();
            }
        }
        total
    }

    pub fn meta_get(&self, key: &str) -> CoreResult<Option<String>> {
        self.with_reader(|conn| {
            Ok(conn
                .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
                .optional()?)
        })
    }

    pub fn meta_set(&self, key: &str, value: &str) -> CoreResult<()> {
        self.with_writer(|conn| {
            conn.execute(
                "INSERT INTO meta(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

    pub fn replace_watched_roots(&self, roots: &[String]) -> CoreResult<()> {
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM watched_roots", [])?;
            for root in roots {
                tx.execute(
                    "INSERT OR IGNORE INTO watched_roots(path) VALUES (?1)",
                    params![root],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn replace_exclusions(&self, exclusions: &[String]) -> CoreResult<()> {
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM exclusions", [])?;
            for path in exclusions {
                tx.execute(
                    "INSERT OR IGNORE INTO exclusions(path, is_default) VALUES (?1, 0)",
                    params![path],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    // -------------------------------------------------------------------------------------
    // Usage / recents / history
    // -------------------------------------------------------------------------------------

    /// Record a usage event (open/reveal/preview/copy) with frecency decay (14-day half-life,
    /// parity F-RES-08 / F-FILE-06).
    pub fn record_usage(
        &self,
        entry_key: &str,
        kind: Option<&str>,
        weight: f64,
        at_ms: i64,
    ) -> CoreResult<()> {
        self.with_writer(|conn| {
            let existing: Option<(f64, Option<i64>)> = conn
                .query_row(
                    "SELECT decayed_score, last_used_ms FROM usage WHERE entry_key = ?1",
                    params![entry_key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let (old_score, last_used) = existing.unwrap_or((0.0, None));
            let decay = match last_used {
                Some(last) if at_ms > last => {
                    let days = (at_ms - last) as f64 / 86_400_000.0;
                    0.5f64.powf(days / 14.0)
                }
                _ => 1.0,
            };
            let new_score = old_score * decay + weight.max(0.0);
            let open_count: i64 = conn
                .query_row(
                    "SELECT open_count FROM usage WHERE entry_key = ?1",
                    params![entry_key],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0)
                + 1;
            conn.execute(
                "INSERT INTO usage(entry_key, kind, open_count, last_used_ms, decayed_score)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(entry_key) DO UPDATE SET
                    kind = COALESCE(excluded.kind, usage.kind),
                    open_count = excluded.open_count,
                    last_used_ms = excluded.last_used_ms,
                    decayed_score = excluded.decayed_score",
                params![entry_key, kind, open_count, at_ms, new_score],
            )?;
            Ok(())
        })
    }

    /// All usage rows: entry_key -> (decayed_score, last_used_ms, open_count).
    pub fn all_usage(&self) -> CoreResult<HashMap<String, (f64, Option<i64>, i64)>> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare("SELECT entry_key, decayed_score, last_used_ms, open_count FROM usage")?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, (r.get::<_, f64>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, i64>(3)?)))
            })?;
            let mut map = HashMap::new();
            for row in rows {
                let (key, value) = row?;
                map.insert(key, value);
            }
            Ok(map)
        })
    }

    /// Recently used entries (from usage, then most recently modified files as fallback).
    pub fn recent_entries(&self, limit: usize) -> CoreResult<Vec<RecentEntry>> {
        let limit = limit.clamp(1, 200) as i64;
        self.with_reader(|conn| {
            let mut out: Vec<RecentEntry> = Vec::new();
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            {
                let mut stmt = conn.prepare(
                    "SELECT e.source_id, e.path, e.name, e.kind, e.size, e.modified_ms, u.last_used_ms
                     FROM usage u JOIN entries e ON e.source_id = u.entry_key AND e.source = 'filesystem'
                     WHERE e.path IS NOT NULL
                     ORDER BY u.last_used_ms DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![limit], |r| {
                    Ok(RecentEntry {
                        source_id: r.get(0)?,
                        path: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        name: r.get(2)?,
                        kind: r.get(3)?,
                        kind_label: String::new(),
                        size: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                        modified_ms: r.get(5)?,
                        last_used_ms: r.get(6)?,
                    })
                })?;
                for row in rows {
                    let mut entry = row?;
                    entry.kind_label = kind_label(&entry.kind).to_string();
                    seen.insert(entry.source_id.clone());
                    out.push(entry);
                }
            }
            if (out.len() as i64) < limit {
                let remaining = limit - out.len() as i64;
                let mut stmt = conn.prepare(
                    "SELECT source_id, path, name, kind, size, modified_ms
                     FROM entries
                     WHERE source = 'filesystem' AND path IS NOT NULL AND modified_ms IS NOT NULL
                     ORDER BY modified_ms DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![remaining * 2], |r| {
                    Ok(RecentEntry {
                        source_id: r.get(0)?,
                        path: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        name: r.get(2)?,
                        kind: r.get(3)?,
                        kind_label: String::new(),
                        size: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                        modified_ms: r.get(5)?,
                        last_used_ms: None,
                    })
                })?;
                for row in rows {
                    if out.len() as i64 >= limit {
                        break;
                    }
                    let mut entry = row?;
                    if seen.contains(&entry.source_id) {
                        continue;
                    }
                    entry.kind_label = kind_label(&entry.kind).to_string();
                    seen.insert(entry.source_id.clone());
                    out.push(entry);
                }
            }
            Ok(out)
        })
    }

    pub fn add_query_history(&self, text: &str, at_ms: i64) -> CoreResult<()> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        self.with_writer(|conn| {
            let tx = conn.transaction()?;
            // Collapse an immediate duplicate (e.g. Enter pressed twice).
            let last: Option<(i64, String)> = tx
                .query_row(
                    "SELECT id, text FROM query_history ORDER BY submitted_at_ms DESC, id DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((last_id, last_text)) = last {
                if last_text == trimmed {
                    tx.execute(
                        "UPDATE query_history SET submitted_at_ms = ?1 WHERE id = ?2",
                        params![at_ms, last_id],
                    )?;
                    tx.commit()?;
                    return Ok(());
                }
            }
            tx.execute(
                "INSERT INTO query_history(text, submitted_at_ms) VALUES (?1, ?2)",
                params![trimmed, at_ms],
            )?;
            tx.execute(
                "DELETE FROM query_history WHERE id NOT IN
                    (SELECT id FROM query_history ORDER BY submitted_at_ms DESC, id DESC LIMIT 200)",
                [],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn query_history(&self, limit: usize) -> CoreResult<Vec<String>> {
        let limit = limit.clamp(1, 500) as i64;
        self.with_reader(|conn| {
            let mut stmt =
                conn.prepare("SELECT text FROM query_history ORDER BY submitted_at_ms DESC, id DESC LIMIT ?1")?;
            let rows = stmt.query_map(params![limit], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
        })
    }

    pub fn clear_query_history(&self) -> CoreResult<()> {
        self.with_writer(|conn| {
            conn.execute("DELETE FROM query_history", [])?;
            Ok(())
        })
    }
}

fn migrate(conn: &mut Connection) -> CoreResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?;
    let current: u32 = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    if current > SCHEMA_VERSION {
        return Err(CoreError::Config(format!(
            "index schema version {current} is newer than supported {SCHEMA_VERSION}"
        )));
    }
    let mut version = current;
    while (version as usize) < MIGRATIONS.len() {
        let migration = MIGRATIONS[version as usize];
        let tx = conn.transaction()?;
        tx.execute_batch(migration)?;
        tx.execute(
            "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![(version + 1).to_string()],
        )?;
        tx.commit()?;
        version += 1;
    }
    Ok(())
}

fn delete_entry_rows(conn: &Connection, id: i64) -> CoreResult<()> {
    conn.execute("DELETE FROM names_fts WHERE rowid = ?1", params![id])?;
    conn.execute("DELETE FROM names_trgm WHERE rowid = ?1", params![id])?;
    conn.execute("DELETE FROM content_fts WHERE rowid = ?1", params![id])?;
    Ok(())
}

fn write_entry(conn: &Connection, rec: &EntryRecord, now: i64) -> CoreResult<i64> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM entries WHERE source = ?1 AND source_id = ?2",
            params![rec.source, rec.source_id],
            |r| r.get(0),
        )
        .optional()?;
    let name_folded = rec.name_folded();
    if let Some(id) = existing {
        delete_entry_rows(conn, id)?;
        conn.execute(
            "UPDATE entries SET
                kind = ?1, category = ?2, path = ?3, name = ?4, name_folded = ?5,
                name_tokens = ?6, alias_tokens = ?7, ext = ?8, size = ?9,
                created_ms = ?10, modified_ms = ?11, opened_ms = ?12,
                metadata = ?13, tags = ?14, extracted_text = ?15, extract_status = ?16,
                flags = ?17, indexed_at_ms = ?18, last_seen_gen = ?19
             WHERE id = ?20",
            params![
                rec.kind,
                rec.category,
                rec.path,
                rec.name,
                name_folded,
                rec.name_tokens,
                rec.alias_tokens,
                rec.ext,
                rec.size.map(|v| v as i64),
                rec.created_ms,
                rec.modified_ms,
                rec.opened_ms,
                rec.metadata,
                rec.tags,
                rec.extracted_text,
                rec.extract_status,
                rec.flags,
                now,
                rec.last_seen_gen,
                id
            ],
        )?;
        insert_fts_rows(conn, id, rec, &name_folded)?;
        Ok(id)
    } else {
        conn.execute(
            "INSERT INTO entries(
                kind, category, source, source_id, path, name, name_folded, name_tokens,
                alias_tokens, ext, size, created_ms, modified_ms, opened_ms, metadata, tags,
                extracted_text, extract_status, flags, indexed_at_ms, last_seen_gen
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
            params![
                rec.kind,
                rec.category,
                rec.source,
                rec.source_id,
                rec.path,
                rec.name,
                name_folded,
                rec.name_tokens,
                rec.alias_tokens,
                rec.ext,
                rec.size.map(|v| v as i64),
                rec.created_ms,
                rec.modified_ms,
                rec.opened_ms,
                rec.metadata,
                rec.tags,
                rec.extracted_text,
                rec.extract_status,
                rec.flags,
                now,
                rec.last_seen_gen
            ],
        )?;
        let id = conn.last_insert_rowid();
        insert_fts_rows(conn, id, rec, &name_folded)?;
        Ok(id)
    }
}

fn insert_fts_rows(conn: &Connection, id: i64, rec: &EntryRecord, name_folded: &str) -> CoreResult<()> {
    conn.execute(
        "INSERT INTO names_fts(rowid, name_tokens, aliases) VALUES (?1, ?2, ?3)",
        params![id, rec.name_tokens, rec.alias_tokens],
    )?;
    conn.execute(
        "INSERT INTO names_trgm(rowid, name_folded) VALUES (?1, ?2)",
        params![id, name_folded],
    )?;
    if let Some(text) = rec.extracted_text.as_deref() {
        if !text.is_empty() {
            let tokens = fts_content_document(text, FTS_CONTENT_DOC_MAX_BYTES);
            if !tokens.is_empty() {
                conn.execute(
                    "INSERT INTO content_fts(rowid, body_tokens) VALUES (?1, ?2)",
                    params![id, tokens],
                )?;
            }
        }
    }
    Ok(())
}

/// Lexicographic bounds covering `root_key` and everything beneath it. Keys use the directory
/// separator; append U+10FFFF to make an exclusive upper bound.
fn source_range_bounds(root_key: &str) -> (String, String) {
    (root_key.to_string(), format!("{root_key}\u{10FFFF}"))
}

/// Normalize a filesystem path into the stable lowercase key stored as `source_id`.
pub fn path_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        text = stripped.to_string();
    }
    while text.len() > 3 && text.ends_with('\\') {
        text.pop();
    }
    text.to_lowercase()
}

/// Normalize display paths by dropping the Windows verbatim prefix.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kind::kind_for_ext;

    fn temp_store() -> (tempfile::TempDir, IndexStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = IndexStore::open(dir.path().join("index").join("index.db")).unwrap();
        (dir, store)
    }

    fn sample_record(path: &str, name: &str, content: Option<&str>) -> EntryRecord {
        let ext = Path::new(name).extension().and_then(|e| e.to_str());
        let kind = kind_or_other(ext);
        let mut rec = EntryRecord::filesystem(
            path,
            path.to_lowercase(),
            name,
            false,
            42,
            Some(1_000),
            Some(2_000),
            0,
            Some(1),
        );
        rec.kind = kind.to_string();
        rec.category = category_for_kind(kind).as_str().to_string();
        rec.ext = ext.map(|e| e.to_ascii_lowercase());
        rec.extracted_text = content.map(|s| s.to_string());
        rec.extract_status = Some(if content.is_some() { "ok".into() } else { "skipped".into() });
        rec
    }

    #[test]
    fn schema_has_fts5_and_trigram_support() {
        let (_dir, store) = temp_store();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let version = store.sqlite_version().unwrap();
        assert!(version.starts_with('3'), "sqlite {version}");
        assert!(kind_for_ext("pdf").is_some());
    }

    #[test]
    fn upsert_search_and_delete_roundtrip() {
        let (_dir, store) = temp_store();
        let rec = sample_record(r"C:\Docs\QuarterlyReport.pdf", "QuarterlyReport.pdf", Some("annual budget total"));
        let id = store.upsert_entry(&rec).unwrap();
        assert_eq!(store.count_entries().unwrap(), 1);
        let found: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT rowid FROM names_fts WHERE names_fts MATCH '\"quarter\"*'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(found, id);
        let content: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT rowid FROM content_fts WHERE content_fts MATCH '\"budget\"'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(content, id);
        let trigram: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT rowid FROM names_trgm WHERE names_trgm MATCH '\"repo\"'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(trigram, id);

        // Update replaces FTS postings instead of duplicating them.
        let mut updated = rec.clone();
        updated.name = "FinalReport.pdf".into();
        updated.name_tokens = fts_name_document(&updated.name);
        updated.extracted_text = Some("changed body".into());
        let id2 = store.upsert_entry(&updated).unwrap();
        assert_eq!(id, id2);
        assert_eq!(store.count_entries().unwrap(), 1);
        let old_count: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM names_fts WHERE names_fts MATCH '\"quarter\"*'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(old_count, 0, "old token removed");
        let old_body: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM content_fts WHERE content_fts MATCH '\"budget\"'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(old_body, 0, "old content removed");

        assert!(store.delete_by_source_id(&path_key(Path::new(r"C:\Docs\QuarterlyReport.pdf"))).unwrap());
        assert_eq!(store.count_entries().unwrap(), 0);
        let names_count: i64 = store
            .with_reader(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM names_fts", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(names_count, 0);
    }

    #[test]
    fn update_content_replaces_body_and_metadata() {
        let (_dir, store) = temp_store();
        let rec = sample_record(r"C:\Docs\notes.txt", "notes.txt", None);
        let id = store.upsert_entry(&rec).unwrap();
        store
            .update_content(id, Some("hello sift"), "ok", Some(r#"{"title":"Notes"}"#), Some(r#"["work"]"#), Some("notes work"))
            .unwrap();
        let count: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM content_fts WHERE content_fts MATCH '\"sift\"'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(count, 1);
        let alias_count: i64 = store
            .with_reader(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM names_fts WHERE names_fts MATCH 'work'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(alias_count, 1);
    }

    #[test]
    fn states_and_prune_stale_under_root() {
        let (_dir, store) = temp_store();
        let root = r"C:\Users\a\Docs";
        let root_key = path_key(Path::new(root));
        let mut r1 = sample_record(r"C:\Users\a\Docs\one.txt", "one.txt", None);
        r1.source_id = path_key(Path::new(r"C:\Users\a\Docs\one.txt"));
        r1.last_seen_gen = Some(5);
        let mut r2 = sample_record(r"C:\Users\a\Docs\sub\two.txt", "two.txt", None);
        r2.source_id = path_key(Path::new(r"C:\Users\a\Docs\sub\two.txt"));
        r2.last_seen_gen = Some(4);
        let mut r3 = sample_record(r"C:\Users\a\Other\three.txt", "three.txt", None);
        r3.source_id = path_key(Path::new(r"C:\Users\a\Other\three.txt"));
        r3.last_seen_gen = Some(4);
        store.upsert_batch(&[r1, r2, r3]).unwrap();

        let states = store.states_under_root(&root_key).unwrap();
        assert_eq!(states.len(), 2);

        let deleted = store.prune_stale_under_root(&root_key, 5).unwrap();
        assert_eq!(deleted, 1, "only stale entry under the root is deleted");
        assert_eq!(store.count_entries().unwrap(), 2);
    }

    #[test]
    fn usage_frecency_and_recents() {
        let (_dir, store) = temp_store();
        let path = r"C:\Docs\budget.xlsx";
        let mut rec = sample_record(path, "budget.xlsx", None);
        rec.source_id = path_key(Path::new(path));
        rec.modified_ms = Some(10_000);
        store.upsert_entry(&rec).unwrap();
        let day = 86_400_000i64;
        store.record_usage(&rec.source_id, Some("spreadsheet"), 1.0, 1_000 * day).unwrap();
        store.record_usage(&rec.source_id, Some("spreadsheet"), 1.0, 1_014 * day).unwrap();
        let usage = store.all_usage().unwrap();
        let (score, last_used, count) = usage.get(&rec.source_id).unwrap();
        // 1.0 decayed by 14 days (half-life) + 1.0 = 1.5
        assert!((score - 1.5).abs() < 1e-6);
        assert_eq!(*last_used, Some(1_014 * day));
        assert_eq!(*count, 2);

        let recent = store.recent_entries(5).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].name, "budget.xlsx");
        assert_eq!(recent[0].kind_label, "Spreadsheet");
    }

    #[test]
    fn query_history_dedupes_and_clears() {
        let (_dir, store) = temp_store();
        store.add_query_history("invoice", 100).unwrap();
        store.add_query_history("invoice", 200).unwrap();
        store.add_query_history("report", 300).unwrap();
        let history = store.query_history(10).unwrap();
        assert_eq!(history, vec!["report", "invoice"]);
        store.clear_query_history().unwrap();
        assert!(store.query_history(10).unwrap().is_empty());
    }

    #[test]
    fn concurrent_readers_see_wal_writes() {
        let (_dir, store) = temp_store();
        let store = std::sync::Arc::new(store);
        let writer_store = store.clone();
        let writer = std::thread::spawn(move || {
            for i in 0..50 {
                let path = format!(r"C:\Docs\file{i}.txt");
                let mut rec = sample_record(&path, &format!("file{i}.txt"), Some("shared body"));
                rec.source_id = path_key(Path::new(&path));
                writer_store.upsert_entry(&rec).unwrap();
            }
        });
        let reader_store = store.clone();
        let reader = std::thread::spawn(move || {
            for _ in 0..50 {
                let _ = reader_store.count_entries().unwrap();
            }
        });
        writer.join().unwrap();
        reader.join().unwrap();
        assert_eq!(store.count_entries().unwrap(), 50);
    }
}
