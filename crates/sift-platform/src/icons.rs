//! Windows shell icons for file/folder results.
//!
//! Two lookups feed the same PNG data-URL pipeline:
//!
//! - **Per-extension type icon** (`SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES` +
//!   `SHGFI_SYSICONINDEX`, then the jumbo system image list via `SHGetImageList(SHIL_JUMBO)`):
//!   fast, no disk touch, keyed by extension + requested size for the process lifetime. Regular
//!   documents (`.pdf`, `.docx`, `.xlsx`, `.mp3`, `.zip`, `.txt`, …) resolve this way, so their
//!   icon follows the user's actual Windows file associations.
//! - **Per-path icon** (`IShellItemImageFactory::GetImage` with `SIIGBF_ICONONLY`): resolves
//!   per-file/embedded icons for folders (including custom folder icons), `.exe`, `.lnk`, `.ico`,
//!   `.msi`, `.cpl`, `.url`, etc. If the path is missing or extraction fails it falls back to the
//!   extension/type icon, and finally to `None` so the frontend keeps its drawn fallback badge.
//!
//! Icons are rendered through GDI onto two 32bpp DIB sections (black and white backgrounds) so
//! the alpha channel can be recovered exactly for every icon style (32bpp alpha or legacy mask);
//! the result is straight-alpha RGBA encoded to PNG with the workspace's existing `png` crate and
//! wrapped as a `data:image/png;base64,…` URL. Nothing here blocks the UI thread or panics on
//! shell failures.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Largest icon size returned by the resolver (jumbo shell image list is 256 px).
pub const MAX_ICON_SIZE: u32 = 256;
/// Smallest cached icon bucket.
pub const MIN_ICON_SIZE: u32 = 64;

const EXT_CACHE_LIMIT: usize = 256;
const PATH_CACHE_LIMIT: usize = 512;

/// Request for one file/folder result icon. Mirrors the frontend IPC payload (`camelCase`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIconRequest {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    /// Result kind hint; `"folder"` selects folder handling even without an extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// Extension set whose icon may be embedded per file or customized per path, so path lookup is
/// tried before the extension-level type icon. Everything else uses the fast type lookup first.
const PATH_FIRST_EXTS: &[&str] = &[
    "exe",
    "lnk",
    "ico",
    "cur",
    "ani",
    "msi",
    "msc",
    "cpl",
    "scr",
    "dll",
    "sys",
    "com",
    "pif",
    "url",
    "appref-ms",
    "library-ms",
    "website",
    "theme",
];

