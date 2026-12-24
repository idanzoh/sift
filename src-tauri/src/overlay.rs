//! Overlay lifecycle: native preparation, summon (position + size + show + focus), dismiss
//! (hide + restore previous foreground window), glass material, global hotkey registration with
//! graceful fallback on conflicts.
//!
//! ## Glass surface on Windows
//!
//! Primary: **HyperGlass** via the vendored `rf-glass` crate (MIT, from gelenmedya/rustyfiles,
//! commit 7adc402). The overlay window is created with `transparent: true` and
//! `noRedirectionBitmap: true`; `rf-glass` captures the live screen behind it (Windows.Graphics.
//! Capture session with a window exclusion list, or DXGI Desktop Duplication + `WDA_EXCLUDEFROM
//! CAPTURE`) and draws refracted, mip-blurred glass into a DirectComposition swap chain on the
//! window with `topmost = false` — behind WebView2's own transparent windowed surface. The page
//! gets the `.rf-glass` class so its placeholder panel fill is transparent over the real glass.
//!
//! The window is the panel plus a transparent margin (`SHADOW_MARGIN` = 28 logical px) on every
//! side. `GlassOptions::shape` draws the glass panel inside that larger window and
//! `GlassOptions::shadow` draws HyperGlass's soft shadow (`Shadow::SOFT`, 0 4px 22px, 26 px reach)
//! into the margin. The frontend reports its panel size (and whether the idle mode dock is shown)
//! over the `sift://panel-size` Tauri event; this module sizes/repositions the window,
//! updates the glass shape (interpolated over 320 ms for layout changes) and tells the page the
//! final in-window geometry over `sift://layout`.
//!
//! Look and tone wiring (all over Tauri events; no extra IPC commands needed):
//! - `sift://glass-look`  → `rf_glass::set_look(LookParams)`
//! - `sift://glass-dark`  → `rf_glass::set_dark(hwnd, dark)`
//! - `sift://glass-lens`  → `rf_glass::set_lens(hwnd, 0, Some(LensSpec), animate)` (the
//!   clear selection lens, with rf-glass's own four-edge spring)
//! - `sift://glass` (Rust → page) reports `rf-glass` / `acrylic` / `solid` + `backdrop_luma`.
//!
//! Fallback: **acrylic** — the window is clipped to a rounded rectangle with `SetWindowRgn` and
//! `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` blurs the desktop inside it,
//! with the CSS glass tokens on top. Used when `rf-glass` fails to attach or reports
//! `GlassState::Failed`, and for A/B debugging via `SIFT_LEGACY_GLASS=1` (the pre-rename
//! variable name is also accepted).
//!
//! T0 **solid**: reduce transparency, a Windows Contrast theme, or Windows transparency effects
//! turned off bypass glass entirely (no capture, no acrylic) and draw the token CSS solid surface.
//! See `docs/adr/0001-stack.md` for the measurements behind both paths.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sift_core::{AppConfig, HotkeyBinding, OpenAt, ThemePreference};
use sift_platform::hotkey::{HotkeyError, HotkeyRegistration};
use sift_platform::{screen, windowing};
use tauri::{AppHandle, Emitter, Listener, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::placement::{
    self, Envelope, PanelSpec, PlacedPanel, Placement, WorkArea,
};
pub use crate::placement::{
    DEFAULT_PANEL_HEIGHT, MAX_PANEL_LOGICAL_HEIGHT, MAX_PANEL_LOGICAL_WIDTH, PANEL_RADIUS,
    SHADOW_MARGIN,
};
use crate::state::{lock, AppState, BackdropInfo, HotkeyAttempt, HotkeyStatus};

pub const OVERLAY_LABEL: &str = "overlay";
pub const SETTINGS_LABEL: &str = "settings";
pub const EVENT_SUMMONED: &str = "sift://summoned";
pub const EVENT_CONFIG_CHANGED: &str = "config://changed";
const EVENT_PANEL_SIZE: &str = "sift://panel-size";
const EVENT_GLASS_LOOK: &str = "sift://glass-look";
const EVENT_GLASS_DARK: &str = "sift://glass-dark";
const EVENT_GLASS_LENS: &str = "sift://glass-lens";
const EVENT_LAYOUT: &str = "sift://layout";
const EVENT_GLASS: &str = "sift://glass";
const EVENT_DISMISSED: &str = "sift://dismissed";
const EVENT_MOTION: &str = "sift://motion";

const MIN_PANEL_HEIGHT: f32 = placement::MIN_PANEL_HEIGHT;
/// Layout morph duration; mirrors `--dur-panel` / spring-soft in the design tokens.
const PANEL_MORPH_MS: u64 = 320;
/// `0xAABBGGRR`: almost clear acrylic blur with a hint of dark blue-grey; the glass tokens tint.
const ACRYLIC_TINT_BGRA: u32 = 0x0114_1418;

/// Alternate bindings tried in order when the configured hotkey is taken (parity K-01 /
/// F-KEY-02: Ctrl+Space first, then Ctrl+Alt+Space; the rest are extra conflict-safe options).
pub const FALLBACK_BINDINGS: &[&str] = &[
    "Ctrl+Space",
    "Ctrl+Alt+Space",
    "Alt+Shift+Space",
    "Ctrl+Shift+Space",
];

/// True while the overlay's glass is drawn by the `rf-glass` HyperGlass engine. False means the
/// acrylic/DWM fallback (rounded window region + accent blur + CSS glass tokens) is active.
static RF_GLASS: AtomicBool = AtomicBool::new(false);
/// True while the T0 solid fallback is active (reduce transparency / contrast theme / OS
/// transparency effects off): no capture, no acrylic blur, CSS token surface only.
static SOLID_MODE: AtomicBool = AtomicBool::new(false);
/// Effective glass polarity last set by the frontend (true = dark tint / light text).
static GLASS_DARK: AtomicBool = AtomicBool::new(true);
/// LookParams seeded from config appearance and updated live by `sift://glass-look`.
static LOOK_PARAMS: Mutex<rf_glass::LookParams> = Mutex::new(rf_glass::LookParams::DEFAULT);

const HOME_PANEL: PanelSpec = PanelSpec {
    width: 680.0,
    height: 473.0,
    dock: true,
};

static PANEL: Mutex<PanelSpec> = Mutex::new(HOME_PANEL);
/// Last home-state panel spec reported by the frontend (kept across dismissals so the next summon
/// opens at the real home size instead of morphing from the compact default).
static HOME_SPEC: Mutex<PanelSpec> = Mutex::new(HOME_PANEL);
static PLACED: Mutex<Option<PlacedPanel>> = Mutex::new(None);
static WORK_AREA: Mutex<Option<WorkArea>> = Mutex::new(None);
/// How the current visible session's panel is anchored in its work area (`appearance.openAt`).
static PLACEMENT: Mutex<Placement> = Mutex::new(Placement::ActiveDisplay);
/// Fixed window rect (physical px) that fits every panel size; set before showing and kept for
/// the whole visible session so viewport origin/size never change mid-morph.
static ENVELOPE: Mutex<Option<Envelope>> = Mutex::new(None);
/// Base panel shape animation (layout/height/width morphs inside the envelope).
static BASE: Mutex<BaseState> = Mutex::new(BaseState::IDLE);
/// Presentation animation (summon reveal / dismiss transform + opacity).
static PRESENT: Mutex<PresentState> = Mutex::new(PresentState::IDLE);
static ANIM_RUN_GEN: AtomicU64 = AtomicU64::new(0);
static DISMISSING: AtomicBool = AtomicBool::new(false);
static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
static LUMA_POLL_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresentKind {
    Idle,
    Reveal,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ease {
    Spring,
    SpringSoft,
    In,
}

impl Ease {
    fn eval(self, t: f64) -> f64 {
        match self {
            Ease::Spring => cubic_bezier(0.20, 0.90, 0.25, 1.06, t),
            Ease::SpringSoft => cubic_bezier(0.24, 0.86, 0.26, 1.02, t),
            Ease::In => cubic_bezier(0.40, 0.0, 0.90, 0.30, t),
        }
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` evaluated at progress `t` (bisection on the x curve).
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let bez = |a: f64, b: f64, s: f64| -> f64 {
        let inv = 1.0 - s;
        3.0 * inv * inv * s * a + 3.0 * inv * s * s * b + s * s * s
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut s = t;
    for _ in 0..22 {
        s = (lo + hi) * 0.5;
        if bez(x1, x2, s) < t {
            lo = s;
        } else {
            hi = s;
        }
    }
    bez(y1, y2, s).clamp(0.0, 1.10)
}

#[derive(Clone, Copy, Debug)]
struct PresentFrame {
    offset: f64,
    scale: f32,
    ty: f32,
    opacity: f32,
}

#[derive(Clone, Copy, Debug)]
struct PresentState {
    kind: PresentKind,
    frames: [PresentFrame; 3],
    count: usize,
    easing: Ease,
    start: Option<Instant>,
    duration_ms: f64,
}

impl PresentState {
    const IDLE: PresentState = PresentState {
        kind: PresentKind::Idle,
        frames: [
            PresentFrame { offset: 0.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
            PresentFrame { offset: 1.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
            PresentFrame { offset: 1.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
        ],
        count: 1,
        easing: Ease::Spring,
        start: None,
        duration_ms: 0.0,
    };

    fn reveal(now: Instant, from: Option<(f32, f32, f32)>) -> PresentState {
        if let Some((scale, ty, opacity)) = from {
            PresentState {
                kind: PresentKind::Reveal,
                frames: [
                    PresentFrame { offset: 0.0, scale, ty, opacity },
                    PresentFrame { offset: 1.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
                    PresentFrame { offset: 1.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
                ],
                count: 2,
                easing: Ease::Spring,
                start: Some(now),
                duration_ms: (MOTION_DUR_REVEAL_MS) as f64,
            }
        } else {
            PresentState {
                kind: PresentKind::Reveal,
                frames: [
                    PresentFrame { offset: 0.0, scale: 0.955, ty: -10.0, opacity: 0.0 },
                    PresentFrame { offset: 0.5, scale: 0.985, ty: -2.0, opacity: 1.0 },
                    PresentFrame { offset: 1.0, scale: 1.0, ty: 0.0, opacity: 1.0 },
                ],
                count: 3,
                easing: Ease::Spring,
                start: Some(now),
                duration_ms: MOTION_DUR_REVEAL_MS as f64,
            }
        }
    }

    fn dismiss(now: Instant, from: (f32, f32, f32)) -> PresentState {
        PresentState {
            kind: PresentKind::Dismiss,
            frames: [
                PresentFrame { offset: 0.0, scale: from.0, ty: from.1, opacity: from.2 },
                PresentFrame { offset: 1.0, scale: 0.96, ty: -6.0, opacity: 0.0 },
                PresentFrame { offset: 1.0, scale: 0.96, ty: -6.0, opacity: 0.0 },
            ],
            count: 2,
            easing: Ease::In,
            start: Some(now),
            duration_ms: MOTION_DUR_DISMISS_MS as f64,
        }
    }
}

const MOTION_DUR_REVEAL_MS: u64 = 360;
const MOTION_DUR_DISMISS_MS: u64 = 120;

#[derive(Clone, Copy, Debug)]
struct BaseState {
    current: [f32; 4],
    from: [f32; 4],
    to: [f32; 4],
    start: Option<Instant>,
    duration_ms: f64,
    easing: Ease,
    emit_final: bool,
}

impl BaseState {
    const IDLE: BaseState = BaseState {
        current: [0.0; 4],
        from: [0.0; 4],
        to: [0.0; 4],
        start: None,
        duration_ms: PANEL_MORPH_MS as f64,
        easing: Ease::SpringSoft,
        emit_final: false,
    };
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// Evaluate the base shape animation; returns `(shape, active)`.
fn eval_base(b: &BaseState, now: Instant) -> ([f32; 4], bool) {
    let Some(start) = b.start else {
        return (b.current, false);
    };
    let elapsed = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
    let progress = (elapsed / b.duration_ms.max(1.0)).clamp(0.0, 1.0);
    let active = elapsed < b.duration_ms;
    if !active {
        return (b.to, false);
    }
    let e = b.easing.eval(progress) as f32;
    (lerp4(b.from, b.to, e), true)
}

/// Evaluate the presentation animation with WAAPI keyframe easing semantics (the timing function
/// eases each keyframe segment): returns `(scale, translate_y, opacity, active)`.
fn eval_present(p: &PresentState, now: Instant) -> (f32, f32, f32, bool) {
    if p.kind == PresentKind::Idle {
        return (1.0, 0.0, 1.0, false);
    }
    let Some(start) = p.start else {
        return (1.0, 0.0, 1.0, false);
    };
    let elapsed = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
    let active = elapsed < p.duration_ms;
    let progress = (elapsed / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
    let count = p.count.clamp(1, 3);
    if count == 1 {
        let f = p.frames[0];
        return (f.scale, f.ty, f.opacity, active);
    }
    let last = count - 1;
    if progress >= p.frames[last].offset {
        let f = p.frames[last];
        return (f.scale, f.ty, f.opacity, active);
    }
    for i in 0..last {
        let a = p.frames[i];
        let b = p.frames[i + 1];
        if progress >= a.offset && progress <= b.offset {
            let span = (b.offset - a.offset).max(1e-6);
            let local = ((progress - a.offset) / span).clamp(0.0, 1.0);
            let e = p.easing.eval(local) as f32;
            return (
                a.scale + (b.scale - a.scale) * e,
                a.ty + (b.ty - a.ty) * e,
                a.opacity + (b.opacity - a.opacity) * e,
                active,
            );
        }
    }
    let f = p.frames[0];
    (f.scale, f.ty, f.opacity, active)
}

/// Apply the panel transform (scale around top-center + translateY, matching the page's
/// `transform-origin: 50% 12%`) to a window-local physical shape.
fn present_shape(base: [f32; 4], scale: f32, ty: f32) -> [f32; 4] {
    let ox = base[0] + base[2] * 0.5;
    let oy = base[1] + base[3] * 0.12;
    [
        ox + (base[0] - ox) * scale,
        oy + (base[1] - oy) * scale + ty,
        (base[2] * scale).max(0.0),
        (base[3] * scale).max(0.0),
    ]
}

fn current_present_values(now: Instant) -> (f32, f32, f32) {
    let p = *lock(&PRESENT);
    let (s, ty, op, _) = eval_present(&p, now);
    (s, ty, op)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SummonedPayload {
    show_ms: f64,
    backdrop_capture_ms: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PanelSizePayload {
    width: f32,
    height: f32,
    #[serde(default)]
    dock: bool,
    #[serde(default = "default_true")]
    animate: bool,
    #[serde(default)]
    home: bool,
}

#[derive(Debug, Deserialize)]
struct MotionPayload {
    reduce: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct LookPayload {
    frost: f32,
    tint: f32,
    refraction: f32,
    saturation: f32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DarkPayload {
    dark: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct LensPayload {
    key: u64,
    rect: [f32; 4],
    clip: [f32; 4],
    radius: f32,
}

#[derive(Debug, Deserialize)]
struct LensEvent {
    lens: Option<LensPayload>,
    #[serde(default)]
    animate: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LayoutPayload {
    phase: &'static str,
    scale: f64,
    margin: f64,
    width: f64,
    height: f64,
    shell: [f64; 4],
    from: Option<[f64; 4]>,
    dock_x: Option<f64>,
    dock_y: Option<f64>,
    animate: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GlassPayload {
    mode: &'static str,
    luma: Option<f32>,
    scale: f64,
}

pub fn overlay_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(OVERLAY_LABEL)
}

/// Convert Tauri's `windows::Win32::Foundation::HWND` into the platform crate's raw handle.
fn raw_hwnd(window: &WebviewWindow) -> Option<isize> {
    window.hwnd().ok().map(|hwnd| hwnd.0 as isize)
}

fn env_flag(name: &str) -> bool {
    sift_core::env::var(name)
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// T0: OS/appearance signals that should bypass glass entirely for legibility.
fn wants_solid_tier(config: &AppConfig) -> bool {
    config.appearance.reduce_transparency
        || windowing::high_contrast_active()
        || !windowing::transparency_effects_enabled()
}

/// Map `appearance.glassIntensity` (0.0 most transparent ..= 1.0 most opaque) to a HyperGlass
/// LookParams preset. Config does not carry explicit material/LookParams fields yet; Settings
/// sends live values over `sift://glass-look` until the core config schema grows them.
fn look_for_intensity(intensity: f32) -> rf_glass::LookParams {
    let v = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        0.72
    };
    let (frost, tint, refraction, saturation) = if v < 0.36 {
        // Clear
        (10.0, 12.0, 92.0, 72.0)
    } else if v < 0.88 {
        // Tinted — the rf-glass default Look
        (52.0, 50.0, 67.0, 62.0)
    } else {
        // Opaque
        (90.0, 100.0, 14.0, 48.0)
    };
    rf_glass::LookParams {
        frost,
        tint,
        refraction,
        saturation,
    }
}

/// Starting glass polarity from config theme: explicit Light/Dark wins, System follows Windows.
fn initial_dark(config: &AppConfig) -> bool {
    match config.appearance.theme {
        ThemePreference::Light => false,
        ThemePreference::Dark => true,
        ThemePreference::System => !windowing::system_theme_is_light(),
    }
}

fn dock_circles(panel_rel: (i32, i32, i32, i32), scale: f64) -> Vec<(i32, i32, i32)> {
    let (x, y, w, _h) = panel_rel;
    let gap = (f64::from(placement::DOCK_GAP_LOGICAL) * scale).round() as i32;
    let size = (52.0 * scale).round() as i32;
    let step = (62.0 * scale).round() as i32;
    let radius = (size / 2).max(1);
    (0..4)
        .map(|i| {
            let cx = x + w + gap + i * step + size / 2;
            let cy = y + size / 2;
            (cx, cy, radius)
        })
        .collect()
}

fn current_envelope(work: WorkArea) -> Envelope {
    if let Some(env) = *lock(&ENVELOPE) {
        return env;
    }
    placement::envelope_for(*lock(&PLACEMENT), work)
}

fn panel_shape_in_env(work: WorkArea, env: Envelope, spec: PanelSpec) -> (PlacedPanel, [f32; 4]) {
    let panel = placement::panel_rect(*lock(&PLACEMENT), work, spec);
    let shape = [
        (panel.x - env.x) as f32,
        (panel.y - env.y) as f32,
        panel.w as f32,
        panel.h as f32,
    ];
    (panel, shape)
}

fn default_panel_shape(scale: f64, spec: PanelSpec) -> [f32; 4] {
    let m = placement::margin_px(scale) as f32;
    let w = (f64::from(spec.width) * scale).round().max(1.0) as f32;
    let h = (f64::from(spec.height) * scale).round().max(1.0) as f32;
    [m, m, w, h]
}

fn shape_for_spec(scale: f64, spec: PanelSpec) -> [f32; 4] {
    let work = *lock(&WORK_AREA);
    if let Some(work) = work {
        let env = current_envelope(work);
        let (_, shape) = panel_shape_in_env(work, env, spec);
        shape
    } else {
        default_panel_shape(scale, spec)
    }
}

fn glass_options(scale: f64, dark: bool, shape: [f32; 4], radius_px: f32) -> rf_glass::GlassOptions {
    let _ = scale;
    rf_glass::GlassOptions {
        dark,
        radius_px: Some(radius_px.max(1.0)),
        cut_corners: true,
        shape: Some(shape),
        shadow: Some(rf_glass::Shadow::SOFT),
    }
}

/// `rf-glass` options for the current geometry (envelope-relative when an envelope is active).
fn rf_glass_options_for(scale: f64, dark: bool, spec: PanelSpec) -> rf_glass::GlassOptions {
    glass_options(scale, dark, shape_for_spec(scale, spec), PANEL_RADIUS * scale as f32)
}

fn apply_fallback_region_scaled(
    raw: isize,
    panel_rel: (i32, i32, i32, i32),
    radius: i32,
    circles: &[(i32, i32, i32)],
) {
    if raw == 0 {
        return;
    }
    if !windowing::set_composite_window_region(raw, panel_rel, radius, circles) {
        log::warn!(
            "could not apply overlay window region (hwnd={raw:#x}, panel={panel_rel:?}, radius={radius}, circles={})",
            circles.len()
        );
    }
}

fn apply_fallback_region(raw: isize, scale: f64, panel_rel: (i32, i32, i32, i32), dock: bool) {
    let radius = (PANEL_RADIUS as f64 * scale).round().max(0.0) as i32;
    let circles = if dock {
        dock_circles(panel_rel, scale)
    } else {
        Vec::new()
    };
    apply_fallback_region_scaled(raw, panel_rel, radius, &circles);
}

/// Keep the window region clipped to the current animated panel + dock so clicks on the transparent
/// envelope around the panel still reach the windows behind. For HyperGlass the region is padded by
/// the shadow margin so the soft shadow is never clipped.
fn apply_region_frame(
    raw: isize,
    scale: f64,
    base_shape: [f32; 4],
    final_shape: [f32; 4],
    present_scale: f32,
    dock: bool,
) {
    if raw == 0 {
        return;
    }
    let px = round_px(f64::from(final_shape[0]));
    let py = round_px(f64::from(final_shape[1]));
    let pw = round_px(f64::from(final_shape[2])).max(1);
    let ph = round_px(f64::from(final_shape[3])).max(1);
    let radius = ((PANEL_RADIUS as f64 * scale) * f64::from(present_scale)).round().max(1.0) as i32;
    if RF_GLASS.load(Ordering::SeqCst) {
        let m = placement::margin_px(scale);
        let mut rects: Vec<(i32, i32, i32, i32, i32)> = vec![(
            px - m,
            py - m,
            pw + 2 * m,
            ph + 2 * m,
            radius + m,
        )];
        if dock {
            let bx = round_px(f64::from(base_shape[0]));
            let by = round_px(f64::from(base_shape[1]));
            let bw = round_px(f64::from(base_shape[2])).max(1);
            let gap = round_px(f64::from(placement::DOCK_GAP_LOGICAL) * scale);
            let row = round_px(f64::from(placement::DOCK_WIDTH_LOGICAL) * scale);
            let pad = round_px(10.0 * scale).max(2);
            let hover = round_px(12.0 * scale);
            let tip_h = round_px(58.0 * scale);
            let h = round_px(52.0 * scale) + pad * 2 + tip_h;
            rects.push((
                bx + bw + gap - pad - hover,
                by - pad,
                row + pad * 2 + hover,
                h,
                round_px(30.0 * scale),
            ));
        }
        let _ = windowing::set_union_window_region(raw, &rects, &[]);
    } else {
        let circles = if dock {
            let base_rel = (
                round_px(f64::from(base_shape[0])),
                round_px(f64::from(base_shape[1])),
                round_px(f64::from(base_shape[2])).max(1),
                round_px(f64::from(base_shape[3])).max(1),
            );
            dock_circles(base_rel, scale)
        } else {
            Vec::new()
        };
        apply_fallback_region_scaled(raw, (px, py, pw, ph), radius, &circles);
    }
}

/// Compose the current base shape + presentation transform and apply it to the native surface.
fn apply_glass_state(app: &AppHandle, raw: isize, now: Instant) {
    let _ = app;
    if raw == 0 {
        return;
    }
    let scale = lock(&WORK_AREA).map(|w| w.scale).unwrap_or(1.0);
    let dark = GLASS_DARK.load(Ordering::SeqCst);
    let base_shape = {
        let mut b = lock(&BASE);
        let (shape, active) = eval_base(&b, now);
        if !active && b.start.is_some() {
            b.current = b.to;
            b.start = None;
        }
        shape
    };
    let (pscale, pty, popacity) = current_present_values(now);
    let final_shape = present_shape(base_shape, pscale, pty);
    let dock = lock(&PLACED).map(|p| p.dock).unwrap_or_else(|| lock(&PANEL).dock);
    if RF_GLASS.load(Ordering::SeqCst) {
        let radius = (PANEL_RADIUS * scale as f32) * pscale;
        rf_glass::set_options(raw, glass_options(scale, dark, final_shape, radius));
        rf_glass::set_effects(
            raw,
            rf_glass::GlassEffects {
                opacity: popacity.clamp(0.0, 1.0),
                ..Default::default()
            },
        );
    }
    apply_region_frame(raw, scale, base_shape, final_shape, pscale, dock);
}

fn glass_mode_name() -> &'static str {
    if SOLID_MODE.load(Ordering::SeqCst) {
        "solid"
    } else if RF_GLASS.load(Ordering::SeqCst) {
        "rf-glass"
    } else {
        "acrylic"
    }
}

fn emit_glass_status(app: &AppHandle, _raw: isize, luma: Option<f32>, scale: f64) {
    let _ = app.emit_to(
        OVERLAY_LABEL,
        EVENT_GLASS,
        GlassPayload {
            mode: glass_mode_name(),
            luma,
            scale,
        },
    );
}

/// One-time native preparation after the windows exist: event listeners, Alt-Tab exclusion and
/// the glass material (HyperGlass via `rf-glass`, falling back to acrylic/DWM; T0 solid bypass),
/// then hide the window until summoned.
pub fn prepare(app: &AppHandle) {
    let Some(window) = overlay_window(app) else {
        log::error!("overlay window is missing from tauri.conf.json");
        return;
    };
    let Some(raw) = raw_hwnd(&window) else {
        log::error!("could not obtain overlay HWND");
        return;
    };
    register_listeners(app);
    let state = app.state::<AppState>();
    state.overlay_hwnd.store(raw, Ordering::SeqCst);
    let _ = windowing::disable_system_backdrop(raw);

    if env_flag("PLAIN_WINDOW") {
        log::warn!("SIFT_PLAIN_WINDOW set: skipping native overlay styling");
        let _ = window.hide();
        return;
    }

    let config = lock(&state.config).clone();
    let look = look_for_intensity(config.appearance.glass_intensity);
    *lock(&LOOK_PARAMS) = look;
    rf_glass::set_look(look);
    let dark = initial_dark(&config);
    GLASS_DARK.store(dark, Ordering::SeqCst);

    if wants_solid_tier(&config) {
        SOLID_MODE.store(true, Ordering::SeqCst);
        RF_GLASS.store(false, Ordering::SeqCst);
        apply_legacy_glass(app, raw, true);
        *lock(&state.overlay_panel_height) = HOME_PANEL.height;
        let _ = window.hide();
        log::info!("glass=solid (T0: reduce transparency / contrast theme / transparency off)");
        return;
    }

    if !env_flag("LEGACY_GLASS") {
        let alt_tab = windowing::exclude_from_alt_tab(raw);
        let dwm = windowing::enable_transparent_backdrop(raw);
        let scale = window.scale_factor().unwrap_or(1.0);
        let spec = *lock(&PANEL);
        let attached = rf_glass::attach_with(raw, rf_glass_options_for(scale, dark, spec));
        if attached && !matches!(rf_glass::state(raw), rf_glass::GlassState::Failed(_)) {
            RF_GLASS.store(true, Ordering::SeqCst);
            SOLID_MODE.store(false, Ordering::SeqCst);
            let _ = window.eval("document.documentElement.classList.add('rf-glass')");
            log::info!(
                "overlay HWND={raw:#x} glass=rf-glass(HyperGlass) alt_tab_excluded={alt_tab} dwm_backdrop={dwm} capture_mode={:?} exstyle={:#x}",
                rf_glass::capture_mode(),
                windowing::extended_style(raw)
            );
            let _ = window.hide();
            return;
        }
        let reason = match rf_glass::state(raw) {
            rf_glass::GlassState::Failed(why) => why,
            other => format!("attach failed ({other:?})"),
        };
        log::warn!("rf-glass could not attach: {reason}; using the acrylic fallback");
        rf_glass::detach(raw);
        state.push_warning(format!(
            "HyperGlass backdrop unavailable ({reason}); using the acrylic fallback."
        ));
    }

    apply_legacy_glass(app, raw, false);
    let _ = window.hide();
}

fn register_listeners(app: &AppHandle) {
    let handle = app.clone();
    app.listen(EVENT_PANEL_SIZE, move |event| {
        match serde_json::from_str::<PanelSizePayload>(event.payload()) {
            Ok(payload) => handle_panel_size(&handle, payload),
            Err(err) => log::warn!("panel-size payload ignored: {err}"),
        }
    });
    app.listen(EVENT_GLASS_LOOK, move |event| {
        match serde_json::from_str::<LookPayload>(event.payload()) {
            Ok(payload) => {
                let look = rf_glass::LookParams {
                    frost: payload.frost,
                    tint: payload.tint,
                    refraction: payload.refraction,
                    saturation: payload.saturation,
                }
                .clamped();
                *lock(&LOOK_PARAMS) = look;
                rf_glass::set_look(look);
                log::debug!("glass look updated: {look:?}");
            }
            Err(err) => log::warn!("glass-look payload ignored: {err}"),
        }
    });
    let handle = app.clone();
    app.listen(EVENT_GLASS_DARK, move |event| {
        match serde_json::from_str::<DarkPayload>(event.payload()) {
            Ok(payload) => {
                GLASS_DARK.store(payload.dark, Ordering::SeqCst);
                let raw = handle.state::<AppState>().overlay_hwnd.load(Ordering::SeqCst);
                if raw != 0 && RF_GLASS.load(Ordering::SeqCst) {
                    rf_glass::set_dark(raw, payload.dark);
                    apply_glass_state(&handle, raw, Instant::now());
                }
            }
            Err(err) => log::warn!("glass-dark payload ignored: {err}"),
        }
    });
    let handle = app.clone();
    app.listen(EVENT_GLASS_LENS, move |event| {
        match serde_json::from_str::<LensEvent>(event.payload()) {
            Ok(payload) => {
                let raw = handle.state::<AppState>().overlay_hwnd.load(Ordering::SeqCst);
                if raw == 0 || !RF_GLASS.load(Ordering::SeqCst) {
                    return;
                }
                let lens = payload.lens.map(|lens| rf_glass::LensSpec {
                    key: lens.key,
                    rect: lens.rect,
                    clip: lens.clip,
                    radius: lens.radius,
                });
                rf_glass::set_lens(raw, 0, lens, payload.animate);
            }
            Err(err) => log::warn!("glass-lens payload ignored: {err}"),
        }
    });
    app.listen(EVENT_MOTION, move |event| {
        match serde_json::from_str::<MotionPayload>(event.payload()) {
            Ok(payload) => REDUCE_MOTION.store(payload.reduce, Ordering::SeqCst),
            Err(err) => log::warn!("motion payload ignored: {err}"),
        }
    });
}

fn handle_panel_size(app: &AppHandle, payload: PanelSizePayload) {
    if !payload.width.is_finite() || !payload.height.is_finite() {
        return;
    }
    let spec = PanelSpec {
        width: payload.width.clamp(360.0, MAX_PANEL_LOGICAL_WIDTH),
        height: payload
            .height
            .clamp(MIN_PANEL_HEIGHT, MAX_PANEL_LOGICAL_HEIGHT as f32),
        dock: payload.dock,
    };
    if payload.home {
        *lock(&HOME_SPEC) = spec;
    }
    {
        let mut current = lock(&PANEL);
        if *current != spec {
            log::debug!("panel spec {current:?} -> {spec:?}");
            *current = spec;
        }
    }
    *lock(&app.state::<AppState>().overlay_panel_height) = spec.height;
    if let Some(window) = overlay_window(app) {
        if window.is_visible().unwrap_or(false) && !DISMISSING.load(Ordering::SeqCst) {
            layout_panel(app, &window, payload.animate);
        }
    }
}

/// The fallback glass path: tool-window style, optional acrylic accent blur, DWM transparent
/// backdrop, rounded window region (panel + mode dock circles) and display-affinity exclusion.
fn apply_legacy_glass(app: &AppHandle, raw: isize, solid: bool) {
    let alt_tab = windowing::exclude_from_alt_tab(raw);
    let acrylic = if solid {
        false
    } else {
        windowing::enable_acrylic_backdrop(raw, ACRYLIC_TINT_BGRA)
    };
    let dwm = windowing::enable_transparent_backdrop(raw);
    let capture = if solid || env_flag("NO_CAPTURE_EXCLUSION") {
        false
    } else {
        windowing::exclude_from_capture(raw)
    };
    if let Some(window) = overlay_window(app) {
        let scale = *lock(&app.state::<AppState>().overlay_scale);
        let spec = *lock(&PANEL);
        let shape = shape_for_spec(scale, spec);
        let panel_rel = (
            round_px(f64::from(shape[0])),
            round_px(f64::from(shape[1])),
            round_px(f64::from(shape[2])).max(1),
            round_px(f64::from(shape[3])).max(1),
        );
        apply_fallback_region(raw, scale, panel_rel, spec.dock);
        let _ = window;
    }
    log::info!(
        "overlay HWND={raw:#x} glass={} alt_tab_excluded={alt_tab} acrylic_backdrop={acrylic} dwm_backdrop={dwm} capture_excluded={capture} exstyle={:#x} affinity={:#x}",
        if solid { "solid(T0)" } else { "acrylic" },
        windowing::extended_style(raw),
        windowing::display_affinity(raw)
    );
    if !alt_tab || (!solid && !acrylic) || !dwm {
        log::debug!(
            "overlay native state partial (alt_tab={alt_tab}, acrylic={acrylic}, dwm={dwm}, hwnd={raw:#x}, exstyle={:#x})",
            windowing::extended_style(raw)
        );
    }
}

/// Switch from HyperGlass to the acrylic fallback after a runtime failure (`GlassState::Failed`).
fn fall_back_to_legacy(app: &AppHandle, raw: isize, reason: &str) {
    RF_GLASS.store(false, Ordering::SeqCst);
    rf_glass::detach(raw);
    if let Some(window) = overlay_window(app) {
        let _ = window.eval("document.documentElement.classList.remove('rf-glass')");
    }
    let warning = format!("HyperGlass backdrop stopped ({reason}); using the acrylic fallback.");
    log::warn!("{warning}");
    app.state::<AppState>().push_warning(warning);
    apply_legacy_glass(app, raw, false);
    if let Some(window) = overlay_window(app) {
        let scale = window.scale_factor().unwrap_or(1.0);
        emit_glass_status(app, raw, None, scale);
    }
}

fn monitor_work_area(monitor: &Monitor) -> WorkArea {
    let work = monitor.work_area();
    WorkArea {
        x: work.position.x,
        y: work.position.y,
        w: work.size.width as i32,
        h: work.size.height as i32,
        scale: monitor.scale_factor(),
    }
}

fn monitor_info(monitor: &Monitor) -> placement::MonitorInfo {
    let pos = monitor.position();
    let size = monitor.size();
    placement::MonitorInfo {
        work: monitor_work_area(monitor),
        bounds: placement::Rect {
            x: pos.x,
            y: pos.y,
            w: size.width as i32,
            h: size.height as i32,
        },
        name: monitor.name().cloned(),
    }
}

fn collect_monitors(app: &AppHandle) -> Vec<placement::MonitorInfo> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(monitor_info)
        .collect()
}

fn save_last_position(app: &AppHandle, panel: PlacedPanel, work: WorkArea) {
    let monitors = collect_monitors(app);
    let saved = placement::LastPosition::capture(panel, work, &monitors);
    let path = sift_core::paths::last_position_path();
    match placement::save_last_position(&path, &saved) {
        Ok(()) => log::debug!(
            "remembered overlay last position ({},{}) scale={} (monitor {:?}) at {}",
            saved.x,
            saved.y,
            saved.scale,
            saved.monitor,
            path.display()
        ),
        Err(err) => log::warn!(
            "could not save last overlay position to {}: {err}",
            path.display()
        ),
    }
}

/// Active-display resolution (preserved): monitor of the previously active window's center,
/// else the monitor under the pointer, else the current monitor, else the primary monitor.
fn active_display_work_area(
    app: &AppHandle,
    window: &WebviewWindow,
    preferred_foreground: Option<isize>,
) -> Option<WorkArea> {
    let active_monitor = preferred_foreground.and_then(|raw| {
        let (cx, cy) = windowing::window_center(raw)?;
        app.monitor_from_point(cx as f64, cy as f64).ok().flatten()
    });
    let used_active = active_monitor.is_some();
    let cursor = app.cursor_position().ok();
    let monitor = active_monitor
        .or_else(|| cursor.and_then(|pos| app.monitor_from_point(pos.x, pos.y).ok().flatten()))
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        log::warn!("no monitor information available; keeping the overlay at its previous position");
        return None;
    };
    let work = monitor.work_area();
    log::debug!(
        "overlay target monitor {:?} ({}) scale={} work=({},{} {}x{})",
        monitor.name(),
        if used_active { "active window" } else { "pointer" },
        monitor.scale_factor(),
        work.position.x,
        work.position.y,
        work.size.width,
        work.size.height
    );
    Some(monitor_work_area(&monitor))
}

