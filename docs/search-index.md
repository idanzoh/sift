# Search & indexing engine (SPOT-5)

Core implementation: `crates/sift-core` (`store`, `index`, `extract`, `query`, `rank`,
`searcher`, `engine`, `kind`, `text`), wired into the Tauri shell at
`src-tauri/src/{commands,state,lib}.rs`.

## Storage (`%APPDATA%\Sift\index\index.db` or `SIFT_DATA_DIR/index/index.db`)

SQLite (bundled `rusqlite`), WAL mode, one serialized writer + pooled read-only connections.
Schema version 1 (`meta.schema_version`), forward-only migrations. `synchronous=NORMAL`,
`busy_timeout=5000`, `temp_store=MEMORY`.

| Object | Purpose |
| --- | --- |
| `entries` | Canonical file/folder rows: `id`, `kind`, `category`, `source` (`filesystem`), `source_id` (lowercased normalized path), `path`, `name`, `name_folded`, `name_tokens`, `alias_tokens`, `ext`, `size`, `created_ms`, `modified_ms`, `opened_ms`, `metadata` (JSON), `tags` (JSON), `extracted_text`, `ocr_text`, `extract_status`, `flags` (bit 1 hidden, 2 system, 4 cloud placeholder, 8 reparse), `indexed_at_ms`, `last_seen_gen`. Unique `(source, source_id)`; indexes on kind/category/ext/modified/name_folded/source_id. |
| `names_fts` | Contentless FTS5 (`contentless_delete=1`) over `name_tokens` + `aliases` (extracted title/author/tags), `unicode61 remove_diacritics 2`, `prefix='2 3'`. |
| `names_trgm` | Contentless FTS5 trigram table over `name_folded` for substring queries. |
| `content_fts` | Contentless FTS5 over `body_tokens` (extracted text, capped 2 MiB text document). |
| `usage` | Frecency per `entry_key` (source_id): `decayed_score` (14-day half-life), `last_used_ms`, `open_count`, `kind`. |
| `query_history` | Submitted queries (`text`, `submitted_at_ms`), deduplicated newest-first by the store. |
| `exclusions` / `watched_roots` | Mirrors of active exclusion rules and indexed roots for diagnostics. |

## Indexer lifecycle

- `IndexService` owns the store, config snapshot, exclusions, status/listener, and a coordinator
  thread plus a small extraction pool (2–4 workers, queue cap 512).
- **Roots**: `indexing.roots` if non-empty, else `paths::default_index_roots()` (Desktop,
  Documents, Downloads, Pictures, Music, Videos + OneDrive variants; existing dirs only).
- **Crawl**: iterative enumeration (`FindFirstFileExW` fast path on Windows), skips hidden/system
  unless `includeHiddenFiles`, skips default exclusions (`node_modules`, `.git`, `target`, `bin`,
  `obj`, `AppData`, `$Recycle.Bin`, Windows dirs, pagefile/thumbnail caches, app data dir) and
  `excludedPaths`; skips reparse points unless `followLinks`; never reads cloud placeholders.
  Changed/new entries are upserted in batches of 500; stale entries removed after a completed
  crawl; unchanged files are skipped by `(modified_ms, size, extract_status)`.
- **Extraction**: pending files are extracted off the UI path; `update_content` replaces FTS
  content/metadata/tags/aliases. See `docs/extraction-matrix.md`.
- **Live watch**: overlapped `ReadDirectoryChangesW` per root (non-elevated), 64 KiB buffer,
  recursive changes; events debounce for `debounceMs` (default 350 ms, max-delay cap 4x, 20k
  entries) then coalesce into upsert/remove/rename batches. Buffer overflow triggers a reconcile.
  A full reconcile also runs every `reconcileIntervalSecs` (default 900; 0 disables).
- **Controls**: pause (stops crawl scheduling; queued events become a reconcile on resume),
  resume, rescan (diff/reconcile), rebuild (clears entries/FTS, full crawl), stop.
- **Config** additions under `indexing`: `watchChanges`, `followLinks`, `debounceMs`,
  `reconcileIntervalSecs`, `maxContentFileMb`, `maxTextKb`; under `search`: `prefixMatching`,
  `substringMatching`, `pageSize`. Config `version` is 2 (v1 migrates additively).

## Query syntax (`query.rs`, `searcher.rs`)

- Terms: unquoted words; quoted phrases (`"quarterly report"`), escaped quotes. Search-as-you-type
  prefix matching on name/content FTS (`prefixMatching`), substring matching through the trigram
  index (`substringMatching`), bounded Damerau-Levenshtein fuzzy name matching (`fuzzyMatching`).
- Booleans: implicit AND, `OR` or `|`, `NOT` or leading `-`, parentheses; `*` wildcards
  (`*suffix` end-anchored, other patterns substring). Tolerates incomplete queries while typing.
- Filters: `kind:pdf` (aliases/groups from `kind.rs`, e.g. `kind:document`, `kind:folder`,
  `kind:spreadsheet`, `kind:image`, `kind:audio`, `kind:video`, `kind:code`, `kind:archive`),
  `type:` alias, `ext:pdf` (single extension), `in:downloads|documents|desktop|pictures|music|
  videos|onedrive` (or a path prefix), `tag:work`, `name:report`, `contains:budget`.
