//! Pure placement geometry for the overlay: active-display centering, near-pointer placement,
//! last-position restore, and the fixed window envelope that fits every panel size.
//!
//! All coordinates are physical desktop pixels in virtual-screen space (negative monitor origins
//! included). Logical panel sizes (CSS px) are scaled by the target monitor's DPI scale.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const MAX_PANEL_LOGICAL_HEIGHT: f64 = 698.0;
pub const MAX_PANEL_LOGICAL_WIDTH: f32 = 1040.0;
pub const DEFAULT_PANEL_HEIGHT: f32 = 66.0;
pub const MIN_PANEL_HEIGHT: f32 = 48.0;
pub const PANEL_RADIUS: f32 = 32.0;
pub const SHADOW_MARGIN: f32 = 28.0;
pub const DOCK_WIDTH_LOGICAL: f32 = 238.0;
pub const DOCK_GAP_LOGICAL: f32 = 14.0;
pub const DOCK_OFFSET_LOGICAL: f64 = 466.0;
/// Gap between the pointer and the panel in Near pointer mode (logical px).
pub const POINTER_GAP_LOGICAL: f64 = 16.0;
/// Minimum distance kept between the panel and the left/right work-area edges in Near pointer
/// mode (logical px).
pub const POINTER_MARGIN_LOGICAL: f64 = 14.0;
pub const LAST_POSITION_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f64,
}