/// Resolve the target work area and placement mode for a fresh summon based on
/// `appearance.openAt`: active display (unchanged default), near pointer, or last position
/// (falling back to active display when there is no restorable saved position).
fn resolve_target(
    app: &AppHandle,
    window: &WebviewWindow,
    config: &AppConfig,
    preferred_foreground: Option<isize>,
    spec: PanelSpec,
) -> Option<(WorkArea, Placement)> {
    match config.appearance.open_at {
        OpenAt::NearPointer => {
            if let Some(pointer) = windowing::cursor_position() {
                if let Ok(Some(monitor)) = app.monitor_from_point(pointer.0 as f64, pointer.1 as f64) {
                    let work = monitor_work_area(&monitor);
                    let anchor = placement::near_pointer_anchor(work, pointer, spec);
                    log::info!(
                        "open-at nearPointer: pointer=({},{}) monitor={:?} work=({},{} {}x{}) scale={} anchor=({},{}) ({:.0}x{:.0} logical)",
                        pointer.0,
                        pointer.1,
                        monitor.name(),
                        work.x,
                        work.y,
                        work.w,
                        work.h,
                        work.scale,
                        anchor.0,
                        anchor.1,
                        spec.width,
                        spec.height
                    );
                    return Some((
                        work,
                        Placement::Anchored {
                            x: anchor.0,
                            y: anchor.1,
                        },
                    ));
                }
            }
            log::warn!("near-pointer placement unavailable (cursor/monitor lookup failed); using the active display");
        }
        OpenAt::LastPosition => {
            let path = sift_core::paths::last_position_path();
            if let Some(saved) = placement::load_last_position(&path) {
                let monitors = collect_monitors(app);
                if let Some(work) = placement::monitor_for_saved_position(&saved, &monitors) {
                    log::info!(
                        "open-at lastPosition: saved=({},{}) savedScale={} monitor={:?} -> work=({},{} {}x{}) scale={}",
                        saved.x,
                        saved.y,
                        saved.scale,
                        saved.monitor,
                        work.x,
                        work.y,
                        work.w,
                        work.h,
                        work.scale
                    );
                    return Some((
                        work,
                        Placement::Anchored {
                            x: saved.x,
                            y: saved.y,
                        },
                    ));
                }
                log::info!(
                    "open-at lastPosition: saved ({},{}) is outside every attached work area; falling back to active display",
                    saved.x,
                    saved.y
                );
            } else {
                log::debug!("no usable saved last position at {}; using the active display", path.display());
            }
        }
        OpenAt::ActiveDisplay => {}
    }
    let work = active_display_work_area(app, window, preferred_foreground)?;
    Some((work, Placement::ActiveDisplay))
}

