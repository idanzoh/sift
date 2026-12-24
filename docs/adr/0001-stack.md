# ADR 0001 — Application stack and glass approach on Windows

- **Status:** Accepted
- **Date:** 2026-12-22
- **Deciders:** Foundation thread (SPOT-2), Sift crew
- **Related:** [docs/architecture.md](../architecture.md),
  [docs/feature-parity.md](../feature-parity.md) (audit §4.11 glass tiers,
  §5.1 module map), [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md)

## Context

Sift for Windows is a native Windows search launcher inspired by modern desktop search on macOS 26:
every launcher capability — fast file/app/content search, dozens of result providers (calculator, units,
currency, dictionary, web, contacts, mail, calendar, notes, music, clipboard history, Quick Keys,
connectors…), rich previews + Quick Look, actions, and a settings surface — behind one instantly
summoned, frameless **glass** panel on Windows 11.

Constraints that drive the stack choice:

1. **Instant summon.** A resident tray process must show the panel in well under 100 ms from the
   global hotkey, on the monitor with the pointer, at the right DPI, over any application.
2. **Glass fidelity.** True glass needs a backdrop behind the panel (captured desktop),
   refraction/lensing at the edges, blur, tint, specular highlights, inner rim light and soft
   shadows — animated smoothly at 60 fps. Native Win32/DWM acrylic alone only gives a uniform
   blur; it cannot do real-time refraction. The parity audit (§4.11) defines tiers T0 solid → T1 DWM
   acrylic → T2 captured-backdrop refraction → T3 native composition, and flags glass fidelity as
   risk R-01. A production MIT implementation of exactly the T2/T3 shader + capture pipeline was
   identified on Windows 11 (HyperGlass in gelenmedya/rustyfiles); the spike below shows it layers
   cleanly under a Tauri 2 + WebView2 window and is now the primary glass layer.
3. **Rust core.** All indexing, search, providers, Win32 interop and OS integration in Rust.
4. **Huge feature surface, small team.** UI must be fast to iterate across many heterogeneous
   result types and rich previews (documents, images, PDFs, web, code, contacts, events…).
5. **Windows-only target**, Windows 11 (build 26300+) with WebView2 preinstalled.

## Options considered

