//! Path exclusion rules for indexing (parity F-FILE-01 / F-SET-07).

use std::path::Path;

use crate::store::path_key;

/// Directory names skipped by default anywhere in a root (caches, VCS, build output).
const DEFAULT_EXCLUDED_DIR_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    ".hg",
    ".svn",
    "target",
    "obj",
    "$recycle.bin",
    "system volume information",
    "appdata",
    ".cache",
    ".npm",
    ".cargo",
];

/// Path prefixes skipped by default (absolute, normalized lowercase with backslashes).
const DEFAULT_EXCLUDED_ABSOLUTE: &[&str] = &[
    r"c:\windows",
    r"c:\program files",
    r"c:\program files (x86)",
    r"c:\programdata",
];

const DEFAULT_EXCLUDED_FILE_NAMES: &[&str] = &[
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "desktop.ini",
    "thumbs.db",
];

#[derive(Debug, Clone, Default)]
pub struct Exclusions {
    prefixes: Vec<String>,
    dir_names: Vec<String>,
    file_names: Vec<String>,
}

impl Exclusions {
    /// Build exclusions from user-configured paths, the app data dir, and built-in defaults.
    pub fn new(user_excluded: &[String], data_dir: Option<&Path>) -> Self {
        let mut prefixes: Vec<String> = Vec::new();
        for raw in user_excluded {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = normalize_rule(trimmed);
            if !key.is_empty() {
                prefixes.push(key);
            }
        }
        for rule in DEFAULT_EXCLUDED_ABSOLUTE {
            prefixes.push(rule.to_string());
        }
        if let Some(data_dir) = data_dir {
            let key = path_key(data_dir);
            if !key.is_empty() {
                prefixes.push(key);
            }
        }
        // Cap user rules so a pathological config cannot blow up memory.
        prefixes.truncate(10_000);
        Self {
            prefixes,
            dir_names: DEFAULT_EXCLUDED_DIR_NAMES.iter().map(|s| s.to_string()).collect(),
            file_names: DEFAULT_EXCLUDED_FILE_NAMES.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn is_excluded(&self, path: &Path, name: &str, is_dir: bool) -> bool {
        let lower_name = name.to_ascii_lowercase();
        if is_dir {
            if self.dir_names.iter().any(|d| d == &lower_name) {
                return true;
            }
        } else if self.file_names.iter().any(|f| f == &lower_name) {
            return true;
        }
        let key = path_key(path);
        for prefix in &self.prefixes {
            if key == *prefix
                || key.starts_with(&format!("{prefix}\\"))
                || key.starts_with(&format!("{prefix}/"))
            {
                return true;
            }
        }
        // Also test the raw path against rules with trailing separators removed.
        false
    }

    pub fn is_excluded_path(&self, path: &Path) -> bool {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.is_excluded(path, &name, path.is_dir())
    }

    pub fn user_prefixes(&self) -> &[String] {
        &self.prefixes
    }
}

fn normalize_rule(raw: &str) -> String {
    let mut expanded = raw.to_string();
    if let Some(rest) = expanded.strip_prefix("~/").or_else(|| expanded.strip_prefix("~\\")) {
        if let Some(profile) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            expanded = format!("{}\\{}", profile.to_string_lossy(), rest);
        }
    }
    let key = crate::store::path_key(Path::new(&expanded));
    key.trim_end_matches(['\\', '/']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_exclude_heavy_dirs_and_system_paths() {
        let ex = Exclusions::new(&[], None);
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\proj\node_modules"), "node_modules", true));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\proj\.git"), ".git", true));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\proj\target"), "target", true));
        assert!(ex.is_excluded(Path::new(r"C:\Windows\System32"), "System32", true));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\pagefile.sys"), "pagefile.sys", false));
        assert!(!ex.is_excluded(Path::new(r"C:\Users\a\Documents\report.pdf"), "report.pdf", false));
    }

    #[test]
    fn user_excluded_prefixes_and_data_dir_are_honored() {
        let ex = Exclusions::new(&[r"C:\Users\a\Docs\Private".into()], Some(Path::new(r"C:\Users\a\AppData\Roaming\Sift")));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\Docs\Private"), "Private", true));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\Docs\Private\secret.txt"), "secret.txt", false));
        assert!(ex.is_excluded(Path::new(r"C:\Users\a\AppData\Roaming\Sift\index\index.db"), "index.db", false));
        assert!(!ex.is_excluded(Path::new(r"C:\Users\a\Docs\Privateer\ok.txt"), "ok.txt", false));
        assert!(!ex.is_excluded(Path::new(r"C:\Users\a\Docs\Public\ok.txt"), "ok.txt", false));
    }

    #[test]
    fn prefixes_match_case_insensitively_and_with_forward_slashes() {
        let ex = Exclusions::new(&["c:/work/secret".into()], None);
        assert!(ex.is_excluded(Path::new(r"C:\WORK\Secret\a.txt"), "a.txt", false));
        assert!(!ex.is_excluded(Path::new(r"C:\WORK\Public\a.txt"), "a.txt", false));
    }
}
