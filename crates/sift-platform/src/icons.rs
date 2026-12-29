//! Windows shell icons for file/folder and application results.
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
//! - **Application icons** (`resolve_app_batch` / `get_app_icons`): `IconRef::App { path }` points
//!   at a Start Menu `.lnk` shortcut, an `.exe`/icon container, or an AppUserModelID (packaged
//!   apps and known-folder AppsFolder entries). Shortcuts resolve through `IShellLinkW` using the
//!   shortcut's `IconLocation` (path + icon index) first, then its target, then its AUMID, then
//!   the shell-rendered shortcut icon. Executables and icon containers are extracted at the
//!   requested size with `SHDefExtractIconW` / `PrivateExtractIconsW` (icon-index aware).
//!   Packaged apps resolve through the `shell:AppsFolder\…` shell item image; known-folder
//!   entries such as `{1AC14E77-…}\MdSched.exe` fall back to the known folder path. Items with no
//!   local icon (`ms-settings:`, protocol URIs, missing targets) return `None` and keep the drawn
//!   tile.
//!
//! Icons are rendered through GDI onto two 32bpp DIB sections (black and white backgrounds) so
//! the alpha channel can be recovered exactly for every icon style (32bpp alpha or legacy mask).
//! The visible alpha bounds are then centered and scaled to fill the icon tile (preserving
//! aspect) so small/padded resources share the same optical size as Explorer/Start. The result is
//! straight-alpha RGBA encoded to PNG with the workspace's existing `png` crate and wrapped as a
//! `data:image/png;base64,…` URL. Nothing here blocks the UI thread or panics on shell failures.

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
const APP_CACHE_LIMIT: usize = 512;

/// Fraction of the output square filled by an icon's visible content after normalization.
const ICON_FILL: f64 = 0.94;
/// Alpha threshold used to find the visible bounds of an icon.
const ALPHA_BOUNDS_THRESHOLD: u8 = 8;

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

