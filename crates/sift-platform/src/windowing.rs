//! Window styling and foreground management helpers.

use windows_sys::Win32::Foundation::{GetLastError, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWM_BLURBEHIND, DWM_BB_BLURREGION,
    DWM_BB_ENABLE,
};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateEllipticRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn,
    HRGN, RGN_OR,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsWindow, SetForegroundWindow,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
    GWL_EXSTYLE, SPI_GETHIGHCONTRAST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows_sys::Win32::Foundation::POINT;

use crate::RawHwnd;

const SPI_GETHIGHCONTRAST_FLAG: u32 = SPI_GETHIGHCONTRAST;
const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

#[repr(C)]
struct HighContrastInfo {
    cb_size: u32,
    flags: u32,
    default_theme: *mut u16,
}

fn registry_dword(subkey: &str, name: &str) -> Option<u32> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(subkey)
        .ok()?;
    key.get_value::<u32, _>(name).ok()
}

/// Whether Windows apps use the light theme (`AppsUseLightTheme == 1`). Defaults to light when
/// the value is missing (older Windows or a fresh profile).
pub fn system_theme_is_light() -> bool {
    registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    )
    .map(|value| value != 0)
    .unwrap_or(true)
}

/// Whether Windows transparency effects are enabled (mirrors Settings ▸ Personalization ▸ Colors;
/// also the signal behind `UISettings.AdvancedEffectsEnabled`). Defaults to true.
pub fn transparency_effects_enabled() -> bool {
    registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "EnableTransparency",
    )
    .map(|value| value != 0)
    .unwrap_or(true)
}

/// Whether a Windows Contrast theme (High contrast) is active (`SPI_GETHIGHCONTRAST`).
pub fn high_contrast_active() -> bool {
    let mut info = HighContrastInfo {
        cb_size: std::mem::size_of::<HighContrastInfo>() as u32,
        flags: 0,
        default_theme: std::ptr::null_mut(),
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST_FLAG,
            info.cb_size,
            (&mut info as *mut HighContrastInfo).cast(),
            0,
        )
    };
    ok != 0 && (info.flags & HCF_HIGHCONTRASTON) != 0
}

const WS_EX_TOOLWINDOW_BITS: isize = WS_EX_TOOLWINDOW as isize;
const WS_EX_APPWINDOW_BITS: isize = WS_EX_APPWINDOW as isize;

fn hwnd(raw: RawHwnd) -> HWND {
    raw as HWND
}

