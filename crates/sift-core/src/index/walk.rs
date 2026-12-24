//! Filesystem enumeration and stat helpers. On Windows directory reads use `FindFirstFileExW`
//! with `FindExInfoBasic` + large fetch so crawl only touches directory metadata (never file
//! contents); a portable fallback handles errors and non-Windows builds.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
    pub hidden: bool,
    pub system: bool,
    pub reparse: bool,
    pub cloud_placeholder: bool,
}

pub fn system_time_ms(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
}

/// Stat a single path (used by the watcher and targeted updates). Never opens file content.
pub fn stat_path(path: &Path) -> Option<FsEntry> {
    let meta = fs::symlink_metadata(path).ok()?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let is_dir = meta.is_dir();
    let size = if is_dir { 0 } else { meta.len() };
    let created_ms = meta.created().ok().and_then(system_time_ms);
    let modified_ms = meta.modified().ok().and_then(system_time_ms);
    #[cfg(windows)]
    let (hidden, system, reparse, cloud_placeholder) = {
        use std::os::windows::fs::MetadataExt;
        let attrs = meta.file_attributes();
        (
            attrs & 0x2 != 0,
            attrs & 0x4 != 0,
            attrs & 0x400 != 0,
            attrs & 0x40000 != 0 || attrs & 0x400000 != 0,
        )
    };
    #[cfg(not(windows))]
    let (hidden, system, reparse, cloud_placeholder) = {
        let name_hidden = name.starts_with('.');
        (name_hidden, false, meta.file_type().is_symlink(), false)
    };
    Some(FsEntry {
        path: path.to_path_buf(),
        name,
        is_dir,
        size,
        created_ms,
        modified_ms,
        hidden,
        system,
        reparse,
        cloud_placeholder,
    })
}

/// Read a directory's immediate children. Errors (access denied, missing directory) are
/// returned as `Err`; the crawler counts them as skipped, never fatal.
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<FsEntry>> {
    #[cfg(windows)]
    {
        match read_dir_windows(dir) {
            Ok(entries) => return Ok(entries),
            Err(_) => {
                // Fall through to the std implementation for unusual error conditions.
            }
        }
    }
    read_dir_std(dir)
}

fn read_dir_std(dir: &Path) -> std::io::Result<Vec<FsEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        if let Some(stat) = stat_path(&path) {
            out.push(stat);
        }
    }
    Ok(out)
}

#[cfg(windows)]
fn read_dir_windows(dir: &Path) -> std::io::Result<Vec<FsEntry>> {
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
        FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }
    fn long_path(path: &Path) -> String {
        let raw = path.to_string_lossy().replace('/', "\\");
        if raw.starts_with(r"\\?\") {
            raw
        } else if raw.starts_with(r"\\") {
            format!(r"\\?\UNC\{}", raw.trim_start_matches('\\'))
        } else if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
            format!(r"\\?\{raw}")
        } else {
            raw
        }
    }
    fn filetime_ms(ft: windows::Win32::Foundation::FILETIME) -> Option<i64> {
        let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        if ticks == 0 {
            return None;
        }
        // 100ns ticks since 1601-01-01 -> Unix ms
        Some((ticks / 10_000) as i64 - 11_644_473_600_000)
    }

    let search = format!(r"{}\*", long_path(dir));
    let search_wide = wide(&search);
    let mut data = WIN32_FIND_DATAW::default();
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(search_wide.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let handle = match handle {
        Ok(h) => h,
        Err(_) => return read_dir_std(dir),
    };
    let mut out = Vec::new();
    loop {
        let name_len = data
            .cFileName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(data.cFileName.len());
        let name = String::from_utf16_lossy(&data.cFileName[..name_len]);
        if name != "." && name != ".." && !name.is_empty() {
            let attrs = data.dwFileAttributes;
            let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            let size = if is_dir {
                0
            } else {
                ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64
            };
            out.push(FsEntry {
                path: dir.join(&name),
                name,
                is_dir,
                size,
                created_ms: filetime_ms(data.ftCreationTime),
                modified_ms: filetime_ms(data.ftLastWriteTime),
                hidden: attrs & FILE_ATTRIBUTE_HIDDEN.0 != 0,
                system: attrs & FILE_ATTRIBUTE_SYSTEM.0 != 0,
                reparse: attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
                cloud_placeholder: attrs & FILE_ATTRIBUTE_RECALL_ON_OPEN.0 != 0
                    || attrs & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 != 0,
            });
        }
        let next = unsafe { FindNextFileW(handle, &mut data) };
        if next.is_err() {
            break;
        }
        if out.len() > 2_000_000 {
            break;
        }
    }
    let _ = unsafe { FindClose(handle) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn read_dir_returns_files_and_dirs_with_metadata() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"hello world").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub").join("b.txt"), b"b").unwrap();
        let entries = read_dir(dir.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"a.txt"));
        assert!(names.contains(&"sub"));
        let a = entries.iter().find(|e| e.name == "a.txt").unwrap();
        assert!(!a.is_dir);
        assert_eq!(a.size, 11);
        assert!(a.modified_ms.is_some());
        let sub = entries.iter().find(|e| e.name == "sub").unwrap();
        assert!(sub.is_dir);
        let stat = stat_path(&dir.path().join("a.txt")).unwrap();
        assert_eq!(stat.size, 11);
    }

    #[test]
    fn missing_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_dir(&dir.path().join("nope")).is_err());
    }
}