#[derive(Debug, Clone)]
enum IconLookup<'a> {
    Type { ext: Option<&'a str>, folder: bool },
    Path { path: &'a str },
}

#[derive(Default)]
struct IconCache {
    ext: HashMap<String, Option<String>>,
    ext_order: VecDeque<String>,
    path: HashMap<String, Option<String>>,
    path_order: VecDeque<String>,
}

impl IconCache {
    fn get(map: &HashMap<String, Option<String>>, key: &str) -> Option<Option<String>> {
        map.get(key).cloned()
    }

    fn put(
        map: &mut HashMap<String, Option<String>>,
        order: &mut VecDeque<String>,
        limit: usize,
        key: String,
        value: Option<String>,
    ) {
        if map.insert(key.clone(), value).is_none() {
            order.push_back(key);
        }
        while order.len() > limit {
            if let Some(old) = order.pop_front() {
                map.remove(&old);
            }
        }
    }
}

/// In-memory icon resolver shared by the Tauri shell. Extension icons are cached for the process
/// lifetime; per-path icons use a small bounded FIFO cache.
pub struct IconResolver {
    cache: Mutex<IconCache>,
}

impl Default for IconResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl IconResolver {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(IconCache::default()),
        }
    }

    /// Resolve a batch of requests, returning `path -> PNG data URL` for every success. Missing or
    /// unresolvable items are omitted so the frontend keeps its fallback badge.
    pub fn resolve_batch(
        &self,
        requests: &[FileIconRequest],
        requested_size: u32,
    ) -> HashMap<String, String> {
        shell_icons::resolve_batch_shell(self, requests, requested_size)
    }

    fn cache_get(&self, ext: bool, key: &str) -> Option<Option<String>> {
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        IconCache::get(if ext { &cache.ext } else { &cache.path }, key)
    }

    fn cache_put(&self, ext: bool, key: String, value: Option<String>) {
        let mut guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let cache = &mut *guard;
        if ext {
            IconCache::put(
                &mut cache.ext,
                &mut cache.ext_order,
                EXT_CACHE_LIMIT,
                key,
                value,
            );
        } else {
            IconCache::put(
                &mut cache.path,
                &mut cache.path_order,
                PATH_CACHE_LIMIT,
                key,
                value,
            );
        }
    }

    fn resolve_with<F>(
        &self,
        requests: &[FileIconRequest],
        requested_size: u32,
        mut extract: F,
    ) -> HashMap<String, String>
    where
        F: FnMut(&IconLookup<'_>, u32) -> Option<String>,
    {
        let size = normalize_size(requested_size);
        let mut out = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for req in requests {
            let raw_path = req.path.trim();
            if raw_path.is_empty() {
                continue;
            }
            let folder = req
                .kind
                .as_deref()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("folder"));
            let ext = normalized_ext(req.ext.as_deref(), raw_path);
            let use_path = folder || ext.as_deref().is_none_or(is_path_first_ext);
            let path_key = format!(
                "{}:{}:{}",
                if folder { "dir" } else { "file" },
                raw_path.to_ascii_lowercase(),
                size
            );
            if !seen.insert(path_key.clone()) {
                if let Some(url) = out.get(raw_path).cloned() {
                    out.insert(req.path.clone(), url);
                }
                continue;
            }

            if use_path {
                if let Some(cached) = self.cache_get(false, &path_key) {
                    if let Some(url) = cached {
                        out.insert(req.path.clone(), url);
                    }
                    continue;
                }
            }

            let mut url = None;
            if use_path {
                let exists = if folder {
                    Path::new(raw_path).is_dir()
                } else {
                    Path::new(raw_path).exists()
                };
                if exists {
                    url = extract(&IconLookup::Path { path: raw_path }, size);
                }
                if url.is_none() && (folder || ext.is_some()) {
                    url = self.type_icon(ext.as_deref(), folder, size, &mut extract);
                }
                self.cache_put(false, path_key, url.clone());
            } else if let Some(ext) = ext.as_deref() {
                url = self.type_icon(Some(ext), false, size, &mut extract);
            }

            if let Some(url) = url {
                out.insert(req.path.clone(), url);
            }
        }
        out
    }

    fn type_icon<F>(
        &self,
        ext: Option<&str>,
        folder: bool,
        size: u32,
        extract: &mut F,
    ) -> Option<String>
    where
        F: FnMut(&IconLookup<'_>, u32) -> Option<String>,
    {
        if !folder && ext.is_none() {
            return None;
        }
        let key = format!(
            "{}:{}:{}",
            if folder { "dir" } else { "file" },
            ext.unwrap_or(""),
            size
        );
        if let Some(cached) = self.cache_get(true, &key) {
            return cached;
        }
        let value = extract(&IconLookup::Type { ext, folder }, size);
        self.cache_put(true, key, value.clone());
        value
    }
}

/// Snap a requested pixel size to one of the cached buckets (64 / 128 / 256 px).
pub fn normalize_size(requested: u32) -> u32 {
    match requested {
        0..=64 => 64,
        65..=128 => 128,
        _ => MAX_ICON_SIZE,
    }
}

fn normalized_ext(explicit: Option<&str>, path: &str) -> Option<String> {
    let raw = explicit
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .or_else(|| {
            Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.trim().to_ascii_lowercase())
                .filter(|e| !e.is_empty())
        })?;
    Some(raw)
}

fn is_path_first_ext(ext: &str) -> bool {
    PATH_FIRST_EXTS.contains(&ext)
}

// ---------------------------------------------------------------------------
// PNG / base64 helpers (pure Rust, unit-tested)
// ---------------------------------------------------------------------------

fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err(format!(
            "invalid RGBA buffer: {width}x{height} needs {expected} bytes, got {}",
            rgba.len()
        ));
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| format!("PNG header failed: {err}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|err| format!("PNG image data failed: {err}"))?;
        writer
            .finish()
            .map_err(|err| format!("PNG finish failed: {err}"))?;
    }
    Ok(out)
}

fn png_data_url_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let png = encode_png_rgba(width, height, rgba).ok()?;
    Some(format!("data:image/png;base64,{}", base64_encode(&png)))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Recover straight-alpha RGBA from an icon drawn over black and white backgrounds (BGRA input).
fn rgba_from_dual_backgrounds(black: &[u8], white: &[u8]) -> Vec<u8> {
    let pixels = black.len().min(white.len()) / 4;
    let mut out = vec![0u8; pixels * 4];
    for i in 0..pixels {
        let idx = i * 4;
        let bb = black[idx] as i32;
        let bg = black[idx + 1] as i32;
        let br = black[idx + 2] as i32;
        let wb = white[idx] as i32;
        let wg = white[idx + 1] as i32;
        let wr = white[idx + 2] as i32;
        let diff = ((wb - bb).max(0) + (wg - bg).max(0) + (wr - br).max(0)) / 3;
        let alpha = (255 - diff.clamp(0, 255)) as u8;
        if alpha == 0 {
            continue;
        }
        let a = alpha as i32;
        let r = (br * 255 / a).clamp(0, 255) as u8;
        let g = (bg * 255 / a).clamp(0, 255) as u8;
        let b = (bb * 255 / a).clamp(0, 255) as u8;
        out[idx] = r;
        out[idx + 1] = g;
        out[idx + 2] = b;
        out[idx + 3] = alpha;
    }
    out
}

#[cfg(windows)]
mod shell_icons {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW,
        ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HBITMAP, HDC, HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW, SHGetImageList,
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES,
        SHIL_JUMBO, SIIGBF_ICONONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

    struct ComScope {
        uninit: bool,
    }

    impl ComScope {
        fn init() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            Self { uninit: hr.is_ok() }
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct DibSection {
        dc: HDC,
        bitmap: HBITMAP,
        old_bitmap: HGDIOBJ,
        bits: *mut u8,
        len: usize,
    }

    impl DibSection {
        fn new(size: u32) -> Result<Self, String> {
            unsafe {
                let dc = CreateCompatibleDC(None);
                if dc.0.is_null() {
                    return Err("CreateCompatibleDC failed".into());
                }
                let mut bmi = BITMAPINFO::default();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size as i32,
                    biHeight: -(size as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bitmap =
                    match CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                        Ok(bitmap) => bitmap,
                        Err(err) => {
                            let _ = DeleteDC(dc);
                            return Err(format!("CreateDIBSection failed: {err}"));
                        }
                    };
                if bits.is_null() {
                    let _ = DeleteObject(HGDIOBJ(bitmap.0));
                    let _ = DeleteDC(dc);
                    return Err("CreateDIBSection returned no pixels".into());
                }
                let old = SelectObject(dc, HGDIOBJ(bitmap.0));
                if old.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(bitmap.0));
                    let _ = DeleteDC(dc);
                    return Err("SelectObject failed for icon DIBSection".into());
                }
                let len = size as usize * size as usize * 4;
                Ok(Self {
                    dc,
                    bitmap,
                    old_bitmap: old,
                    bits: bits as *mut u8,
                    len,
                })
            }
        }