/// Hide the window from Alt-Tab and Win+Tab by marking it as a tool window, then flush the frame
/// cache with `SetWindowPos(SWP_FRAMECHANGED)` so the shell re-reads the extended style.
/// (`skipTaskbar` in tauri.conf.json handles the taskbar separately.) Returns true on success.
pub fn exclude_from_alt_tab(raw: RawHwnd) -> bool {
    if raw == 0 {
        return false;
    }
    unsafe {
        let window = hwnd(raw);
        let current = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let updated = (current | WS_EX_TOOLWINDOW_BITS) & !WS_EX_APPWINDOW_BITS;
        if updated != current {
            SetWindowLongPtrW(window, GWL_EXSTYLE, updated);
        }
        SetWindowPos(
            window,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let after = GetWindowLongPtrW(window, GWL_EXSTYLE);
        (after & WS_EX_TOOLWINDOW_BITS) != 0 && (after & WS_EX_APPWINDOW_BITS) == 0
    }
}

/// Make a frameless window truly transparent (desktop visible through transparent web content).
///
/// Tauri/tao enable transparency once at creation with `DwmEnableBlurBehindWindow` and an empty
/// blur region, but any later extended-style change or frame refresh (`SetWindowLongPtrW` +
/// `SetWindowPos(SWP_FRAMECHANGED)`) can drop DWM's blur-behind state, leaving an opaque fill
/// behind transparent web content (tauri-apps/tauri#16341). Re-apply the empty-region blur
/// behind and flush the frame. Must be called after style changes and after showing the window.
pub fn enable_transparent_backdrop(raw: RawHwnd) -> bool {
    if raw == 0 {
        return false;
    }
    unsafe {
        let window = hwnd(raw);
        let region = CreateRectRgn(0, 0, -1, -1);
        if region.is_null() {
            return false;
        }
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        let hr = DwmEnableBlurBehindWindow(window, &blur);
        DeleteObject(region);
        SetWindowPos(
            window,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        hr >= 0
    }
}

/// Turn off the DWM system backdrop (Mica). Windows may assign one to the dark-themed frameless
/// window; it fills the transparent margin around the HyperGlass shape with an opaque,
/// wallpaper-tinted layer instead of letting the desktop show through.
pub fn disable_system_backdrop(raw: RawHwnd) -> bool {
    if raw == 0 {
        return false;
    }
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_NONE: i32 = 1;
    unsafe {
        let value = DWMSBT_NONE;
        DwmSetWindowAttribute(
            hwnd(raw),
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        ) >= 0
    }
}

/// Clip a window to a rounded rectangle in window-local physical pixels. The area outside the
/// region is neither drawn nor hit-tested (clicks fall through to the desktop/windows behind),
/// which lets the frameless overlay shape itself exactly to the floating glass panel while the
/// desktop stays visible around it. On success the system owns the region; on failure it is freed.
pub fn set_rounded_window_region(
    raw: RawHwnd,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    radius: i32,
) -> bool {
    if raw == 0 || width <= 0 || height <= 0 {
        return false;
    }
    let radius = radius.clamp(0, width.min(height) / 2);
    unsafe {
        let region = CreateRoundRectRgn(
            x,
            y,
            x + width + 1,
            y + height + 1,
            radius * 2,
            radius * 2,
        );
        if region.is_null() {
            return false;
        }
        let ok = SetWindowRgn(hwnd(raw), region, 1) != 0;
        if !ok {
            DeleteObject(region);
        }
        ok
    }
}

/// Clip a window to the union of a rounded panel and optional circular surfaces (the idle mode
/// dock): outside the region the window is neither drawn nor hit-tested, so clicks on the desktop
/// around the floating chip/dock reach the windows behind while the panel keeps its transparent
/// shadow margin. Coordinates are window-local device pixels; circles are `(cx, cy, radius)`.
pub fn set_composite_window_region(
    raw: RawHwnd,
    panel: (i32, i32, i32, i32),
    radius: i32,
    circles: &[(i32, i32, i32)],
) -> bool {
    if raw == 0 || panel.2 <= 0 || panel.3 <= 0 {
        return false;
    }
    let (x, y, width, height) = panel;
    let radius = radius.clamp(0, width.min(height) / 2);
    unsafe {
        let region = CreateRoundRectRgn(
            x,
            y,
            x + width + 1,
            y + height + 1,
            radius * 2,
            radius * 2,
        );
        if region.is_null() {
            return false;
        }
        for &(cx, cy, r) in circles {
            if r <= 0 {
                continue;
            }
            let circle = CreateEllipticRgn(cx - r, cy - r, cx + r + 1, cy + r + 1);
            if !circle.is_null() {
                CombineRgn(region, region, circle, RGN_OR);
                DeleteObject(circle);
            }
        }
        let ok = SetWindowRgn(hwnd(raw), region, 1) != 0;
        if !ok {
            DeleteObject(region);
        }
        ok
    }
}

/// Clip a window to the union of one or more rounded rectangles and optional circular surfaces.
/// Each rect is `(x, y, width, height, corner_radius)` in window-local device pixels; circles are
/// `(cx, cy, radius)`. Used by the fixed-envelope overlay so the glass, html and hit-testing stay
/// confined to the animated panel + dock while the window itself keeps a stable origin/size.
pub fn set_union_window_region(
    raw: RawHwnd,
    rects: &[(i32, i32, i32, i32, i32)],
    circles: &[(i32, i32, i32)],
) -> bool {
    if raw == 0 {
        return false;
    }
    unsafe {
        let mut region: HRGN = std::ptr::null_mut();
        for &(x, y, width, height, radius) in rects {
            if width <= 0 || height <= 0 {
                continue;
            }
            let radius = radius.clamp(0, width.min(height) / 2);
            let part = CreateRoundRectRgn(
                x,
                y,
                x + width + 1,
                y + height + 1,
                radius * 2,
                radius * 2,
            );
            if part.is_null() {
                continue;
            }
            if region.is_null() {
                region = part;
            } else {
                CombineRgn(region, region, part, RGN_OR);
                DeleteObject(part);
            }
        }
        for &(cx, cy, r) in circles {
            if r <= 0 {
                continue;
            }
            let circle = CreateEllipticRgn(cx - r, cy - r, cx + r + 1, cy + r + 1);
            if circle.is_null() {
                continue;
            }
            if region.is_null() {
                region = circle;
            } else {
                CombineRgn(region, region, circle, RGN_OR);
                DeleteObject(circle);
            }
        }
        if region.is_null() {
            return false;
        }
        let ok = SetWindowRgn(hwnd(raw), region, 1) != 0;
        if !ok {
            DeleteObject(region);
        }
        ok
    }
}

/// Aero/glass acrylic backdrop via the undocumented `SetWindowCompositionAttribute`
/// (`ACCENT_ENABLE_ACRYLICBLURBEHIND`). Blurs the live desktop behind the window; combined with a
/// clipped rounded window region the blur is confined to the panel and its corners stay clear.
///
/// `gradient_color_bgra` is `0xAABBGGRR` (alpha in the high byte; keep it small, e.g.
/// `0x01141418`, for nearly untinted blur — the page's glass tokens supply the tint). Loaded
/// dynamically so older Windows builds without the export simply fall back to the DWM blur
/// behind that tao already applied.
pub fn enable_acrylic_backdrop(raw: RawHwnd, gradient_color_bgra: u32) -> bool {
    if raw == 0 {
        return false;
    }
    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttributeData {
        attribute: u32,
        data: *mut std::ffi::c_void,
        size_of_data: usize,
    }
    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
    const ACCENT_FLAG_DRAW_ALL_BORDERS: u32 = 2;

    unsafe {
        let module_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let user32 = GetModuleHandleW(module_name.as_ptr());
        if user32.is_null() {
            return false;
        }
        let Some(export) = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr().cast()) else {
            return false;
        };
        let set_window_composition_attribute: SetWindowCompositionAttributeFn =
            std::mem::transmute(export);
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: ACCENT_FLAG_DRAW_ALL_BORDERS,
            gradient_color: gradient_color_bgra,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttributeData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size_of_data: std::mem::size_of::<AccentPolicy>(),
        };
        set_window_composition_attribute(hwnd(raw), &mut data) != 0
    }
}