fn apply_window_bounds(window: &WebviewWindow, rect: (i32, i32, i32, i32)) {
    let (x, y, w, h) = rect;
    let w = w.max(1) as u32;
    let h = h.max(1) as u32;
    let sized = window
        .outer_size()
        .map(|s| s.width == w && s.height == h)
        .unwrap_or(false);
    let placed = window
        .outer_position()
        .map(|p| p.x == x && p.y == y)
        .unwrap_or(false);
    if !sized {
        let _ = window.set_size(PhysicalSize::new(w, h));
    }
    if !placed {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

fn round_px(v: f64) -> i32 {
    v.round() as i32
}

fn emit_layout_panel(
    app: &AppHandle,
    phase: &'static str,
    env: Envelope,
    scale: f64,
    panel: PlacedPanel,
    shape: [f32; 4],
    from: Option<[f32; 4]>,
    animate: bool,
) {
    let to_shell = |s: [f32; 4]| -> [f64; 4] {
        [
            f64::from(s[0]) / scale,
            f64::from(s[1]) / scale,
            f64::from(s[2]) / scale,
            f64::from(s[3]) / scale,
        ]
    };
    let gap = round_px(f64::from(placement::DOCK_GAP_LOGICAL) * scale);
    let dock = panel.dock.then(|| {
        (
            f64::from(panel.x - env.x + panel.w + gap) / scale,
            f64::from(panel.y - env.y) / scale,
        )
    });
    let payload = LayoutPayload {
        phase,
        scale,
        margin: f64::from(SHADOW_MARGIN),
        width: f64::from(env.w) / scale,
        height: f64::from(env.h) / scale,
        shell: to_shell(shape),
        from: from.map(to_shell),
        dock_x: dock.map(|d| d.0),
        dock_y: dock.map(|d| d.1),
        animate,
    };
    let _ = app.emit_to(OVERLAY_LABEL, EVENT_LAYOUT, payload);
}

fn emit_final_layout(app: &AppHandle) {
    let Some(work) = *lock(&WORK_AREA) else {
        return;
    };
    let env = current_envelope(work);
    let Some(panel) = *lock(&PLACED) else {
        return;
    };
    let shape = [
        (panel.x - env.x) as f32,
        (panel.y - env.y) as f32,
        panel.w as f32,
        panel.h as f32,
    ];
    emit_layout_panel(app, "final", env, work.scale, panel, shape, None, false);
    log::debug!(
        "overlay layout morphed in {PANEL_MORPH_MS} ms: panel {panel:?} envelope {env:?}"
    );
}

fn advance_anim_states(now: Instant) -> (bool, bool, bool, bool) {
    let (base_active, emit_final) = {
        let mut b = lock(&BASE);
        let (_, active) = eval_base(&b, now);
        let mut emit = false;
        if b.start.is_some() && !active {
            b.current = b.to;
            b.start = None;
            if b.emit_final {
                b.emit_final = false;
                emit = true;
            }
        }
        (active, emit)
    };
    let (present_active, dismiss_done) = {
        let mut p = lock(&PRESENT);
        let (_, _, _, active) = eval_present(&p, now);
        let mut done = false;
        if p.start.is_some() && !active {
            if p.kind == PresentKind::Reveal {
                *p = PresentState::IDLE;
            } else if p.kind == PresentKind::Dismiss {
                done = true;
            }
        }
        (active, done)
    };
    (base_active, emit_final, present_active, dismiss_done)
}

fn has_active_animation(now: Instant) -> bool {
    let (_, base_active) = eval_base(&*lock(&BASE), now);
    let p = *lock(&PRESENT);
    let (_, _, _, present_active) = eval_present(&p, now);
    base_active || present_active
}

/// Ensure the animation runner thread is running (a new generation supersedes older runners).
fn kick_animation(app: &AppHandle, raw: isize) {
    if raw == 0 {
        return;
    }
    let gen = ANIM_RUN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    std::thread::spawn(move || {
        loop {
            if ANIM_RUN_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let now = Instant::now();
            let (base_active, emit_final, present_active, dismiss_done) = advance_anim_states(now);
            if ANIM_RUN_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            apply_glass_state(&handle, raw, now);
            if emit_final && !DISMISSING.load(Ordering::SeqCst) {
                emit_final_layout(&handle);
            }
            if dismiss_done {
                finish_dismiss_hide(&handle, gen);
                return;
            }
            if !base_active && !present_active {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    });
}

fn finish_dismiss_hide(app: &AppHandle, gen: u64) {
    if ANIM_RUN_GEN.load(Ordering::SeqCst) != gen {
        return;
    }
    if !DISMISSING.swap(false, Ordering::SeqCst) {
        return;
    }
    let restore = DISMISS_RESTORE_FOCUS.swap(false, Ordering::SeqCst);
    hide_overlay_now(app, restore, false);
}

/// Hide the overlay immediately, reset the motion state and (when asked) tell the page so it can
/// clear its state while hidden. Used by blur / Settings / reduced-motion dismissal.
fn hide_overlay_now(app: &AppHandle, restore_focus: bool, notify: bool) {
    ANIM_RUN_GEN.fetch_add(1, Ordering::SeqCst);
    DISMISSING.store(false, Ordering::SeqCst);
    DISMISS_RESTORE_FOCUS.store(false, Ordering::SeqCst);
    *lock(&PRESENT) = PresentState::IDLE;
    *lock(&BASE) = BaseState::IDLE;
    if let (Some(panel), Some(work)) = (*lock(&PLACED), *lock(&WORK_AREA)) {
        save_last_position(app, panel, work);
    }
    *lock(&PLACED) = None;
    *lock(&PANEL) = *lock(&HOME_SPEC);
    let Some(window) = overlay_window(app) else {
        return;
    };
    let _ = window.hide();
    LUMA_POLL_GEN.fetch_add(1, Ordering::SeqCst);
    let state = app.state::<AppState>();
    let raw = state.overlay_hwnd.load(Ordering::SeqCst);
    if raw != 0 && RF_GLASS.load(Ordering::SeqCst) {
        rf_glass::set_lens(raw, 0, None, false);
        rf_glass::set_effects(raw, rf_glass::GlassEffects::default());
    }
    if notify {
        let _ = app.emit_to(OVERLAY_LABEL, EVENT_DISMISSED, ());
    }
    let previous = lock(&state.previous_foreground).take();
    if restore_focus {
        if let Some(previous) = previous {
            let restored = windowing::restore_foreground(previous);
            log::debug!(
                "overlay dismissed; previous foreground restored={restored} (hwnd={previous:#x})"
            );
        }
    }
}

/// Size/position the overlay window for the current [`PANEL`] spec inside the fixed envelope.
/// Layout changes morph only the glass shape + page shell (inside the constant window); the window
/// itself never resizes/moves while visible, so the page viewport never jumps.
fn layout_panel(app: &AppHandle, window: &WebviewWindow, animate: bool) {
    let Some(work) = *lock(&WORK_AREA) else {
        return;
    };
    let raw = raw_hwnd(window).unwrap_or(0);
    let scale = work.scale;
    let spec = *lock(&PANEL);
    let env = current_envelope(work);
    let (new_panel, new_shape) = panel_shape_in_env(work, env, spec);
    let prev = *lock(&PLACED);
    let prev_differs = prev
        .map(|p| p.x != new_panel.x || p.y != new_panel.y || p.w != new_panel.w || p.h != new_panel.h || p.dock != new_panel.dock)
        .unwrap_or(false);
    let do_anim = animate
        && prev.is_some()
        && prev_differs
        && !REDUCE_MOTION.load(Ordering::SeqCst)
        && !DISMISSING.load(Ordering::SeqCst);
    let now = Instant::now();

    if !do_anim {
        {
            let mut b = lock(&BASE);
            *b = BaseState {
                current: new_shape,
                from: new_shape,
                to: new_shape,
                start: None,
                duration_ms: PANEL_MORPH_MS as f64,
                easing: Ease::SpringSoft,
                emit_final: false,
            };
        }
        *lock(&PLACED) = Some(new_panel);
        emit_layout_panel(app, "final", env, scale, new_panel, new_shape, None, false);
        log::debug!(
            "overlay layout final: panel {new_panel:?} envelope {env:?} scale {scale} mode {}",
            glass_mode_name()
        );
        *lock(&app.state::<AppState>().overlay_panel_height) = new_panel.h as f32 / scale as f32;
        if has_active_animation(now) {
            kick_animation(app, raw);
        } else {
            ANIM_RUN_GEN.fetch_add(1, Ordering::SeqCst);
            apply_glass_state(app, raw, now);
        }
        return;
    }

    let from_shape = {
        let b = *lock(&BASE);
        let (shape, _) = eval_base(&b, now);
        if shape[2] <= 0.5 || shape[3] <= 0.5 {
            let p = prev.unwrap_or(new_panel);
            [
                (p.x - env.x) as f32,
                (p.y - env.y) as f32,
                p.w as f32,
                p.h as f32,
            ]
        } else {
            shape
        }
    };
    {
        let mut b = lock(&BASE);
        *b = BaseState {
            current: from_shape,
            from: from_shape,
            to: new_shape,
            start: Some(now),
            duration_ms: PANEL_MORPH_MS as f64,
            easing: Ease::SpringSoft,
            emit_final: true,
        };
    }
    *lock(&PLACED) = Some(new_panel);
    emit_layout_panel(
        app,
        "start",
        env,
        scale,
        new_panel,
        new_shape,
        Some(from_shape),
        true,
    );
    log::debug!(
        "overlay layout morph start: panel {new_panel:?} from {from_shape:?} envelope {env:?} scale {scale}"
    );
    kick_animation(app, raw);
}

static DISMISS_RESTORE_FOCUS: AtomicBool = AtomicBool::new(false);

pub fn summon(app: &AppHandle) {
    let started = Instant::now();
    let Some(window) = overlay_window(app) else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    let resummon = visible && DISMISSING.load(Ordering::SeqCst);
    if visible && !resummon {
        return;
    }
    let state = app.state::<AppState>();
    let overlay_raw = raw_hwnd(&window).unwrap_or(0);

    if resummon {
        ANIM_RUN_GEN.fetch_add(1, Ordering::SeqCst);
        DISMISSING.store(false, Ordering::SeqCst);
        DISMISS_RESTORE_FOCUS.store(false, Ordering::SeqCst);
    } else {
        let own_pid = std::process::id();
        if let Some(previous) = windowing::foreground_window() {
            let from_own_process = windowing::window_process_id(previous) == Some(own_pid);
            if previous != overlay_raw && previous != 0 && !from_own_process {
                *lock(&state.previous_foreground) = Some(previous);
            }
        }
    }

    if RF_GLASS.load(Ordering::SeqCst) {
        if let rf_glass::GlassState::Failed(reason) = rf_glass::state(overlay_raw) {
            fall_back_to_legacy(app, overlay_raw, &reason);
        }
    }

    let config = lock(&state.config).clone();
    if wants_solid_tier(&config) && !SOLID_MODE.load(Ordering::SeqCst) {
        RF_GLASS.store(false, Ordering::SeqCst);
        SOLID_MODE.store(true, Ordering::SeqCst);
        rf_glass::detach(overlay_raw);
        let _ = window.eval("document.documentElement.classList.remove('rf-glass')");
        apply_legacy_glass(app, overlay_raw, true);
    }

    let work = if resummon {
        *lock(&WORK_AREA)
    } else {
        let preferred_foreground = *lock(&state.previous_foreground);
        let spec = *lock(&PANEL);
        let resolved = resolve_target(app, &window, &config, preferred_foreground, spec);
        if let Some((work, placement)) = resolved {
            *lock(&WORK_AREA) = Some(work);
            *lock(&PLACEMENT) = placement;
            log::debug!(
                "overlay placement mode {:?} panel anchor {:?} work {work:?}",
                config.appearance.open_at,
                placement
            );
        }
        resolved.map(|(work, _)| work)
    };
    let scale = match work {
        Some(work) => work.scale,
        None => window.scale_factor().unwrap_or(1.0),
    };
    *lock(&state.overlay_scale) = scale;

    let now = Instant::now();
    let prev_present = if resummon {
        Some(current_present_values(now))
    } else {
        None
    };
    let native_present = RF_GLASS.load(Ordering::SeqCst) && !REDUCE_MOTION.load(Ordering::SeqCst);
    *lock(&PRESENT) = if native_present {
        PresentState::reveal(now, prev_present.map(|(s, ty, op)| (s, ty, op)))
    } else {
        PresentState::IDLE
    };

    if let Some(work) = work {
        let env = if resummon {
            lock(&ENVELOPE).unwrap_or_else(|| placement::envelope_for(*lock(&PLACEMENT), work))
        } else {
            let env = placement::envelope_for(*lock(&PLACEMENT), work);
            *lock(&ENVELOPE) = Some(env);
            apply_window_bounds(&window, (env.x, env.y, env.w, env.h));
            env
        };
        let win_rect = (env.x, env.y, env.w, env.h);
        let spec = if resummon {
            let home = *lock(&HOME_SPEC);
            *lock(&PANEL) = home;
            home
        } else {
            *lock(&PANEL)
        };
        let (panel, shape) = panel_shape_in_env(work, env, spec);
        {
            let mut b = lock(&BASE);
            *b = BaseState {
                current: shape,
                from: shape,
                to: shape,
                start: None,
                duration_ms: PANEL_MORPH_MS as f64,
                easing: Ease::SpringSoft,
                emit_final: false,
            };
        }
        *lock(&PLACED) = Some(panel);
        *lock(&state.overlay_panel_height) = panel.h as f32 / scale as f32;
        emit_layout_panel(app, "final", env, scale, panel, shape, None, false);
        log::info!(
            "overlay placed: mode={} anchor={:?} window {win_rect:?} panel {panel:?} scale {scale} glass {}",
            config.appearance.open_at.as_str(),
            *lock(&PLACEMENT),
            glass_mode_name()
        );
    }

    if RF_GLASS.load(Ordering::SeqCst) {
        rf_glass::set_dark(overlay_raw, GLASS_DARK.load(Ordering::SeqCst));
    }
    apply_glass_state(app, overlay_raw, now);

    if !resummon {
        let _ = window.show();
    }
    let _ = window.set_focus();
    if RF_GLASS.load(Ordering::SeqCst) {
        rf_glass::shown(overlay_raw);
        #[cfg(debug_assertions)]
        probe_first_glass_frame(overlay_raw);
    }
    // First attempt right away; tao rebuilds the ex-style when it processes `show()` on the main
    // thread, so we re-assert again once the show has landed (see `reassert_overlay_styles`, the
    // delayed re-check below and the Focused(true) handler).
    reassert_overlay_styles(app);
    let reassert_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        reassert_overlay_styles(&reassert_handle);
        std::thread::sleep(Duration::from_millis(160));
        reassert_overlay_styles(&reassert_handle);
    });

    if has_active_animation(now) {
        kick_animation(app, overlay_raw);
    }

    // Legacy acrylic path only: snapshot the backdrop behind the panel (BitBlt) for tooling and
    // the planned capture-to-frontend glass fallback. HyperGlass captures and renders its own.
    let backdrop = if RF_GLASS.load(Ordering::SeqCst) || SOLID_MODE.load(Ordering::SeqCst) {
        None
    } else {
        capture_backdrop(&window, &config)
    };
    let backdrop_ms = backdrop.as_ref().map(|b| b.capture_ms);
    *lock(&state.last_backdrop) = backdrop;

    // Mode/luma updates + runtime-failure watchdog for the page.
    spawn_luma_poller(app, overlay_raw);
    emit_glass_status(app, overlay_raw, if RF_GLASS.load(Ordering::SeqCst) { rf_glass::backdrop_luma(overlay_raw) } else { None }, scale);

    let show_ms = started.elapsed().as_secs_f64() * 1000.0;
    let _ = app.emit_to(
        OVERLAY_LABEL,
        EVENT_SUMMONED,
        SummonedPayload {
            show_ms,
            backdrop_capture_ms: backdrop_ms,
        },
    );
    log::info!(
        "overlay summoned in {:.1} ms (glass: {}, backdrop capture: {})",
        show_ms,
        glass_mode_name(),
        backdrop_ms
            .map(|ms| format!("{ms:.1} ms"))
            .unwrap_or_else(|| "unavailable".into())
    );
}

/// Poll `rf_glass::backdrop_luma` a few times a second while the overlay is visible, so the page
/// can pick light/dark tone (0.58 / 0.46 thresholds + hysteresis) and keep the glass tint dark
/// flag in sync. Also downgrades to acrylic if HyperGlass reports `GlassState::Failed`.
fn spawn_luma_poller(app: &AppHandle, raw: isize) {
    let gen = LUMA_POLL_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    std::thread::spawn(move || {
        let mut last: Option<Option<f32>> = None;
        let mut hidden_ticks = 0u32;
        loop {
            if LUMA_POLL_GEN.load(Ordering::SeqCst) != gen {
                break;
            }
            let Some(window) = overlay_window(&handle) else {
                break;
            };
            if !window.is_visible().unwrap_or(false) {
                hidden_ticks += 1;
                if hidden_ticks > 3 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }
            hidden_ticks = 0;
            if RF_GLASS.load(Ordering::SeqCst) {
                if let rf_glass::GlassState::Failed(reason) = rf_glass::state(raw) {
                    fall_back_to_legacy(&handle, raw, &reason);
                }
            }
            let luma = if RF_GLASS.load(Ordering::SeqCst) {
                rf_glass::backdrop_luma(raw)
            } else {
                None
            };
            let changed = match last {
                None => true,
                Some(prev) => match (prev, luma) {
                    (Some(a), Some(b)) => (a - b).abs() > 0.004,
                    (None, None) => false,
                    _ => true,
                },
            };
            if changed {
                let scale = *lock(&handle.state::<AppState>().overlay_scale);
                emit_glass_status(&handle, raw, luma, scale);
                last = Some(luma);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
}

/// Hide the overlay and give focus back to the window that was active before summoning
/// (Esc, hotkey toggle, tray).
pub fn dismiss(app: &AppHandle) {
    dismiss_inner(app, true);
}

fn dismiss_inner(app: &AppHandle, restore_focus: bool) {
    let Some(window) = overlay_window(app) else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    if DISMISSING.load(Ordering::SeqCst) {
        if restore_focus {
            DISMISS_RESTORE_FOCUS.store(true, Ordering::SeqCst);
        }
        return;
    }
    let state = app.state::<AppState>();
    let raw = state.overlay_hwnd.load(Ordering::SeqCst);
    if !RF_GLASS.load(Ordering::SeqCst) || REDUCE_MOTION.load(Ordering::SeqCst) || raw == 0 {
        hide_overlay_now(app, restore_focus, true);
        return;
    }
    let now = Instant::now();
    let from = current_present_values(now);
    DISMISSING.store(true, Ordering::SeqCst);
    DISMISS_RESTORE_FOCUS.store(restore_focus, Ordering::SeqCst);
    *lock(&PRESENT) = PresentState::dismiss(now, from);
    log::debug!(
        "overlay dismiss: from scale={:.3} ty={:.1} opacity={:.2} ({} ms, restore_focus={restore_focus})",
        from.0,
        from.1,
        from.2,
        MOTION_DUR_DISMISS_MS
    );
    let _ = app.emit_to(OVERLAY_LABEL, EVENT_DISMISSED, ());
    apply_glass_state(app, raw, now);
    kick_animation(app, raw);
}

/// Hotkey / tray action: close the overlay if open, otherwise summon it.
pub fn toggle(app: &AppHandle) {
    if let Some(window) = overlay_window(app) {
        if window.is_visible().unwrap_or(false) {
            if DISMISSING.load(Ordering::SeqCst) {
                summon(app);
            } else {
                dismiss(app);
            }
            return;
        }
    }
    summon(app);
}

/// Re-apply the native state tao drops whenever the window is shown: the tool-window style
/// (Alt-Tab / Win+Tab exclusion; tao rebuilds `GWL_EXSTYLE` from its flags and restores
/// `WS_EX_APPWINDOW`), the acrylic backdrop and the rounded window region that clips it.
/// Idempotent and cheap.
pub fn reassert_overlay_styles(app: &AppHandle) {
    if env_flag("PLAIN_WINDOW") {
        return;
    }
    let state = app.state::<AppState>();
    let raw = state.overlay_hwnd.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let _ = windowing::disable_system_backdrop(raw);
    if RF_GLASS.load(Ordering::SeqCst) {
        if let rf_glass::GlassState::Failed(reason) = rf_glass::state(raw) {
            fall_back_to_legacy(app, raw, &reason);
            return;
        }
        let alt_tab = windowing::exclude_from_alt_tab(raw);
        let dwm = windowing::enable_transparent_backdrop(raw);
        apply_glass_state(app, raw, Instant::now());
        if !alt_tab || !dwm {
            log::debug!(
                "rf-glass overlay style partial (alt_tab={alt_tab}, dwm={dwm}, hwnd={raw:#x}, exstyle={:#x})",
                windowing::extended_style(raw)
            );
        }
        return;
    }
    let solid = SOLID_MODE.load(Ordering::SeqCst);
    let alt_tab = windowing::exclude_from_alt_tab(raw);
    let acrylic = if solid {
        false
    } else {
        windowing::enable_acrylic_backdrop(raw, ACRYLIC_TINT_BGRA)
    };
    let dwm = windowing::enable_transparent_backdrop(raw);
    if lock(&PLACED).is_some() {
        apply_glass_state(app, raw, Instant::now());
    }
    if !alt_tab || (!solid && !acrylic) || !dwm {
        log::debug!(
            "overlay native state partial (alt_tab={alt_tab}, acrylic={acrylic}, dwm={dwm}, solid={solid}, hwnd={raw:#x}, exstyle={:#x})",
            windowing::extended_style(raw)
        );
    }
}

/// Called when the overlay loses focus. The user clicked another window or switched away, so the
/// overlay hides without pulling focus back to the previously active window.
pub fn on_overlay_blur(app: &AppHandle) {
    let Some(window) = overlay_window(app) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        log::debug!("overlay blurred; hiding");
        dismiss_inner(app, false);
    }
}

/// Show (and focus) the Settings window, closing the overlay first (no focus restore: Settings
/// becomes the foreground window).
pub fn open_settings(app: &AppHandle) {
    let Some(settings) = app.get_webview_window(SETTINGS_LABEL) else {
        log::error!("settings window is missing from tauri.conf.json");
        return;
    };
    if let Some(overlay) = overlay_window(app) {
        if overlay.is_visible().unwrap_or(false) {
            hide_overlay_now(app, false, true);
        }
    }
    let _ = settings.set_title("Settings");
    let _ = settings.unminimize();
    let _ = settings.show();
    let _ = settings.set_focus();
}

/// Update the panel's logical height (reported by the frontend) and resize the glass window to
/// fit. Kept for the shell contract; new frontends report width + height + dock over
/// `sift://panel-size`.
pub fn set_overlay_panel_height(app: &AppHandle, height: f32) {
    if !height.is_finite() {
        return;
    }
    let clamped = height.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_LOGICAL_HEIGHT as f32);
    {
        let mut panel = lock(&PANEL);
        panel.height = clamped;
    }
    *lock(&app.state::<AppState>().overlay_panel_height) = clamped;
    if let Some(window) = overlay_window(app) {
        if !window.is_visible().unwrap_or(false) || DISMISSING.load(Ordering::SeqCst) {
            return;
        }
        layout_panel(app, &window, true);
    }
}

/// Debug-only instrumentation: log how long after `show()` HyperGlass presents its first frame
/// (and the resolved state/capture mode/backdrop brightness at that moment).
#[cfg(debug_assertions)]
fn probe_first_glass_frame(raw: isize) {
    let started = Instant::now();
    std::thread::spawn(move || {
        let base = rf_glass::present_seq(raw);
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(50));
            let seq = rf_glass::present_seq(raw);
            if seq > base {
                log::info!(
                    "rf-glass first frame presented after {:.0} ms (seq {base}->{seq}, state={:?}, capture_mode={:?}, luma={:?})",
                    started.elapsed().as_secs_f64() * 1000.0,
                    rf_glass::state(raw),
                    rf_glass::capture_mode(),
                    rf_glass::backdrop_luma(raw)
                );
                return;
            }
        }
        log::warn!(
            "rf-glass presented no frame within 3000 ms (state={:?}, capture_mode={:?}, seq={})",
            rf_glass::state(raw),
            rf_glass::capture_mode(),
            rf_glass::present_seq(raw)
        );
    });
}

/// Detach the glass engine on shutdown so its threads/resources are released cleanly.
pub fn shutdown(app: &AppHandle) {
    LUMA_POLL_GEN.fetch_add(1, Ordering::SeqCst);
    ANIM_RUN_GEN.fetch_add(1, Ordering::SeqCst);
    DISMISSING.store(false, Ordering::SeqCst);
    if let (Some(panel), Some(work)) = (*lock(&PLACED), *lock(&WORK_AREA)) {
        save_last_position(app, panel, work);
    }
    let raw = app.state::<AppState>().overlay_hwnd.load(Ordering::SeqCst);
    if raw != 0 && RF_GLASS.load(Ordering::SeqCst) {
        rf_glass::detach(raw);
    }
}

fn capture_backdrop(window: &WebviewWindow, config: &AppConfig) -> Option<BackdropInfo> {
    if config.appearance.reduce_transparency {
        return None;
    }
    let position = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let rect = screen::ScreenRect::new(position.x, position.y, size.width, size.height);
    match screen::capture_rect(rect) {
        Ok(frame) => Some(BackdropInfo {
            width: frame.width,
            height: frame.height,
            capture_ms: frame.capture_ms,
        }),
        Err(err) => {
            log::warn!("backdrop snapshot unavailable: {err}");
            None
        }
    }
}

/// Register the configured hotkey, falling back through [`FALLBACK_BINDINGS`] if it is taken.
/// Records every attempt in `hotkey_status` so Settings and logs can report what actually won.
pub fn register_hotkey_from_config(app: &AppHandle) {
    let configured = lock(&app.state::<AppState>().config).hotkey;
    let status = register_with_fallback(app, configured);
    *lock(&app.state::<AppState>().hotkey_status) = status;
}

fn register_with_fallback(app: &AppHandle, preferred: HotkeyBinding) -> HotkeyStatus {
    let mut candidates: Vec<HotkeyBinding> = vec![preferred];
    for fallback in FALLBACK_BINDINGS {
        if let Ok(binding) = fallback.parse::<HotkeyBinding>() {
            if !candidates.contains(&binding) {
                candidates.push(binding);
            }
        }
    }

    let mut attempts = Vec::new();
    for candidate in candidates {
        let candidate_text = candidate.to_string();
        match register_hotkey(app, candidate) {
            Ok(registration) => {
                let state = app.state::<AppState>();
                *lock(&state.hotkey) = Some(registration);
                if candidate == preferred {
                    log::info!("global hotkey registered: {candidate_text}");
                } else {
                    let warning = format!(
                        "Configured hotkey {preferred} is unavailable; using {candidate_text} instead."
                    );
                    log::warn!("{warning}");
                    state.push_warning(warning);
                }
                return HotkeyStatus {
                    configured: preferred.to_string(),
                    active: Some(candidate_text),
                    attempts,
                };
            }
            Err(err) => {
                log::warn!("global hotkey {candidate_text} unavailable: {err}");
                attempts.push(HotkeyAttempt {
                    binding: candidate_text,
                    error: Some(err.to_string()),
                });
            }
        }
    }

    let warning = format!(
        "No global hotkey could be registered (configured: {preferred}). Open Sift from the tray icon."
    );
    log::error!("{warning}");
    app.state::<AppState>().push_warning(warning);
    HotkeyStatus {
        configured: preferred.to_string(),
        active: None,
        attempts,
    }
}

fn register_hotkey(app: &AppHandle, binding: HotkeyBinding) -> Result<HotkeyRegistration, HotkeyError> {
    let handle = app.clone();
    HotkeyRegistration::register(binding, move || {
        let app = handle.clone();
        toggle(&app);
    })
}

/// Drop stale hotkey warnings once a hotkey change succeeded, so Settings' warning banner does
/// not keep showing the old binding's conflict after the user picks a working one.
fn clear_hotkey_warnings(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut warnings = lock(&state.warnings);
    warnings.retain(|warning| {
        let lower = warning.to_lowercase();
        !(lower.contains("hotkey") || lower.contains("shortcut"))
    });
}

/// Register a new hotkey chosen in Settings. Keeps the existing registration active if the new
/// binding is unavailable, and returns a friendly error to the UI.
pub fn change_hotkey(app: &AppHandle, new_binding: HotkeyBinding) -> Result<(), String> {
    let state = app.state::<AppState>();
    let new_text = new_binding.to_string();

    {
        let status = lock(&state.hotkey_status);
        if status.active.as_deref() == Some(new_text.as_str()) {
            drop(status);
            let mut config = lock(&state.config).clone();
            config.hotkey = new_binding;
            state
                .config_store
                .save(&config)
                .map_err(|e| format!("Could not save settings: {e}"))?;
            *lock(&state.config) = config.clone();
            {
                let mut status = lock(&state.hotkey_status);
                status.configured = new_text;
                status.attempts.clear();
            }
            clear_hotkey_warnings(app);
            emit_config_changed(app, &config);
            return Ok(());
        }
    }

    let registration = register_hotkey(app, new_binding)
        .map_err(|err| format!("Could not register {new_binding}: {err}"))?;

    let mut config = lock(&state.config).clone();
    config.hotkey = new_binding;
    if let Err(err) = state.config_store.save(&config) {
        // Persisting failed: drop the new registration; the old one is still held.
        let _ = registration;
        return Err(format!("Could not save settings: {err}"));
    }

    {
        let mut slot = lock(&state.hotkey);
        let previous = slot.replace(registration);
        drop(slot);
        drop(previous);
    }
    *lock(&state.config) = config.clone();
    *lock(&state.hotkey_status) = HotkeyStatus {
        configured: new_text.clone(),
        active: Some(new_text.clone()),
        attempts: Vec::new(),
    };
    clear_hotkey_warnings(app);
    emit_config_changed(app, &config);
    log::info!("global hotkey changed to {new_text}");
    Ok(())
}

pub fn emit_config_changed(app: &AppHandle, config: &AppConfig) {
    let _ = app.emit(EVENT_CONFIG_CHANGED, config);
}