        fn pixels(&mut self) -> &mut [u8] {
            unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
        }
    }

    impl Drop for DibSection {
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.dc, self.old_bitmap);
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                let _ = DeleteDC(self.dc);
            }
        }
    }

    /// Initialize COM (the resolver runs on a Tauri blocking worker) and resolve with the real
    /// Windows shell extractor.
    pub(super) fn resolve_batch_shell(
        resolver: &IconResolver,
        requests: &[FileIconRequest],
        requested_size: u32,
    ) -> HashMap<String, String> {
        let _com = ComScope::init();
        resolver.resolve_with(requests, requested_size, extract_shell_icon)
    }

    fn extract_shell_icon(lookup: &IconLookup<'_>, size: u32) -> Option<String> {
        match lookup {
            IconLookup::Type { ext, folder } => icon_for_type(*ext, *folder, size),
            IconLookup::Path { path } => icon_for_path(path, size),
        }
    }

    fn icon_for_type(ext: Option<&str>, folder: bool, size: u32) -> Option<String> {
        let (dummy, attrs) = if folder {
            ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY)
        } else {
            let ext = ext.filter(|e| !e.is_empty())?;
            (format!("sift.{ext}"), FILE_ATTRIBUTE_NORMAL)
        };
        let wide_path = wide(&dummy);
        let mut info = SHFILEINFOW::default();
        let index_ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide_path.as_ptr()),
                attrs,
                Some(&mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX,
            )
        };
        if index_ok != 0 {
            if let Ok(image_list) = unsafe { SHGetImageList::<IImageList>(SHIL_JUMBO as i32) } {
                if let Ok(hicon) = unsafe { image_list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) } {
                    let url = hicon_to_data_url(hicon, size);
                    let _ = unsafe { DestroyIcon(hicon) };
                    if url.is_some() {
                        return url;
                    }
                }
            }
        }

        // 32 px large-icon fallback (older Windows or unavailable jumbo image list).
        let mut info = SHFILEINFOW::default();
        let icon_ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide_path.as_ptr()),
                attrs,
                Some(&mut info),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON,
            )
        };
        if icon_ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let url = hicon_to_data_url(info.hIcon, size);
        let _ = unsafe { DestroyIcon(info.hIcon) };
        url
    }

    fn icon_for_path(path: &str, size: u32) -> Option<String> {
        unsafe {
            let wide_path = wide(path);
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None::<&IBindCtx>).ok()?;
            let hbm = factory
                .GetImage(
                    SIZE {
                        cx: size as i32,
                        cy: size as i32,
                    },
                    SIIGBF_ICONONLY,
                )
                .ok()?;
            let result = hbitmap_to_rgba(hbm)
                .ok()
                .and_then(|(w, h, rgba)| png_data_url_rgba(w, h, &rgba));
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            result
        }
    }

    fn hicon_to_data_url(hicon: HICON, size: u32) -> Option<String> {
        let mut dib = DibSection::new(size).ok()?;
        dib.pixels().fill(0);
        unsafe {
            DrawIconEx(
                dib.dc,
                0,
                0,
                hicon,
                size as i32,
                size as i32,
                0,
                None,
                DI_NORMAL,
            )
            .ok()?;
        }
        let black = dib.pixels().to_vec();
        dib.pixels().fill(0xff);
        unsafe {
            DrawIconEx(
                dib.dc,
                0,
                0,
                hicon,
                size as i32,
                size as i32,
                0,
                None,
                DI_NORMAL,
            )
            .ok()?;
        }
        let white = dib.pixels().to_vec();
        let rgba = rgba_from_dual_backgrounds(&black, &white);
        png_data_url_rgba(size, size, &rgba)
    }

    fn hbitmap_to_rgba(hbm: HBITMAP) -> Result<(u32, u32, Vec<u8>), String> {
        let mut bmp = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(hbm.0),
                size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut _ as *mut c_void),
            )
        };
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
            return Err("GetObjectW failed for icon bitmap".into());
        }
        let width = bmp.bmWidth as u32;
        let height = bmp.bmHeight.unsigned_abs();
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut buf = vec![0u8; width as usize * height as usize * 4];
        let hdc = unsafe { GetDC(None) };
        if hdc.0.is_null() {
            return Err("GetDC failed for icon bitmap".into());
        }
        let lines = unsafe {
            GetDIBits(
                hdc,
                hbm,
                0,
                height,
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        unsafe {
            ReleaseDC(None, hdc);
        }
        if lines == 0 {
            return Err("GetDIBits failed for icon bitmap".into());
        }
        let has_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
        if !has_alpha {
            // Legacy icon bitmap without an alpha plane: keep non-black pixels opaque. If every
            // pixel is empty, report failure so the resolver falls back to the type icon.
            if !buf
                .chunks_exact(4)
                .any(|px| px[0] != 0 || px[1] != 0 || px[2] != 0)
            {
                return Err("icon bitmap has no visible pixels".into());
            }
            for px in buf.chunks_exact_mut(4) {
                px[3] = if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                    255
                } else {
                    0
                };
            }
        }
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Ok((width, height, buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sift-icon-test-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn normalize_size_buckets_to_64_128_256() {
        assert_eq!(normalize_size(0), 64);
        assert_eq!(normalize_size(40), 64);
        assert_eq!(normalize_size(64), 64);
        assert_eq!(normalize_size(65), 128);
        assert_eq!(normalize_size(128), 128);
        assert_eq!(normalize_size(129), 256);
        assert_eq!(normalize_size(512), 256);
    }

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn rgba_from_dual_backgrounds_recovers_straight_alpha() {
        // Opaque red, 50% red, fully transparent, black opaque, 50% blue (BGRA input).
        let black = [
            0u8, 0, 255, 0, // opaque red over black
            0, 0, 128, 0, // 50% red over black
            0, 0, 0, 0, // transparent
            0, 0, 0, 0, // opaque black
            128, 0, 0, 0, // 50% blue over black
        ];
        let white = [
            0u8, 0, 255, 255, // opaque red over white
            127, 127, 255, 255, // 50% red over white
            255, 255, 255, 255, // transparent
            0, 0, 0, 255, // opaque black
            255, 127, 127, 255, // 50% blue over white
        ];
        let rgba = rgba_from_dual_backgrounds(&black, &white);
        let px = |i: usize| -> [u8; 4] {
            [
                rgba[i * 4],
                rgba[i * 4 + 1],
                rgba[i * 4 + 2],
                rgba[i * 4 + 3],
            ]
        };
        assert_eq!(px(0), [255, 0, 0, 255]);
        let half_red = px(1);
        assert_eq!(&half_red[..2], &[255, 0]);
        assert_eq!(half_red[3], 128);
        assert_eq!(px(2), [0, 0, 0, 0]);
        assert_eq!(px(3), [0, 0, 0, 255]);
        let half_blue = px(4);
        assert_eq!(half_blue[2], 255);
        assert_eq!(half_blue[3], 128);
    }

    #[test]
    fn png_encoding_preserves_rgba_and_alpha() {
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, // opaque red
            0, 0, 0, 0, // transparent
            0, 255, 0, 128, // half green
            255, 255, 255, 255,
        ];
        let png = encode_png_rgba(2, 2, &rgba).expect("encode png");
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        // IHDR: width, height, bit depth 8, color type 6 (RGBA).
        assert_eq!(&png[16..20], &2u32.to_be_bytes());
        assert_eq!(&png[20..24], &2u32.to_be_bytes());
        assert_eq!(png[24], 8);
        assert_eq!(png[25], 6);
        let decoder = png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader = decoder.read_info().expect("decode header");
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(rgba.len())];
        let info = reader.next_frame(&mut buf).expect("decode frame");
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(&buf[..info.buffer_size()], &rgba[..]);
        let data_url = png_data_url_rgba(2, 2, &rgba).expect("data url");
        assert!(data_url.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn encode_png_rejects_bad_dimensions() {
        assert!(encode_png_rgba(0, 2, &[]).is_err());
        assert!(encode_png_rgba(2, 2, &[0; 3]).is_err());
    }

    #[test]
    fn extension_cache_avoids_repeated_extraction_and_path_fallback_works() {
        let resolver = IconResolver::new();
        let dir = unique_temp_dir("cache");
        let pdf = dir.join("report.pdf");
        let txt = dir.join("notes.txt");
        let exe = dir.join("tool.exe");
        let lnk = dir.join("shortcut.lnk");
        for path in [&pdf, &txt, &exe, &lnk] {
            std::fs::write(path, b"x").expect("write temp file");
        }
        let calls = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
        let calls_ref = calls.clone();
        let mut extract = move |lookup: &IconLookup<'_>, size: u32| -> Option<String> {
            let (label, path_kind) = match lookup {
                IconLookup::Type { ext, folder } => (
                    format!(
                        "type:{}:{}",
                        if *folder { "dir" } else { "file" },
                        ext.unwrap_or("")
                    ),
                    false,
                ),
                IconLookup::Path { path } => (
                    format!(
                        "path:{}",
                        std::path::Path::new(path)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                    ),
                    true,
                ),
            };
            calls_ref.lock().unwrap().push((label.clone(), path_kind));
            Some(format!("data:image/png;base64,{label}:{size}"))
        };
        let requests = vec![
            FileIconRequest {
                path: pdf.to_string_lossy().into(),
                ext: None,
                kind: Some("file".into()),
            },
            FileIconRequest {
                path: txt.to_string_lossy().into(),
                ext: Some("TXT".into()),
                kind: None,
            },
            // Existing .exe/.lnk prefer per-path extraction.
            FileIconRequest {
                path: exe.to_string_lossy().into(),
                ext: None,
                kind: None,
            },
            FileIconRequest {
                path: lnk.to_string_lossy().into(),
                ext: None,
                kind: None,
            },
        ];
        let out = resolver.resolve_with(&requests, 40, &mut extract);
        assert_eq!(out.len(), 4);
        assert!(out.values().all(|url| url.ends_with(":64")));
        assert_eq!(calls.lock().unwrap().len(), 4);
        assert_eq!(calls.lock().unwrap()[0].0, "type:file:pdf");
        assert_eq!(calls.lock().unwrap()[1].0, "type:file:txt");
        assert_eq!(calls.lock().unwrap()[2].0, "path:exe");
        assert_eq!(calls.lock().unwrap()[3].0, "path:lnk");

        // Second batch: everything comes from the extension or path cache, no new extraction.
        let out2 = resolver.resolve_with(&requests, 40, &mut extract);
        assert_eq!(out, out2);
        assert_eq!(calls.lock().unwrap().len(), 4);

        // A missing .exe falls back to its extension type icon and is cached by path.
        let missing = dir.join("gone.exe");
        let missing_req = vec![FileIconRequest {
            path: missing.to_string_lossy().into(),
            ext: None,
            kind: None,
        }];
        let out3 = resolver.resolve_with(&missing_req, 40, &mut extract);
        assert_eq!(out3.len(), 1);
        assert!(out3.values().next().unwrap().contains("type:file:exe:64"));
        assert_eq!(calls.lock().unwrap().len(), 5);
        let out4 = resolver.resolve_with(&missing_req, 128, &mut extract);
        assert!(out4.values().next().unwrap().ends_with(":128"));
        assert_eq!(calls.lock().unwrap().len(), 6);
        let out5 = resolver.resolve_with(&missing_req, 128, &mut extract);
        assert_eq!(out4, out5);
        assert_eq!(calls.lock().unwrap().len(), 6);

        // Folders: existing folder uses path lookup; missing folder falls back to folder type icon.
        let folder = dir.join("sub");
        std::fs::create_dir_all(&folder).expect("create folder");
        let folder_req = vec![FileIconRequest {
            path: folder.to_string_lossy().into(),
            ext: None,
            kind: Some("folder".into()),
        }];
        let out6 = resolver.resolve_with(&folder_req, 64, &mut extract);
        assert!(out6.values().next().unwrap().contains("path:"));
        let missing_folder = vec![FileIconRequest {
            path: dir.join("no-such-folder").to_string_lossy().into(),
            ext: None,
            kind: Some("folder".into()),
        }];
        let out7 = resolver.resolve_with(&missing_folder, 64, &mut extract);
        assert!(out7.values().next().unwrap().contains("type:dir:"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_extraction_returns_no_entry_so_frontend_keeps_fallback() {
        let resolver = IconResolver::new();
        let mut extract = |_: &IconLookup<'_>, _: u32| None;
        let out = resolver.resolve_with(
            &[FileIconRequest {
                path: "C:\\does-not-exist\\file.unknownext".into(),
                ext: Some("unknownext".into()),
                kind: None,
            }],
            128,
            &mut extract,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn bounded_path_cache_evicts_oldest_entries() {
        let resolver = IconResolver::new();
        let mut extract = |lookup: &IconLookup<'_>, _: u32| match lookup {
            IconLookup::Type { .. } => Some("data:image/png;base64,type".into()),
            IconLookup::Path { .. } => Some("data:image/png;base64,path".into()),
        };
        for i in 0..(PATH_CACHE_LIMIT + 5) {
            let path = format!("C:\\missing-{}.lnk", i);
            let out = resolver.resolve_with(
                &[FileIconRequest {
                    path,
                    ext: None,
                    kind: None,
                }],
                64,
                &mut extract,
            );
            assert_eq!(out.len(), 1);
        }
        let oldest_key = "file:c:\\missing-0.lnk:64";
        {
            let cache = resolver.cache.lock().unwrap();
            assert_eq!(cache.path.len(), PATH_CACHE_LIMIT);
            assert!(
                !cache.path.contains_key(oldest_key),
                "oldest path entry should be evicted"
            );
            assert!(cache
                .path
                .contains_key(&format!("file:c:\\missing-{}.lnk:64", PATH_CACHE_LIMIT + 4)));
        }
        // Re-resolving the evicted path works and re-inserts it within the same bound.
        let out = resolver.resolve_with(
            &[FileIconRequest {
                path: "C:\\missing-0.lnk".into(),
                ext: None,
                kind: None,
            }],
            64,
            &mut extract,
        );
        assert_eq!(out.len(), 1);
        let cache = resolver.cache.lock().unwrap();
        assert!(cache.path.contains_key(oldest_key));
        assert_eq!(cache.path.len(), PATH_CACHE_LIMIT);
    }

    #[test]
    fn png_data_url_is_small_for_real_icons_and_has_alpha() {
        // Smoke test against the real Windows shell; skips gracefully if unavailable (e.g. a
        // session without shell handlers).
        let resolver = IconResolver::new();
        let dir = unique_temp_dir("shell");
        let pdf = dir.join("smoke.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").expect("write pdf");
        let requests = vec![
            FileIconRequest {
                path: pdf.to_string_lossy().into(),
                ext: Some("pdf".into()),
                kind: None,
            },
            FileIconRequest {
                path: "C:\\__sift_smoke__\\sheet.xlsx".into(),
                ext: Some("xlsx".into()),
                kind: None,
            },
            FileIconRequest {
                path: dir.to_string_lossy().into(),
                ext: None,
                kind: Some("folder".into()),
            },
        ];
        let out = resolver.resolve_batch(&requests, 128);
        let _ = std::fs::remove_dir_all(&dir);
        if out.is_empty() {
            eprintln!("skipping real-shell icon smoke test: shell icon APIs returned no icons");
            return;
        }
        for (path, url) in &out {
            assert!(
                url.starts_with("data:image/png;base64,"),
                "bad url for {path}"
            );
            let b64 = &url["data:image/png;base64,".len()..];
            let png = base64_decode(b64);
            let decoder = png::Decoder::new(std::io::Cursor::new(&png));
            let mut reader = decoder.read_info().expect("decode shell icon png");
            let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
            let info = reader
                .next_frame(&mut buf)
                .expect("decode shell icon frame");
            assert_eq!(info.color_type, png::ColorType::Rgba);
            assert!(info.width > 0 && info.height > 0);
            let frame = &buf[..info.buffer_size()];
            assert!(
                frame.chunks_exact(4).any(|px| px[3] == 255),
                "icon has no opaque pixels"
            );
            assert!(
                frame.chunks_exact(4).any(|px| px[3] < 255),
                "icon has no transparent/alpha pixels"
            );
            assert!(
                url.len() < 120_000,
                "icon data URL unexpectedly large: {}",
                url.len()
            );
        }
    }

    fn base64_decode(input: &str) -> Vec<u8> {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let mut buf = 0u32;
        let mut bits = 0u32;
        for ch in input.bytes() {
            if ch == b'=' {
                break;
            }
            let Some(val) = TABLE.iter().position(|&c| c == ch) else {
                continue;
            };
            buf = (buf << 6) | val as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
                buf &= (1 << bits) - 1;
            }
        }
        out
    }
}