/// Current extended window style bits (for diagnostics).
pub fn extended_style(raw: RawHwnd) -> isize {
    if raw == 0 {
        return 0;
    }
    unsafe { GetWindowLongPtrW(hwnd(raw), GWL_EXSTYLE) }
}

/// Hide a helper top-level window by exact class and title. Used to keep the single-instance
/// plugin's visible 0x0 event-target window (titled with the bundle identifier) out of
/// `Process.MainWindowTitle` / window pickers. `FindWindowW` still finds hidden windows, so the
/// single-instance handshake (WM_COPYDATA) keeps working.
pub fn hide_window_by_class_and_title(class_name: &str, title: &str) -> bool {
    let class_wide: Vec<u16> = class_name.encode_utf16().chain(std::iter::once(0)).collect();
    let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let window = FindWindowW(class_wide.as_ptr(), title_wide.as_ptr());
        if window.is_null() {
            return false;
        }
        ShowWindow(window, SW_HIDE) != 0
    }
}

/// Current Windows cursor position in physical desktop pixels (virtual-screen coordinates,
/// negative origins included). `None` if `GetCursorPos` fails.
pub fn cursor_position() -> Option<(i32, i32)> {
    unsafe {
        let mut point = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point) != 0 {
            Some((point.x, point.y))
        } else {
            None
        }
    }
}

/// Center point (screen pixels) of a top-level window's rect, for picking the monitor of the
/// previously active window on summon (parity F-WIN-05). `None` for an invalid handle or an empty
/// rect (e.g. a minimized window).
pub fn window_center(raw: RawHwnd) -> Option<(i32, i32)> {
    if raw == 0 {
        return None;
    }
    unsafe {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd(raw), &mut rect) == 0 {
            return None;
        }
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return None;
        }
        Some((
            rect.left + (rect.right - rect.left) / 2,
            rect.top + (rect.bottom - rect.top) / 2,
        ))
    }
}

