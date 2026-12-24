//! Minimal Win32 clipboard writer (new file added by the providers thread).
//!
//! Used by provider actions such as "Copy Result" and "Copy Definition". Kept tiny on purpose:
//! plain Unicode text only, with the retry loop Windows requires when another process holds the
//! clipboard open.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_UNICODETEXT: u32 = 13;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        for attempt in 0..5 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Err("the clipboard is in use by another application".into())
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Replace the clipboard contents with `text` (`CF_UNICODETEXT`).
pub fn set_text(text: &str) -> Result<(), String> {
    let _guard = ClipboardGuard::open()?;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let handle: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, byte_len)
            .map_err(|e| format!("could not allocate clipboard memory: {e}"))?;
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Err("could not lock clipboard memory".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        let _ = GlobalUnlock(handle);

        EmptyClipboard().map_err(|e| format!("could not clear clipboard: {e}"))?;
        SetClipboardData(CF_UNICODETEXT, Some(HANDLE(handle.0)))
            .map_err(|e| format!("could not set clipboard text: {e}"))?;
    }
    Ok(())
}