/// Request for one application result icon (`IconRef::App { path }`): a `.lnk` shortcut path, an
/// `.exe`/icon container path, or an AppUserModelID (bare or `shell:AppsFolder\…`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppIconRequest {
    pub path: String,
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
    app: HashMap<String, Option<String>>,
    app_order: VecDeque<String>,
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
/// lifetime; per-path file icons and application icons use small bounded FIFO caches (misses are
/// cached too so unresolvable items keep their drawn fallback without re-hitting the shell).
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

    /// Resolve a batch of file/folder requests, returning `path -> PNG data URL` for every
    /// success. Missing or unresolvable items are omitted so the frontend keeps its fallback.
    pub fn resolve_batch(
        &self,
        requests: &[FileIconRequest],
        requested_size: u32,
    ) -> HashMap<String, String> {
        shell_icons::resolve_batch_shell(self, requests, requested_size)
    }

    /// Resolve a batch of application-icon requests (`IconRef::App { path }`), returning
    /// `path -> PNG data URL` for every success. Unresolvable paths are omitted so the frontend
    /// keeps its drawn application tile.
    pub fn resolve_app_batch(
        &self,
        requests: &[AppIconRequest],
        requested_size: u32,
    ) -> HashMap<String, String> {
        shell_icons::resolve_app_batch_shell(self, requests, requested_size)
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

    fn cache_get_app(&self, key: &str) -> Option<Option<String>> {
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        IconCache::get(&cache.app, key)
    }

    fn cache_put_app(&self, key: String, value: Option<String>) {
        let mut guard = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let cache = &mut *guard;
        IconCache::put(
            &mut cache.app,
            &mut cache.app_order,
            APP_CACHE_LIMIT,
            key,
            value,
        );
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

    fn resolve_app_with<F>(
        &self,
        requests: &[AppIconRequest],
        requested_size: u32,
        mut extract: F,
    ) -> HashMap<String, String>
    where
        F: FnMut(&str, u32) -> Option<String>,
    {
        let size = normalize_size(requested_size);
        let mut out = HashMap::new();
        let mut batch: HashMap<String, Option<String>> = HashMap::new();
        for req in requests {
            let raw_path = req.path.trim();
            if raw_path.is_empty() {
                continue;
            }
            let key = format!("app:{}:{}", raw_path.to_lowercase(), size);
            if let Some(value) = batch.get(&key) {
                if let Some(url) = value {
                    out.insert(req.path.clone(), url.clone());
                }
                continue;
            }
            if let Some(cached) = self.cache_get_app(&key) {
                batch.insert(key, cached.clone());
                if let Some(url) = cached {
                    out.insert(req.path.clone(), url);
                }
                continue;
            }
            let value = extract(raw_path, size);
            self.cache_put_app(key.clone(), value.clone());
            if let Some(url) = &value {
                out.insert(req.path.clone(), url.clone());
            }
            batch.insert(key, value);
        }
        out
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

/// Icon source for an application result path (`IconRef::App { path }`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum AppIconSource {
    /// Start Menu / desktop `.lnk` shortcut: resolve IconLocation, target or AUMID.
    Shortcut(String),
    /// PE / icon resource container (`.exe`, `.dll`, `.ico`, `.cpl`, …): extract at icon index.
    IconResource(String, i32),
    /// Packaged / UWP AppUserModelID (bare or stripped of `shell:AppsFolder\…`), including
    /// known-folder entries such as `{1AC14E77-…}\MdSched.exe`.
    Aumid(String),
    /// Existing file, folder or URL shortcut resolved through the shell item image factory.
    File(String),
    /// No local icon (protocol URIs such as `ms-settings:`, missing/empty paths).
    Unsupported,
}

fn is_icon_resource_ext(ext: &str) -> bool {
    matches!(
        ext,
        "exe" | "dll" | "ico" | "icl" | "cpl" | "scr" | "msc" | "sys"
    )
}

fn strip_apps_folder_prefix(raw: &str) -> Option<&str> {
    const PREFIX_LEN: usize = "shell:AppsFolder\\".len();
    if raw.len() >= PREFIX_LEN
        && raw.is_char_boundary(PREFIX_LEN)
        && raw[..PREFIX_LEN].eq_ignore_ascii_case("shell:AppsFolder\\")
    {
        Some(&raw[PREFIX_LEN..])
    } else {
        None
    }
}

/// Split a known-folder-relative AppsFolder ID (`{GUID}\relative\file.exe`) into its GUID and
/// relative path. Returns `None` for normal AUMIDs (`…!App`).
fn split_known_folder_aumid(aumid: &str) -> Option<(&str, &str)> {
    let aumid = aumid.trim();
    if !aumid.starts_with('{') {
        return None;
    }
    let close = aumid.find('}')?;
    if close != 37 {
        return None;
    }
    let guid = &aumid[..=close];
    let bytes = guid.as_bytes();
    let valid = bytes.len() == 38
        && bytes[0] == b'{'
        && bytes[37] == b'}'
        && (1..37).all(|i| {
            if matches!(i, 9 | 14 | 19 | 24) {
                bytes[i] == b'-'
            } else {
                bytes[i].is_ascii_hexdigit()
            }
        });
    if !valid {
        return None;
    }
    let rest = aumid.get(close + 1..)?.trim_start_matches('\\');
    if rest.is_empty() || rest.contains('!') {
        return None;
    }
    Some((guid, rest))
}

/// Expand `%VAR%` environment references (case-insensitive on Windows). Unknown variables stay
/// untouched so a missing variable never turns into an empty path.
fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let end = i + 1 + rel_end;
                if end > i + 1 {
                    let name: String = chars[i + 1..end].iter().collect();
                    if let Ok(value) = std::env::var(&name) {
                        if !value.is_empty() {
                            out.push_str(&value);
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Parse a shell icon location (`path` or `path,index`, where index may be negative for resource
/// IDs), expanding environment variables in the path.
fn parse_icon_location(raw: &str) -> (String, i32) {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return (String::new(), 0);
    }
    if let Some(comma) = trimmed.rfind(',') {
        let (head, tail) = trimmed.split_at(comma);
        let index_text = tail[1..].trim();
        if let Ok(index) = index_text.parse::<i32>() {
            return (
                expand_env_vars(head.trim().trim_matches('"')),
                index,
            );
        }
    }
    (expand_env_vars(trimmed), 0)
}

fn classify_app_path(raw: &str) -> AppIconSource {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return AppIconSource::Unsupported;
    }
    let cleaned = expand_env_vars(trimmed);
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return AppIconSource::Unsupported;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("ms-")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        return AppIconSource::Unsupported;
    }
    if let Some(aumid) = strip_apps_folder_prefix(cleaned) {
        let aumid = aumid.trim();
        if aumid.is_empty() {
            return AppIconSource::Unsupported;
        }
        return AppIconSource::Aumid(aumid.to_string());
    }
    if lower.starts_with("shell:") {
        return AppIconSource::File(cleaned.to_string());
    }
    if lower.ends_with(".lnk") {
        return AppIconSource::Shortcut(cleaned.to_string());
    }
    if split_known_folder_aumid(cleaned).is_some() {
        return AppIconSource::Aumid(cleaned.to_string());
    }
    let (location_path, location_index) = parse_icon_location(cleaned);
    let location_path = location_path.trim();
    if location_path.is_empty() {
        return AppIconSource::Unsupported;
    }
    let looks_like_path = location_path.contains('\\')
        || location_path.contains('/')
        || (location_path.len() >= 2 && location_path.as_bytes()[1] == b':');
    let ext = Path::new(location_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    if !looks_like_path {
        // Relative filenames (`notepad.exe`) resolve as resources; anything else is a bare
        // AppUserModelID (`Package_family!App`, `Microsoft.AutoGenerated.{GUID}`).
        if ext.as_deref().is_some_and(is_icon_resource_ext) {
            return AppIconSource::IconResource(location_path.to_string(), location_index);
        }
        return AppIconSource::Aumid(cleaned.to_string());
    }
    if ext.as_deref().is_some_and(is_icon_resource_ext) {
        return AppIconSource::IconResource(location_path.to_string(), location_index);
    }
    if location_index == 0 && Path::new(location_path).exists() {
        return AppIconSource::File(location_path.to_string());
    }
    AppIconSource::Unsupported
}

// ---------------------------------------------------------------------------
// Icon bitmap normalization (pure Rust, unit-tested)
// ---------------------------------------------------------------------------

fn opaque_bbox(width: u32, height: u32, rgba: &[u8]) -> Option<(u32, u32, u32, u32)> {
    if width == 0
        || height == 0
        || rgba.len() < width as usize * height as usize * 4
    {
        return None;
    }
    let mut x0 = width;
    let mut y0 = height;
    let mut x1 = 0u32;
    let mut y1 = 0u32;
    let mut any = false;
    for y in 0..height {
        let row = y as usize * width as usize * 4;
        for x in 0..width {
            if rgba[row + x as usize * 4 + 3] > ALPHA_BOUNDS_THRESHOLD {
                any = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    any.then_some((x0, y0, x1, y1))
}

fn axis_taps(src_len: u32, dst_len: u32) -> Vec<Vec<(usize, f64)>> {
    let mut out = Vec::with_capacity(dst_len as usize);
    if src_len == 0 || dst_len == 0 {
        return out;
    }
    if src_len >= dst_len {
        let ratio = src_len as f64 / dst_len as f64;
        for i in 0..dst_len {
            let start = i as f64 * ratio;
            let end = (i + 1) as f64 * ratio;
            let first = start.floor() as i64;
            let last = (end.ceil() as i64 - 1).max(first);
            let mut taps: Vec<(usize, f64)> = Vec::new();
            let mut total = 0.0;
            for p in first..=last {
                let overlap = end.min(p as f64 + 1.0) - start.max(p as f64);
                if overlap > 0.0 {
                    let idx = p.clamp(0, src_len as i64 - 1) as usize;
                    taps.push((idx, overlap / (end - start)));
                    total += overlap / (end - start);
                }
            }
            if total > 0.0 {
                for tap in &mut taps {
                    tap.1 /= total;
                }
            }
            out.push(taps);
        }
    } else {
        let ratio = src_len as f64 / dst_len as f64;
        for i in 0..dst_len {
            let center = (i as f64 + 0.5) * ratio - 0.5;
            let base = center.floor();
            let frac = center - base;
            let p0 = (base as i64).clamp(0, src_len as i64 - 1) as usize;
            let p1 = (base as i64 + 1).clamp(0, src_len as i64 - 1) as usize;
            if frac.abs() < 1e-9 || p0 == p1 {
                out.push(vec![(p0, 1.0)]);
            } else {
                out.push(vec![(p0, 1.0 - frac), (p1, frac)]);
            }
        }
    }
    out
}

/// Resample a source region `(sx0, sy0, cw, ch)` to `dw x dh` straight-alpha RGBA. Downscaling
/// uses area averaging; upscaling uses bilinear interpolation. Both filters run in premultiplied
/// alpha so transparent pixels never darken edges.
fn resample_region(
    src: &[u8],
    sw: u32,
    sh: u32,
    sx0: u32,
    sy0: u32,
    cw: u32,
    ch: u32,
    dw: u32,
    dh: u32,
) -> Vec<u8> {
    let mut out = vec![0u8; dw as usize * dh as usize * 4];
    if sw == 0 || sh == 0 || cw == 0 || ch == 0 || dw == 0 || dh == 0 {
        return out;
    }
    let taps_x = axis_taps(cw, dw);
    let taps_y = axis_taps(ch, dh);
    for dy in 0..dh {
        let ty = &taps_y[dy as usize];
        for dx in 0..dw {
            let tx = &taps_x[dx as usize];
            let (mut a, mut pr, mut pg, mut pb) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for &(iy, wy) in ty {
                let py = (sy0 + iy as u32).min(sh - 1);
                let row = (py * sw) as usize * 4;
                for &(ix, wx) in tx {
                    let px = (sx0 + ix as u32).min(sw - 1);
                    let idx = row + px as usize * 4;
                    let sa = src[idx + 3] as f64 / 255.0;
                    if sa <= 0.0 {
                        continue;
                    }
                    let w = wx * wy;
                    a += sa * w;
                    pr += (src[idx] as f64 / 255.0) * sa * w;
                    pg += (src[idx + 1] as f64 / 255.0) * sa * w;
                    pb += (src[idx + 2] as f64 / 255.0) * sa * w;
                }
            }
            let o = ((dy * dw + dx) * 4) as usize;
            if a > 1e-6 {
                out[o] = ((pr / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[o + 1] = ((pg / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[o + 2] = ((pb / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[o + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    out
}

/// Normalize an icon bitmap into a `output_size` square: trim transparent padding, center the
/// visible content, and scale it (preserving aspect) so its major axis fills `ICON_FILL` of the
/// tile when the source icon is smaller. Icons that already fill the tile keep their scale (they
/// are only re-centered). Returns `None` when the image has no visible pixels.
fn normalize_icon_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    output_size: u32,
) -> Option<Vec<u8>> {
    if width == 0
        || height == 0
        || output_size == 0
        || rgba.len() != width as usize * height as usize * 4
    {
        return None;
    }
    let (x0, y0, x1, y1) = opaque_bbox(width, height, rgba)?;
    let cw = x1 - x0 + 1;
    let ch = y1 - y0 + 1;
    let canvas = width.max(height) as f64;
    let content_frac = cw.max(ch) as f64 / canvas;
    let frac = content_frac.max(ICON_FILL);
    let desired = (frac * output_size as f64).round().max(1.0) as u32;
    let scale = desired as f64 / cw.max(ch) as f64;
    let dst_w = ((cw as f64 * scale).round() as u32).clamp(1, output_size);
    let dst_h = ((ch as f64 * scale).round() as u32).clamp(1, output_size);
    let ox = (output_size - dst_w) / 2;
    let oy = (output_size - dst_h) / 2;
    if width == output_size
        && height == output_size
        && dst_w == output_size
        && dst_h == output_size
        && ox == 0
        && oy == 0
    {
        return Some(rgba.to_vec());
    }
    let scaled = resample_region(rgba, width, height, x0, y0, cw, ch, dst_w, dst_h);
    let mut out = vec![0u8; (output_size * output_size * 4) as usize];
    for row in 0..dst_h {
        let src_start = (row * dst_w * 4) as usize;
        let dst_start = (((oy + row) * output_size + ox) * 4) as usize;
        let row_bytes = (dst_w * 4) as usize;
        out[dst_start..dst_start + row_bytes]
            .copy_from_slice(&scaled[src_start..src_start + row_bytes]);
    }
    Some(out)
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

    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW,
        ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        HBITMAP, HDC, HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW, SHGetFileInfoW,
        SHGetImageList, SHGetKnownFolderPath, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
        SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHIL_EXTRALARGE, SHIL_JUMBO, SIIGBF_ICONONLY,
        KF_FLAG_DEFAULT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, DrawIconEx, PrivateExtractIconsW, DI_NORMAL, HICON,
    };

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

    /// Resolve application icons (`IconRef::App { path }`: `.lnk`, `.exe`, AUMID).
    pub(super) fn resolve_app_batch_shell(
        resolver: &IconResolver,
        requests: &[AppIconRequest],
        requested_size: u32,
    ) -> HashMap<String, String> {
        let _com = ComScope::init();
        resolver.resolve_app_with(requests, requested_size, extract_app_icon)
    }

    fn extract_shell_icon(lookup: &IconLookup<'_>, size: u32) -> Option<String> {
        match lookup {
            IconLookup::Type { ext, folder } => icon_for_type(*ext, *folder, size),
            IconLookup::Path { path } => icon_for_file_target(path, 0, size),
        }
    }

    fn extract_app_icon(path: &str, size: u32) -> Option<String> {
        match classify_app_path(path) {
            AppIconSource::Shortcut(lnk) => icon_for_shortcut(&lnk, size),
            AppIconSource::IconResource(file, index) => icon_for_file_target(&file, index, size),
            AppIconSource::Aumid(aumid) => icon_for_aumid(&aumid, size),
            AppIconSource::File(file) => icon_for_shell_item(&file, size),
            AppIconSource::Unsupported => None,
        }
    }

    fn icon_from_image_list(
        index: i32,
        list: i32,
        canvas: u32,
        output_size: u32,
    ) -> Option<String> {
        unsafe {
            let images = SHGetImageList::<IImageList>(list).ok()?;
            let hicon = images.GetIcon(index, ILD_TRANSPARENT.0).ok()?;
            let url = hicon_to_data_url(hicon, canvas, output_size);
            let _ = DestroyIcon(hicon);
            url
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
            if let Some(url) =
                icon_from_image_list(info.iIcon, SHIL_JUMBO as i32, MAX_ICON_SIZE, size)
            {
                return Some(url);
            }
            if let Some(url) = icon_from_image_list(info.iIcon, SHIL_EXTRALARGE as i32, 48, size) {
                return Some(url);
            }
        }

        // Large-icon fallback (32 px class) when the system image lists are unavailable.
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
        let url = hicon_to_data_url(info.hIcon, size, size);
        let _ = unsafe { DestroyIcon(info.hIcon) };
        url
    }

    fn resolve_shortcut_path(raw: &str, lnk: &Path) -> String {
        let expanded = expand_env_vars(raw.trim().trim_matches('"'));
        let expanded = expanded.trim();
        if expanded.is_empty() {
            return String::new();
        }
        let looks_absolute = expanded.starts_with("\\\\")
            || expanded.starts_with("//")
            || (expanded.len() >= 2 && expanded.as_bytes()[1] == b':');
        if looks_absolute {
            expanded.to_string()
        } else if let Some(parent) = lnk.parent() {
            parent.join(expanded).to_string_lossy().to_string()
        } else {
            expanded.to_string()
        }
    }

    /// Resolve a Start Menu / desktop `.lnk` the way Windows does: explicit `IconLocation`
    /// (path + icon index) first, then the resolved target, then the packaged AUMID, and finally
    /// the shell-rendered shortcut itself.
    fn icon_for_shortcut(lnk: &str, size: u32) -> Option<String> {
        let lnk_path = Path::new(lnk);
        if let Some(info) = crate::shell::resolve_shortcut(lnk_path) {
            if let Some(raw_icon) = info.icon_path.as_deref() {
                let (icon_file, location_index) = parse_icon_location(raw_icon);
                if !icon_file.is_empty() {
                    let expanded = resolve_shortcut_path(&icon_file, lnk_path);
                    let lower = expanded.to_ascii_lowercase();
                    let points_to_shortcut =
                        lower.ends_with(".lnk") || expanded.eq_ignore_ascii_case(lnk);
                    if !points_to_shortcut && Path::new(&expanded).exists() {
                        let index = if location_index != 0 {
                            location_index
                        } else {
                            info.icon_index
                        };
                        if let Some(url) = icon_for_file_target(&expanded, index, size) {
                            return Some(url);
                        }
                    }
                }
            }
            if let Some(target) = info.target.as_deref() {
                let resolved = resolve_shortcut_path(target, lnk_path);
                if !resolved.is_empty() {
                    if let Some(url) = icon_for_file_target(&resolved, 0, size) {
                        return Some(url);
                    }
                }
            }
            if let Some(aumid) = info.aumid.as_deref() {
                if let Some(url) = icon_for_aumid(aumid, size) {
                    return Some(url);
                }
            }
        }
        icon_for_shell_item(lnk, size)
    }

    fn icon_for_file_target(path: &str, index: i32, size: u32) -> Option<String> {
        let target = path.trim().trim_matches('"');
        if target.is_empty() {
            return None;
        }
        if target.to_ascii_lowercase().ends_with(".lnk") {
            return icon_for_shortcut(target, size);
        }
        let is_dir = Path::new(target).is_dir();
        if !is_dir {
            if let Some(ext) = Path::new(target)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
            {
                if is_icon_resource_ext(&ext) {
                    return extract_icon_resource(target, index, size);
                }
            }
        }
        icon_for_shell_item(target, size)
    }

    fn extract_icon_resource(path: &str, index: i32, size: u32) -> Option<String> {
        if let Some(url) = shdef_extract_icon(path, index, size) {
            return Some(url);
        }
        if let Some(url) = private_extract_icon(path, index, size) {
            return Some(url);
        }
        icon_for_shell_item(path, size)
    }

    fn shdef_extract_icon(path: &str, index: i32, size: u32) -> Option<String> {
        unsafe {
            let wp = wide(path);
            let mut large = HICON::default();
            let mut small = HICON::default();
            let hr = SHDefExtractIconW(
                PCWSTR(wp.as_ptr()),
                index,
                0,
                Some(&mut large),
                Some(&mut small),
                size | (size << 16),
            );
            let mut url = None;
            if hr.is_ok() {
                if !large.is_invalid() {
                    url = hicon_to_data_url(large, size, size);
                }
                if url.is_none() && !small.is_invalid() {
                    url = hicon_to_data_url(small, size, size);
                }
            }
            if !large.is_invalid() {
                let _ = DestroyIcon(large);
            }
            if !small.is_invalid() {
                let _ = DestroyIcon(small);
            }
            url
        }
    }

    fn private_extract_icon(path: &str, index: i32, size: u32) -> Option<String> {
        let units: Vec<u16> = path.encode_utf16().collect();
        if units.is_empty() || units.len() > 259 {
            return None;
        }
        let mut buffer = [0u16; 260];
        buffer[..units.len()].copy_from_slice(&units);
        unsafe {
            let mut icons = [HICON::default()];
            let count = PrivateExtractIconsW(
                &buffer,
                index,
                size as i32,
                size as i32,
                Some(&mut icons),
                None,
                0,
            );
            if count == 0 || icons[0].is_invalid() {
                return None;
            }
            let url = hicon_to_data_url(icons[0], size, size);
            let _ = DestroyIcon(icons[0]);
            url
        }
    }

    fn parse_guid(text: &str) -> Option<GUID> {
        let s = text.trim().trim_start_matches('{').trim_end_matches('}');
        let parts: Vec<&str> = s.split('-').collect();
        if parts.len() != 5
            || parts[0].len() != 8
            || parts[1].len() != 4
            || parts[2].len() != 4
            || parts[3].len() != 4
            || parts[4].len() != 12
        {
            return None;
        }
        let data1 = u32::from_str_radix(parts[0], 16).ok()?;
        let data2 = u16::from_str_radix(parts[1], 16).ok()?;
        let data3 = u16::from_str_radix(parts[2], 16).ok()?;
        let mut data4 = [0u8; 8];
        data4[0] = u8::from_str_radix(&parts[3][0..2], 16).ok()?;
        data4[1] = u8::from_str_radix(&parts[3][2..4], 16).ok()?;
        for i in 0..6 {
            data4[2 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(GUID {
            data1,
            data2,
            data3,
            data4,
        })
    }

    fn known_folder_path(guid_text: &str) -> Option<String> {
        let guid = parse_guid(guid_text)?;
        unsafe {
            let pw = SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?;
            if pw.0.is_null() {
                return None;
            }
            let value = pw.to_string().ok();
            CoTaskMemFree(Some(pw.0 as *const _));
            value.filter(|s| !s.trim().is_empty())
        }
    }

    fn icon_for_aumid(aumid: &str, size: u32) -> Option<String> {
        let aumid = aumid.trim();
        if aumid.is_empty() {
            return None;
        }
        let parsing_name = format!("shell:AppsFolder\\{aumid}");
        if let Some(url) = icon_for_shell_item(&parsing_name, size) {
            return Some(url);
        }
        // AppsFolder also lists classic tools as known-folder-relative items
        // (e.g. `{1AC14E77-…}\MdSched.exe`); resolve the GUID to its folder and extract the file.
        if let Some((guid, relative)) = split_known_folder_aumid(aumid) {
            if let Some(folder) = known_folder_path(guid) {
                let path = Path::new(&folder).join(relative);
                if path.exists() {
                    return icon_for_file_target(&path.to_string_lossy(), 0, size);
                }
            }
        }
        None
    }

    fn icon_for_shell_item(path: &str, size: u32) -> Option<String> {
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
                .and_then(|(w, h, rgba)| normalize_icon_rgba(w, h, &rgba, size))
                .and_then(|rgba| png_data_url_rgba(size, size, &rgba));
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            result
        }
    }

    /// Draw `hicon` into a `canvas`-square DIB on black and white backgrounds, recover straight
    /// alpha, then normalize to `output_size`.
    fn hicon_to_data_url(hicon: HICON, canvas: u32, output_size: u32) -> Option<String> {
        let mut dib = DibSection::new(canvas).ok()?;
        dib.pixels().fill(0);
        unsafe {
            DrawIconEx(
                dib.dc,
                0,
                0,
                hicon,
                canvas as i32,
                canvas as i32,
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
                canvas as i32,
                canvas as i32,
                0,
                None,
                DI_NORMAL,
            )
            .ok()?;
        }
        let white = dib.pixels().to_vec();
        let rgba = rgba_from_dual_backgrounds(&black, &white);
        let normalized = normalize_icon_rgba(canvas, canvas, &rgba, output_size)?;
        png_data_url_rgba(output_size, output_size, &normalized)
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
    #[test]
    fn app_path_classification_handles_shortcuts_executables_and_aumids() {
        assert_eq!(
            classify_app_path(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Vendor App.lnk"),
            AppIconSource::Shortcut(
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Vendor App.lnk".into()
            )
        );
        assert_eq!(
            classify_app_path("  \"C:\\Program Files\\Vendor\\app.exe\" "),
            AppIconSource::IconResource(r"C:\Program Files\Vendor\app.exe".into(), 0)
        );
        assert_eq!(
            classify_app_path(r"C:\Windows\System32\imageres.dll"),
            AppIconSource::IconResource(r"C:\Windows\System32\imageres.dll".into(), 0)
        );
        assert_eq!(
            classify_app_path(r"C:\Windows\explorer.exe,0"),
            AppIconSource::IconResource(r"C:\Windows\explorer.exe".into(), 0)
        );
        assert_eq!(
            classify_app_path(r"C:\Windows\System32\imageres.dll,-114"),
            AppIconSource::IconResource(r"C:\Windows\System32\imageres.dll".into(), -114)
        );
        assert_eq!(
            classify_app_path(
                r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
            ),
            AppIconSource::Aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into())
        );
        assert_eq!(
            classify_app_path("shell:appsfolder\\Microsoft.Paint_8wekyb3d8bbwe!App"),
            AppIconSource::Aumid("Microsoft.Paint_8wekyb3d8bbwe!App".into())
        );
        assert_eq!(
            classify_app_path("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            AppIconSource::Aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into())
        );
        assert_eq!(
            classify_app_path("Microsoft.AutoGenerated.{62B3A734-7F1A-3650-0655-E0C2616C539E}"),
            AppIconSource::Aumid(
                "Microsoft.AutoGenerated.{62B3A734-7F1A-3650-0655-E0C2616C539E}".into()
            )
        );
        assert_eq!(
            classify_app_path(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\MdSched.exe"),
            AppIconSource::Aumid(
                r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\MdSched.exe".into()
            )
        );
        assert_eq!(classify_app_path("ms-settings:display"), AppIconSource::Unsupported);
        assert_eq!(
            classify_app_path("https://example.com/app"),
            AppIconSource::Unsupported
        );
        assert_eq!(classify_app_path("   "), AppIconSource::Unsupported);
        assert_eq!(
            classify_app_path(r"C:\definitely\missing\nothing.exe"),
            AppIconSource::IconResource(r"C:\definitely\missing\nothing.exe".into(), 0)
        );
        assert_eq!(
            classify_app_path("sift-unused-probe-xyz.unknownext"),
            AppIconSource::Aumid("sift-unused-probe-xyz.unknownext".into())
        );
    }

    #[test]
    fn icon_location_parsing_handles_indices_quotes_and_env_vars() {
        assert_eq!(
            parse_icon_location(r"C:\Windows\System32\imageres.dll,-114"),
            (r"C:\Windows\System32\imageres.dll".to_string(), -114)
        );
        assert_eq!(
            parse_icon_location("\"C:\\Apps\\My, App.exe\", 3"),
            (r"C:\Apps\My, App.exe".to_string(), 3)
        );
        assert_eq!(
            parse_icon_location(r"C:\Apps\app.exe"),
            (r"C:\Apps\app.exe".to_string(), 0)
        );
        assert_eq!(parse_icon_location("  "), (String::new(), 0));
        // Unknown variables stay literal instead of collapsing to an empty path.
        assert_eq!(
            expand_env_vars(r"%SIFT_PROBE_UNSET_VAR%\app.exe"),
            r"%SIFT_PROBE_UNSET_VAR%\app.exe"
        );
        if let Ok(root) = std::env::var("SystemRoot") {
            assert_eq!(
                expand_env_vars(r"%SystemRoot%\System32"),
                format!(r"{root}\System32")
            );
            let (path, index) = parse_icon_location(r"%SystemRoot%\System32\imageres.dll,-114");
            assert_eq!(path, format!(r"{root}\System32\imageres.dll"));
            assert_eq!(index, -114);
        }
    }

    #[test]
    fn known_folder_aumids_split_from_normal_aumids() {
        assert_eq!(
            split_known_folder_aumid(
                r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\MdSched.exe"
            ),
            Some((
                "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}",
                "MdSched.exe"
            ))
        );
        assert_eq!(
            split_known_folder_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            None
        );
        assert_eq!(
            split_known_folder_aumid(r"{not-a-guid}\MdSched.exe"),
            None
        );
        assert_eq!(
            split_known_folder_aumid(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\"),
            None
        );
    }

    fn solid_rgba(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        color
            .iter()
            .copied()
            .cycle()
            .take(width as usize * height as usize * 4)
            .collect()
    }

    fn fill_rect(
        rgba: &mut [u8],
        width: u32,
        x0: u32,
        y0: u32,
        w: u32,
        h: u32,
        color: [u8; 4],
    ) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let idx = ((y * width + x) * 4) as usize;
                rgba[idx..idx + 4].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn normalize_icon_scales_padded_content_to_fill_the_tile() {
        // 24x16 red mark in the corner of a 64x64 transparent canvas -> fills 94% (60x40).
        let mut rgba = vec![0u8; 64 * 64 * 4];
        fill_rect(&mut rgba, 64, 4, 6, 24, 16, [255, 0, 0, 255]);
        let out = normalize_icon_rgba(64, 64, &rgba, 64).expect("normalized");
        assert_eq!(out.len(), 64 * 64 * 4);
        let (x0, y0, x1, y1) = opaque_bbox(64, 64, &out).expect("visible pixels");
        let cw = x1 - x0 + 1;
        let ch = y1 - y0 + 1;
        assert_eq!(cw, 60, "major axis should fill 94% of 64 px");
        assert_eq!(ch, 40, "aspect ratio should be preserved");
        let cx = (x0 + x1) as i32;
        let cy = (y0 + y1) as i32;
        assert!((cx - 63).abs() <= 1, "content should be horizontally centered");
        assert!((cy - 63).abs() <= 1, "content should be vertically centered");
        let center = ((32 * 64 + 32) * 4) as usize;
        assert_eq!(&out[center..center + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn normalize_icon_centers_full_bleed_icons_without_rescaling() {
        // Full-width, half-height opaque block -> width keeps filling the tile, height is centered.
        let mut rgba = vec![0u8; 64 * 64 * 4];
        fill_rect(&mut rgba, 64, 0, 0, 64, 32, [0, 0, 255, 255]);
        let out = normalize_icon_rgba(64, 64, &rgba, 64).expect("normalized");
        let (x0, y0, x1, y1) = opaque_bbox(64, 64, &out).expect("visible pixels");
        assert_eq!((x0, x1), (0, 63));
        assert_eq!(y1 - y0 + 1, 32);
        let center = (y0 + y1) as i32;
        assert!((center - 63).abs() <= 2, "block should be vertically centered");

        // A full-bleed square icon is passed through unchanged.
        let full = solid_rgba(64, 64, [10, 200, 30, 255]);
        let same = normalize_icon_rgba(64, 64, &full, 64).expect("normalized");
        assert_eq!(same, full);

        // A 256px source downscales to the requested 64px bucket with alpha intact.
        let mut big = vec![0u8; 256 * 256 * 4];
        fill_rect(&mut big, 256, 32, 0, 192, 256, [200, 100, 50, 255]);
        let small = normalize_icon_rgba(256, 256, &big, 64).expect("normalized");
        assert_eq!(small.len(), 64 * 64 * 4);
        let (sx0, sy0, sx1, sy1) = opaque_bbox(64, 64, &small).expect("visible pixels");
        assert_eq!(sy1 - sy0 + 1, 64);
        assert!(sx1 - sx0 + 1 >= 46 && sx1 - sx0 + 1 <= 50);
    }

    #[test]
    fn normalize_icon_rejects_empty_and_invalid_bitmaps() {
        assert!(normalize_icon_rgba(64, 64, &vec![0u8; 64 * 64 * 4], 64).is_none());
        assert!(normalize_icon_rgba(64, 64, &[], 64).is_none());
        assert!(normalize_icon_rgba(0, 0, &[], 64).is_none());
        assert!(normalize_icon_rgba(64, 64, &solid_rgba(64, 64, [1, 2, 3, 255]), 0).is_none());
    }

    #[test]
    fn app_cache_caches_hits_misses_and_dedupes_batches() {
        let resolver = IconResolver::new();
        let calls = Arc::new(Mutex::new(Vec::<(String, u32)>::new()));
        let calls_ref = calls.clone();
        let mut extract = move |path: &str, size: u32| -> Option<String> {
            calls_ref.lock().unwrap().push((path.to_string(), size));
            if path.to_ascii_lowercase().contains("missing") {
                None
            } else {
                Some(format!("data:image/png;base64,{path}:{size}"))
            }
        };
        let requests = vec![
            AppIconRequest {
                path: r"C:\Apps\One.exe".into(),
            },
            // Duplicate (case-insensitive) in the same batch resolves once and maps both keys.
            AppIconRequest {
                path: r"c:\apps\one.EXE".into(),
            },
            AppIconRequest {
                path: r"C:\Apps\Missing.exe".into(),
            },
        ];
        let out = resolver.resolve_app_with(&requests, 40, &mut extract);
        assert_eq!(out.len(), 2);
        assert_eq!(
            out.get(r"C:\Apps\One.exe").map(String::as_str),
            Some("data:image/png;base64,C:\\Apps\\One.exe:64")
        );
        assert_eq!(
            out.get(r"c:\apps\one.EXE").map(String::as_str),
            Some("data:image/png;base64,C:\\Apps\\One.exe:64")
        );
        assert_eq!(calls.lock().unwrap().len(), 2, "duplicate path extracted once");

        // Second batch: hit and miss both come from the cache, no extraction.
        let out2 = resolver.resolve_app_with(&requests, 40, &mut extract);
        assert_eq!(out2, out);
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert!(out2.get(r"C:\Apps\Missing.exe").is_none());

        // A different size bucket is a separate cache entry.
        let out3 = resolver.resolve_app_with(&requests, 128, &mut extract);
        assert_eq!(
            out3.get(r"C:\Apps\One.exe").map(String::as_str),
            Some("data:image/png;base64,C:\\Apps\\One.exe:128")
        );
        assert_eq!(calls.lock().unwrap().len(), 4);
        // Empty paths are ignored entirely.
        let empty = resolver.resolve_app_with(
            &[AppIconRequest { path: "  ".into() }],
            64,
            &mut extract,
        );
        assert!(empty.is_empty());
        assert_eq!(calls.lock().unwrap().len(), 4);
    }

    #[test]
    fn app_cache_is_bounded_and_evicts_oldest_entries() {
        let resolver = IconResolver::new();
        let mut extract = |path: &str, size: u32| Some(format!("url:{path}:{size}"));
        for i in 0..(APP_CACHE_LIMIT + 5) {
            let out = resolver.resolve_app_with(
                &[AppIconRequest {
                    path: format!(r"C:\Apps\Evict-{i}.exe"),
                }],
                64,
                &mut extract,
            );
            assert_eq!(out.len(), 1);
        }
        let oldest_key = r"app:c:\apps\evict-0.exe:64";
        {
            let cache = resolver.cache.lock().unwrap();
            assert_eq!(cache.app.len(), APP_CACHE_LIMIT);
            assert!(!cache.app.contains_key(oldest_key));
            assert!(cache
                .app
                .contains_key(&format!(r"app:c:\apps\evict-{}.exe:64", APP_CACHE_LIMIT + 4)));
        }
        let out = resolver.resolve_app_with(
            &[AppIconRequest {
                path: r"C:\Apps\Evict-0.exe".into(),
            }],
            64,
            &mut extract,
        );
        assert_eq!(out.len(), 1);
        let cache = resolver.cache.lock().unwrap();
        assert!(cache.app.contains_key(oldest_key));
        assert_eq!(cache.app.len(), APP_CACHE_LIMIT);
    }

    #[cfg(windows)]
    fn create_test_shortcut(
        path: &Path,
        target: &str,
        icon_location: &str,
        icon_index: i32,
    ) -> bool {
        use windows::core::{Interface, PCWSTR};
        use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let _ = std::fs::remove_file(path);
        let to_wide = |s: &str| -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let wide_path = to_wide(&path.to_string_lossy());
        let wide_target = to_wide(target);
        let wide_icon = to_wide(icon_location);
        unsafe {
            let Ok(link) =
                CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
            else {
                return false;
            };
            if link.SetPath(PCWSTR(wide_target.as_ptr())).is_err() {
                return false;
            }
            if !icon_location.is_empty()
                && link
                    .SetIconLocation(PCWSTR(wide_icon.as_ptr()), icon_index)
                    .is_err()
            {
                return false;
            }
            let Ok(file) = link.cast::<IPersistFile>() else {
                return false;
            };
            file.Save(PCWSTR(wide_path.as_ptr()), true).is_ok()
        }
    }

    #[test]
    fn real_app_icons_resolve_for_shortcut_exe_icon_index_and_aumid() {
        // Real-shell smoke test: skips gracefully when shell/COM APIs are unavailable.
        let resolver = IconResolver::new();
        let dir = unique_temp_dir("app-shell");
        let system_root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        let explorer = system_root.join("explorer.exe");
        let imageres = system_root.join("System32").join("imageres.dll");
        let lnk = dir.join("Sift App Icon Test.lnk");
        let mut requests: Vec<AppIconRequest> = Vec::new();
        let mut requested_paths: Vec<String> = Vec::new();

        if explorer.exists() {
            let exe = explorer.to_string_lossy().to_string();
            requests.push(AppIconRequest { path: exe.clone() });
            requested_paths.push(exe);
        }
        if imageres.exists() {
            let dll = imageres.to_string_lossy().to_string();
            requests.push(AppIconRequest { path: dll.clone() });
            requested_paths.push(dll);
        }
        if explorer.exists()
            && imageres.exists()
            && create_test_shortcut(&lnk, &explorer.to_string_lossy(), &imageres.to_string_lossy(), -114)
        {
            // The shortcut's IconLocation (dll + negative resource index) must round-trip.
            if let Some(info) = crate::shell::resolve_shortcut(&lnk) {
                assert_eq!(info.icon_index, -114);
                assert!(info
                    .icon_path
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().ends_with("imageres.dll")));
            }
            let lnk_str = lnk.to_string_lossy().to_string();
            requests.push(AppIconRequest { path: lnk_str.clone() });
            requested_paths.push(lnk_str);
        }
        // Packaged-app AUMID: only test extraction if the app is present on this machine.
        requests.push(AppIconRequest {
            path: "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
        });
        requested_paths.push("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into());

        let out = resolver.resolve_app_batch(&requests, 64);
        let out128 = resolver.resolve_app_batch(&requests, 128);

        // Unresolvable special items return no entry (frontend keeps the drawn tile).
        let unsupported = resolver.resolve_app_batch(
            &[
                AppIconRequest {
                    path: "ms-settings:display".into(),
                },
                AppIconRequest {
                    path: r"C:\definitely\missing\sift-no-such-app.exe".into(),
                },
            ],
            64,
        );
        assert!(unsupported.is_empty());

        if out.is_empty() {
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("skipping real app icon smoke test: shell icon APIs returned no icons");
            return;
        }
        let payloads: Vec<&String> = requested_paths
            .iter()
            .filter_map(|path| out.get(path))
            .collect();
        assert!(!payloads.is_empty(), "expected at least one resolved app icon");
        for url in payloads {
            let png = decode_png_data_url(url).expect("valid PNG data URL");
            assert_eq!(png.color_type, png::ColorType::Rgba);
            assert_eq!((png.width, png.height), (64, 64));
            assert!(
                png.rgba.chunks_exact(4).any(|px| px[3] == 255),
                "icon has no opaque pixels"
            );
            assert!(
                png.rgba.chunks_exact(4).any(|px| px[3] < 255),
                "icon has no transparent/alpha pixels"
            );
            assert!(url.len() < 120_000, "app icon data URL unexpectedly large");
        }
        if let Some(url) = out128.get("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
            .or_else(|| out128.get(&requested_paths[0]))
        {
            let png = decode_png_data_url(url).expect("valid 128 px PNG");
            assert_eq!((png.width, png.height), (128, 128));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct DecodedPng {
        width: u32,
        height: u32,
        color_type: png::ColorType,
        rgba: Vec<u8>,
    }

    fn decode_png_data_url(url: &str) -> Option<DecodedPng> {
        let b64 = url.strip_prefix("data:image/png;base64,")?;
        let bytes = base64_decode(b64);
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
        let info = reader.next_frame(&mut buf).ok()?;
        buf.truncate(info.buffer_size());
        Some(DecodedPng {
            width: info.width,
            height: info.height,
            color_type: info.color_type,
            rgba: buf,
        })
    }

}
