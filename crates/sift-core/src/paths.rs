//! Well-known on-disk locations for Sift data.
//!
//! Everything lives under `%APPDATA%\Sift` (override with `SIFT_DATA_DIR`, which tests and
//! development shells use to keep their state isolated; the pre-rename environment variable and
//! data folder are still honored and migrated on first launch):
//!
//! ```text
//! %APPDATA%\Sift\
//!   config.json          typed versioned settings
//!   last-position.json   last overlay top-left for "Open at: Last position"
//!   logs\sift.log        rotating text log
//!   index\               search index (owned by sift-core)
//!   cache\               icons, backdrop frames, thumbnails
//! ```

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const APP_DIR_NAME: &str = "Sift";
pub const DATA_DIR_ENV: &str = "SIFT_DATA_DIR";
pub const HOME_DIR_NAME: &str = ".sift";

fn legacy_app_dir_name() -> String {
    crate::legacy_names::title()
}

fn legacy_home_dir_name() -> String {
    format!(".{}", crate::legacy_names::lower())
}

fn resolve_data_dir(appdata: Option<&OsStr>, override_dir: Option<&OsStr>, home: Option<&OsStr>) -> PathBuf {
    if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(appdata) = appdata.filter(|v| !v.is_empty()) {
        return PathBuf::from(appdata).join(APP_DIR_NAME);
    }
    if let Some(home) = home.filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(HOME_DIR_NAME);
    }
    PathBuf::from(APP_DIR_NAME)
}

/// `%APPDATA%\Sift`, or `SIFT_DATA_DIR` (the pre-rename variable name is also accepted) when set.
pub fn data_dir() -> PathBuf {
    let override_dir = crate::env::var_os("DATA_DIR");
    let appdata = std::env::var_os("APPDATA");
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    resolve_data_dir(appdata.as_deref(), override_dir.as_deref(), home.as_deref())
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// Last overlay top-left (physical px + captured scale/topology), written on dismiss/hide.
pub fn last_position_path() -> PathBuf {
    data_dir().join("last-position.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn log_path() -> PathBuf {
    logs_dir().join("sift.log")
}

pub fn index_dir() -> PathBuf {
    data_dir().join("index")
}

pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}

/// Outcome of the one-time rename migration from the pre-rename data location.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MigrationReport {
    pub from: PathBuf,
    pub to: PathBuf,
    pub moved: Vec<String>,
    pub copied: Vec<String>,
    pub present: Vec<String>,
    pub errors: Vec<String>,
}

impl MigrationReport {
    /// True when at least one entry was moved or copied into the new location.
    pub fn migrated_any(&self) -> bool {
        !self.moved.is_empty() || !self.copied.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut message = format!(
            "migrated legacy data from {} to {} ({} moved, {} copied, {} already present)",
            self.from.display(),
            self.to.display(),
            self.moved.len(),
            self.copied.len(),
            self.present.len()
        );
        if !self.errors.is_empty() {
            message.push_str(&format!(" — {} failed: {}", self.errors.len(), self.errors.join("; ")));
        }
        message
    }
}

fn default_app_dirs(appdata: Option<&OsStr>, home: Option<&OsStr>) -> (PathBuf, PathBuf) {
    if let Some(appdata) = appdata.filter(|v| !v.is_empty()) {
        let base = PathBuf::from(appdata);
        return (base.join(legacy_app_dir_name()), base.join(APP_DIR_NAME));
    }
    if let Some(home) = home.filter(|v| !v.is_empty()) {
        let base = PathBuf::from(home);
        return (base.join(legacy_home_dir_name()), base.join(HOME_DIR_NAME));
    }
    (PathBuf::from(legacy_app_dir_name()), PathBuf::from(APP_DIR_NAME))
}

/// One-time migration of the pre-rename data folder into `%APPDATA%\Sift`.
///
/// Does nothing when a data-dir override (`SIFT_DATA_DIR` or its pre-rename alias) is
/// active, so isolated runs and tests never touch the shared folder. Returns `None` when there
/// is no legacy folder to migrate.
pub fn migrate_legacy_data_dir() -> Option<MigrationReport> {
    if crate::env::var_os("DATA_DIR").is_some() {
        return None;
    }
    let appdata = std::env::var_os("APPDATA");
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let (legacy, current) = default_app_dirs(appdata.as_deref(), home.as_deref());
    migrate_dir_into(&legacy, &current)
}

/// Merge missing top-level entries from `legacy` into `current`. Each entry is moved with
/// `rename` first and copied (then removed from the legacy folder) if renaming fails. Existing
/// destinations are never overwritten, so a partial earlier migration converges safely.
pub fn migrate_dir_into(legacy: &Path, current: &Path) -> Option<MigrationReport> {
    migrate_dir_with(legacy, current, |from, to| fs::rename(from, to))
}

