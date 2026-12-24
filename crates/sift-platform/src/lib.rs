//! Win32 interop for Sift for Windows.
//!
//! Owned by the foundation/platform thread. Everything unsafe and OS-specific lives here so the
//! rest of the workspace stays portable, testable Rust:
//! - [`hotkey`]: global hotkeys through `RegisterHotKey` on a dedicated message-pump thread
//! - [`windowing`]: Alt-Tab/taskbar exclusion, foreground capture/restore, capture exclusion
//! - [`startup`]: start-with-Windows via the per-user `Run` registry key
//! - [`screen`]: GDI `BitBlt` screen-backdrop snapshot for glass refraction (ADR 0001)

/// Raw Win32 window handle (`HWND`) as an `isize`; the shell's stable handle currency.
pub type RawHwnd = isize;

#[cfg(not(windows))]
compile_error!("sift-platform currently supports Windows only");

#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod icons;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod startup;
#[cfg(windows)]
pub mod system;
#[cfg(windows)]
pub mod windowing;