impl WorkArea {
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }

    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }

    #[cfg(test)]
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelSpec {
    pub width: f32,
    pub height: f32,
    pub dock: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedPanel {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dock: bool,
}

impl PlacedPanel {
    #[cfg(test)]
    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// How the panel is anchored inside its target work area for one visible session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Placement {
    /// Centered near the top of the work area (macOS-like default).
    #[default]
    ActiveDisplay,
    /// Fixed top-left anchor (physical px): the panel's top-left stays put as it grows and is
    /// clamped inside the work area.
    Anchored { x: i32, y: i32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub work: WorkArea,
    /// Full monitor bounds (physical px), excluding nothing.
    pub bounds: Rect,
    pub name: Option<String>,
}

pub fn sanitize_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

pub fn scaled_size(spec: PanelSpec, scale: f64) -> (i32, i32) {
    let scale = sanitize_scale(scale);
    let w = (f64::from(spec.width) * scale).round().max(1.0) as i32;
    let h = (f64::from(spec.height) * scale).round().max(1.0) as i32;
    (w, h)
}

pub fn margin_px(scale: f64) -> i32 {
    (f64::from(SHADOW_MARGIN) * sanitize_scale(scale))
        .round()
        .max(0.0) as i32
}

pub fn dock_total_px(scale: f64) -> i32 {
    let scale = sanitize_scale(scale);
    let gap = (f64::from(DOCK_GAP_LOGICAL) * scale).round() as i32;
    let row = (f64::from(DOCK_WIDTH_LOGICAL) * scale).round() as i32;
    gap + row
}

fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if hi <= lo {
        lo
    } else {
        v.clamp(lo, hi)
    }
}

/// Existing active-display placement: horizontally centered in the work area (or shifted left by
/// the dock offset when the home mode dock is shown), top at 14% of the leftover height with a
/// 96 logical-px floor, clamped above the taskbar.
pub fn active_display_rect(work: WorkArea, spec: PanelSpec) -> PlacedPanel {
    let scale = sanitize_scale(work.scale);
    let (pw, ph) = scaled_size(spec, scale);
    let px = if spec.dock {
        let offset = (DOCK_OFFSET_LOGICAL * scale).round() as i32;
        (work.x + work.w / 2 - offset).max(work.x)
    } else {
        work.x + (work.w - pw) / 2
    };
    let logical_work_h = work.h as f64 / scale;
    let top_logical = ((logical_work_h - f64::from(spec.height)) * 0.14).max(96.0);
    let mut py = work.y + (top_logical * scale).round() as i32;
    let max_y = work.y + (work.h - ph).max(0);
    if py > max_y {
        py = max_y;
    }
    PlacedPanel {
        x: px,
        y: py,
        w: pw,
        h: ph,
        dock: spec.dock,
    }
}

/// Near-pointer placement: horizontally centered on the pointer's x (clamped inside the work
/// area with a margin), then 16 logical px below the pointer when it fits inside the work area,
/// flipped above when the panel would overflow the bottom, and clamped into the work area
/// otherwise (never under the taskbar).
pub fn near_pointer_rect(work: WorkArea, pointer: (i32, i32), spec: PanelSpec) -> PlacedPanel {
    let scale = sanitize_scale(work.scale);
    let (pw, ph) = scaled_size(spec, scale);
    let margin = (POINTER_MARGIN_LOGICAL * scale).round() as i32;
    let gap = (POINTER_GAP_LOGICAL * scale).round() as i32;

    let desired_x = pointer.0.saturating_sub(pw / 2);
    let dock_reserve = if spec.dock { dock_total_px(scale) } else { 0 };
    let wide_min = work.x + margin;
    let wide_max = work.right() - margin - pw - dock_reserve;
    let x = if wide_max >= wide_min {
        desired_x.clamp(wide_min, wide_max)
    } else {
        let hard_max = work.x + (work.w - pw).max(0);
        clamp_i32(desired_x, work.x, hard_max)
    };

    let max_y = work.y + (work.h - ph).max(0);
    let below = pointer.1.saturating_add(gap);
    let above = pointer
        .1
        .saturating_sub(gap)
        .saturating_sub(ph);
    let y = if below >= work.y && below <= max_y {
        below
    } else if above >= work.y && above <= max_y {
        above
    } else if below > max_y && above >= work.y {
        clamp_i32(above, work.y, max_y)
    } else if pointer.1 < work.y + work.h / 2 {
        clamp_i32(below, work.y, max_y)
    } else {
        clamp_i32(above, work.y, max_y)
    };

    PlacedPanel {
        x,
        y,
        w: pw,
        h: ph,
        dock: spec.dock,
    }
}

/// Top-left anchor for near-pointer placement (physical px) for the given panel spec.
pub fn near_pointer_anchor(work: WorkArea, pointer: (i32, i32), spec: PanelSpec) -> (i32, i32) {
    let panel = near_pointer_rect(work, pointer, spec);
    (panel.x, panel.y)
}

/// Anchored placement: the panel's top-left stays at `anchor` as it grows/shrinks, clamped so the
/// whole panel stays inside the work area.
pub fn anchored_rect(work: WorkArea, anchor: (i32, i32), spec: PanelSpec) -> PlacedPanel {
    let scale = sanitize_scale(work.scale);
    let (pw, ph) = scaled_size(spec, scale);
    let dock_reserve = if spec.dock { dock_total_px(scale) } else { 0 };
    let max_x = work.x + (work.w - pw - dock_reserve).max(0);
    let max_y = work.y + (work.h - ph).max(0);
    PlacedPanel {
        x: clamp_i32(anchor.0, work.x, max_x),
        y: clamp_i32(anchor.1, work.y, max_y),
        w: pw,
        h: ph,
        dock: spec.dock,
    }
}

/// Place `spec` for the session's placement mode.
pub fn panel_rect(placement: Placement, work: WorkArea, spec: PanelSpec) -> PlacedPanel {
    match placement {
        Placement::ActiveDisplay => active_display_rect(work, spec),
        Placement::Anchored { x, y } => anchored_rect(work, (x, y), spec),
    }
}

/// Candidate panel sizes the frontend can report (search home, modes, preview, Quick Look, Quick
/// Keys, mode dock), used to size the fixed native envelope.
pub fn candidate_specs() -> Vec<PanelSpec> {
    let widths = [
        360.0_f64,
        524.0,
        680.0,
        700.0,
        780.0,
        820.0,
        MAX_PANEL_LOGICAL_WIDTH as f64,
    ];
    let heights = [
        MIN_PANEL_HEIGHT as f64,
        300.0,
        473.0,
        524.0,
        635.0,
        642.0,
        MAX_PANEL_LOGICAL_HEIGHT,
    ];
    let mut specs = Vec::new();
    for &w in &widths {
        for &h in &heights {
            for dock in [false, true] {
                if dock && (w - 680.0).abs() > 0.5 {
                    continue;
                }
                specs.push(PanelSpec {
                    width: w as f32,
                    height: h as f32,
                    dock,
                });
            }
        }
    }
    specs
}

/// Fixed window rect (physical px) that fits every panel size for a work area under `placement`.
/// The panel (and its shadow margin / dock) always lives inside it, so the window itself never
/// resizes or moves while visible and the page's viewport coordinate space stays constant during
/// morphs. For anchored placements the panel anchors stay put as it grows down/right, clamped to
/// the work area.
pub fn envelope_for(placement: Placement, work: WorkArea) -> Envelope {
    let scale = sanitize_scale(work.scale);
    let m = margin_px(scale);
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_r = i32::MIN;
    let mut max_b = i32::MIN;
    for spec in candidate_specs() {
        let p = panel_rect(placement, work, spec);
        let mut r = p.x + p.w;
        let mut b = p.y + p.h;
        if p.dock {
            r += dock_total_px(scale);
            b = b.max(p.y + (52.0 * scale).round() as i32);
        }
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_r = max_r.max(r);
        max_b = max_b.max(b);
    }
    if min_x == i32::MAX {
        let fallback = PanelSpec {
            width: 680.0,
            height: 473.0,
            dock: true,
        };
        let p = panel_rect(placement, work, fallback);
        min_x = p.x;
        min_y = p.y;
        max_r = p.x + p.w;
        max_b = p.y + p.h;
    }
    Envelope {
        x: min_x - m,
        y: min_y - m,
        w: (max_r - min_x) + 2 * m,
        h: (max_b - min_y) + 2 * m,
    }
}

// ---------------------------------------------------------------------------------------------
// Last position persistence
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedMonitor {
    pub name: Option<String>,
    pub work: Rect,
    pub bounds: Rect,
    pub scale: f64,
}

/// Last overlay top-left (physical px) plus the scale/topology it was captured in. Persisted to
/// `%APPDATA%\Sift\last-position.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LastPosition {
    pub version: u32,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub monitor: Option<String>,
    pub topology: Vec<SavedMonitor>,
}