- Metadata filters: `author:`, `by:`, `title:`, `from:`, `to:`, `keyword:`, `album:`, `genre:`
  (match extracted metadata/tags).
- Dates: `date:`, `modified:`, `created:`, `opened:` with `today`, `yesterday`, `this week`,
  `last week`, `this month`, `last month`, `this year`, `last year`, ISO `YYYY-MM-DD`, `dd/mm/yyyy`,
  comparators (`>`, `>=`, `<`, `<=`, `=`), ranges `a..b`, and unquoted multiword forms
  (`modified:this week`).
- Size: `size:>10mb`, `size:<=500kb`, `size:1mb..5mb` (b/kb/mb/gb/tb, raw bytes).
- Invalid date/size expressions do not fail the search; they produce entries in
  `SearchResponse.warnings`.

## Ranking, Top Hit, facets & sections (`rank.rs`, `engine.rs`)

- Match classes: exact name/token > prefix > substring/trigram > fuzzy > content-only.
- Score = match (0.72) + kind (0.06) + recency (0.10) + frecency (0.10) + content bonus (0.02),
  clamped 0..1; deterministic tie-break by modified time, name, id.
- **Top Hit**: the first non-web item with score ≥ 0.56 is pinned to the front with
  `badge: "Top Hit"` and reported in `topHitId`.
- Facets (`facets: [{id,label,count,category?}]`) combine provider facets with index kind groups;
  sections (`sections: [{id,title,category?,total,shown,hasMore,itemIds}]`) group the current page.
- Paging: `limit`/`offset`/`category` via `SearchOptions`; `totalCandidates` reflects total
  matches; `total_matches` from the provider.
- New search with a newer `requestId` cancels an older in-flight request
  (`cancelled: true`, empty items).

## Model additions (additive, camelCase over IPC)

- `ResultItem.snippet?: string` for content matches.
- `SearchResponse`: `facets`, `sections`, `topHitId?`, `cancelled`, `warnings?`.
- `IndexState`: `"stopped" | "starting" | "scanning" | "ready" | "error" | "paused"`.
- `IndexStatus` (event payload / `get_index_status`):
  `state`, `indexedDocuments`, `pendingDocuments`, `lastUpdatedUnix?`, `message?`,
  `contentDocuments`, `scannedDocuments`, `errors`, `paused`, `rootCount`, `currentRoot?`,
  `dbSizeBytes`, `lastFullScanUnix?`, `watcherActive`, `contentIndexing`.

## Tauri IPC (`src-tauri/src/commands.rs`)

Existing commands keep their signatures (`search(query, requestId)`, `perform_action`,
`get_preview`, `get_config`, `get_runtime_status`, …). New/changed:

| Command | Args | Returns | Notes |
| --- | --- | --- | --- |
| `search_page` | `query: string`, `requestId: number`, `options?: { limit?: number; offset?: number; category?: string }` | `SearchResponse` | Paging / Show More / facet filter. |
| `get_index_status` | — | `IndexStatus` | Current indexer state/counters. |
| `start_indexing` | — | `IndexStatus` (or error) | Starts background indexer. |
| `stop_indexing` | — | `IndexStatus` | Stops indexer and watcher threads. |
| `pause_indexing` | `paused: boolean` | `IndexStatus` | Pauses/resumes crawl scheduling. |
| `rescan_index` | — | `IndexStatus` | Diff/reconcile now. |
| `rebuild_index` | — | `IndexStatus` | Clears index and full-recrawls. |
| `get_recent_items` | `limit?: number` | `ResultItem[]` | For empty-query recents. |
| `set_indexing_config` | `indexing: IndexingConfig` | `IndexStatus` | Sanitizes, saves, reconfigures, emits `config://changed`. |
| `record_item_usage` | `itemId: string`, `action?: string` | `void` | Frecency boost (`open` 1.0, `reveal` 0.6, `copy` 0.5, `preview` 0.4). |
| `record_search_history` | `query: string` | `void` | Dedupes history. |
| `get_search_history` | `limit?: number` | `string[]` | Newest first. |
| `clear_search_history` | — | `void` | Clears history. |

- **Event**: `sift://index-status` carries `IndexStatus` (camelCase), throttled to ~4/s
  during scans and forced on state changes.
- `perform_action` now handles file results: `itemId = "file:<sourceId>"` with actions
  `file.open` (Shell open + usage), `file.reveal` (`explorer /select,` + usage),
  `file.copy-path` (`clip.exe` + usage). Placeholder actions unchanged.
- `get_preview("file:<sourceId>")` returns `PreviewData::File` from the index row.
- Provider registered: `files` (`FileIndexProvider`); `FileIndexProvider::recent(limit)` returns
  recent files for the empty query.

## Frontend handoff (src/lib owner)

`src/lib/types.ts` / `src/lib/ipc.ts` should add `snippet?`, `facets`, `sections`, `topHitId?`,
`cancelled`, `warnings?` to models, the new config fields, `IndexStatus`/`IndexState`, and typed
wrappers for the commands above plus `onIndexStatus` listening to `sift://index-status`.
The model/config Rust types remain the source of truth (`crates/sift-core/src/{model,config,provider}.rs`).