fn migrate_dir_with<R>(legacy: &Path, current: &Path, mut rename: R) -> Option<MigrationReport>
where
    R: FnMut(&Path, &Path) -> io::Result<()>,
{
    if !legacy.is_dir() || legacy == current {
        return None;
    }
    let mut report = MigrationReport {
        from: legacy.to_path_buf(),
        to: current.to_path_buf(),
        ..Default::default()
    };
    if let Err(err) = fs::create_dir_all(current) {
        report.errors.push(format!("could not create {}: {err}", current.display()));
        return Some(report);
    }
    let mut entries = match fs::read_dir(legacy) {
        Ok(entries) => entries.filter_map(|e| e.ok()).collect::<Vec<_>>(),
        Err(err) => {
            report.errors.push(format!("could not read {}: {err}", legacy.display()));
            return Some(report);
        }
    };
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let from = entry.path();
        let to = current.join(entry.file_name());
        if to.exists() {
            report.present.push(name);
            continue;
        }
        match rename(&from, &to) {
            Ok(()) => report.moved.push(name),
            Err(_) => match copy_entry(&from, &to) {
                Ok(()) => {
                    let removed = if from.is_dir() {
                        fs::remove_dir_all(&from)
                    } else {
                        fs::remove_file(&from)
                    };
                    if let Err(err) = removed {
                        report
                            .errors
                            .push(format!("copied {name} but could not remove legacy entry: {err}"));
                    }
                    report.copied.push(name);
                }
                Err(err) => {
                    let _ = if to.is_dir() { fs::remove_dir_all(&to) } else { fs::remove_file(&to) };
                    report.errors.push(format!("could not migrate {name}: {err}"));
                }
            },
        }
    }
    if let Ok(mut remaining) = fs::read_dir(legacy) {
        if remaining.next().is_none() {
            let _ = fs::remove_dir(legacy);
        }
    }
    Some(report)
}

fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_entry(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_wins_over_appdata() {
        let dir = resolve_data_dir(
            Some(OsStr::new(r"C:\Users\a\AppData\Roaming")),
            Some(OsStr::new(r"D:\sift-dev")),
            Some(OsStr::new(r"C:\Users\a")),
        );
        assert_eq!(dir, PathBuf::from(r"D:\sift-dev"));
    }

    #[test]
    fn appdata_default_is_sift_folder() {
        let dir = resolve_data_dir(
            Some(OsStr::new(r"C:\Users\a\AppData\Roaming")),
            None,
            Some(OsStr::new(r"C:\Users\a")),
        );
        assert_eq!(dir, PathBuf::from(r"C:\Users\a\AppData\Roaming").join("Sift"));
    }

    #[test]
    fn empty_env_values_are_ignored_and_home_is_the_last_resort() {
        let dir = resolve_data_dir(Some(OsStr::new("")), Some(OsStr::new("")), Some(OsStr::new(r"C:\Users\a")));
        assert_eq!(dir, PathBuf::from(r"C:\Users\a").join(".sift"));
        assert_eq!(resolve_data_dir(None, None, None), PathBuf::from("Sift"));
    }

    #[test]
    fn default_app_dirs_pair_legacy_and_current() {
        assert_eq!(
            default_app_dirs(Some(OsStr::new(r"C:\Users\a\AppData\Roaming")), None),
            (
                PathBuf::from(r"C:\Users\a\AppData\Roaming").join(legacy_app_dir_name()),
                PathBuf::from(r"C:\Users\a\AppData\Roaming").join("Sift"),
            )
        );
        assert_eq!(
            default_app_dirs(None, Some(OsStr::new(r"C:\Users\a"))),
            (
                PathBuf::from(r"C:\Users\a").join(legacy_home_dir_name()),
                PathBuf::from(r"C:\Users\a").join(".sift")
            )
        );
    }

    #[test]
    fn derived_paths_hang_off_the_data_dir() {
        let base = PathBuf::from(r"C:\data");
        assert_eq!(base.join("config.json"), PathBuf::from(r"C:\data\config.json"));
        assert_eq!(base.join("logs").join("sift.log"), PathBuf::from(r"C:\data\logs\sift.log"));
    }

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    #[test]
    fn migrate_moves_legacy_tree_and_removes_source() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(legacy_app_dir_name());
        let current = dir.path().join("Sift");
        write(&legacy.join("config.json"), "{\"version\":5}");
        write(&legacy.join("index\\index.db"), "db");
        write(&legacy.join("plugin-data\\stocks\\quotes-cache.json"), "{}");
        let report = migrate_dir_into(&legacy, &current).expect("legacy dir exists");
        assert!(report.migrated_any());
        assert_eq!(report.moved, vec!["config.json", "index", "plugin-data"]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(fs::read_to_string(current.join("config.json")).unwrap(), "{\"version\":5}");
        assert_eq!(fs::read_to_string(current.join("index\\index.db")).unwrap(), "db");
        assert!(!legacy.exists());
        assert!(migrate_dir_into(&legacy, &current).is_none());
    }

    #[test]
    fn migrate_merges_incomplete_destination_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(legacy_app_dir_name());
        let current = dir.path().join("Sift");
        write(&legacy.join("config.json"), "old");
        write(&legacy.join("index\\index.db"), "legacy-db");
        write(&current.join("config.json"), "new");
        let report = migrate_dir_into(&legacy, &current).expect("legacy dir exists");
        assert_eq!(report.present, vec!["config.json"]);
        assert_eq!(report.moved, vec!["index"]);
        assert_eq!(fs::read_to_string(current.join("config.json")).unwrap(), "new");
        assert_eq!(fs::read_to_string(current.join("index\\index.db")).unwrap(), "legacy-db");
        assert!(legacy.exists(), "legacy entry that was already present stays untouched");
        assert!(!legacy.join("index").exists());
    }

    #[test]
    fn migrate_falls_back_to_copy_then_remove_when_rename_fails() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(legacy_app_dir_name());
        let current = dir.path().join("Sift");
        write(&legacy.join("config.json"), "cfg");
        write(&legacy.join("plugin-data\\stocks\\watchlist.json"), "[\"NVDA\"]");
        let report = migrate_dir_with(&legacy, &current, |_, _| {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "rename blocked"))
        })
        .expect("legacy dir exists");
        assert!(report.moved.is_empty());
        assert_eq!(report.copied, vec!["config.json", "plugin-data"]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(fs::read_to_string(current.join("config.json")).unwrap(), "cfg");
        assert_eq!(
            fs::read_to_string(current.join("plugin-data\\stocks\\watchlist.json")).unwrap(),
            "[\"NVDA\"]"
        );
        assert!(!legacy.exists());
    }
}