impl Default for LastPosition {
    fn default() -> Self {
        Self {
            version: LAST_POSITION_VERSION,
            x: 0,
            y: 0,
            scale: 1.0,
            monitor: None,
            topology: Vec::new(),
        }
    }
}

impl LastPosition {
    pub fn capture(panel: PlacedPanel, work: WorkArea, monitors: &[MonitorInfo]) -> Self {
        let topology = monitors
            .iter()
            .map(|m| SavedMonitor {
                name: m.name.clone(),
                work: m.work.rect(),
                bounds: m.bounds,
                scale: m.work.scale,
            })
            .collect();
        let monitor = monitors
            .iter()
            .find(|m| {
                m.work.x == work.x
                    && m.work.y == work.y
                    && m.work.w == work.w
                    && m.work.h == work.h
            })
            .and_then(|m| m.name.clone());
        Self {
            version: LAST_POSITION_VERSION,
            x: panel.x,
            y: panel.y,
            scale: sanitize_scale(work.scale),
            monitor,
            topology,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.version == LAST_POSITION_VERSION && self.scale.is_finite() && self.scale > 0.0
    }
}

/// Find the existing monitor whose work area contains the saved top-left point. Returns `None`
/// when the point is gone (e.g. the monitor it was on was unplugged) so the caller can fall back
/// to active-display placement.
pub fn monitor_for_saved_position(
    saved: &LastPosition,
    monitors: &[MonitorInfo],
) -> Option<WorkArea> {
    if !saved.is_valid() {
        return None;
    }
    monitors
        .iter()
        .find(|m| {
            m.work.w > 0
                && m.work.h > 0
                && saved.x >= m.work.x
                && saved.x < m.work.x + m.work.w
                && saved.y >= m.work.y
                && saved.y < m.work.y + m.work.h
        })
        .map(|m| m.work)
}

pub fn load_last_position(path: &Path) -> Option<LastPosition> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: LastPosition = serde_json::from_str(&raw).ok()?;
    parsed.is_valid().then_some(parsed)
}

