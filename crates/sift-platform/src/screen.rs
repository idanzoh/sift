//! Screen-backdrop capture for glass refraction.
//!
//! `BitBlt` from the screen DC is the low-latency fallback described in ADR 0001: it captures a
//! physical-pixel rectangle of the desktop in a few milliseconds on summon, without the frame
//! pool and session setup cost of `Windows.Graphics.Capture`. The overlay excludes itself from
//! capture via `windowing::exclude_from_capture`, so the snapshot contains only what is behind
//! the panel.
//!
//! The returned frame is top-down BGRA (matching `Windows.Graphics.Capture` and WebGL
//! `RGBA` with swapped red/blue), ready to be uploaded as a texture.

use std::fmt;
use std::mem::size_of;
use std::time::Instant;

use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, HDC, SRCCOPY,
};
use windows_sys::Win32::Foundation::HWND;

/// A rectangle in physical desktop pixels (virtual-screen coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl ScreenRect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// A captured backdrop frame: top-down 32-bit BGRA pixels, `width * height * 4` bytes.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub pixels_bgra: Vec<u8>,
    pub capture_ms: f64,
}

#[derive(Debug)]
pub enum ScreenError {
    InvalidRect { width: u32, height: u32 },
    Gdi(String),
}

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScreenError::InvalidRect { width, height } => {
                write!(f, "invalid capture rect {width}x{height}")
            }
            ScreenError::Gdi(message) => write!(f, "screen capture failed: {message}"),
        }
    }
}

impl std::error::Error for ScreenError {}

const MAX_CAPTURE_DIMENSION: u32 = 16_384;

/// Snapshot `rect` (physical pixels) from the desktop. Captures layered windows too (`CAPTUREBLT`)
/// so acrylic/blurred windows behind Sift appear in the refraction source.
pub fn capture_rect(rect: ScreenRect) -> Result<CapturedFrame, ScreenError> {
    if rect.width == 0
        || rect.height == 0
        || rect.width > MAX_CAPTURE_DIMENSION
        || rect.height > MAX_CAPTURE_DIMENSION
    {
        return Err(ScreenError::InvalidRect {
            width: rect.width,
            height: rect.height,
        });
    }
    let started = Instant::now();
    let width = rect.width as i32;
    let height = rect.height as i32;

    unsafe {
        let screen_dc: HDC = GetDC(std::ptr::null_mut::<std::ffi::c_void>() as HWND);
        if screen_dc.is_null() {
            return Err(ScreenError::Gdi("GetDC(screen) returned null".into()));
        }
        let memory_dc = CreateCompatibleDC(screen_dc);
        if memory_dc.is_null() {
            ReleaseDC(std::ptr::null_mut::<std::ffi::c_void>() as HWND, screen_dc);
            return Err(ScreenError::Gdi("CreateCompatibleDC returned null".into()));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
        if bitmap.is_null() {
            DeleteDC(memory_dc);
            ReleaseDC(std::ptr::null_mut::<std::ffi::c_void>() as HWND, screen_dc);
            return Err(ScreenError::Gdi("CreateCompatibleBitmap returned null".into()));
        }

        let previous = SelectObject(memory_dc, bitmap);
        let blit_ok = BitBlt(
            memory_dc,
            0,
            0,
            width,
            height,
            screen_dc,
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        ) != 0;

        let mut pixels = if blit_ok {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // negative: top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut buffer = vec![0u8; rect.width as usize * rect.height as usize * 4];
            let lines = GetDIBits(
                memory_dc,
                bitmap,
                0,
                rect.height,
                buffer.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            );
            if lines == 0 {
                Vec::new()
            } else {
                buffer
            }
        } else {
            Vec::new()
        };

        SelectObject(memory_dc, previous);
        DeleteObject(bitmap);
        DeleteDC(memory_dc);
        ReleaseDC(std::ptr::null_mut::<std::ffi::c_void>() as HWND, screen_dc);

        if !blit_ok {
            return Err(ScreenError::Gdi("BitBlt from screen DC failed".into()));
        }
        if pixels.is_empty() {
            return Err(ScreenError::Gdi("GetDIBits returned no rows".into()));
        }
        // GDI leaves the alpha channel untouched (usually 0); refraction only reads RGB.
        for chunk in pixels.chunks_exact_mut(4) {
            chunk[3] = 255;
        }

        Ok(CapturedFrame {
            width: rect.width,
            height: rect.height,
            pixels_bgra: pixels,
            capture_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_rects_are_rejected_without_touching_gdi() {
        assert!(matches!(
            capture_rect(ScreenRect::new(0, 0, 0, 10)),
            Err(ScreenError::InvalidRect { .. })
        ));
        assert!(matches!(
            capture_rect(ScreenRect::new(0, 0, 10, 0)),
            Err(ScreenError::InvalidRect { .. })
        ));
        assert!(matches!(
            capture_rect(ScreenRect::new(0, 0, MAX_CAPTURE_DIMENSION + 1, 1)),
            Err(ScreenError::InvalidRect { .. })
        ));
    }
}
