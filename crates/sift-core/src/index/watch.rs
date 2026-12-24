//! Non-elevated live filesystem watcher built directly on `ReadDirectoryChangesW`
//! (parity §4.3). One overlapped handle per indexed root; buffer overflow surfaces as
//! [`RawWatchEvent::Overflow`] so the indexer reconciles that root.

use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawWatchEvent {
    Upsert(PathBuf),
    Remove(PathBuf),
    Rename { from: PathBuf, to: PathBuf },
    /// The kernel event buffer overflowed; a full rescan of the root is required.
    Overflow,
    Error(String),
}

/// Parse a `FILE_NOTIFY_INFORMATION` buffer into path events rooted at `root`. Exposed for
/// tests without an actual filesystem change.
pub fn parse_notify_buffer(root: &Path, bytes: &[u8]) -> Vec<RawWatchEvent> {
    const FILE_ACTION_ADDED: u32 = 1;
    const FILE_ACTION_REMOVED: u32 = 2;
    const FILE_ACTION_MODIFIED: u32 = 3;
    const FILE_ACTION_RENAMED_OLD_NAME: u32 = 4;
    const FILE_ACTION_RENAMED_NEW_NAME: u32 = 5;

    let mut events: Vec<RawWatchEvent> = Vec::new();
    let mut offset = 0usize;
    let mut pending_old: Option<PathBuf> = None;
    while offset + 12 <= bytes.len() {
        let next = u32::from_ne_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]]) as usize;
        let action = u32::from_ne_bytes([bytes[offset + 4], bytes[offset + 5], bytes[offset + 6], bytes[offset + 7]]);
        let name_len = u32::from_ne_bytes([bytes[offset + 8], bytes[offset + 9], bytes[offset + 10], bytes[offset + 11]]) as usize;
        let name_start = offset + 12;
        let name_end = name_start.saturating_add(name_len).min(bytes.len());
        let units: Vec<u16> = bytes[name_start..name_end]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let rel = String::from_utf16_lossy(&units);
        let rel = rel.trim_end_matches('\0').replace('/', "\\");
        let path = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        match action {
            FILE_ACTION_ADDED | FILE_ACTION_MODIFIED => {
                if let Some(old) = pending_old.take() {
                    events.push(RawWatchEvent::Remove(old));
                }
                events.push(RawWatchEvent::Upsert(path));
            }
            FILE_ACTION_REMOVED => {
                if let Some(old) = pending_old.take() {
                    events.push(RawWatchEvent::Remove(old));
                }
                events.push(RawWatchEvent::Remove(path));
            }
            FILE_ACTION_RENAMED_OLD_NAME => {
                if let Some(old) = pending_old.take() {
                    events.push(RawWatchEvent::Remove(old));
                }
                pending_old = Some(path);
            }
            FILE_ACTION_RENAMED_NEW_NAME => {
                if let Some(old) = pending_old.take() {
                    events.push(RawWatchEvent::Rename { from: old, to: path });
                } else {
                    events.push(RawWatchEvent::Upsert(path));
                }
            }
            _ => {}
        }
        if next == 0 {
            break;
        }
        let next_offset = offset.saturating_add(next);
        if next_offset <= offset || next_offset >= bytes.len() {
            break;
        }
        offset = next_offset;
    }
    if let Some(old) = pending_old.take() {
        events.push(RawWatchEvent::Remove(old));
    }
    events
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::io;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE,
        FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};

    pub struct WatcherHandle {
        stop_event: HANDLE,
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
        root: PathBuf,
    }

    unsafe impl Send for WatcherHandle {}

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

    /// Start watching `root` recursively. Events are sent through `tx`; if the channel is full
    /// the watcher degrades to an `Overflow` event (the debounce worker then triggers reconcile).
    pub fn start_watcher(root: &Path, tx: SyncSender<RawWatchEvent>) -> io::Result<WatcherHandle> {
        let root_path = root.to_path_buf();
        let wide_root = wide(&long_path(root));
        let dir_handle = unsafe {
            CreateFileW(
                PCWSTR(wide_root.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OVERLAPPED.0),
                None,
            )
        }
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("CreateFileW({}): {e}", root.display())))?;

        let stop_event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("CreateEventW: {e}")))?;
        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = stop_flag.clone();
        let thread_root = root_path.clone();
        let dir_raw = dir_handle.0 as usize;
        let stop_raw = stop_event.0 as usize;
        let thread = thread::Builder::new()
            .name(format!("sift-watch-{}", short_name(root)))
            .spawn(move || unsafe {
                watch_loop(
                    thread_root,
                    dir_raw,
                    stop_raw,
                    tx,
                    thread_stop,
                );
            })
            .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("spawn watcher: {e}")))?;

        Ok(WatcherHandle {
            stop_event,
            stop_flag,
            thread: Some(thread),
            root: root_path,
        })
    }

    fn short_name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "root".into())
    }

    unsafe fn watch_loop(
        root: PathBuf,
        dir_handle: usize,
        stop_event: usize,
        tx: SyncSender<RawWatchEvent>,
        stop_flag: Arc<AtomicBool>,
    ) {
        let dir_handle = HANDLE(dir_handle as *mut c_void);
        let stop_event = HANDLE(stop_event as *mut c_void);
        let ov_event = match CreateEventW(None, true, false, PCWSTR::null()) {
            Ok(h) => h,
            Err(e) => {
                let _ = tx.try_send(RawWatchEvent::Error(format!("CreateEventW: {e}")));
                let _ = CloseHandle(dir_handle);
                return;
            }
        };
        let mut buffer: Vec<u32> = vec![0u32; 64 * 1024 / 4];
        let filter = FILE_NOTIFY_CHANGE(FILE_NOTIFY_CHANGE_FILE_NAME.0
            | FILE_NOTIFY_CHANGE_DIR_NAME.0
            | FILE_NOTIFY_CHANGE_LAST_WRITE.0
            | FILE_NOTIFY_CHANGE_SIZE.0
            | FILE_NOTIFY_CHANGE_CREATION.0);
        loop {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            let mut overlapped = OVERLAPPED::default();
            overlapped.hEvent = ov_event;
            let read_result = ReadDirectoryChangesW(
                dir_handle,
                buffer.as_mut_ptr() as *mut c_void,
                (buffer.len() * 4) as u32,
                true,
                filter,
                None,
                Some(&mut overlapped),
                None,
            );
            if let Err(e) = read_result {
                let _ = tx.try_send(RawWatchEvent::Error(format!("ReadDirectoryChangesW: {e}")));
                break;
            }
            let wait = WaitForMultipleObjects(&[ov_event, stop_event], false, u32::MAX);
            if wait == WAIT_OBJECT_0 {
                let mut bytes_transferred = 0u32;
                if GetOverlappedResult(dir_handle, &overlapped, &mut bytes_transferred, false).is_err() {
                    // Buffer overflow (ERROR_NOTIFY_ENUM_DIR) or a canceled read.
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = tx.try_send(RawWatchEvent::Overflow);
                    continue;
                }
                let bytes_len = (bytes_transferred as usize).min(buffer.len() * 4);
                let bytes = std::slice::from_raw_parts(buffer.as_ptr() as *const u8, bytes_len);
                for event in parse_notify_buffer(&root, bytes) {
                    if tx.try_send(event).is_err() {
                        let _ = tx.try_send(RawWatchEvent::Overflow);
                    }
                }
            } else {
                // Stop event: cancel the pending I/O and exit.
                let _ = CancelIoEx(dir_handle, Some(&overlapped));
                let mut ignored = 0u32;
                let _ = GetOverlappedResult(dir_handle, &overlapped, &mut ignored, false);
                break;
            }
        }
        let _ = CloseHandle(ov_event);
        let _ = CloseHandle(dir_handle);
    }

    impl WatcherHandle {
        pub fn root(&self) -> &Path {
            &self.root
        }

        pub fn stop(&mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            unsafe {
                let _ = SetEvent(self.stop_event);
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            unsafe {
                let _ = CloseHandle(self.stop_event);
            }
        }
    }

    impl Drop for WatcherHandle {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    use std::io;
    use std::sync::mpsc::SyncSender;

    pub struct WatcherHandle {
        root: PathBuf,
    }

    pub fn start_watcher(root: &Path, _tx: SyncSender<RawWatchEvent>) -> io::Result<WatcherHandle> {
        Ok(WatcherHandle { root: root.to_path_buf() })
    }

    impl WatcherHandle {
        pub fn root(&self) -> &Path {
            &self.root
        }
        pub fn stop(&mut self) {}
    }
}

pub use platform::{start_watcher, WatcherHandle};

#[cfg(test)]
mod tests {
    use super::*;

    fn notify_record(action: u32, name: &str, next: u32) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let len = 12 + units.len() * 2;
        // `next` in tests is a has-more flag; real FILE_NOTIFY_INFORMATION holds a byte offset.
        let next_offset = if next == 0 { 0 } else { len as u32 };
        let mut out = Vec::new();
        out.extend_from_slice(&next_offset.to_ne_bytes());
        out.extend_from_slice(&action.to_ne_bytes());
        out.extend_from_slice(&((units.len() * 2) as u32).to_ne_bytes());
        for u in units {
            out.extend_from_slice(&u.to_ne_bytes());
        }
        out
    }

    #[test]
    fn parses_add_modify_remove_and_renames() {
        let root = Path::new(r"C:\Docs");
        let mut buf = Vec::new();
        let r1 = notify_record(1, "new.txt", 0);
        buf.extend_from_slice(&r1);
        let events = parse_notify_buffer(root, &buf);
        assert_eq!(events, vec![RawWatchEvent::Upsert(PathBuf::from(r"C:\Docs\new.txt"))]);

        let mut buf = Vec::new();
        let r1 = notify_record(4, "old.txt", 1);
        let r2 = notify_record(5, "renamed.txt", 0);
        buf.extend_from_slice(&r1);
        buf.extend_from_slice(&r2);
        let events = parse_notify_buffer(root, &buf);
        assert_eq!(
            events,
            vec![RawWatchEvent::Rename {
                from: PathBuf::from(r"C:\Docs\old.txt"),
                to: PathBuf::from(r"C:\Docs\renamed.txt"),
            }]
        );

        let mut buf = Vec::new();
        let r1 = notify_record(3, "sub\\edited.txt", 1);
        let r2 = notify_record(2, "gone.txt", 0);
        buf.extend_from_slice(&r1);
        buf.extend_from_slice(&r2);
        let events = parse_notify_buffer(root, &buf);
        assert_eq!(
            events,
            vec![
                RawWatchEvent::Upsert(PathBuf::from(r"C:\Docs\sub\edited.txt")),
                RawWatchEvent::Remove(PathBuf::from(r"C:\Docs\gone.txt")),
            ]
        );
    }
}
