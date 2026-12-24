//! Read-only index benchmark / smoke probe used for SPOT-5 verification.
//!
//! Usage:
//!   cargo run -p sift-core --release --example index_bench -- <root> <data_dir> [content=1] [timeout_secs=300]
//!
//! Opens (or creates) `<data_dir>/index.db` with `watch_changes` disabled, crawls `<root>` once,
//! waits for extraction, then runs repeated queries and prints a JSON report to stdout. It never
//! modifies files under `<root>`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use sift_core::config::{AppConfig, IndexingConfig};
use sift_core::provider::{IndexState, ProviderQueryOptions};
use sift_core::query::ParsedQuery;
use sift_core::{search_query_from_parsed, FileIndexProvider, IndexService, IndexStore};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: index_bench <root> <data_dir> [content=1] [timeout_secs=300]");
        std::process::exit(64);
    }
    let root = PathBuf::from(&args[1]);
    let data_dir = PathBuf::from(&args[2]);
    let content = args.get(3).map(|v| v != "0").unwrap_or(true);
    let timeout_secs: u64 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(300);
    if !root.is_dir() {
        eprintln!("root is not a directory: {}", root.display());
        std::process::exit(66);
    }
    std::fs::create_dir_all(&data_dir).expect("create data dir");
    let db_path = data_dir.join("index.db");
    let store = Arc::new(IndexStore::open(&db_path).expect("open index store"));
    let config = IndexingConfig {
        enabled: true,
        index_content: content,
        roots: vec![root.to_string_lossy().to_string()],
        watch_changes: false,
        reconcile_interval_secs: 0,
        ..IndexingConfig::default()
    };
    let service = IndexService::new(store.clone(), config, Some(data_dir.clone()));
    let started = Instant::now();
    service.start().expect("start indexer");
    let ready = service.wait_until_idle(Duration::from_secs(timeout_secs));
    let elapsed = started.elapsed();
    let status = service.status();
    if !ready {
        eprintln!("indexer did not finish in {timeout_secs}s: {status:?}");
    }

    let provider = FileIndexProvider::new(store.clone());
    let app_config = AppConfig::default();
    let queries = [
        "re",
        "doc",
        "report",
        "kind:pdf",
        "the",
        "invoice OR budget",
        "-budget report",
        "modified:this year",
        "size:>1kb",
    ];
    let mut results = Vec::new();
    for query in queries {
        let parsed = ParsedQuery::parse(query);
        let sq = search_query_from_parsed(&parsed, 20);
        let options = ProviderQueryOptions {
            offset: 0,
            limit: Some(20),
            category: None,
        };
        let _ = provider.search(&sq, &app_config, &options);
        let mut samples_us: Vec<f64> = Vec::new();
        let mut hits = 0usize;
        let mut top_titles: Vec<String> = Vec::new();
        for _ in 0..25 {
            let t0 = Instant::now();
            let out = provider
                .search(&sq, &app_config, &options)
                .expect("provider search");
            samples_us.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
            hits = out.items.len();
            if top_titles.is_empty() {
                top_titles = out.items.iter().take(3).map(|i| i.title.clone()).collect();
            }
        }
        samples_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pick = |q: f64| -> f64 {
            let idx = ((samples_us.len() as f64 - 1.0) * q).round() as usize;
            samples_us[idx] / 1000.0
        };
        results.push(json!({
            "query": query,
            "hits": hits,
            "p50Ms": round3(pick(0.5)),
            "p95Ms": round3(pick(0.95)),
            "maxMs": round3(samples_us[samples_us.len() - 1] / 1000.0),
            "top": top_titles,
        }));
    }

    let report = json!({
        "root": root.display().to_string(),
        "contentIndexing": content,
        "finished": ready,
        "state": status.state,
        "elapsedMs": elapsed.as_millis() as u64,
        "indexedDocuments": status.indexed_documents,
        "contentDocuments": status.content_documents,
        "scannedDocuments": status.scanned_documents,
        "errors": status.errors,
        "dbSizeBytes": store.disk_size_bytes(),
        "scanThroughputDocsPerSec": if elapsed.as_secs_f64() > 0.0 {
            round3(status.indexed_documents as f64 / elapsed.as_secs_f64())
        } else { 0.0 },
        "queries": results,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    service.stop();
    if status.state != IndexState::Ready {
        std::process::exit(2);
    }
    let _ = Path::new(&db_path);
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