| Criterion | **Tauri 2 + WebView2 + React/TS/Vite** | Native Rust UI (egui / iced) | WinUI 3 (C#/C++ or Rust via windows-rs) | Electron |
| --- | --- | --- | --- | --- |
| Language fit | Rust backend + typed TS frontend; clean boundary | All Rust | C#/C++ (or awkward Rust bindings) | JS + Rust/native addons |
| Summon latency | Hidden, pre-warmed webview shows in ~10–40 ms; window pre-created | Best (single process, immediate) | Good | Poor (heavy runtime) |
| Glass/refraction rendering | Chromium GPU stack: CSS, SVG filters, **WebGL2 shaders** for real refraction; easy glass material in CSS | Custom GPU paint code; every glass pixel hand-written | XAML composition; shader effects awkward | Same as Tauri but heavy |
| Rich previews (PDF, docs, syntax, maps, web) | Huge ecosystem; iframe/sandbox, PDF.js, highlighters | Minimal; months of work | Moderate | Huge |
| UI iteration speed for 20+ providers, settings, previews | High (component model + CSS tokens) | Slow | Medium | High |
| Win32 precision (hotkey, Alt-Tab, DWM, capture) | Full via `sift-platform` crate | Full | Full (interop) | Full via addons |
| Binary size / RAM | ~10 MB app + shared WebView2 runtime; ~80–150 MB resident | Smallest (~20–40 MB RAM) | Medium | Largest |
| Cross-platform future | macOS/Linux for free | Compile per OS | Windows only | Yes |
| Security posture | WebView2 sandbox, strict CSP, minimal capabilities, no devtools in release | Small attack surface | Mature | Larger surface |
| Team/ecosystem risk | Mature (Tauri 2.13, WebView2 159 on device) | egui/iced churn, weak accessibility, no native text input IME polish | Windows-only toolchain/UI idioms; Rust support immature | Not Rust-first, rejected |

**Rejected:** Electron (contradicts the Rust requirement, heavy summon latency); WinUI 3 (weak Rust
path, shader-based glass is awkward, slower UI iteration for this team); pure native Rust UI
(egui/iced) as the primary shell because it would force re-implementing text layout, IME, rich
previews, accessibility and every glass effect from scratch with no ecosystem leverage. A native
Rust renderer remains a viable future escape hatch if WebView2 limitations prove blocking — all
business logic lives in Rust crates behind traits, so only `src-tauri` + `src/` would be replaced.

## Decision

Use **Tauri 2 (Rust backend) + WebView2 frontend in React 19 + TypeScript + Vite**, organised as a
Cargo workspace:

- `crates/sift-core` — domain model, query parsing, search engine, provider/indexer traits, config store (pure Rust).
- `crates/sift-providers` — result providers, actions, previews (pure Rust, one module per provider).
- `crates/sift-platform` — Win32 interop: `RegisterHotKey`, window styles, foreground restore, startup registry, screen capture; target module map per parity §5.1.
- `crates/rf-glass` — vendored **HyperGlass** glass engine (MIT, gelenmedya/rustyfiles `7adc402`): screen capture, HLSL glass shader, DirectComposition layer, lenses/shape/shadow/look. Engine code unmodified; standalone `Cargo.toml`; attribution in `THIRD_PARTY_NOTICES.md`.
- `src-tauri` — Tauri application shell: tray, single instance, IPC commands, overlay lifecycle, glass mode selection (HyperGlass primary → acrylic fallback), settings window.
- `src` — React + TypeScript + Vite frontend (overlay + settings entry points), consuming design tokens from `design/`.
- `docs/feature-parity.md` — engineering source of truth for feature IDs, keybindings, feasibility and crate/module ownership (§5.1). Feature IDs below are quoted from it.

## Glass on Windows: how fidelity and performance are achieved

### What we measured on Windows 11 build 26300 (drives the design)

Before committing to a mechanism we probed the transparency paths on the build device:

1. Tauri `transparent: true` (tao applies `DwmEnableBlurBehindWindow` with an empty blur region at
   window creation; wry sets the WebView2 default background to alpha 0) does **not** give a
   per-pixel desktop-transparent window on this build: transparent page pixels show an opaque,
   frosted dark-tinted blur of the desktop behind (RGB ≈ `#1A2225` over dark content, ≈ `#8F1295`
   under a 50 % magenta page over a bright window) rather than the desktop itself. Disabling the
   DWM blur-behind leaves the window's opaque black background brush behind the page.
2. `SetWindowCompositionAttribute(WCA_ACCENT_POLICY, ACCENT_ENABLE_ACRYLICBLURBEHIND, flags=2,
   color=0x01141418)` gives a live tinted blur of the actual desktop behind the window (verified
   over a colourful test window; blurred shapes follow the content behind).
3. `SetWindowRgn(CreateRoundRectRgn(…))` clips both the acrylic backdrop and WebView2 content to a
   rounded shape — the desktop stays visible around the corners and clicks outside the region fall
   through. The empty-region DWM blur-backdrop path ignored the region (the fill leaked outside
   it), so acrylic is the material required for rounded window shaping.

GitHub issue tauri-apps/tauri#16341 documents related DWM blur-behind / transparency state loss on
Windows 11 and the recovery step (re-apply blur-behind + `SetWindowPos(SWP_FRAMECHANGED)`), which
`sift-platform::windowing::enable_transparent_backdrop` implements for the DWM path.

### HyperGlass (`rf-glass`) — primary glass layer (upstream reference; spike verified on device)

**Reference.** The HyperGlass design in **https://github.com/gelenmedya/rustyfiles** (MIT): the
standalone `crates/rf-glass` crate. Inspected at commit `7adc402` (`~/.capy/work/ref/rustyfiles`):
`src/lib.rs` module docs and public API; `capture.rs`/`wgc.rs` (Windows.Graphics.Capture session with
its own exclusion list where the `graphicsCaptureWithoutBorder` permission is allowed, otherwise
DXGI Desktop Duplication + `WDA_EXCLUDEFROMCAPTURE`); `gpu.rs`/`glass.hlsl` (one HLSL pixel shader:
cropped, mip-blurred backdrop + edge refraction + rim light + tint/saturation, `LookParams`);
`engine.rs` (one engine thread for the process, D3D11 device, per-window
`CreateSwapChainForComposition` premultiplied BGRA8 swap chain in a DirectComposition visual on a
target created with `CreateTargetForHwnd(hwnd, false)` = `topmost = false`, so the glass composes
**behind** the app's own scene; visibility-aware throttling 60 fps max / 20 fps when not in front,
frozen when unseen, `GlassState::Failed` fail-safe; lenses, `GlassOptions::shape` + `shadow`,
`backdrop_luma` readback, `present_seq`); README "Experimental on Windows: HyperGlass, the Dock and
the desktop"; `docs/design/dock.md` (§ The glass).

**Decision.** Reuse `rf-glass` (vendored, MIT attribution) as the **primary** glass renderer instead
of writing a custom glass layer. Acrylic remains the automatic fallback; the capture-to-frontend
path over `rf_glass::render_offscreen_shape` + our BitBlt snapshot is the documented second fallback
if live DirectComposition ever fails on a machine.

**How it layers in Tauri 2 + WebView2 (spike on the build device: Windows 11 build 26300,
WebView2 159).**

- Overlay window in `src-tauri/tauri.conf.json`: `transparent: true` and
  `noRedirectionBitmap: true` (tao sets `WS_EX_NOREDIRECTIONBITMAP` and skips
  `DwmEnableBlurBehindWindow` for `no_redirection_bitmap` windows), `decorations: false`,
  `shadow: false`, `alwaysOnTop`, `skipTaskbar`. wry's WebView2 windowed controller sets
  `DefaultBackgroundColor` to alpha 0 (`ICoreWebView2ControllerOptions3`/`Controller2`), so the page
  is transparent without composition hosting.
- `rf_glass::attach_with(hwnd, GlassOptions { dark: true, radius_px: Some(28 × scale),
  cut_corners: true, shape: None, shadow: None })` and `rf_glass::set_rim_cap(hwnd, Some(28.0))`
  create the DirectComposition glass target (`topmost = false`); `rf_glass::shown(hwnd)` after
  `show()` asks for a fresh frame; `rf_glass::set_options` updates the corner radius with the actual
  monitor scale on summon; `rf_glass::detach` runs on exit.
- Rust adds the `rf-glass` class on `<html>`; `src/overlay/overlay.css` makes `.glass-panel`
  transparent (no fill/border/shadow) so the DComp glass behind the WebView2 content is what the
  user sees, with WebView2 text/controls on top. Removing the class restores the CSS glass tokens
  for the acrylic fallback.
- **Verified result** (spike renders captured on the build device:
  `07-hyperglass-compact.png`, `08-hyperglass-query-settings.png`,
  `09-hyperglass-desktop-closeup.png`, `09b-hyperglass-desktop-expanded-closeup.png`,
  `10-hyperglass-desktop-full.png`, `10b-hyperglass-desktop-full-expanded.png`): live refraction of
  the windows/desktop behind the panel with smooth antialiased rounded corners (no hard
  `SetWindowRgn` clip), overlay remains visible to screenshots and recordings (WGC
  `CaptureMode::Session`, own window in the exclusion list), WebView2 text and layout unchanged.
  Works over a bright colourful test window and over the real dark desktop (VS Code, Explorer,
  browser).
- **No wry/Tauri patch and no `CoreWebView2CompositionController` is needed**: a `topmost = false`
  DirectComposition target on the same HWND composes behind the transparent windowed WebView2
  surface. This resolves the T2/T3 "native composition + WebView2 composition controller" concern in
  parity §4.11 / risk R-01 (F-WIN-09) with a path proven on this device.

**Spike measurements (debug build; 3440×1440 primary at 100 %, 144 Hz):**

| Metric | Measured |
| --- | --- |
| Attach | async on the `rf-glass` engine thread; state `Starting` → `Running` on first visible frame |
| Summon (`show()` + focus; HyperGlass has no BitBlt step) | 6.0–16.3 ms (occasionally ~35 ms) |
| First glass frame after `show()` — very first summon after launch | **302 ms** (WGC session setup + first draw; search field text is already visible, glass resolves) |
| First glass frame after `show()` — warm re-summons (also after idle session close + reopen) | **50–51 ms** |
| Capture backend on this device | `CaptureMode::Session` (Windows.Graphics.Capture, exclusion list of 1 window); DXGI Desktop Duplication + `WDA_EXCLUDEFROMCAPTURE` is the automatic fallback elsewhere |
| Capture pacing | 50 ms interval at rest ("paced Slow"), 16.7 ms at full rate while the shape moves |
| Backdrop brightness readback | `backdrop_luma` 0.87 over the light test form, 0.11 over the dark desktop |
| Window style after show | `exstyle=0x200198` (`WS_EX_NOREDIRECTIONBITMAP \| WS_EX_TOOLWINDOW \| WS_EX_TOPMOST`), `appwindow=False` |
| Resize | panel resized 680×66 → 680×136 → 680×177; glass follows the window size and corner radius (no region updates) |
| Tests | 194 upstream unit tests pass (shader build-time/runtime equivalence, geometry, looks, lenses, springs, offscreen WARP rendering) in ~4 s |

**Attribution, license and dependency notes.**

- Vendored at `crates/rf-glass` from `gelenmedya/rustyfiles` commit `7adc402`; **MIT**, Copyright
  (c) 2026 Özer Güzel (gelenmedya); full text in `crates/rf-glass/LICENSE`, summary in
  `THIRD_PARTY_NOTICES.md`. Engine/render code is unmodified; only `Cargo.toml` was rewritten as a
  standalone workspace member (`log` 0.4, `crossbeam-channel` 0.5, `windows` 0.62.2,
  `windows-core` 0.62, `windows-collections` 0.3) with the minimal `windows` feature set needed.
  Upstream credits the optical model/presets to `tomacco/amazing-glass` (MIT).
- **`windows` 0.62.2** is already in the dependency graph via tauri 2.13.1 / tao 0.38 /
  webview2-com 0.39, so `rf-glass` and future platform WinRT/COM/DirectX code should use that
  version. Parity §4.1 lists `windows` 0.101 + `windows-future` 0.101; adopting 0.101 now would
  compile a second bindings generation next to tauri's 0.62 for no gain. `sift-platform` keeps
  `windows-sys` 0.59 for small raw Win32 helpers. Revisit only if upstream tauri moves its `windows`
  version.
- `crates/rf-glass/build.rs` compiles `glass.hlsl` at build time via `d3dcompiler_47.dll` and falls
  back to runtime compilation if unavailable.
- Upstream caveats carried in: the engine thread catches panics only in debug/test builds; our
  release profile is `panic = "abort"`, so an engine panic would abort the process (upstream avoids
  unwrap/expect on fallible paths). Capture cannot see protected/DRM content (black frames). In
  DXGI mode the overlay is marked `WDA_EXCLUDEFROMCAPTURE` (hidden from screenshots/recordings);
  in WGC Session mode (this device) it stays capturable.
- Settings & design follow-ups not wired yet: mapping `appearance.glassIntensity` / theme to
  `LookParams` and Clear/Tinted variants (parity 26.1); using `backdrop_luma` to switch light/dark
  tint (`rf_glass::set_dark`) and text tokens for contrast over bright backdrops; T0 solid mode for
  `reduceTransparency` / RDP / high contrast.

### Acrylic fallback architecture (initial scaffold path; now the fallback tier)

The overlay window can also **be** the floating panel — there is no transparent margin around it:

| Glass layer | Mechanism |
| --- | --- |
| 1. Frameless floating surface | Tauri window `decorations: false`, `alwaysOnTop: true`, `skipTaskbar: true`, `shadow: false`, `transparent: true`; in HyperGlass mode also `noRedirectionBitmap: true` (and HyperGlass draws/shapes the glass). `WS_EX_TOOLWINDOW` with `WS_EX_APPWINDOW` cleared (`sift-platform::windowing::exclude_from_alt_tab`) re-applied after every show keeps it out of Alt-Tab / Win+Tab. |
| 2. Panel-shaped window | Window sized to exactly `panelWidth × scale` by `panelHeight × scale` (height reported by the frontend's `ResizeObserver`: 66 px compact search bar, growing to 520 px as results/footer/toast appear), clipped with `SetWindowRgn` to a rounded rectangle (radius 28 px × scale). Top edge and horizontal position stay fixed while it grows. |
| 3. Live frosted backdrop | `SetWindowCompositionAttribute` acrylic blur (`ACCENT_ENABLE_ACRYLICBLURBEHIND`, tint `0x01141418`) fills the rounded region with the blurred live desktop; tao's empty-region `DwmEnableBlurBehindWindow` backdrop is re-applied as the secondary material (used if the undocumented accent export is unavailable). |
| 4. Tint, stroke, inner rim, content | WebView2 page over the backdrop using glass tokens (`--spot-glass-bg` translucent gradient, 1 px stroke, inset top highlight, blur/saturation vars). Placeholder token values until the design thread lands. |
| 5. Materialise motion | CSS opacity/transform ramp ≤ 140 ms, GPU-composited only. |
| 6. Captured backdrop for refraction | `sift-platform::screen::capture_rect` (GDI `BitBlt`/`CAPTUREBLT`, physical pixels, top-down BGRA) snapshots the panel rect on summon; the overlay excludes itself via `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`; size and duration are recorded in `RuntimeStatus.lastBackdrop` (5.5–25.5 ms measured). A cached DXGI Desktop Duplication / Windows.Graphics.Capture frame is the planned upgrade (glass milestone). |
| 7. Refraction shader (superseded by HyperGlass) | The initial plan was a WebGL2 fragment shader in the overlay uploading the BitBlt frame. That is now the T3 capture-to-frontend escape hatch (same `rf-glass` offscreen renderer); the primary T1 path is HyperGlass's own DirectComposition/HLSL shader. |

Outer drop shadow is not drawn in the acrylic fallback because the OS window region clips anything
outside the panel. In HyperGlass mode `GlassOptions::shadow` + a transparent `shape` margin inside
a larger window are available upstream if the design wants a soft drop shadow (currently the
window is exactly panel-sized, `shape: None`, `shadow: None`).

### Summon hot path (budget < 100 ms hotkey → pixels)

1. **Resident process.** Starts at login hidden in the tray (Run key, `--autostart`); overlay and
   settings webviews are created hidden at startup and kept warm (parsed JS + loaded page); the
   `rf-glass` engine thread is started at attach and idles on its command channel while hidden.
2. **Dedicated hotkey thread** calls `RegisterHotKey` for the configured binding (default
   `Alt+Space`; `MOD_NOREPEAT`) and pumps `WM_HOTKEY`. No window creation, no WebView navigation
   on the hot path. Conflicts (Win32 error 1409) fall through the configured binding → fallback
   list (`Ctrl+Space`, `Ctrl+Alt+Space`, `Alt+Shift+Space`, `Ctrl+Shift+Space` — parity K-01 /
   F-KEY-02), recorded in runtime status, settings UI and logs.
3. **Position, size & show.** The previous foreground HWND is recorded first (ignoring our own
   process); target display = that window's monitor (parity F-WIN-05), else the monitor under the
   pointer. The overlay is sized to `panel_width × scale` × `panel_height × scale` physical pixels,
   centered horizontally in the work area, anchored in the upper third (`verticalAnchorPercent`,
   default 18 %), shown and focused; the HyperGlass corner radius is updated for the target
   monitor's scale (`rf_glass::set_options`) and a fresh frame requested (`rf_glass::shown`).
4. **Native re-assert.** tao rebuilds `GWL_EXSTYLE` whenever the window is shown, so the tool-window
   style is re-applied immediately, after 40 ms and 200 ms, and on `Focused(true)`; in the acrylic
   fallback the same checkpoints re-apply the acrylic backdrop and rounded region, and a
   `GlassState::Failed` from HyperGlass switches to the fallback once.
5. **Glass frame.** HyperGlass presents its first glass frame 50 ms after show when warm (302 ms
   cold, first summon after launch) — logged in debug builds
   (`rf-glass first frame presented after X ms`). The acrylic fallback takes its `BitBlt` snapshot
   right after show (5.5–25.5 ms) instead.
6. **Frontend render.** The overlay receives `sift://summoned`, resets query/results, focuses
   the input; first paint is already in memory, glass resolves a frame later.

### Why not rely on DWM acrylic alone

`DWMWA_SYSTEMBACKDROP_TYPE` / `DwmEnableBlurBehindWindow` / `SetWindowCompositionAttribute` only
provide a uniform blur behind a window — no edge lensing, no chromatic dispersion, no
pointer-reactive specular highlight, no Tahoe-style refraction. They are the perfect **backdrop**
(and the fallback when capture or WebGL is unavailable), but the full glass look itself must be
rendered by the panel's shader/CSS over the captured backdrop.

### Fallback ladder (revised for HyperGlass)

| Tier | Trigger | Behaviour |
| --- | --- | --- |
| **T1 — HyperGlass live (primary)** | Default on Windows 11 | Vendored `rf-glass`: live screen capture (WGC Session where allowed, else DXGI + exclusion) + HLSL refraction/blur/rim/tint into a DirectComposition visual behind the transparent WebView2 content; antialiased rounded corners; WGC/DXGI visibility throttling; overlay stays capturable in Session mode. |
| **T2 — Acrylic (automatic fallback + `SIFT_LEGACY_GLASS=1`)** | `rf-glass` attach fails or reports `GlassState::Failed`; forced legacy mode | Rounded window region (`SetWindowRgn`) + `SetWindowCompositionAttribute` acrylic blur + DWM blur backdrop + CSS glass tokens; BitBlt backdrop snapshot kept in memory for tooling. A warning is surfaced in Settings/log. |
| **T3 — Capture-to-frontend (planned fallback)** | Live DirectComposition composition unavailable, or the design wants the glass inside the web surface | Keep the BitBlt/Capture backdrop snapshot and render it with the **same** `rf-glass` shader through `rf_glass::render_offscreen_shape(...)` (premultiplied BGRA), surfaced as the panel background image in WebView2. Not needed on the build device; documented as the escape hatch that still reuses `rf-glass`. |
| **T4 — Solid tinted panel (planned)** | `appearance.reduceTransparency`, Remote Desktop, high-contrast theme, transparency disabled | Opaque panel from design tokens, no capture, no acrylic. |

The CSS glass tokens and acrylic tier are also the fallback when `abort`/capture/permission errors
make HyperGlass fail-safe (`GlassState::Failed`). `GlassState::Failed` is checked before each
summon and on the show/focus re-assert; the switch happens once and is logged/warned.

### Performance budgets (targets; measured values tracked in logs/status)

| Metric | Target |
| --- | --- |
| Hotkey → overlay visible (`summoned` event `showMs`) | < 100 ms (p95) | HyperGlass: 6.0–16.3 ms (occasional 35 ms); acrylic fallback: 29.7–75.1 ms |
| Hotkey → first HyperGlass frame (debug, probe) | ≤ 100 ms warm | 50–51 ms warm; 302 ms on the very first summon after launch |
| Backdrop snapshot (`BitBlt`, acrylic fallback only) | ≤ 16 ms | 5.5–25.5 ms (legacy path) |
| Provider fan-out for one query (`search` `elapsedMs`) | ≤ 16 ms with sync providers; async sources stream |
| Typing → results painted | ≤ 50 ms typical (25 ms debounce + IPC) |
| Idle resident memory | ≤ 200 MB (tray + hidden webviews) |
| Idle CPU | < 0.5 % |
| Cold start to tray-ready | < 1.5 s |

## Consequences

- **Positive:** Rust owns all search/indexing/providers/Win32; frontend iteration for dozens of
  result types and previews is fast; **HyperGlass reuses a production MIT glass engine** (capture,
  shader, DirectComposition, lenses, luma, throttling) instead of a hand-written glass layer, and it
  layers under unmodified Tauri/WebView2 (no composition-controller fork); acrylic fallback keeps
  the app usable if HyperGlass fails; typed IPC keeps the boundary explicit.
- **Negative / risks:**
  - HyperGlass needs `transparent: true` + `noRedirectionBitmap: true` and a working WGC or DXGI
    capture; on failure (`GlassState::Failed`) the app automatically switches to the acrylic
    fallback and surfaces a warning. The acrylic path was re-verified on this device with the
    `noRedirectionBitmap` window (`glass=acrylic`, `affinity=0x11`).
  - First glass frame after launch is ~302 ms (warm 50 ms): the WebView2 content appears at once
    over the transparent window and the glass resolves shortly after. Acceptable for a launcher;
    keeping the capture session alive longer or draw-on-attach could trim the cold case later.
  - Text contrast over bright backdrops: HyperGlass is highly transparent; the white placeholder
    tokens are low-contrast over light windows (`backdrop_luma` 0.87 in the light test render).
    The design milestone must switch tint (`rf_glass::set_dark`) and foreground tokens with luma.
  - Vendored upstream crate: updates require a manual sync; `rf-glass` 1.3.3 is MIT (attribution in
    `THIRD_PARTY_NOTICES.md`); engine panics abort release builds (`panic = "abort"` upstream note);
    protected/DRM content captures black (no glass there); WGC Session mode keeps the overlay
    visible to screenshots/recordings while DXGI mode marks it `WDA_EXCLUDEFROMCAPTURE`.
  - `SetWindowCompositionAttribute` (acrylic fallback) is an undocumented Win32 API loaded
    dynamically; failure is non-fatal (DWM/CSS fallbacks).
  - `SetWindowRgn` corners in the acrylic fallback are hard-clipped (no antialiasing, no shadow);
    HyperGlass uses antialiased shader corners.
  - WebView2 runtime version differences on managed machines (preinstalled on Windows 11; NSIS
    bootstrapper in the installer covers older builds).
  - Screen capture privacy: HyperGlass captures the monitor behind the panel only while the overlay
    is seen and excludes our own window; the acrylic snapshot stays in memory; protected content is
    black. WGC shows the standard Windows capture use while capturing the monitor (system-managed).
  - WebView2 is a large engine from a security perspective: strict CSP, `devtools: false`,
    `withGlobalTauri: false`, minimal capability (`core:default` only), all privileged work via
    typed app commands, remote URLs never loaded in the main webview (web previews will use
    sandboxed iframes or captured thumbnails).
  - Mixed-DPI multi-monitor positioning must always use physical pixels + per-monitor scale
    (implemented in `src-tauri/src/overlay.rs`; the HyperGlass corner radius is refreshed with the
    monitor scale on summon; still unexercised on this 100 %-scale device).
  - The first cold start pays WebView2 creation (~0.5–1 s); mitigated by login autostart and warm
    hidden webviews.

## References

- Tauri 2 configuration, capabilities, tray and window APIs (tauri 2.13.1 on device).
- Win32: `RegisterHotKey`, `GetForegroundWindow`/`SetForegroundWindow`, `SetWindowLongPtrW`,
  `SetWindowDisplayAffinity`, `SetWindowRgn`/`CreateRoundRectRgn`, `SetWindowCompositionAttribute`
  (`WCA_ACCENT_POLICY` / `ACCENT_ENABLE_ACRYLICBLURBEHIND`), `DwmEnableBlurBehindWindow`,
  `DwmSetWindowAttribute`, `BitBlt`/`GetDIBits`.
- tauri-apps/tauri#16341 — transparent-window DWM blur-behind state loss on Windows 11 and the
  re-apply recovery step.
- Windows.Graphics.Capture / DXGI Desktop Duplication (HyperGlass capture backends; T3 fallback).
- HyperGlass reference implementation: https://github.com/gelenmedya/rustyfiles (MIT) at commit
  `7adc402`, `crates/rf-glass` (vendored here), README "Experimental on Windows: HyperGlass, the
  Dock and the desktop", `docs/design/dock.md`; optical model after `tomacco/amazing-glass` (MIT).
- [docs/feature-parity.md](../feature-parity.md) — F-WIN-01/05/07/08/09/11/19,
  F-KEY-02/09/11, K-01/K-20/K-21, §4.1, §4.10–4.11, §5.1, §5.4 (R-01, R-02, R-09).