pub fn save_last_position(path: &Path, position: &LastPosition) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut json = serde_json::to_string_pretty(position)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    json.push('\n');
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    fs::write(&tmp, json)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: PanelSpec = PanelSpec {
        width: 680.0,
        height: 473.0,
        dock: false,
    };
    const HOME_DOCK: PanelSpec = PanelSpec {
        width: 680.0,
        height: 473.0,
        dock: true,
    };
    const PREVIEW: PanelSpec = PanelSpec {
        width: 1040.0,
        height: 698.0,
        dock: false,
    };

    fn primary() -> WorkArea {
        WorkArea {
            x: 0,
            y: 0,
            w: 3440,
            h: 1400,
            scale: 1.0,
        }
    }

    fn portrait() -> WorkArea {
        WorkArea {
            x: -1080,
            y: 0,
            w: 1080,
            h: 1880,
            scale: 1.0,
        }
    }

    fn inside(panel: PlacedPanel, work: WorkArea) -> bool {
        panel.x >= work.x
            && panel.y >= work.y
            && panel.x + panel.w <= work.x + work.w
            && panel.y + panel.h <= work.y + work.h
    }

    #[test]
    fn active_display_center_behavior_unchanged() {
        let work = primary();
        let p = active_display_rect(work, HOME);
        assert_eq!(p.x, (3440 - 680) / 2);
        // top = max((1400 - 473) * 0.14, 96) = 129.78 -> 130
        assert_eq!(p.y, 130);
        assert_eq!((p.w, p.h), (680, 473));

        let dock = active_display_rect(work, HOME_DOCK);
        assert_eq!(dock.x, 3440 / 2 - 466);
        assert_eq!(dock.y, 130);
        assert!(dock.dock);

        // Short work area clamps above the taskbar.
        let short = WorkArea {
            x: 0,
            y: 0,
            w: 1280,
            h: 500,
            scale: 1.0,
        };
        let clamped = active_display_rect(short, HOME);
        assert_eq!(clamped.y, 500 - 473);
        assert_eq!(clamped.x, (1280 - 680) / 2);

        // DPI scale applies to size, center and top anchor.
        let scaled = WorkArea {
            x: 0,
            y: 0,
            w: 2580,
            h: 2100,
            scale: 1.5,
        };
        let p = active_display_rect(scaled, HOME);
        assert_eq!((p.w, p.h), (1020, 710));
        assert_eq!(p.x, (2580 - 1020) / 2);
        // logical work height 1400, (1400 - 473) * 0.14 = 129.78 * 1.5 = 194.67 -> 195
        assert_eq!(p.y, 195);
    }

    #[test]
    fn near_pointer_opens_below_and_centered_on_pointer() {
        let work = primary();
        let pointer = (1500, 400);
        let p = near_pointer_rect(work, pointer, HOME);
        assert_eq!(p.x, 1500 - 340);
        assert_eq!(p.y, 400 + 16);
        assert!(inside(p, work));
        assert!(!p.contains_point(pointer.0, pointer.1));
    }

    #[test]
    fn near_pointer_flips_above_when_bottom_overflows() {
        let work = primary();
        let pointer = (1700, 1200);
        let below_bottom = 1200 + 16 + 473;
        assert!(below_bottom > work.bottom());
        let p = near_pointer_rect(work, pointer, HOME);
        assert_eq!(p.x, 1700 - 340);
        assert_eq!(p.y, 1200 - 16 - 473);
        assert_eq!(p.y + p.h, 1200 - 16);
        assert!(inside(p, work));
        assert!(!p.contains_point(pointer.0, pointer.1));
    }

    #[test]
    fn near_pointer_clamps_horizontally_with_margin() {
        let work = primary();
        let left = near_pointer_rect(work, (5, 400), HOME);
        assert_eq!(left.x, 14);
        let right = near_pointer_rect(work, (3435, 400), HOME);
        assert_eq!(right.x, 3440 - 14 - 680);
        assert!(inside(right, work));
        assert_eq!(right.x + right.w, 3440 - 14);

        // Work area narrower than panel + 2 margins: falls back to the work area edges.
        let tiny = WorkArea {
            x: 100,
            y: 50,
            w: 690,
            h: 600,
            scale: 1.0,
        };
        let p = near_pointer_rect(tiny, (400, 200), HOME);
        assert_eq!(p.x, 100);
        assert_eq!(p.x + p.w, 780);
        assert_eq!(p.w, 680);
        assert!(p.x >= tiny.x && p.x + p.w <= tiny.x + tiny.w);
    }

    #[test]
    fn near_pointer_handles_all_four_corners() {
        let work = primary();
        let corners = [(0, 0), (3439, 0), (0, 1399), (3439, 1399)];
        for pointer in corners {
            let p = near_pointer_rect(work, pointer, HOME);
            assert!(inside(p, work), "corner {pointer:?} -> {p:?}");
            assert!(
                !p.contains_point(pointer.0, pointer.1),
                "pointer {pointer:?} hidden under {p:?}"
            );
            if pointer.1 == 0 {
                assert_eq!(p.y, 16, "top corners open below the pointer");
            } else {
                assert!(p.y + p.h <= pointer.1 - 16, "bottom corners flip above");
            }
        }
        let tl = near_pointer_rect(work, (0, 0), HOME);
        assert_eq!(tl.x, 14);
        let tr = near_pointer_rect(work, (3439, 0), HOME);
        assert_eq!(tr.x, 3440 - 14 - 680);
        let bl = near_pointer_rect(work, (0, 1399), HOME);
        assert_eq!(bl.x, 14);
        assert_eq!(bl.y + bl.h, 1399 - 16);
        let br = near_pointer_rect(work, (3439, 1399), HOME);
        assert_eq!(br.x, 3440 - 14 - 680);
        assert_eq!(br.y + br.h, 1399 - 16);

        // With the home mode dock shown, the right-edge clamp also keeps the dock on-screen.
        let docked = near_pointer_rect(work, (3439, 700), HOME_DOCK);
        assert!(docked.dock);
        assert_eq!(docked.x + docked.w + dock_total_px(1.0), 3440 - 14);
        assert!(docked.x < 3439 - 340, "panel shifts left to keep the dock visible");
    }

    #[test]
    fn near_pointer_respects_taskbar_and_pointer_over_taskbar() {
        let work = primary();
        let above_taskbar = near_pointer_rect(work, (1500, 1400), HOME);
        assert!(inside(above_taskbar, work));
        assert_eq!(above_taskbar.y + above_taskbar.h, 1400 - 16);
        assert!(above_taskbar.y + above_taskbar.h <= 1400);

        // Pointer over the taskbar below the work area: the panel stays above the taskbar and the
        // pointer stays outside the panel.
        let taskbar = near_pointer_rect(work, (1500, 1420), HOME);
        assert!(inside(taskbar, work));
        assert_eq!(taskbar.y + taskbar.h, 1400);
        assert!(!taskbar.contains_point(1500, 1420));

        // Work area shorter than the panel: clamped to its top/horizontal edges without panicking.
        let tiny = WorkArea {
            x: 0,
            y: 0,
            w: 800,
            h: 320,
            scale: 1.0,
        };
        let p = near_pointer_rect(tiny, (400, 160), HOME);
        assert_eq!(p.y, 0);
        assert_eq!(p.x, 400 - 340);
        assert_eq!(p.x + p.w, 740);
        assert_eq!(p.w, 680);
    }

    #[test]
    fn near_pointer_on_portrait_and_negative_origin_monitors() {
        let work = portrait();
        let p = near_pointer_rect(work, (-540, 900), HOME);
        assert_eq!(p.x, -540 - 340);
        assert_eq!(p.y, 900 + 16);
        assert!(inside(p, work));

        // Bottom of the portrait monitor flips above and clamps with the margin.
        let flipped = near_pointer_rect(work, (-20, 1850), HOME);
        assert!(inside(flipped, work));
        assert_eq!(flipped.x, -1080 + 1080 - 14 - 680);
        assert_eq!(flipped.y, 1850 - 16 - 473);
        assert!(!flipped.contains_point(-20, 1850));

        // Monitor above the primary (negative y).
        let upper = WorkArea {
            x: 0,
            y: -1080,
            w: 1920,
            h: 1040,
            scale: 1.0,
        };
        let p = near_pointer_rect(upper, (960, -700), HOME);
        assert!(inside(p, upper));
        assert_eq!(p.x, 960 - 340);
        assert_eq!(p.y, -700 + 16);
    }

    #[test]
    fn near_pointer_mixed_dpi_scale_conversions() {
        // 150% monitor with a negative origin, logical 2560x1440 work area.
        let work = WorkArea {
            x: -1920,
            y: 0,
            w: 3840,
            h: 2160,
            scale: 1.5,
        };
        let p = near_pointer_rect(work, (100, 300), HOME);
        assert_eq!((p.w, p.h), (1020, 710));
        // x centered on pointer (within the margin-clamped range)
        assert_eq!(p.x, 100 - 510);
        // y below pointer by gap(16*1.5=24)
        assert_eq!(p.y, 324);
        assert!(inside(p, work));

        // Pointer at the left edge: clamped to work.x + margin(14*1.5=21).
        let near_left = near_pointer_rect(work, (-1920, 2000), HOME);
        assert_eq!(near_left.x, -1920 + 21);
        assert_eq!(near_left.y, 2000 - 24 - 710);
        assert!(inside(near_left, work));

        // 125% mixed-DPI monitor at a positive origin.
        let work125 = WorkArea {
            x: 3840,
            y: 0,
            w: 2400,
            h: 1320,
            scale: 1.25,
        };
        let p = near_pointer_rect(work125, (5000, 300), HOME);
        assert_eq!((p.w, p.h), (850, 591));
        assert_eq!(p.x, 5000 - 425);
        assert_eq!(p.y, 300 + 20);
        assert!(inside(p, work125));
    }

    #[test]
    fn anchored_growth_keeps_top_left_and_clamps_to_work_area() {
        let work = primary();
        let anchor = (1160, 416);
        let home = placed_anchored(work, anchor, HOME);
        let grown = placed_anchored(work, anchor, PREVIEW);
        assert_eq!((home.x, home.y), anchor);
        assert_eq!((grown.x, grown.y), anchor, "fits: top-left stays put as it grows");

        // Near the right/bottom edge growth clamps back inside the work area.
        let edge = (2760, 927);
        let home = placed_anchored(work, edge, HOME);
        assert_eq!((home.x, home.y), edge);
        let grown = placed_anchored(work, edge, PREVIEW);
        assert_eq!(grown.x, 3440 - 1040);
        assert_eq!(grown.y, 1400 - 698);
        assert!(inside(grown, work));

        // Shrinking keeps the anchor.
        let shrunk = placed_anchored(work, anchor, PanelSpec { width: 360.0, height: 300.0, dock: false });
        assert_eq!((shrunk.x, shrunk.y), anchor);

        // A docked home panel near the right edge keeps the dock footprint inside the work area.
        let docked = placed_anchored(work, (3300, 400), HOME_DOCK);
        assert_eq!(docked.x + docked.w + dock_total_px(1.0), 3440);
    }

    fn placed_anchored(work: WorkArea, anchor: (i32, i32), spec: PanelSpec) -> PlacedPanel {
        panel_rect(Placement::Anchored { x: anchor.0, y: anchor.1 }, work, spec)
    }

    #[test]
    fn near_pointer_anchor_matches_panel_and_envelope_contains_all_candidates() {
        let work = primary();
        let pointer = (1700, 1200);
        let anchor = near_pointer_anchor(work, pointer, HOME);
        let placement = Placement::Anchored {
            x: anchor.0,
            y: anchor.1,
        };
        let env = envelope_for(placement, work);
        let m = margin_px(work.scale);
        for spec in candidate_specs() {
            let p = panel_rect(placement, work, spec);
            let mut right = p.x + p.w;
            let mut bottom = p.y + p.h;
            if p.dock {
                right += dock_total_px(work.scale);
                bottom = bottom.max(p.y + (52.0 * work.scale).round() as i32);
            }
            assert!(
                p.x >= env.x + m
                    && p.y >= env.y + m
                    && right <= env.x + env.w - m
                    && bottom <= env.y + env.h - m,
                "candidate {spec:?} panel {p:?} escapes envelope {env:?}"
            );
            assert!(inside(p, work), "candidate {spec:?} escapes work area: {p:?}");
        }
        // The first shown home panel lands exactly at the near-pointer anchor inside the envelope.
        let home = panel_rect(placement, work, HOME);
        assert_eq!((home.x, home.y), anchor);
        assert!(home.x - m >= env.x && home.y - m >= env.y);
        assert!(home.x + home.w + m <= env.x + env.w);
        assert!(home.y + home.h + m <= env.y + env.h);
    }

    #[test]
    fn active_display_envelope_unchanged_by_placement_refactor() {
        let work = primary();
        let env = envelope_for(Placement::ActiveDisplay, work);
        let m = margin_px(1.0);
        // All candidate panels (and the dock on home) stay inside the envelope margin.
        for spec in candidate_specs() {
            let p = panel_rect(Placement::ActiveDisplay, work, spec);
            assert!(p.x >= env.x + m && p.y >= env.y + m);
            let mut right = p.x + p.w;
            let mut bottom = p.y + p.h;
            if p.dock {
                right += dock_total_px(1.0);
                bottom = bottom.max(p.y + 52);
            }
            assert!(right <= env.x + env.w - m, "{spec:?} right overflow");
            assert!(bottom <= env.y + env.h - m, "{spec:?} bottom overflow");
        }
        // Envelope is tight around the tallest/widest active-display candidates (the preview
        // panel drives both edges on a 3440x1400 work area).
        let tall = active_display_rect(work, PREVIEW);
        assert_eq!(env.y, tall.y - m);
        assert_eq!((env.x, env.y, env.w, env.h), (1172, 70, 1096, 754));
    }

    #[test]
    fn last_position_restores_clamps_and_falls_back_when_monitor_disappears() {
        let primary_work = primary();
        let portrait_work = WorkArea {
            x: 3440,
            y: 0,
            w: 1080,
            h: 1880,
            scale: 1.0,
        };
        let monitors = vec![
            MonitorInfo {
                work: primary_work,
                bounds: Rect { x: 0, y: 0, w: 3440, h: 1440 },
                name: Some("PRIMARY".into()),
            },
            MonitorInfo {
                work: portrait_work,
                bounds: Rect { x: 3440, y: 0, w: 1080, h: 1920 },
                name: Some("PORTRAIT".into()),
            },
        ];

        let saved = LastPosition {
            x: 3600,
            y: 500,
            ..Default::default()
        };
        let work = monitor_for_saved_position(&saved, &monitors).unwrap();
        assert_eq!(work, portrait_work);
        let p = placed_anchored(work, (saved.x, saved.y), HOME);
        assert_eq!((p.x, p.y), (3600, 500));

        // Saved point inside the work area but the panel is partially off-screen: clamp in.
        let partially = LastPosition {
            x: 3760,
            y: 1600,
            ..Default::default()
        };
        let work = monitor_for_saved_position(&partially, &monitors).unwrap();
        let p = placed_anchored(work, (partially.x, partially.y), HOME);
        assert_eq!(p.x, 3760);
        assert_eq!(p.y, 1880 - 473);
        assert!(inside(p, work));

        // Unplug the portrait monitor: point outside every remaining work area -> fallback.
        assert!(monitor_for_saved_position(&saved, &monitors[..1]).is_none());
        assert!(monitor_for_saved_position(&partially, &monitors[..1]).is_none());

        // Point in the taskbar strip (below work area) is not a valid restore.
        let taskbar = LastPosition {
            x: 100,
            y: 1420,
            ..Default::default()
        };
        assert!(monitor_for_saved_position(&taskbar, &monitors).is_none());

        // Primary near its edges clamps the restored panel back inside.
        let edge = LastPosition {
            x: 3300,
            y: 1300,
            ..Default::default()
        };
        let work = monitor_for_saved_position(&edge, &monitors).unwrap();
        let p = placed_anchored(work, (edge.x, edge.y), HOME);
        assert_eq!((p.x, p.y), (3440 - 680, 1400 - 473));
        assert!(inside(p, work));

        // Negative-origin secondary monitor (left of primary).
        let left = MonitorInfo {
            work: WorkArea {
                x: -1920,
                y: 0,
                w: 1920,
                h: 1040,
                scale: 1.0,
            },
            bounds: Rect { x: -1920, y: 0, w: 1920, h: 1080 },
            name: Some("LEFT".into()),
        };
        let saved_left = LastPosition {
            x: -900,
            y: 400,
            ..Default::default()
        };
        assert_eq!(
            monitor_for_saved_position(&saved_left, &[left.clone()]),
            Some(left.work)
        );
        assert!(monitor_for_saved_position(&saved_left, &monitors[..1]).is_none());

        // Invalid saved files are ignored.
        let invalid = LastPosition {
            version: 99,
            ..Default::default()
        };
        assert!(monitor_for_saved_position(&invalid, &monitors).is_none());
    }

    #[test]
    fn last_position_restores_on_mixed_dpi_monitor() {
        let work = WorkArea {
            x: 0,
            y: 0,
            w: 3840,
            h: 2160,
            scale: 1.5,
        };
        let monitors = vec![MonitorInfo {
            work,
            bounds: Rect { x: 0, y: 0, w: 3840, h: 2160 },
            name: Some("DP-1".into()),
        }];
        let saved = LastPosition {
            x: 3000,
            y: 1900,
            scale: 1.5,
            ..Default::default()
        };
        let work = monitor_for_saved_position(&saved, &monitors).unwrap();
        let p = placed_anchored(work, (saved.x, saved.y), HOME);
        assert_eq!((p.w, p.h), (1020, 710));
        assert_eq!(p.x, 3840 - 1020);
        assert_eq!(p.y, 2160 - 710);
    }

    #[test]
    fn last_position_capture_and_file_round_trip() {
        let work = primary();
        let monitors = vec![MonitorInfo {
            work,
            bounds: Rect { x: 0, y: 0, w: 3440, h: 1440 },
            name: Some("DELL U34".into()),
        }];
        let panel = PlacedPanel {
            x: 1160,
            y: 416,
            w: 680,
            h: 473,
            dock: false,
        };
        let saved = LastPosition::capture(panel, work, &monitors);
        assert_eq!((saved.x, saved.y), (1160, 416));
        assert_eq!(saved.scale, 1.0);
        assert_eq!(saved.monitor.as_deref(), Some("DELL U34"));
        assert_eq!(saved.topology.len(), 1);
        assert_eq!(saved.topology[0].work, Rect { x: 0, y: 0, w: 3440, h: 1400 });
        assert_eq!(saved.topology[0].scale, 1.0);

        let dir = std::env::temp_dir().join(format!(
            "sift-placement-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("last-position.json");
        assert!(load_last_position(&path).is_none(), "missing file -> None");
        save_last_position(&path, &saved).unwrap();
        assert_eq!(load_last_position(&path), Some(saved.clone()));
        assert!(!dir.join("last-position.json.tmp").exists());

        fs::write(&path, "{ not json").unwrap();
        assert!(load_last_position(&path).is_none());
        let wrong_version = r#"{ "version": 99, "x": 10, "y": 20, "scale": 1.0 }"#;
        fs::write(&path, wrong_version).unwrap();
        assert!(load_last_position(&path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