// ---------------------------------------------------------------------------------------------
// Indexing roots and folder scopes (parity F-FILE-01, `in:` operator)
// ---------------------------------------------------------------------------------------------

fn user_profile_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Default roots crawled when `config.indexing.roots` is empty: the user's profile folders
/// (existing ones only), matching parity F-FILE-01. OneDrive-redirected Desktop/Documents/Pictures
/// are included when the standard OneDrive environment variables are present.
pub fn default_index_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut add_if_dir = |candidate: PathBuf| {
        if candidate.is_dir() && !roots.iter().any(|r| r == &candidate) {
            roots.push(candidate);
        }
    };
    if let Some(profile) = user_profile_dir() {
        for folder in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"] {
            add_if_dir(profile.join(folder));
        }
    }
    for env_key in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(base) = std::env::var_os(env_key).filter(|v| !v.is_empty()) {
            let base = PathBuf::from(base);
            for folder in ["Desktop", "Documents", "Pictures"] {
                add_if_dir(base.join(folder));
            }
        }
    }
    roots
}

/// Map a well-known `in:` scope name to the folder path it refers to.
pub fn known_scope_folder(scope: &str) -> Option<PathBuf> {
    let lower = scope.trim().to_ascii_lowercase();
    let folder = match lower.as_str() {
        "desktop" => "Desktop",
        "documents" | "docs" => "Documents",
        "downloads" => "Downloads",
        "pictures" | "photos" | "images" => "Pictures",
        "music" => "Music",
        "videos" | "movies" => "Videos",
        _ => {
            if lower == "home" || lower == "profile" || lower == "userprofile" {
                return user_profile_dir();
            }
            if lower == "onedrive" {
                return std::env::var_os("OneDrive")
                    .or_else(|| std::env::var_os("OneDriveConsumer"))
                    .or_else(|| std::env::var_os("OneDriveCommercial"))
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from);
            }
            return None;
        }
    };
    user_profile_dir().map(|p| p.join(folder))
}

/// Normalized `source_id` prefix for a known scope, when resolvable.
pub fn known_scope_prefix(scope: &str) -> Option<String> {
    known_scope_folder(scope).map(|p| crate::store::path_key(&p))
}

/// Best-known scope name for a path (`downloads`, `documents`, `desktop`, …), used for item
/// metadata and `in:` filtering.
pub fn known_scope_for_path(path: &str) -> Option<&'static str> {
    let key = crate::store::path_key(std::path::Path::new(path));
    let scopes = [
        ("downloads", "downloads"),
        ("documents", "documents"),
        ("desktop", "desktop"),
        ("pictures", "pictures"),
        ("music", "music"),
        ("videos", "videos"),
    ];
    for (scope, folder) in scopes {
        let Some(folder_path) = known_scope_folder(folder) else {
            continue;
        };
        let prefix = crate::store::path_key(&folder_path);
        if key == prefix
            || key.starts_with(&format!("{prefix}\\"))
            || key.starts_with(&format!("{prefix}/"))
        {
            return Some(scope);
        }
    }
    if let Some(profile) = user_profile_dir() {
        let prefix = crate::store::path_key(&profile);
        if key == prefix || key.starts_with(&format!("{prefix}\\")) {
            return Some("home");
        }
    }
    None
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn known_scopes_resolve_under_profile() {
        if let Some(profile) = user_profile_dir() {
            let downloads = known_scope_folder("downloads");
            if let Some(downloads) = downloads {
                assert_eq!(downloads, profile.join("Downloads"));
                assert!(known_scope_prefix("in:downloads").is_none());
                assert!(known_scope_prefix("downloads").is_some());
            }
        }
        assert!(known_scope_folder("not-a-real-scope").is_none());
    }
}