/// Current display affinity (`WDA_EXCLUDEFROMCAPTURE` = 0x11 when excluded, 0 when capturable).
pub fn display_affinity(raw: RawHwnd) -> u32 {
    if raw == 0 {
        return 0;
    }
    let mut affinity: u32 = 0;
    let ok = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity(hwnd(raw), &mut affinity)
    };
    if ok != 0 {
        affinity
    } else {
        0
    }
}

/// Exclude the window from screen capture (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004+). The
/// overlay must not appear in its own glass backdrop snapshot. Returns false on failure
/// (older Windows), in which case the capture path crops out the overlay rect instead.
pub fn exclude_from_capture(raw: RawHwnd) -> bool {
    if raw == 0 {
        return false;
    }
    unsafe { SetWindowDisplayAffinity(hwnd(raw), WDA_EXCLUDEFROMCAPTURE) != 0 }
}

/// Make the window non-activating (reserved for HUD-style preview panels).
pub fn make_non_activating(raw: RawHwnd) -> bool {
    if raw == 0 {
        return false;
    }
    unsafe {
        let window = hwnd(raw);
        let current = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, current | WS_EX_NOACTIVATE as isize) != 0
    }
}

/// Handle of the foreground window, or `None` when there is none.
pub fn foreground_window() -> Option<RawHwnd> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        None
    } else {
        Some(window as RawHwnd)
    }
}

/// Process id that owns the window, or `None` if the handle is not a valid window.
pub fn window_process_id(raw: RawHwnd) -> Option<u32> {
    if !is_window(raw) {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd(raw), &mut pid);
    }
    if pid == 0 {
        None
    } else {
        Some(pid)
    }
}

/// True when `raw` refers to an existing top-level window.
pub fn is_window(raw: RawHwnd) -> bool {
    raw != 0 && unsafe { IsWindow(hwnd(raw)) != 0 }
}

/// Try to bring `raw` back to the foreground. Returns true when it became foreground.
///
/// Called right after hiding the Sift overlay. Because Sift's process owned the
/// foreground (it was just dismissed), `SetForegroundWindow` is permitted immediately; the
/// `AttachThreadInput` branch is a fallback for slow focus transitions and keyboard-dismiss paths.
pub fn restore_foreground(raw: RawHwnd) -> bool {
    if !is_window(raw) {
        return false;
    }
    unsafe {
        let target = hwnd(raw);
        if SetForegroundWindow(target) != 0 {
            return true;
        }
        let current_tid = GetCurrentThreadId();
        let foreground = GetForegroundWindow();
        let foreground_tid = if foreground.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, std::ptr::null_mut())
        };
        let target_tid = GetWindowThreadProcessId(target, std::ptr::null_mut());

        let mut attached_foreground = false;
        let mut attached_target = false;
        if foreground_tid != 0 && foreground_tid != current_tid {
            attached_foreground = AttachThreadInput(current_tid, foreground_tid, 1) != 0;
        }
        if target_tid != 0 && target_tid != current_tid && target_tid != foreground_tid {
            attached_target = AttachThreadInput(current_tid, target_tid, 1) != 0;
        }
        BringWindowToTop(target);
        let ok = SetForegroundWindow(target) != 0;
        if attached_target {
            AttachThreadInput(current_tid, target_tid, 0);
        }
        if attached_foreground {
            AttachThreadInput(current_tid, foreground_tid, 0);
        }
        ok
    }
}

/// Last Win32 error code, for logging around window operations.
pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}

/// Hide a window synchronously without activating anything else.
pub fn hide_window(raw: RawHwnd) {
    if raw != 0 {
        unsafe {
            ShowWindow(hwnd(raw), SW_HIDE);
        }
    }
}

/// Show a window without giving it focus.
pub fn show_window_no_activate(raw: RawHwnd) {
    if raw != 0 {
        unsafe {
            ShowWindow(hwnd(raw), SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_handles_are_rejected() {
        assert!(!is_window(0));
        assert!(!exclude_from_alt_tab(0));
        assert!(!exclude_from_capture(0));
        assert!(!restore_foreground(0));
        assert!(window_center(0).is_none());
    }
}
