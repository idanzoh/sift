//! Persisted usage/recent store (`%APPDATA%\Sift\usage.json`, overridable with
//! `SIFT_DATA_DIR`, plus its pre-rename alias) with graceful in-memory fallback when the file is unwritable.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::util::{now_unix, write_json_file};

const USAGE_VERSION: u32 = 1;
const HALF_LIFE_DAYS: f64 = 14.0;
const MAX_ENTRIES: usize = 4000;
const MAX_BOOST: f32 = 0.03;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UsageEntry {
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub last_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct UsageFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, UsageEntry>,
}

/// In-memory usage table with optional persistence. Kept as a plain struct so tests can use
/// temp files or no file at all.
pub struct UsageStore {
    path: Option<PathBuf>,
    data: UsageFile,
    warned: bool,
}

impl UsageStore {
    pub fn in_memory() -> Self {
        Self {
            path: None,
            data: UsageFile {
                version: USAGE_VERSION,
                entries: BTreeMap::new(),
            },
            warned: false,
        }
    }

    pub fn load(path: PathBuf) -> Self {
        let data = crate::util::read_json_file::<UsageFile>(&path)
            .filter(|file| file.version == 0 || file.version == USAGE_VERSION)
            .unwrap_or(UsageFile {
                version: USAGE_VERSION,
                entries: BTreeMap::new(),
            });
        Self {
            path: Some(path),
            data,
            warned: false,
        }
    }

    pub fn record(&mut self, key: &str, now: u64) {
        if key.is_empty() {
            return;
        }
        let entry = self.data.entries.entry(key.to_string()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last_unix = now;
        if self.data.entries.len() > MAX_ENTRIES {
            // Drop the stalest quarter to keep the file small.
            let mut ages: Vec<(String, u64)> = self
                .data
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), v.last_unix))
                .collect();
            ages.sort_by_key(|(_, last)| *last);
            for (k, _) in ages.into_iter().take(MAX_ENTRIES / 4) {
                self.data.entries.remove(&k);
            }
        }
        self.persist();
    }

    fn persist(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        self.data.version = USAGE_VERSION;
        if !write_json_file(path, &self.data) && !self.warned {
            log::warn!(
                "usage store at {} is not writable; keeping usage in memory only",
                path.display()
            );
            self.warned = true;
        }
    }

    /// Decayed score for `key` at `now` (half-life 14 days).
    pub fn decayed(&self, key: &str, now: u64) -> f64 {
        let Some(entry) = self.data.entries.get(key) else {
            return 0.0;
        };
        let age_days = now.saturating_sub(entry.last_unix) as f64 / 86_400.0;
        entry.count as f64 * 0.5f64.powf(age_days / HALF_LIFE_DAYS)
    }

    /// Additive scoring boost in `0.0..=0.03`.
    pub fn boost(&self, key: &str, now: u64) -> f32 {
        let decayed = self.decayed(key, now);
        if decayed <= 0.0 {
            return 0.0;
        }
        ((decayed / (decayed + 2.0)) as f32 * MAX_BOOST).clamp(0.0, MAX_BOOST)
    }

    pub fn count(&self, key: &str) -> u64 {
        self.data.entries.get(key).map(|e| e.count).unwrap_or(0)
    }
}

fn global() -> &'static Mutex<UsageStore> {
    static USAGE: OnceLock<Mutex<UsageStore>> = OnceLock::new();
    USAGE.get_or_init(|| {
        let path = crate::util::data_dir().join("usage.json");
        Mutex::new(UsageStore::load(path))
    })
}

fn lock(mutex: &Mutex<UsageStore>) -> std::sync::MutexGuard<'_, UsageStore> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Record a successful use of `key` (e.g. an app launch) and persist best-effort.
pub fn record(key: &str) {
    lock(global()).record(key, now_unix());
}

/// Usage boost for ranking, `0.0..=0.03`.
pub fn boost(key: &str) -> f32 {
    lock(global()).boost(key, now_unix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frecency_decays_and_boosts_within_cap() {
        let mut store = UsageStore::in_memory();
        let now = 1_700_000_000;
        store.record("app:file:abc", now);
        assert!(store.boost("app:file:abc", now) > 0.0);
        let fresh = store.boost("app:file:abc", now);
        let later = store.boost("app:file:abc", now + 14 * 86_400);
        assert!(later < fresh && later > 0.0);
        assert_eq!(store.boost("unknown", now), 0.0);
        for _ in 0..50 {
            store.record("hot", now);
        }
        assert!(store.boost("hot", now) <= MAX_BOOST + 1e-6);
    }

    #[test]
    fn roundtrips_through_disk_and_survives_corruption() {
        let dir = std::env::temp_dir().join(format!("sift-usage-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage.json");
        {
            let mut store = UsageStore::load(path.clone());
            store.record("setting:display", 1_000);
        }
        let reloaded = UsageStore::load(path.clone());
        assert_eq!(reloaded.count("setting:display"), 1);
        std::fs::write(&path, "{not json").unwrap();
        let recovered = UsageStore::load(path);
        assert_eq!(recovered.count("setting:display"), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
