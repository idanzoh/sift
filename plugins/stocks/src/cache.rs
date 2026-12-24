//! In-memory quote cache with a fresh TTL, an offline stale window and optional on-disk
//! persistence under the plugin `dataDir`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::quote::Quote;

/// Quotes younger than this are served without touching the network.
pub const FRESH_TTL_SECS: u64 = 60;
/// Quotes up to this age may be served (marked stale) when the network is unavailable.
pub const STALE_MAX_AGE_SECS: u64 = 24 * 60 * 60;
const MAX_PERSISTED_ENTRIES: usize = 300;
const CACHE_FILE: &str = "quotes-cache.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    fetched_at: u64,
    quote: Quote,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, CacheEntry>,
}

pub struct QuoteCache {
    entries: HashMap<String, CacheEntry>,
    file: Option<PathBuf>,
    dirty: bool,
}

impl Default for QuoteCache {
    fn default() -> Self {
        Self::new()
    }
}

impl QuoteCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            file: None,
            dirty: false,
        }
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Point the cache at a writable directory and load any persisted quotes from it.
    pub fn attach_data_dir(&mut self, dir: &Path) {
        self.file = Some(dir.join(CACHE_FILE));
        self.load();
    }

    fn load(&mut self) {
        let Some(path) = self.file.clone() else {
            return;
        };
        let Ok(text) = fs::read_to_string(&path) else {
            return;
        };
        match serde_json::from_str::<CacheFile>(&text) {
            Ok(file) => {
                self.entries = file.entries;
            }
            Err(err) => {
                eprintln!("[stocks] ignoring unreadable quote cache at {}: {err}", path.display());
            }
        }
    }

    /// A quote fetched less than [`FRESH_TTL_SECS`] ago.
    pub fn fresh(&self, key: &str, now: u64) -> Option<&Quote> {
        let entry = self.entries.get(key)?;
        (now.saturating_sub(entry.fetched_at) <= FRESH_TTL_SECS).then_some(&entry.quote)
    }

    /// A quote old enough to need a refresh but still within [`STALE_MAX_AGE_SECS`].
    pub fn stale(&self, key: &str, now: u64) -> Option<&Quote> {
        let entry = self.entries.get(key)?;
        (now.saturating_sub(entry.fetched_at) <= STALE_MAX_AGE_SECS).then_some(&entry.quote)
    }

    pub fn insert(&mut self, key: &str, quote: Quote, now: u64) {
        self.entries.insert(
            key.to_string(),
            CacheEntry {
                fetched_at: now,
                quote,
            },
        );
        self.dirty = true;
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let removed = self.entries.remove(key).is_some();
        if removed {
            self.dirty = true;
        }
        removed
    }

    /// Persist the cache (pruning expired entries and bounding its size). Failures are logged to
    /// stderr and never abort a query.
    pub fn save(&mut self, now: u64) {
        if !self.dirty {
            return;
        }
        let Some(path) = self.file.clone() else {
            return;
        };
        self.dirty = false;
        self.entries
            .retain(|_, entry| now.saturating_sub(entry.fetched_at) <= STALE_MAX_AGE_SECS);
        if self.entries.len() > MAX_PERSISTED_ENTRIES {
            let mut by_age: Vec<(String, u64)> = self
                .entries
                .iter()
                .map(|(key, entry)| (key.clone(), entry.fetched_at))
                .collect();
            by_age.sort_by_key(|(_, fetched_at)| *fetched_at);
            let drop_count = self.entries.len() - MAX_PERSISTED_ENTRIES;
            for (key, _) in by_age.into_iter().take(drop_count) {
                self.entries.remove(&key);
            }
        }
        let file = CacheFile {
            version: 1,
            entries: self.entries.clone(),
        };
        let write = || -> Result<(), String> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
            }
            let text = serde_json::to_string(&file).map_err(|e| format!("serializing cache: {e}"))?;
            let tmp = path.with_extension("json.tmp");
            fs::write(&tmp, text).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
            fs::rename(&tmp, &path).map_err(|e| format!("replacing {}: {e}", path.display()))
        };
        if let Err(err) = write() {
            eprintln!("[stocks] could not persist quote cache: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(symbol: &str, price: f64) -> Quote {
        Quote {
            symbol: symbol.into(),
            name: None,
            exchange: None,
            currency: "USD".into(),
            price,
            change: 0.0,
            change_percent: 0.0,
            previous_close: Some(price),
            day_high: None,
            day_low: None,
            fifty_two_week_high: None,
            fifty_two_week_low: None,
            volume: None,
            market_cap: None,
            sparkline: Vec::new(),
            updated_at: None,
            stale: false,
            source: "Yahoo Finance".into(),
            url: None,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sift-stocks-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_window_is_sixty_seconds() {
        let mut cache = QuoteCache::new();
        cache.insert("NVDA", quote("NVDA", 100.0), 1_000);
        assert!(cache.fresh("NVDA", 1_000).is_some());
        assert!(cache.fresh("NVDA", 1_060).is_some());
        assert!(cache.fresh("NVDA", 1_061).is_none());
        assert!(cache.stale("NVDA", 1_061).is_some());
        assert!(cache.fresh("AAPL", 1_000).is_none());
    }

    #[test]
    fn stale_window_is_twenty_four_hours() {
        let mut cache = QuoteCache::new();
        cache.insert("NVDA", quote("NVDA", 100.0), 1_000);
        assert!(cache.stale("NVDA", 1_000 + STALE_MAX_AGE_SECS).is_some());
        assert!(cache.stale("NVDA", 1_001 + STALE_MAX_AGE_SECS).is_none());
    }

    #[test]
    fn remove_drops_entry() {
        let mut cache = QuoteCache::new();
        cache.insert("ZZZZ", quote("ZZZZ", 1.0), 10);
        assert!(cache.remove("ZZZZ"));
        assert!(!cache.remove("ZZZZ"));
        assert!(cache.fresh("ZZZZ", 10).is_none());
    }

    #[test]
    fn persists_and_reloads_from_data_dir() {
        let dir = temp_dir("persist");
        let mut cache = QuoteCache::new();
        cache.attach_data_dir(&dir);
        cache.insert("NVDA", quote("NVDA", 123.45), 5_000);
        cache.insert("OLD", quote("OLD", 1.0), 10);
        cache.save(5_000 + STALE_MAX_AGE_SECS - 400);

        let raw = fs::read_to_string(dir.join(CACHE_FILE)).unwrap();
        assert!(!raw.contains("\"OLD\""), "expired entries are pruned on save");
        let mut reloaded = QuoteCache::new();
        reloaded.attach_data_dir(&dir);
        let loaded = reloaded.fresh("NVDA", 5_030).expect("fresh after reload");
        assert_eq!(loaded.price, 123.45);
        assert_eq!(loaded.symbol, "NVDA");
        assert!(reloaded.stale("OLD", 20).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_cache_file_is_ignored() {
        let dir = temp_dir("corrupt");
        fs::write(dir.join(CACHE_FILE), "{ not json").unwrap();
        let mut cache = QuoteCache::new();
        cache.attach_data_dir(&dir);
        assert!(cache.fresh("NVDA", 0).is_none());
        cache.insert("NVDA", quote("NVDA", 1.0), 0);
        assert!(cache.fresh("NVDA", 0).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_is_a_noop_without_data_dir_or_changes() {
        let mut cache = QuoteCache::new();
        cache.save(10);
        assert!(cache.file_path().is_none());
    }
}
