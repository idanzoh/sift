# Sift for Windows — glass design specification

**Version** 0.1.0 · **Status** design preview, ready for implementation · **Updated** 2026-12-22
**Product brief** "A fast Windows search launcher built in Rust, covering the full feature set of the modern macOS search experience in a glass material design."

This document is the visual and interaction contract for Sift for Windows. It covers the glass material, layout metrics, color and typography tokens, component anatomy, keyboard model, accessibility fallbacks, iconography, and the Windows 11 / Tauri + WebView2 engineering handoff. Everything here is implemented in the interactive prototype at `design/prototype/index.html`; machine-readable tokens are in `design/design-tokens.json` and generated CSS variables in `design/tokens.css`.

The visual language is an **original Windows glass interpretation built on the HyperGlass optical model**. HyperGlass is adapted from `rf-glass` in [gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles) (MIT, © Özer Güzel / gelenmedya; optical model after tomacco/amazing-glass, MIT, © 2026 Ivan Tomac). The intended native glass layer is a reuse/fork of `crates/rf-glass` with live backdrop capture and DirectComposition; the browser prototype approximates that model in WebGL1. The design is informed by public coverage of the macOS 26 search redesign, but contains no Apple artwork, SF Symbols, SF fonts, macOS wallpapers, screenshots, or copied assets. The app runs on Windows-native Segoe UI Variable and Windows key mappings, with Windows 11 accessibility behavior.

---

## 1. Research basis and references

Research was gathered from primary announcements and hands-on coverage in mid-2025 and translated into an original Windows design. The prototype implements features and visual principles, not Apple's pixel geometry.

| Source | What it informed |
| --- | --- |
| Apple Newsroom, macOS software design announcement (9 Jun 2025) | Glass as a translucent material that reflects and refracts its surroundings, adapts to content behind it, and adds specular highlights; glass as a layer over content rather than a flat fill. |
| Apple Newsroom, macOS Tahoe 26 platform announcement (9 Jun 2025) | Platform-level redesign context; system search as a first-class surface; Windows counterpart needs equivalent capability without copying macOS chrome. |
| MacRumors, macOS Tahoe 26 search and Quick Keys coverage (9 Jun 2025) | Grouped results, quick keys, modes, actions, clipboard history, and the overall scope of the redesigned system search. |
| MacRumors, hands-on macOS Tahoe 26 search guide | Hands-on behavior of browsing modes (Applications, Files, Actions, Clipboard), Quick Keys, and clipboard usage. |
| MacRumors, macOS Tahoe 26 hands-on (18 Jun 2025) | Visual reference for the idle search bar with four glass mode circles, dark-mode list with a tinted selection, apps grid, actions list, and clipboard list. None of the images are shipped or traced. |
| 9to5Mac, macOS Tahoe 26 announcement coverage (9 Jun 2025) | Independent confirmation of the redesign scope and system-search emphasis. |
| Cult of Mac, advanced macOS 26 Tahoe search features guide | Actions list, quick keys, and clipboard history as user-facing capabilities. |
| [gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles) · `crates/rf-glass` (HyperGlass), commit `7adc402` — MIT, © Özer Güzel / gelenmedya; optical model after [tomacco/amazing-glass](https://github.com/tomacco/amazing-glass) (MIT, © 2026 Ivan Tomac) | The optical model, parameter names and presets: `LookParams { frost, tint, refraction, saturation }`, rounded-box/Snell rim refraction, clear-lens selection with a four-edge spring, backdrop-luma adaptive light/dark tone, and the native Windows.Graphics.Capture / DXGI + DirectComposition plan. |

### What we adopted, and what we deliberately changed

| macOS 26 reference | Windows design in this spec |
| --- | --- |
| Glass panel floating over a rich desktop wallpaper, with strong edge refraction and specular rim. | HyperGlass: a rounded-box height-profile lens with Snell rim shift, live backdrop frost, directional rim/specular light, backdrop-luma adaptive light/dark tone, and a clear-lens selection pill. Native reuses/fork `rf-glass`; the prototype approximates it in WebGL1 over procedural wallpapers. |
| Idle search field plus four floating circular glass buttons for Applications, Files, Actions, Clipboard. | Same four-mode mental model: 680 px idle glass panel at `(254, 132)` plus a 4 × 52 px circular glass dock, 14 px to its right. |
| Grouped results, Top Hit, colored selection in dark mode, list and grid modes. | Grouped result lists with a single clear-lens selection pill (HyperGlass clear lens on a spring; solid fallback bar), `Top Hit` group, per-group Show More, filter chips, and grid view for Applications and Files. |
| Preview pane enlarges the window instead of replacing results. | Window expands in place from 680 px to 1040 px; a 360 px preview pane slides in on the right. |
| Quick Look floats above Sift for a large preview. | 820 × 642 px glass window with image, PDF/document, and video previews; Sift hides behind the scrim. |
| Quick Keys let users assign short letter shortcuts to actions. | 1–3 character quick keys (`a–z`, `0–9`) with a dedicated Quick Keys sheet, settings tab, inline capture, reset, and exact-match ranking in Universal Search. |
| Actions and clipboard history are first-class modes. | Actions with inline quick-key assignment and a token-based action composer; Clipboard history with retention (30 min / 8 hours / 7 days), copy, delete, clear, and undo. |
| macOS shortcut conventions (`⌘Space`, `⌘1–4`, `⌘,`, `⌘B`, `⌘↩`). | Windows mapping: `Alt+Space` summon, `Ctrl+1–4` modes, `Ctrl+,` settings, `Ctrl+B` web search, `Ctrl+Enter` reveal, `Enter` open/run, `Esc` layered back. |
| SF Pro / San Francisco type and Apple system iconography. | Segoe UI Variable Display/Text, Cascadia Code for paths, and an original 24 px stroke icon set. |
| Apple wallpapers and marketing imagery. | Three original procedural wallpapers — Tidal Glass, Solar Dune, Alpine Bloom — built only for testing adaptive glass. |

---

## 2. Design principles

1. **Glass that does something.** Blur alone is not glass. HyperGlass bends the live backdrop at the rim with a Snell-shifted height profile, separates the edge with directional rim/specular light, freezes a clear lens on the selection pill, and lets the backdrop's brightness choose light or dark glass and text. The surrounding hue moves through while the core stays readable.
2. **Legibility beats transparency.** Adaptive tone picks light or dark glass from the raw backdrop luma, the app-level surface wash keeps secondary text readable on vivid local regions, and every measured text run in the QA set clears WCAG AA (min median 5.29:1 over 28 views / 658 runs). Contrast is a token contract, not a visual opinion.
3. **Keyboard first, pointer equal.** The window opens focused in the search field. Arrows select, Enter acts, Right/Tab previews, Space Quick Looks after explicit selection, Esc unwinds one layer at a time.
4. **Expand in place.** The window is one continuous surface. Results, preview, apps, files, actions, and clipboard never swap to a new screen; the same glass shell grows or shrinks around the content with spring-eased motion.
5. **Calm hierarchy.** One query line, one selection, one preview column. Secondary text is quiet; icon tiles and preview heroes carry color. No decorative chrome, traffic-light buttons, or platform-inappropriate glyphs.
6. **Windows-native semantics.** Alt+Space, Ctrl shortcuts, Segoe UI Variable, Windows 11 theme and accessibility settings, File Explorer terminology, and familiar Windows app identities in a mock desktop that never masquerades as macOS.
7. **Material must degrade gracefully.** WebGL off, reduced transparency, high contrast, reduced motion, or Windows Contrast themes each have a defined, tested visual result.

---

## 3. Reference artboard and layout

The design is drawn on a **1440 × 900** reference stage at 1× (renders at 2×: 2880 × 1800). The prototype scales the whole stage to fit the browser viewport; the native app instead sizes its window to the active panel and positions it using the same metrics, scaled by the user's DPI.

- Desktop: three original wallpapers (`tidal`, `solar`, `alpine`), desktop icons at top-left, wordmark-free clock at top-right (`Tuesday, 22 December`, `15:25`).
- Simulated Windows 11 taskbar: 48 px high, centered app icons, Sift active indicator; tray and clock on the right. It exists only for the prototype context, not as part of the Sift window.
- Layer order: wallpaper → desktop icons/clock → Sift shell → mode dock → scrim → Quick Look → Quick Keys → Settings → context menu → toast → Design Lab.

### 3.1 Window geometry

| Surface | Size (px) | Position (px, 1440×900) | Radius | Notes |
| --- | --- | --- | --- | --- |
| Sift idle home | 680 × 473 | x 254, y 132 | 32 | Search row 68, body 365, footer 40. Leaves room for the 4 mode circles at x 948 → 1186. |
| Sift results (no preview) | 680 × up to 698 | x 380, y 132 | 32 | Chips 46, body up to 544, footer 40. |
| Sift results + preview | 1040 × 698 | x 200, y 132 | 32 | 680 px list column + 360 px preview pane; expanded in place. |
| Calculator result | 680 × 330 | x 380, y 132 | 32 | Compact auto-height body (222) — no empty glass below the card. |
| Empty result | 680 × 379 | x 380, y 132 | 32 | Auto-height body (271). |
| Applications mode | 780 × 698 | x 330, y 132 | 32 | 5-column app grid; preview expands to 1040. |
| Files mode | 820 × 698 | x 310, y 132 | 32 | 4-column file grid; preview expands to 1040. |
| Actions mode | 700 × up to 652 | x 370, y 132 | 32 | Rows 54 px min-height. |
| Clipboard mode | 1040 × 652 | x 200, y 132 | 32 | List + preview; preview open by default. |
| Quick Look | 820 × 642 | x 310, y 98 | 34 | Hides Sift and its dock behind a scrim. |
| Settings | 1032 × 708 | x 204, y 96 | 28 | 44 px titlebar, 228 px sidebar, main content. |
| Quick Keys sheet | 524 × ≥ 300 | x 458, y 186 | 32 | Centered; auto height. |
| Mode circles | 52 × 52 each, 10 gap | first at x 948, y 132 | 9999 | Four circles: Applications, Files, Actions, Clipboard. |

Panel shell chrome:

- **Search row:** 68 px; 20 px search glyph, 24 px / 600 query, 44 px hit area inside the field, right-side Preview pill (when available) and overflow “…” button.
- **Filter chips row:** 46 px; 9 px horizontal padding; horizontal scroll with fade masks; chips 28 px tall, radius 999 px, 12 px text, optional count.
- **Body:** 6 px top / 8 px sides / 10 px bottom padding; max height 544 px in preview layouts; auto-height otherwise, clamped 150–544 px. Scrollable with a thin overlay scrollbar.
- **Footer:** 40 px; 11.5 px hints on the left, result count or index status on the right; `kbd` caps 19 px tall, radius 5.5 px.
- **Selection pill:** the selected row is filled by a **HyperGlass clear lens** drawn by the glass shader inside the Sift canvas (radius 14 px, clipped to the scroll viewport, width 666 px in the 680 px list column and 684 px in Actions), so the backdrop refracts through the pill with a crisp rim and soft shadow. The lens is driven by four edge springs and works for every `.sel-item` (results, actions, clipboard rows, home tiles, app/file cells). The `.selection-glide` element remains as the fallback when WebGL is unavailable, for reduced transparency / high contrast (solid bar), and as the keyboard focus ring (`.lens-mode .selection-glide.is-kbd`).

### 3.2 Responsive/native sizing

The native window should use the surface sizes above as CSS pixel sizes at 100% scale, with WebView2 handling DPI. For very small displays (< 900 px height or < 1280 px width), scale all glass surfaces and type by `min(viewportWidth / 1440, viewportHeight / 900)` with a floor of 0.8; never let the preview pane squeeze below 320 px or let the list below 560 px. On multi-monitor setups, compute the panel's `(x, y)` on the active display: top `y = max(96, (displayHeight − panelHeight) × 0.14)`; idle home remains horizontally biased left only when the mode dock is visible (`x = displayCenter − 466`), otherwise centered.

---

## 4. Glass material — HyperGlass

### 4.1 Provenance and intended native implementation

The material in this design is **HyperGlass**, a direct adaptation of `rf-glass` from **[gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles)** at commit `7adc402`:

- **License / attribution:** MIT · **© Özer Güzel / gelenmedya**. Upstream notice: the optical model is after **tomacco/amazing-glass** (MIT, © 2026 Ivan Tomac); the shader was written from its numbers and formulas. Any reuse or fork of the Rust crate, HLSL or parameter tables must preserve this attribution and the MIT notice.
- **Intended engineering path:** the native glass layer is a **reuse or fork of `crates/rf-glass`** (`lib.rs`, `glass.hlsl`, `gpu.rs`, `lens.rs`, `spring.rs`, `luma.rs`, `capture.rs`, `wgc.rs`). On Windows it captures the desktop with **Windows.Graphics.Capture** (Windows 11 24H2+, borderless) using an exclusion list, falling back to **DXGI Desktop Duplication** with `WDA_EXCLUDEFROMCAPTURE`; it renders D3D11 and composes with **DirectComposition** behind the WebView2/GPUI window scene. The engine thread skips hidden/minimized/cloaked windows, caps background windows at 20 fps and the foreground at 60 fps (30 on battery), retains a backdrop for 15 s, and reads backdrop luma at no extra GPU cost; capture failure falls back cleanly (`GlassState::Failed`).
- **Browser prototype approximation:** `design/prototype/index.html` (source `proto/glass.js`) implements the same model in a WebGL1 fragment shader over three pre-blurred textures of the procedural wallpaper. It approximates the 13-tap Jimenez mip chain, has no screen-space derivatives, supports one active clear lens instead of up to eight, and renders a 1440 × 900 wallpaper rather than live desktop capture. **The prototype only approximates `rf-glass`; `rf-glass` is the reference implementation for engineering.**

```mermaid
flowchart LR
  A["Raw backdrop<br/>live desktop capture (native)<br/>1440 × 900 wallpaper (prototype)"] --> B["Frost textures<br/>native: 13-tap Jimenez mip chain<br/>prototype: edge 0.12σ · full σ · lens 4 px"]
  B --> C["ShapeDist rounded box<br/>D = signed distance · n = normal"]
  C --> D["HeightProfile H(t) = 1 − (1 − t)^4<br/>RimShift via Snell, IOR 1.5"]
  D --> E["Refracted sample at p − n·rim<br/>(dispersion 0 in default Look)"]
  E --> F["Grade: saturate → lum/contrast → tint<br/>→ app surface wash"]
  F --> G["Rim light + shade<br/>soft outer shadow"]
  C --> H["ApplyLens: clear selection lens<br/>shadow → clear sample → rim → dark line"]
  G --> H
  H --> I["Premultiplied output<br/>content layer above"]
```

Each glass surface is its own canvas/quad with one shared shader program (8 glass surfaces in the prototype: Sift panel, four mode circles, Quick Look, Quick Keys, Settings). A `requestAnimationFrame` watcher measures every surface against its on-screen box and re-renders only when geometry or look parameters change; the selection lens redraws only while its springs or fade are in motion. Luma sampling uses a cached 720 × 450 copy of the wallpaper so the raw 1440 × 900 canvas is never read back repeatedly.

### 4.2 LookParams — the four HyperGlass parameters

`LookParams` is four numbers in `0..100`, clamped, with non-finite/missing values falling back to the default. The names and defaults are `rf-glass`'s own so engineering maps 1:1 onto `crates/rf-glass`:

| Parameter | Default | What it controls | Derived value (`Look::regular`) |
| --- | --- | --- | --- |
| `frost` | 52 | Backdrop blur / frost amount | `blurSigmaCssPx = piece(frost, 52, 0, 10.351, 20.0)` — 10.351 px at default |
| `tint` | 50 | Tint strength and dark luminance | light tint alpha `piece(tint, 50, 0, 0.70, 0.92)`, dark tint alpha `piece(tint, 50, 0, 0.10, 0.20)`, dark luminance `piece(tint, 50, 1.0, 0.80, 0.60)`, light luminance 1.0 |
| `refraction` | 67 | Edge lens depth | `depth = piece(refraction, 67, 0, 1.6, 2.4)`; `T = B · depth` |
| `saturation` | 62 | Backdrop colour grade | `saturate = piece(saturation, 62, 1.0, 2.252, 3.0)` |

```
piece(v, at, lo, def, hi) = v <= at
    ? def + (def - lo) * (v / at - 1)
    : def + (hi - def) * ((v - at) / (100 - at))
```

Regular-look constants at the default Look: `bezel 0.421`, `maxBezel 44 px`, `zoom 1.0`, `dispersion 0.0`, `rim 0.25`, `rimWidth 0.3 CSS px`, `shade 0.03`, `light −135°`, `rimFrost 0.12`, `IOR 1.5`, light contrast 0.9, dark contrast 1.0. Dark tint RGB is `(20,20,24)/255`; light tint RGB is `(1,1,1)`. Shapes smaller than 160 px cap the rim band at 1/3 of the short side (the 52 px mode circles use `bezel = 1/3` in the prototype).

### 4.3 Optical math (`glass.hlsl` → WebGL1 approximation)

Let `c` be the centered pixel, `half` half the surface size, `r = min(radius, min(half.x, half.y))`.

| Stage | Formula / behavior |
| --- | --- |
| `ShapeDist` (rounded box) | `q = abs(c) − (half − r)`. Corner region (`q.x > 0 && q.y > 0`): `l = length(q)`, `n = q / l · sign(c)`, `d = l − r` (signed; `D = −d`). Edge regions: `n` is the dominant axis sign, `d = max(q.x, q.y) − r`. `rO = min(max(r, B), half)` feeds the normal; true radius `r` feeds `D`. |
| Rim band `B` | `B = max(4, min(44, shortSide · bezel))`; `rO` above. The rim is a smooth height profile over `D ∈ [0, B]`. |
| `HeightProfile` | `H(t) = (t · (4 − t · (6 − t · (4 − t))))^0.25 = 1 − (1 − t)^4`, with `t = clamp(D / B, 0, 1)`. |
| `RimShift` (Snell) | `slope = (H(t+0.001) − H(t)) / 0.001 · T / B`; `inc = atan(slope)`; `refr = asin(sin(inc) / 1.5)`; `shift = T · tan(inc − refr)`; displacement vector `v = −n · shift`. |
| Backdrop sample | Sample the frost texture at `(origin + p + v) / desktopSize`; dispersion multiplies the vector by `(1 + disp, 1, 1 − disp)` per channel and is `0` by default. `edgeFrost` / `rim_frost` selects the crisper rim sample near the edge and blends to the full frost inward (`smoothstep(0,1,t)`); the prototype blends `blurEdge` and `blurFull` by `t`, the lens samples the 4 px `blurLens` texture. |
| Grade | `luma = dot(c, Rec709)`; `c = mix(luma, c, saturate)`; `c = c · (lum · contrast) + 0.5 · (1 − contrast)`; `c = mix(c, tint, tintAlpha)`. |
| App surface wash | `c = mix(c, wash.rgb, wash.a)` — design-level legibility layer applied after the HyperGlass grade/tint (see §4.4). |
| Rim / specular | `L = (cos θ, sin θ)` with `θ = −135°`; `facing = dot(n, L)`; `lit = pow(max(0, facing), 1.6)`; `back = pow(max(0, −facing), 2.2) · 0.55`; `rw = max(rimWidth · dpr, 1 device px)`; `ln = exp(−(Dd / rw)^2) · (0.22 + 0.78 · (lit + back))`; `soft = exp(−Dd / (0.55 · B · dpr)) · 0.22 · (lit + 0.6 · back)`; `alpha = min(1, (ln + soft) · aa · rim)`; `col = mix(col, white, alpha)`. |
| Shade | `dz = (Dd − 1.6 · rw) / (0.9 · rw)`; `shade = exp(−dz²) · shadeConst · aa · (1 − lit)`; `col = mix(col, black, shade)`. `Dd = D · dpr`. |
| Coverage | `shapeCov = clamp(D · dpr + 0.5, 0, 1)`; output premultiplied `col · shapeCov, shapeCov`. The pixels outside the rounded silhouette are transparent so the CSS shadow (and the desktop) remains visible at the corners. |
| Outer shadow | HyperGlass `Shadow::SOFT { opacity 0.26, dy 4, blur 22 }`, reach 26 px, falloff `opacity · (1 − t²(3 − 2t))`, `t = clamp(d / blur)`, drawn outside the shape only. Design token `--shadow-soft: 0 4px 22px rgba(0, 0, 0, 0.26)`. |

### 4.4 Material presets and the surface wash

Material presets are `LookParams` values over the same HyperGlass shader. `design/design-tokens.json → material.materials` is authoritative; the prototype inlines the same numbers in `HYPER_MATERIALS`.

| Material | LookParams (frost / tint / refraction / saturation) | Wash light (RGB, α) | Wash dark (RGB, α) | Intent |
| --- | --- | --- | --- | --- |
| **Clear** | 10 / 12 / 92 / 72 | `(1, 1, 1, 0.34)` | `(0.008, 0.010, 0.016, 0.54)` | Most backdrop, sharpest refraction (depth 2.4, blur ≈ 2 px), deep rim shift; wash stays visible so text keeps AA over vivid/dark local backdrop regions. |
| **Tinted** (default) | **52 / 50 / 67 / 62** — HyperGlass `Look::regular` default | `(1, 1, 1, 0.10)` | `(0.012, 0.015, 0.022, 0.62)` | Balanced frost (≈ 10.35 px) and Snell depth 1.6; reads as smoked glass in dark tone and frosted white in light tone. |
| **Opaque** | 90 / 100 / 14 / 48 | `(1, 1, 1, 0.64)` | `(0.030, 0.034, 0.042, 0.84)` | Maximum legibility; only a faint backdrop hue and rim refraction remain. |

**Why an app wash?** HyperGlass's `Look::regular` dark tint alpha is only 0.10 at the default `tint = 50`; over a vivid live wallpaper (or our Tidal/Solar test wallpapers) bright local regions drop light secondary ink below 4.5:1. The wash is an **app-level legibility layer applied after the rf-glass grade/tint** — it does not change `LookParams` or any HyperGlass optical number. Native can composite it as an overlay after `rf-glass` output or add an optional wash uniform in the fork. The wash is also mixed into the clear lens at **0.75 × alpha** so selected label text stays legible while the lens still reads crisper/clearer than the panel.

**Accessibility overrides** (`material.accessibilityOverrides`):

| Mode | Material behavior |
| --- | --- |
| **Reduce transparency** | Wash light `(0.962, 0.965, 0.974, 0.94)` / dark `(0.086, 0.090, 0.102, 0.94)`; `depth = 0`, `zoom = 1`, blur sigma 20 px, saturate 1.05, rim 0.10, shade 0.02. WebGL surface renders a near-solid themed wash; the clear lens is disabled and the selection falls back to the CSS translucent bar. |
| **High contrast** | Forces themed tone (`state.theme`); wash light `(0.988, 0.990, 0.994, 0.97)` / dark `(0.018, 0.020, 0.026, 0.97)`; `depth = 0`, `zoom = 1`, blur sigma 20 px, saturate 1.0, rim 0.05, shade 0; lens disabled; solid selection bar, 1.5 px outer hairline, 2 px focus ring, outlined chips and kbd caps. |

**CSS fallback** (WebGL unavailable, before first frame): `--glass-fallback` per theme + `--glass-surface-fallback` per material — light Clear `rgba(255,255,255,.42)`, Tinted `rgba(248,250,254,.80)`, Opaque `rgba(253,254,255,.96)`; dark Clear `rgba(14,20,34,.68)`, Tinted `rgba(16,21,32,.84)`, Opaque `rgba(28,31,38,.97)`, with a 1 px `--glass-edge` border and 0.5 px inset rim. The fallback does not draw the clear lens or refraction; contrast tokens still hold.

### 4.5 Backdrop-luma adaptive tone

HyperGlass (`tone.rs` / `luma.rs`) decides whether the window uses light glass with dark text or dark glass with light text from the **mean Rec.709 brightness of the raw backdrop under the window**:

- **Thresholds:** `TO_DARK_TEXT_ABOVE = 0.58` (bright backdrop → light glass + dark text) and `TO_LIGHT_TEXT_BELOW = 0.46` (dark backdrop → dark glass + light text), with **hysteresis** between them (previous polarity is held) and a **300 ms ease**.
- **Starting point / fallback:** starts from the system theme and falls back to the system theme when no luma is available. High contrast forces the shell's theme tone.
- **Prototype default:** `adaptiveTone: true` ("Match glass tone to backdrop" in Settings → Appearance; **Auto** in the Design Lab). Light/Dark in the Lab or `tone=theme` forces the explicit theme. The prototype samples the 720 × 450 raw wallpaper copy under the visible primary surface (Sift panel, Quick Look, Settings or Quick Keys) and caches the mean per rectangle.
- **Measured wallpaper luma (raw wallpaper, no glass):**

| Wallpaper | Panel | Preview | Quick Look | Settings | Quick Keys | Auto result |
| --- | --- | --- | --- | --- | --- | --- |
| Tidal Glass | 0.325 | 0.387 | 0.397 | 0.389 | 0.403 | dark glass + light text |
| Solar Dune | 0.273 | 0.336 | 0.353 | 0.338 | 0.348 | dark glass + light text |
| Alpine Bloom | 0.793 | 0.714 | 0.750 | 0.730 | 0.748 | light glass + dark text |

The light/dark render pairs (`01-home-dark-tidal`, `02-home-light-alpine`, `03-home-dark-solar`, …) are produced by this luma rule, not by hard-coded per-wallpaper colors. `data-tone="auto|theme"` and `data-theme="light|dark"` carry the effective result to CSS.

### 4.6 Selection pill = clear lens + four-edge spring

The selected row's highlight is a HyperGlass **clear lens** (`lens.rs` / `spring.rs`), not a frosted fill:

| Property | Value |
| --- | --- |
| Lens look | `frost 4.0`, `rimMax 10.0`, `rimFrac 0.45`, `depth 0.9`, `zoom 1.04`, `bright 1.08`, `highlight 0.6`, `darkLine 0.2`, `shadow 0.22`, `shadowDy 1.5`, `shadowBlur 8.0` |
| Lens tint | light `paneTint + (1 − paneTint) · 0.4`; dark `0.10`; RGB white; app wash `0.75 × material wash alpha` |
| Shadow on glass | logistic `opacity / (1 + exp(1.702 · d2 / sig))`, `sig = max(shadowBlur · 0.5, 0.01)`, darkens the base under the lens and composites as premultiplied shadow. |
| Coverage & clear sample | Coverage from `BoxDist` (rounded rect); clip rect intersection with the scroll viewport; clear sample at lens frost 4 with `RimShift(t, B, T)` and zoom squeeze `−p · (1 − 1 / zoom)`; grade → brighten → tint → wash. |
| Highlight | `edgeLine = exp(−((Dd − 0.8 rw)/rw)²) · (0.25 + 0.75 · lit)`; `glow = exp(−Dd / (0.5 B s)) · 0.2 · lit`; `c = mix(white, min(1, (edgeLine + glow) · aa · highlight))`. |
| Dark line | `dz = (Dd − 2.4 rw) / (1.2 rw)`; `c = mix(black, exp(−dz²) · back · aa · darkLine)`. |
| Composite | `c · covL + base · (1 − covL)`; up to 8 lenses natively, one active selection lens in the prototype, clipped to the scroller and panel. |
| Spring | Four independent edges `[left, top, right, bottom]` solved in closed form: `omegaLead 22.0 rad/s`, `omegaTrail 15.0 rad/s`, `zeta 0.82`, `MAX_STEP 0.05 s`, rest `0.25 px` / `1 px/s`, travel epsilon `0.5 px`. Leading edges are stiffer than trailing edges (direction from delta). |
| State changes | Same key while resting snaps; same key while moving follows; a new key slides from the previous rect. A new slot fades in over `0.12 s` and grows from `0.92` with smoothstep (`FADE_SECS`, `GROW_FROM`); removal fades over 0.12 s. At rest no redraw is scheduled. Reduce motion snaps the lens instantly. |

The lens only exists while an item is selected inside the visible scroller of the active Sift surface; it is cleared when Quick Look, Settings, Quick Keys or the composer is open, and restored when returning. Its rect is recomputed from `getBoundingClientRect` each animation frame while the selection/scroll geometry changes, so it follows panel resizes, scrolling, and the preview pane opening.

### 4.7 Material behavior over live-ish wallpapers

- **Tidal Glass (cobalt silk + warm horizon):** auto tone picks dark glass (`luma ≈ 0.32–0.40`); the cobalt and gold horizon stay visible through the smoke wash and bend at the rim; selected rows show a clear blue lens with a bright top-left rim and soft inner shadow.
- **Solar Dune (magenta/orange dusk):** auto dark glass; the warm horizon reads as deep plum/ember through the panel; the clear lens glows warmer over the selected row.
- **Alpine Bloom (high-key pastel):** auto tone picks light glass (`luma ≈ 0.71–0.79`); the white tint plus wash produces a milky frosted panel with the teal/rose gradient showing through, dark ink, and a crisp darker-rimmed clear lens on the selection.
- **Clear / Tinted / Opaque:** over the same wallpaper the wash and optical settings produce distinct results — Clear shows the sharpest refracted backdrop and deepest rim shift, Tinted balances frost and tint, Opaque keeps only a faint hue and rim; all three keep the same layout, lens behavior and tone rule.

---

## 5. Color and contrast

Full palettes for `light`, `dark`, `highContrast.light`, and `highContrast.dark` live in `design/design-tokens.json → color.themes`; `design/tokens.css` exposes them as CSS variables. High-contrast values override only the delta, inheriting the rest from the active theme. The palette was re-tuned for HyperGlass's more saturated light/dark glass: dark secondary inks moved closer to white and the light accent deepened so links and secondary text stay readable over vivid backdrops.

### 5.1 Core tokens

| Semantic token | CSS variable | Light | Dark | Role |
| --- | --- | --- | --- | --- |
| Ink | `--ink` | `#0b0f17` | `#ffffff` | Query, titles, primary labels |
| Ink secondary | `--ink-2` | `#252e3d` | `#f1f5fb` | Body copy, preview metadata values, kbd labels, chip text |
| Ink muted | `--ink-3` | `#2b3547` | `#e5ecf6` | Subtitles, row metadata, footer hints, section counts |
| Ink tertiary | `--ink-4` | `#3a4558` | `#d5deeb` | Non-essential tertiary labels only; never required copy |
| Ink placeholder | `--ink-placeholder` | `#232c3b` | `rgba(241,245,251,.92)` | Search placeholder; intentionally readable, not ghost-gray |
| Accent | `--accent` | `#003a9e` | `#cfe8ff` | Primary buttons, links (`Show More`, `All Actions`), active quick-key indicators |
| Accent strong | `--accent-strong` | `#002f85` | `#eef7ff` | Hover/active accent |
| On accent | `--on-accent` | `#ffffff` | `#04101f` | Text/icons on accent fills |
| Selection background | `--sel-bg` | `rgba(255,255,255,.56)` | `rgba(255,255,255,.145)` | Fallback glide fill / solid selection context |
| Selection ink | `--sel-ink` | `#0b0f17` | `#ffffff` | Selected row title |
| Selection ink secondary | `--sel-ink-2` | `#252e3d` | `#f1f5fb` | Selected row body/button labels |
| Selection ink muted | `--sel-ink-3` | `#2b3547` | `#e5ecf6` | Selected row subtitles/meta over the clear lens |
| Hairline | `--hair` | `rgba(13,22,42,.10)` | `rgba(255,255,255,.11)` | Dividers, card insets |
| Focus ring | `--focus-ring` | `#003a9e` | `#cfe8ff` | 2 px keyboard focus outline |
| Scrim | `--scrim` | `rgba(6,12,24,.26)` | `rgba(3,7,16,.42)` | Quick Look / Quick Keys overlay dim |
| Scrim soft | `--scrim-soft` | `rgba(6,12,24,.14)` | `rgba(3,7,16,.26)` | Settings overlay dim |
| Glass edge | `--glass-edge` | `rgba(255,255,255,.68)` | `rgba(255,255,255,.22)` | CSS fallback border and inset rim (WebGL rim is in the shader) |
| Glass fallback | `--glass-fallback` | `rgba(242,245,252,.84)` | `rgba(20,24,35,.84)` | Pre-WebGL fallback surface |
| Shadow soft | `--shadow-soft` | `0 4px 22px rgba(0,0,0,.26)` | `0 4px 22px rgba(0,0,0,.26)` | HyperGlass `Shadow::SOFT` for glass surfaces |

Material fallbacks live in `material.cssFallback`; taskbar/desktop mock tokens (`--tb-*`, `--dt-*`) are prototype-only context and are not required in the shipped window.

### 5.2 Measured contrast (WCAG 2.2)

**Method.** Measured from 1× prototype renders (1440 × 900) on the final HyperGlass build. The measurement script collects every rendered text run in the visible clip region of the active surfaces, isolates background pixels inside each text line box from glyph pixels, and evaluates the WCAG 2.2 contrast ratio against the **median background** behind that run. Dark and light glyph antialiasing is discarded; translucent text/opacity is composited over the sampled background. **28 views × 658 text runs** were measured across Tidal Glass, Solar Dune and Alpine Bloom with Tinted, Clear, Opaque, Reduce transparency and High contrast. **0 runs fall below 4.5:1; the minimum median is 5.29:1.**

| Group | Views | Text runs | Worst median contrast | Where |
| --- | --- | --- | --- | --- |
| Tinted · light tone (Alpine Bloom) | 6 | 94 | **6.05:1** | group action link in results/preview |
| Tinted · dark tone (Tidal / Solar) | 12 | 292 | **6.70:1** | Settings Appearance subtitle over Tidal |
| Clear · both tones | 4 | 102 | **5.29:1** | chip count, Clear dark over Solar Dune; light Clear 5.51:1 |
| Opaque · both tones | 4 | 102 | **9.69:1** | light Opaque group action; dark Opaque 10.89:1 |
| Reduced transparency | 2 | 68 | **8.70:1** light / **9.30:1** dark | solid wash |
| High contrast | 2 | 68 | **5.84:1** light / **9.94:1** dark | HC light selected subtitle on `#0b57d0` |
| **All measured runs** | **28** | **658** | **5.29:1** | Clear dark over Solar Dune |

By text role (across all 658 runs):

| Text role | Worst measured median | Token / note |
| --- | --- | --- |
| Primary titles, headings, section labels | **5.51:1** | `--ink` / `--ink-2`; worst is Clear light group label over cyan |
| Secondary, metadata, chips, footer hints, accent links | **5.29:1** | `--ink-3`, `--accent`, `--chip-ink`; worst is Clear dark chip count over Solar |
| Muted tertiary | **7.73:1** | `--ink-4` / index status on dark Tinted Tidal |
| Search placeholder | **6.31:1** | light placeholder over Alpine Bloom |
| Selection label over clear lens | **8.25:1** | selected row subtitle, Clear dark Tidal; Tinted Tidal 8.82:1 results / 10.35:1 preview; Tinted light ≥ 12:1 |
| High contrast primary/secondary | **≥ 5.84:1** | HC light selected row subtitle; HC dark ≥ 9.94:1 |

The Settings **Contrast check** card reports these conservative numbers: Primary `AA · ≥ 5.5:1`, Secondary & muted `AA · ≥ 5.3:1`, Selection label `AA · ≥ 8.2:1`.

**Engineering requirement:** these ratios come from the prototype's procedural wallpapers and seeded views. Before shipping, repeat the pixel-contrast test against live desktop capture with real wallpapers and all three materials in both tones. Do not lower light `--ink-muted` below `#2b3547`, dark `--ink-muted` below `#e5ecf6`, light `--accent` below `#003a9e`, dark `--accent` below `#cfe8ff`, or the clear-lens ink tokens below the values above without re-measuring. The per-material surface wash is part of the contrast contract, not decoration.

### 5.3 High contrast

- **Light HC:** near-opaque white wash (`0.988, 0.990, 0.994, 0.97`), black ink (`#000`), `#1e1e1e` muted, `#0b57d0` solid selection bar with white text, black chip outlines, `#004fc4` focus ring, black kbd caps, 1.5 px black shell outline.
- **Dark HC:** near-black wash (`0.018, 0.020, 0.026, 0.97`), white ink, `#9bd1ff` selection bar with `#04101f` text, white outlines and focus ring.
- Additional HC styling: tone is forced to `state.theme`; the clear lens is disabled (`--lens-mode` absent); `.selection-glide` renders the solid bar instead of the frost; 1.5 px opaque shell border (`#desktop.high-contrast .glass-shell::after`), 2 px focus ring, stronger hairlines, underlined search marks, opaque kbd caps.

---

## 6. Typography

| Role | Family | Size / weight / tracking | Usage |
| --- | --- | --- | --- |
| Display | `Segoe UI Variable Display`, fallback `Segoe UI Variable`, `Inter`, `Segoe UI` | 24 px / 600 / −0.022em | Search query |
| Preview title | Segoe UI Variable Display | 18 px / 650 / −0.022em, line-height 1.22 | Preview heading; clamps to 2 lines, 1 line in Show More |
| Hero display | Segoe UI Variable Display | 27 px / 650 / −0.03em (PDF card), 34 px (dictionary word), 46 px (calc result) | Type-specific preview heroes only |
| Row title | Segoe UI Variable Display | 14.5 px / 600 / −0.010em | Result, action, clipboard, app, and file names |
| Section / group | Segoe UI Variable Text | 12.5 px / 600 | Group labels, “Suggestions”, “Recents” |
| Body | Segoe UI Variable Text | 12.5 px / 450, line-height 1.3 | Subtitles, metadata descriptions, snippets |
| Caption | Segoe UI Variable Text | 11.5 px / 500 | Footer hints, metadata, chips, badges |
| Kicker | Segoe UI Variable Text | 10.5 px / 700, +0.075em, uppercase | Preview section labels, PDF hero kicker |
| Mono | `Cascadia Code`, `Cascadia Mono`, `Consolas` | 10.5 px / 400–500 | File paths, token names, debug values |

Rules: text never uses opacity below 0.8 for essential copy; no synthetic italic; no letter-spacing tighter than −0.03em; tabular numerals for timers, counters, prices, and calculation results; single-line ellipsis for row titles/subtitles/meta and app/file names; preview title wraps and clamps at two lines; truncation never hides the query context in the search field (input width measures the query and stops at panel width − 250 px).

---

## 7. Component anatomy

### 7.1 Search header
- 68 px row; search glyph 20 px at 22 px left inset; input 24 px display type; right-side controls: Preview toggle pill (icon + “Preview”, hidden when no preview is possible), overflow `…` menu button (32 × 32 px, radius 10 px).
- Context badge appears inside the input row once the query resolves to a special result: “Calculator”, “Dictionary”, “Wikipedia”, “Contact”, “Calendar Event”, “File”, “Folder”, “Application”, “Setting”, “Action”, etc. Badge uses `--pill-bg`, 22 px height, radius 7 px, 11 px caption with glyph.
- Search query is cleared by Esc (returns home, does not dismiss); placeholder is mode-specific: “Sift Search”, “Applications”, “Files”, “Actions”, “Clipboard”, “Send Email” in composer.

### 7.2 Mode dock
- Four circular 52 px glass buttons, 10 px gap: Applications (apps glyph), Files (folder), Actions (stack), Clipboard (clipboard). Each has a glass surface canvas, 36 px screen shadow, hover lift −2 px + 1.045 scale, active scale 0.95, 2 px focus ring with 3 px offset, and a tooltip pill below (`Applications  Ctrl 1`). Tooltip appears on hover and keyboard focus; `aria-label` includes mode and shortcut.
- Dock hidden when: dismissed, settings/Quick Look/Quick Keys open, or mode buttons disabled in Settings → Sift.

### 7.3 Home
- 680 × 473 px. Header 68 px, body 365 px, footer 40 px.
- **Suggestions:** 4-column grid of action tiles (8 px gap); tile min-height 88 px, radius 15 px, `--recess` fill with hairline inset; 28–30 px app icon, keycap pair on the right (e.g. `s e`), 13.5 px name, 11 px app subtitle. Tiles are selectable (`sel-item`), click runs the action, arrow navigation moves through them.
- **Recents:** “From this PC” meta label; list of 3 recent items (Design Review — Q1.pdf, Maya Lindqvist, Design Sync) with 40 px icon/avatar tiles, title, subtitle, right-aligned type/date meta. Selecting and pressing Enter opens the matching result/preview state.
- Footer: `↑↓ Navigate · ↵ Open · Ctrl 1–4 Modes · Esc Close` + green dot `148,210 items indexed`.

### 7.4 Results and groups
- Groups: `Top Hit` first, then per-category groups (Applications, Documents, Folders, Images, Videos, Contacts, Calendar Events, Mail & Messages, Web Searches). Group header 30 px with title + count and right-aligned `Show More (N)` / `Show Less` button (rendered only when the group exceeds the collapse limit, typically 3).
- Result row: 54 px min-height (58 px clipboard, 54 px actions), 12 px radius, 12 px side padding, 12 px gap, 38–40 px icon tile, title, subtitle, right meta; row text is highlighted with a light accent-tinted `<mark>` for matched terms (in HC, underline instead of mark).
- Selection: pointer hover uses `--hover`; the selected row is filled by the HyperGlass clear lens (clear backdrop refract, rim highlight, soft inner shadow). Selected rows set `--ink/--ink-2/--ink-3` to the selection tokens; a 2 px focus ring is added when navigated by keyboard. In reduced transparency/high contrast/no-WebGL the shared `.selection-glide` bar renders instead (solid `--sel-bg`, optional focus ring).
- Filter chips: `All N`, category chips with counts; active chip uses `--chip-bg-active` (light: white .82, dark: white .20), inactive `--pill-bg`; clicking sets `typeFilter` and filters groups. Chips row scrolls horizontally with 14/22 px edge fades.
- Empty state: 48 px search-glass icon plate, 18 px title `No results for “…”`, 12.5 px explanation, two pill buttons (`Search the web`, `Search Wikipedia`), compact 379 px panel, footer `Esc Clear` + `0 results`.
- Indexing state (`indexing` query or simulated rebuild): skeleton rows with shimmer-free opacity pulse, header status `Indexing… 68%` with pulsing warning dot; Esc cancels.

### 7.5 Preview pane
- 360 px wide; left 1 px hairline; background `--footer-bg`; padding 14/18/16; scrolls independently. Header row: kicker with icon (e.g. `PREVIEW` / type) and 26 px close button; closes with ←, Esc, or close button.
- Hero: 164 px high, radius 16 px, shadow; shrinks to 92 px in Show More state. Hero variants: PDF/document gradient poster, image art, video still, app icon composition, contact gradient avatar, calendar event card, calculator dark card with warm numerals, dictionary teal card, Wikipedia card with glass sphere, folder stack, mail/chat card, clipboard preview card, web search card, setting card.
- Title 18 px, subtitle 12.5 px; action row (primary accent button + secondary pills + icon buttons; 31 px tall, radius 9.5 px).
- Meta rows: key column 74 px, value right-aligned, 12 px; 2-column variant for Show More; separators `--hair`.
- Show More expands inline: hero shrinks, title clamps to 1 line, and extra sections appear: snippet, tags, path (mono), quick actions, file facts, related items. The button toggles `Show More` / `Show Less` with rotating chevron.
- Preview content types implemented: file/PDF, image, video, application, folder, contact, calendar event, calculator, dictionary, Wikipedia, web search, setting, mail, chat, clipboard item.

### 7.6 Apps and Files modes
- **Apps:** 780 px wide (1040 with preview), 5-column grid, 4 px gaps, 28 apps. Each cell: 58 px app tile, name, category/sub, optional badge (`NEW`) or iPhone glyph; selectable; Enter opens (toast in prototype); Tab/Preview opens 360 px app preview with hero, metadata, and quick actions. Toolbar row has “Applications” title and grid/list toggle; list view uses compact 46 px rows.
- **Files:** 820 px wide (1040 with preview), 4-column grid, 12 recent files from `FILES_RECENT`; filter chips for All / Documents / Images / Videos / Folders; grid/list toggle; each cell shows 44 px thumbnail, name, size/type meta. Space opens Quick Look, →/Tab opens preview, Enter opens, Ctrl+Enter reveals.
- Both grids use 2D arrow navigation and the same clear-lens selection pill (radius 14, full cell width, clipped to the grid scroller), keyboard focus moves the selection while the input stays ready for typing.

### 7.7 Actions, Quick Keys, and composer
- **Actions mode:** 700 px wide, up to 652 px tall; groups by provider/app; 16 actions. Row shows 38 px app icon, title, `App · description`, right-side quick key assignment or `Add quick key` / keycaps; selecting a row and pressing Enter runs it. Clicking the quick-key affordance enters capture (pill shows “Press keys…” then live keycaps; 1–3 alphanumeric; Enter saves; Esc cancels; Backspace edits).
- **Quick Keys sheet:** 524 px glass sheet centered near top; header mark 34 px, title 19 px, subtitle 12 px; rows 46 px with icon, title, app, keycaps, `Change` / `Set key` button; footer hint `Up to 3 letters or digits · unique across actions` plus `Reset defaults` and primary `Done`. Assigned defaults: `se` Send Email, `ce` Create Calendar Event, `st` Start Timer, `cn` Create Note, `ar` Add Reminder. Two actions start unset (Send Message, Capture Screenshot) to demonstrate assignment. Assigning an existing key moves it; invalid/duplicate keys are rejected with a toast.
- **Action composer:** opened by `Send Email` quick key, Send Email action, or `scene=composer`. Search header shows the action icon and action name (“Send Email”); body contains an editable sentence flow: `Send [message token] to [recipient token] with [attachment token] — [Run ↵]`; tokens are contenteditable fields with dashed/focus rings; below is a recipient candidate row (Maya Lindqvist with check), and a hint line “Flow values are editable — click a token to change it. Enter runs the action, Esc goes back.” Footer `↵ Run action · Esc Back` and `Runs locally · nothing sent in prototype`. Enter runs and shows a toast (e.g. `Email sent to Maya Lindqvist · “Design Review — Q1”`); empty recipient shows a warning toast.

### 7.8 Clipboard mode
- 1040 × 652 px, list + preview; header “Clipboard” + retention pill and mode actions; rows 58 px: 36 px type icon (link, text, image, file, color), title, source subtitle, timestamp, copy pill button; current item marked `Current`; selected row uses selection tokens. Enter or copy button writes to clipboard (prototype uses a safe fallback) and shows toast `Copied to clipboard · …`; Delete removes the selected item; clearing in Settings supports Undo until leaving Settings; disabling history shows a disabled empty state.
- Footer shows `↑↓ Navigate · ↵ Copy · Esc Back · Del Delete` and `<n> items · 8 hours history`.
- **Production default:** the crew parity ruling sets Clipboard History (and Messages connectors) **OFF until explicit opt-in**. The prototype ships with simulated clipboard history enabled so reviewers can inspect the surface immediately; the native build must start with the toggle off, show the disabled state in Clipboard mode, and only record copies after the user opts in.

### 7.9 Quick Look
- 820 × 642 px glass window, radius 34 px, top 98; HyperGlass SOFT shadow, scrim `--scrim` over desktop and Sift hidden (`.is-behind`).
- Top bar 46 px: file icon 20 px, file name 13.5 px semibold, right actions `Open with…`, `Share`, close (29 px pills). Content well radius 22 px, inset hairline; footer 40 px with type/size/dimensions meta and item navigation `‹ 1 of N ›`.
- Content types: image (cover with caption chip showing dimensions, color space, size); PDF/document (`ql-paper` page: branded title band, two-column text, bar chart, callout note, page footer and floating page-count chip); video (poster/hero art with 64 px glass play button, title scrim, progress track with fill, play/pause, volume, title, `0:13 / 0:42`). Arrow keys/chevrons step through quick-lookable results; Enter opens in default app; typing closes Quick Look and appends the typed character to the query; Esc or Space closes.

### 7.10 Settings
- 1032 × 708 px glass window at (204, 96), radius 28; custom 44 px titlebar `Settings › System › Sift` with minimize/maximize/close glyph buttons (prototype explains window controls are OS-managed in real app).
- 228 px sidebar: user card (avatar, Alex Rivera, alex@example.com), `Find a setting` recessed search field filtering visible nav items, nav list (`Sift`, `Appearance & material`, `Actions`, `Clipboard history`, `Quick Keys`, `Privacy & indexing`, `About Sift`) with active accent bar, version footer + `Alt + Space to open Sift`.
- Main: 28 px side padding, scrollable 18 px padded content; heading 22 px + 12.5 px lede; cards radius 15 px, `--recess`, inset hairline; rows with title, subtitle, right-side control; switches 40 × 24 px with knob; segmented controls 25 px tall; HyperGlass material cards 3-up with gradient swatches (Clear, Tinted, Opaque), their LookParams values (`Frost 52 · Tint 50 · Refr. 67 · Sat. 62` for Tinted = rf-glass default), and check badge; “Match glass tone to backdrop” switch explaining the 0.58 / 0.46 luma thresholds, hysteresis and 300 ms ease; accessibility fallback switches; contrast check rows with measured status pills; Quick Keys chips; shortcut grid; About Sift card (HyperGlass material line + rf-glass MIT note).
- Settings tabs implemented: Sift, Appearance & material, Actions, Clipboard history, Quick Keys, Privacy & indexing, About Sift. Material cards reset the live LookParams preset; the tone switch toggles Auto vs forced theme; Reduce transparency / High contrast / Reduce motion toggle the real prototype state and reflect `aria-checked`. Category toggles hide groups from Universal Search.
- Open with `Ctrl+,` or overflow menu; close with Esc or titlebar close; soft scrim `--scrim-soft` over desktop while open.

### 7.11 Menu, toasts, hints, and prototype-only Lab
- Overflow menu: 60 z-index popover anchored top-right of panel, radius 15 px, menu background (light `rgba(249,250,254,.88)`, dark `rgba(28,33,46,.92)`), 12 px padding, items with glyph, label, shortcut hint, separators; “Design Lab” entry; closes on outside click/Esc.
- Toast: centered bottom 72 px, 46 px pill, `--toast-bg`/`--toast-ink` inversion, 13 px text, 2.6 s default; carries action-specific glyphs.
- Dismissed state: Sift and dock fade/translate out; centered summon hint `Alt + Space to open Sift` (46 px pill, blur backdrop, clickable); pressing a printable key summons and starts a query; Alt+Space or click summons.
- Design Lab (drawer, prototype-only; `?lab=1` or top-right Lab badge, `F1` or `?` toggles): Auto/Light/Dark tone segmented control with live backdrop luma readout, wallpaper, material, the four HyperGlass LookParams sliders (Frost, Tint, Refraction, Saturation) with numeric outputs, accessibility switches, scene deep links, sample queries, reset. This is a review instrument, not a shipped product surface; do not include in the production build.

---

## 8. Motion

| Motion | Duration / easing | Details |
| --- | --- | --- |
| Panel resize (width/height/left/top) | 320 ms `cubic-bezier(0.24, 0.86, 0.26, 1.02)` | One spring-soft transition for idle ↔ results ↔ preview ↔ modes; content body height is measured before animating so compact states do not leave blank glass. |
| Selection pill (clear lens) | HyperGlass edge springs: `omegaLead 22`, `omegaTrail 15`, `zeta 0.82`; 120 ms fade in/grow from 0.92 | Four edges `[left, top, right, bottom]` run closed-form damped springs; leading edges stiffer than trailing. Same key snaps while resting / follows while moving; new key slides; new slot fades in over 0.12 s; removal fades 0.12 s. At rest no redraw. Reduced motion snaps. |
| Selection fallback glide | 190 ms `cubic-bezier(0.20, 0.85, 0.25, 1)` | Used when WebGL is unavailable and for the solid bar in reduced transparency / high contrast; instant on panel geometry changes or reduce motion. |
| Preview pane enter | 320 ms spring-soft | Slides/fades in; hero eases from 164 → 92 px when Show More opens. |
| Row reveal | 240 ms ease-out, 22 ms stagger (tiles 28 ms) | Disabled under reduce motion. |
| Quick Look / Settings / Quick Keys shell | 320 ms spring (~1.06) transform + 240 ms opacity | Scale from 0.965–0.972 and translate 12–14 px to rest; quick keys 0.96. |
| Scrim | 240 ms ease-out | Brightness only; Settings uses softer scrim. |
| Mode circle hover/active | 240 ms spring / 160 ms ease-out | Translate −2 px, scale 1.045; active 0.95; dock enter 460 ms spring with 38 ms stagger. |
| Wallpaper cross-fade | 520 ms ease-out | Two stacked canvases; glass textures update at the same moment. |
| Toast | 240 ms fade + 320 ms spring | Bottom 72 px entrance. |
| Reduced motion | 0.01 ms durations | Stagger, spring, lens spring/glide and wallpaper cross-fade removed; the clear lens snaps to the selected row and selection UI updates instantly. Follows Windows “Animation effects”. |

All durations/easings are tokens (`--dur-*`, `--ease-*`). Native implementation may use the same curves via WebView CSS or DirectComposition; do not add extra bounces beyond the values above.

---

## 9. Iconography and artwork

- **Glyphs:** 24 px grid, 1.8 px stroke, round caps/joins, `currentColor`. 66 glyphs exist in the prototype (`proto/icons.js`, inlined); `design/icons/` ships 42 standalone SVG icons + manifest `design/icons/icons.json`:
  - Brand: `sift-app.svg` (256 px continuous-corner blue-to-cyan tile with glass lens and search mark), `sift-tray.svg` (32 px monochrome magnifier with inner highlight, inherits `currentColor`).
  - Modes: `mode-apps.svg`, `mode-files.svg`, `mode-actions.svg`, `mode-clipboard.svg`.
  - Glyphs: search, preview, quicklook, sparkle, globe, wiki, mail, calendar, clock, note, contact, dictionary, doc, image, folder, command, shield, keyboard, trash, copy, check, close, more, chevron-left/right/down, arrow-right, lock, settings, warning, info, send, edit, eye, star, timer.
- **App and file tiles:** 64 × 64 viewBox, radius 16; each of the 28 apps in Applications has an original gradient tile with simple geometric lettering/marks (no vendor logos copied; recognizable by name and general category color only). File thumbnails are procedural inline SVG/canvas art: PDF poster, image studies, video still, folder stack, markdown/doc tiles.
- **Wallpapers:** three original procedural canvases at 1440 × 900, rendered into 2880 × 1800 layers for 2× crispness of gradients: Tidal Glass (cobalt silk + warm horizon), Solar Dune (magenta/orange dusk glow), Alpine Bloom (high-key pastel teal/rose sunrise). Used only as test backdrops for glass; the shipped app shows the user's real desktop.
- **No external runtime assets:** the prototype has zero network requests, zero CDN fonts, zero third-party icon libraries or images. Everything is inline SVG, canvas, or CSS.

---

## 10. Keyboard and interaction model

Mapping follows the crew's Windows decision: `⌘Space → Alt+Space`, `Return → Enter`, `⌘↩ → Ctrl+Enter` (reveal), `Space/⌘Y/Alt+P → Quick Look`, `⌘1–4 → Ctrl+1–4` scopes, `⌘, → Ctrl+,`, `⌘B → Ctrl+B`.

| Input | Context | Action |
| --- | --- | --- |
| `Alt+Space` | Global / dismissed | Summon or focus Sift; prototype uses it when dismissed or to focus the field. |
| Any printable key | Sift dismissed | Summon and start a query with that character. |
| Typing | Search open | Updates query; clears selection; cancels loading; resets filters/expanded groups. `Space` types a space unless a result was explicitly selected (`state.userNavigated`). |
| `↑` / `↓` (or `←`/`→` in grids) | Results / apps / files / actions / clipboard | Spatial navigation across selectable items; first press selects the first item. `↑` on empty home recalls last search history when nothing is selected. `Home`? Not implemented — use `Ctrl+1–4` and `Esc`. |
| `Enter` | Universal results | Open selected result; calculator with no selection copies the result; home with no query runs Send Email suggestion. |
| `Ctrl+Enter` | File/folder/app/image selected | Reveal in File Explorer (toast in prototype). |
| `→` or `Tab` | Results / files / apps | Open preview pane (in apps/files grid mode, `→` moves right until a preview button/Tab triggers preview; `Tab` toggles preview whenever available). |
| `←` | Preview open | Close preview (or move left in grids if no preview). |
| `Space` | After explicit selection | Open Quick Look if the selected item is quick-lookable (file, image, video, PDF/document); Quick Look rule is disabled for app results (apps use preview pane). |
| `Alt+P` | Search / files mode | Quick Look the selected result, or the first quick-lookable result when nothing is selected (matches the crew key map; no typing conflict). |
| `Esc` | Layered | Capture cancels → menu closes → Quick Look closes → preview closes → non-home mode/query clears to home → home dismisses Sift. Quick Keys/Settings close. |
| `Ctrl+1` / `2` / `3` / `4` | Anywhere | Applications / Files / Actions / Clipboard. |
| `Ctrl+,` | Anywhere | Open Settings (Sift tab). |
| `Ctrl+B` | Non-empty query | Search the web for the current query (toast in prototype; opens Microsoft Edge in native app). |
| `Delete` | Clipboard mode with selection | Remove selected clipboard item (settings clear also available). |
| `Backspace` | Empty query in apps/files/actions | Return to Universal home. |
| Quick Look: `←`/`→`/`↑`/`↓` | Quick Look open | Step through quick-lookable results in current list order. |
| Quick Look: `Enter` | Quick Look open | Open current item in default app, close Quick Look. |
| Quick Look: printable key | Quick Look open | Close Quick Look, append key to query, return to results. |
| Quick Look: `Esc` / `Space` | Quick Look open | Close Quick Look back to Sift. |
| Quick Keys: `1–3` alnum, `Backspace`, `Enter`, `Esc` | Capture active | Append/trim/commit/cancel quick key; duplicates rejected with toast. |
| Composer: typing in tokens, `Enter`, `Esc` | Composer | Edit any field; Enter runs; Esc closes back to previous query. |
| `F1` / `Shift+?` | Search open | Toggle Design Lab (prototype only). |

Pointer behavior: clicking a row selects it; double-click opens/runs it (clipboard double-click copies); clicking the input returns typing; the preview toggle and overflow menu are buttons; clicking outside the context menu closes it; Quick Look and overlays capture clicks via scrim. Hover lifts and active scales are defined per component; touch/long-press is out of scope for v1.

---

## 11. Accessibility

- **Contrast:** AA verified across 28 views / 658 measured text runs on the final HyperGlass build — minimum median 5.29:1 (Clear dark over Solar Dune), selection label over the clear lens minimum 8.25:1, HC minimum 5.84:1 (see §5.2). Adaptive tone chooses light/dark glass from raw backdrop luma, and the per-material surface wash keeps secondary text readable on vivid local wallpaper regions. Focus indicators are 2 px `--focus-ring` with 2–3 px offset; selected rows show a ring when navigated by keyboard (`.lens-mode .selection-glide.is-kbd`).
- **Reduced transparency:** mirrors Windows “Transparency effects”; switches to a near-solid themed wash with depth/zoom 0, blur 20 px, quieter rim, no refraction and no clear lens; selection uses the CSS translucent bar. Keeps hierarchy via hairlines, recessed surfaces, and shadows.
- **High contrast:** mirrors Windows Contrast themes; forces themed tone, near-opaque wash, black/white palette, clear lens disabled, 1.5 px shell border, 2 px focus ring, underlined search matches instead of tinted marks, solid selection bar, solid switches/toggles with borders, black chip outlines, opaque kbd caps.
- **Reduce motion:** mirrors Windows “Animation effects”; all `--dur-*` become 0.01 ms, staggers/springs/lens motion/glides disabled; the selection lens snaps. Loading skeleton remains without shimmer.
- **Keyboard:** every action is reachable by keyboard; Escape chain; arrow navigation is spatial; hidden overlays do not trap focus (`is-behind` surfaces are non-interactive); Quick Look and sheets manage focus on open/close.
- **Semantics in the prototype:** buttons and inputs carry `aria-label`/visible text; switches use `role="switch"` + `aria-checked` (including the three accessibility switches and the glass-tone switch); selection is mirrored in DOM classes for styling, while native implementation must expose UIA/ARIA selection, list, dialog, and live-toast announcements.
- **Text scaling:** tokens are px-based on the 1440 × 900 stage; native WebView2 should honor Windows text size 100–200% by scaling the stage or using rem-based type tokens. Prototype QA covered 1440 × 900 only.
- **Native obligations (not yet verified):** Narrator/UIA names for results and preview actions; high-contrast verification in live Windows Contrast themes; screen magnifier; focus return to the previously active app when Sift dismisses; honor `SystemParametersInfo(SPI_GETCLIENTAREAANIMATION)` and `SPI_GETHIGHCONTRAST`.

---

## 12. Windows 11 / Tauri + WebView2 engineering handoff

> **Status:** the prototype uses a simulated desktop and procedural backdrop and approximates HyperGlass in WebGL1. The intended native glass layer is a reuse/fork of **`crates/rf-glass` (HyperGlass) from gelenmedya/rustyfiles** — MIT, © Özer Güzel / gelenmedya; optical model after tomacco/amazing-glass (MIT, © 2026 Ivan Tomac) — with live Windows.Graphics.Capture / DXGI capture and D3D11 + DirectComposition behind the WebView2/GPUI window scene. That native integration is a design-stage engineering plan and has **not** been validated on a Tauri/WebView2 build in this environment.
>
> **Scope split:** feature coverage and parity rulings are tracked in `docs/feature-parity.md` (SPOT-4, 498 rows; stable F-* IDs). This spec owns the visual system and the glass rendering contract. The crew's glass tiers are: **T1** DWM Acrylic/Mica fallback, **T2** HyperGlass (`rf-glass`) captured-backdrop refraction, **T3** native DirectComposition optimization for later.

### 12.1 Integration with the SPOT-2 shell scaffold

The foundation branch (`main`, commit `d8be2a8`) already defines a component contract in `src/styles/tokens.css` (`--spot-*`). `design/shell-token-bridge.css` maps every existing `--spot-*` variable onto the glass tokens so the React/TS shell can adopt the visual system without renaming component variables. Load `design/tokens.css` first, then the bridge (or paste the bridge into `src/styles/tokens.css`).

Four shell-contract deltas must be handled when wiring the full design:

| Shell contract today | Glass requirement |
| --- | --- |
| `--spot-radius-panel: 28px`, mirrored by `PANEL_RADIUS = 28` in `src-tauri/src/overlay.rs`. | Panel radius is **32 px** across the Sift shell (Quick Look 34, Settings 28, Quick Keys 32). Update `PANEL_RADIUS` and the window clip region to 32, or temporarily override the bridge variable to 28 until the Rust constant is bumped. |
| Overlay panel height grows 66–520 px logical. | Results + preview needs **698 px** (68 search + 46 chips + 544 body + 40 footer); Quick Look is a separate **820 × 642** surface; Settings is **1032 × 708**. Raise the overlay contract to 698 px (or scale the stage on short displays). |
| Outer drop shadow is clipped by `SetWindowRgn`; only inner highlight is kept. | HyperGlass `Shadow::SOFT` is `0 4px 22px rgba(0,0,0,.26)` with a 26 px reach. Reserve a **~28 px transparent margin** around the clipped composed surface (or let DWM draw the shadow) so the soft shadow is not cut off. `--spot-glass-shadow` in the bridge carries this value. |
| Placeholder summon animation ~120–160 ms. | First usable frame and input focus must be ready **≤ 140 ms**. The prototype's 240–460 ms spring is the visual *settle* only; native Tier 1/early Tier 2 may shorten summon opacity/scale to 140–160 ms ease-out while keeping the spring for layout changes. |

**Glass layer — explicit engineering instruction.** Reuse or fork **`crates/rf-glass` (HyperGlass)** from `gelenmedya/rustyfiles` (commit `7adc402`, MIT, © Özer Güzel / gelenmedya; upstream notice: optical model after tomacco/amazing-glass, MIT, © 2026 Ivan Tomac) rather than rewriting the shader from this document. Keep its parameter names and presets (`LookParams { frost, tint, refraction, saturation }`, `Look::regular`, `LensLook::regular`, `RectSpring`, `tone` thresholds). Register the Sift panel, mode circles, Quick Look, Quick Keys and Settings as glass surfaces/windows; use rf-glass's Windows.Graphics.Capture / DXGI capture and DirectComposition output, plus its luma readback for adaptive tone. Add the design's material surface wash (and lens 0.75× wash) as an app-level overlay or an optional wash uniform in the fork; do not change the upstream optical numbers.

**Theme / tone wiring:** set `data-theme="light|dark"`, `data-material="clear|tinted|opaque"`, `data-tone="auto|theme"`, and `.high-contrast` / `data-contrast="high"` on `<html>` (or the app root) from Rust whenever Windows theme, transparency, or Contrast theme changes. With adaptive tone on (default), compute the effective light/dark theme from the rf-glass luma of the backdrop under the window using the 0.58 / 0.46 thresholds + hysteresis + 300 ms ease, and write that result to `data-theme` (fallback: system theme). High contrast forces the app theme tone. Until attributes are set, `tokens.css` follows `prefers-color-scheme`. When the rf-glass surface is active, set `--spot-glass-bg: transparent` on the panel root; keep the fallback value for Tier 1 Acrylic/Mica or `GlassState::Failed`.

### 12.2 Recommended architecture

```mermaid
flowchart TB
  subgraph Rust["Rust core (Tauri 2)"]
    HK["Global hotkey + tray"]
    CAP["Desktop capture<br/>Windows.Graphics.Capture / DXGI"]
    IDX["Indexer + providers<br/>files · apps · actions · clipboard · calc · dictionary · web"]
    IPC["IPC / shared snapshot"]
  end
  subgraph Web["WebView2 front end"]
    UI["Semantic UI<br/>search, modes, preview, settings"]
    GL["Glass surface layer<br/>rf-glass HyperGlass fork<br/>LookParams · clear lens · tone"]
  end
  HK --> UI
  CAP --> GL
  IDX <--> UI
  GL --> WIN["Transparent, borderless<br/>always-on-top window<br/>D3D11 + DirectComposition"]
  UI --> WIN
```

**Intended native stack:** `rf-glass` diffs the desktop via Windows.Graphics.Capture (Win11 24H2+, borderless, exclusion list) or DXGI Desktop Duplication + `WDA_EXCLUDEFROMCAPTURE`, renders the HyperGlass shader with D3D11, and composites the glass layers with DirectComposition under the window's UI scene. The prototype's WebGL1 shader is a visual approximation for design review only.

- **Window:** Tauri 2 borderless, transparent, non-resizable (or resizable to preview widths), `skipTaskbar`, temporarily always-on-top while open, hidden on blur/dismiss; size/position from §3.1 on the display containing the cursor. Render the full shadow inside a padded transparent margin or extend DWM frame (`DwmExtendFrameIntoClientArea`) so the shadow is native and crisp. Do not use standard Windows titlebar/traffic lights.
- **Front end:** WebView2 with transparent background; reuse the prototype's HTML/CSS/JS structure and tokens. `design/tokens.css` is generated from `design/design-tokens.json`; build step should regenerate it rather than editing CSS by hand. Chrome/semantic icons come from `design/icons/` or the inline glyph set; file, image, folder and application result icons use the real Windows shell icons (per-extension associations, per-path embedded/custom icons, `.lnk` IconLocation/exe/AUMID app icons, normalized to fill the tile, rendered as bare PNG data URLs with no framed badge box) with the prototype's drawn badges/tiles as loading/unavailable fallback.
- **Backdrop capture:** use rf-glass's capture engine — **Windows.Graphics.Capture** (Win11 24H2+, borderless, exclusion list) with **DXGI Desktop Duplication** fallback and `WDA_EXCLUDEFROMCAPTURE`. It skips hidden/minimized/cloaked windows, caps background windows at 20 fps and foreground at 60 fps (30 on battery), retains the backdrop for 15 s, and reads luma without a GPU readback stall. In the prototype this is approximated by the procedural wallpaper; contrast and visuals must be re-verified over live captures. If capture fails or is protected, fall back to Windows Mica/Acrylic (`DWMWA_SYSTEMBACKDROP_TYPE`) or the CSS fallback and disable the lens/refraction (`GlassState::Failed`).
- **Privacy/security:** captures stay in memory for the lifetime of the open window, are never written to disk, never uploaded, and are dropped on dismiss. Document this in the privacy settings copy (`Stored only on this PC`). Exclude protected DRM surfaces gracefully.
- **Hotkey and tray:** `Alt+Space` can conflict with the active window's system menu; implement with a low-level keyboard hook or Raw Input, and keep an explicit fallback global hotkey (configurable in Settings → Sift → Keyboard shortcut; the prototype shows the recorder as a design placeholder). Tray icon uses `sift-tray.svg` (monochrome, currentColor) via Tauri tray or `Shell_NotifyIcon`; left-click summons, right-click menu (Open, Settings, Pause indexing, Quit).
- **Windows integration signals:** read theme (`AppsUseLightTheme` / `UISettings`), transparency effects, Animation effects, High Contrast, text scaling and per-monitor DPI; subscribe to change events so glass and palette update live. Use `AddClipboardFormatListener` for clipboard history (text, links, images, files; retention timer + clear/undo). Index with Windows Search Indexer OLE DB (`Search.CollatorDSO`) plus a lightweight USN/journal watcher for fresh files; resolve app icons via `SHGetFileInfo`/package manifests; actions via registered URI schemes/COM handlers or a declarative action manifest.
- **Performance:** use rf-glass's mip chain and engine thread as-is; at rest no redraw is scheduled (the clear lens only redraws while its springs/fade move). Budget: hotkey → usable frame ≤ 140 ms, frame ≤ 8 ms on integrated GPUs at 1040 × 698 for the glass layer, memory ≤ 120 MB for backdrop textures. The prototype's WebGL1 path is design-review only; if a WebGL fallback is ever needed, handle `webglcontextlost` by switching to CSS surfaces.
- **DPI and multi-monitor:** rf-glass/render scale must match device pixel ratio so the rim (`max(rimWidth·s, 1 device px)`) stays crisp; texture luma thresholds are scale-independent. Reposition/re-capture on monitor change, display scaling change, or wallpaper change; recompute adaptive tone for the window rect on the new backdrop. On portrait/tight displays, scale the stage per §3.2 and keep preview accessible.
- **Accessibility hooks:** expose UIA names/roles from provider data, announce result counts and toasts politely, support Windows HC/transparency/motion flags, restore focus to the previous app on Esc dismiss. Test Narrator and keyboard-only flows before release.

### 12.3 Feature surface represented in the prototype

Universal search and quick keys · grouped results + Top Hit + per-group Show More · filter chips · apps mode (grid/list, preview) · files mode (grid/list, filters, preview, Quick Look) · actions mode (grouped actions, quick-key assignment, run) · action composer (editable token sentence) · clipboard history (link/text/image/file, copy, delete, clear/undo, retention) · calculator (expression parser, local copy, preview) · dictionary (definition, copy, preview) · Wikipedia/web rows · contacts, calendar events, mail/chat items · file/PDF/image/video preview pane + Show More metadata · Quick Look image/PDF/video with item stepping · Quick Keys sheet + capture + reset · Settings 7 tabs · light/dark/high-contrast/reduced-transparency/reduced-motion · Design Lab for visual review. The native provider layer must supply the same data contract and behaviors; visual QA can reuse the scenes as fixtures.

---

## 13. Prototype guide and verification

**Open:** `design/prototype/index.html` directly in Chromium/Edge (no server or network). The single file is self-contained (~474 KB) and includes tokens, styles, icons, datasets, HyperGlass shader, app logic, and overlays.

**Deep links:** `index.html?scene=<id>&theme=<light|dark>&wallpaper=<tidal|solar|alpine>&material=<clear|tinted|opaque>&tone=<auto|theme>&frost=<0..100>&tint=<0..100>&refraction=<0..100>&saturation=<0..100>&hc=<0|1>&reduced=<0|1>&motion=<0|1>&lab=<0|1>`

- `tone` defaults to `auto`; passing `theme=...` without `tone` forces that theme (`tone=theme`) for deterministic screenshots. Use `tone=auto` with `theme=` to set the starting/system theme while the wallpaper luma still chooses the effective tone.
- `material` applies a LookParams preset; explicit `frost`/`tint`/`refraction`/`saturation` override the preset sliders. `lab=1` opens the Design Lab; `lab=0` hides it for clean renders.

**Scenes (30):** `home`, `results`, `preview`, `show-more`, `many`, `empty`, `indexing`, `calc`, `dictionary`, `wikipedia`, `contact`, `calendar`, `app-preview`, `folder-preview`, `quicklook`, `quicklook-pdf`, `quicklook-video`, `settings`, `settings-appearance`, `quickkeys`, `composer`, `apps`, `files`, `actions`, `clipboard`, `clear`, `opaque`, `reduced`, `high-contrast`, `dismissed`.

**Design Lab:** top-right pill (or `?lab=1`) opens Auto/Light/Dark tone (with live backdrop luma readout), wallpaper, material, the four HyperGlass LookParams sliders, visual accessibility switches, scene jump list, query presets, and reset. Lab state is local to the prototype; `lab=0` hides it for clean renders.

### Verification performed

- **Scene smoke:** all 30 scenes loaded in Playwright Chromium (headless, software WebGL via `--enable-unsafe-swiftshader`): 0 page errors, 0 console warnings/errors, 0 WebGL surface initialization failures (`gfail: 0`, 8 surfaces), expected panel sizes (home 680×473, preview 1040×698, calc 680×330, empty 680×379, apps 780×698, files 820×698, actions 700×652, clipboard 1040×652, Quick Look 820×642, settings 1032×708, Quick Keys 524).
- **Interaction script:** Playwright coverage of boot auto tone (dark over Tidal, 8 WebGL surfaces, lens mode), typing queries, selection/navigation, clear lens following selection and clearing/restoring around Quick Look, preview open/close, Quick Look open/step/close, Alt+P Quick Look, calculator result + Enter copy + preview, empty state, dictionary, group Show More, chip filter, quick key `se` → composer → Enter send, Ctrl+1–4 modes, actions Enter, clipboard copy/delete, files Quick Look, Settings switches/material/tone freeze/clear+tinted LookParams/category/clipboard clear+undo, Quick Keys capture/reset/done, Design Lab LookParams slider, material reset, Auto tone over Tidal ↔ Alpine, forced dark theme, wallpaper switch, dismissed → Alt+Space summon → Esc dismiss. **70 assertions pass, 0 failures, 0 page errors** on the final build (see `interact-hyper.log` in the working tools folder; `reports/SPOT-3.md` in Captain artifacts records the delivery summary).
- **Contrast:** 28 views × 658 text runs measured from 1× renders; 0 below 4.5:1; global minimum median 5.29:1 (see §5.2). Data saved as `contrast-final.log` / `contrast/results.json` in the working tools folder.
- **Rendered QA:** visual captures were taken at 2880 × 1800 (2×) from the prototype and are kept outside the repository (see `design/renders/README.md`). The set covers auto dark/light over Tidal/Solar/Alpine, results + preview with the clear lens, Actions, Clipboard, Files, Quick Look PDF/image, Settings Appearance in both tones, Quick Keys, reduced transparency, high contrast, Opaque, Clear, and the Design Lab showing HyperGlass LookParams and the luma readout.
- **Not verified here:** real WebView2/Tauri build, live Windows desktop capture via `rf-glass`, DirectComposition composition, multi-monitor/DPI, screen reader, hardware GPU frame pacing, and native contrast over real wallpapers. Those are explicit engineering follow-ups in §12.

### Known limitations and design decisions to reconcile

1. **Simulated backdrop + WebGL1 approximation.** Prototype glass samples original procedural wallpapers through three pre-blurred textures, not live desktop capture or the rf-glass mip chain; the native app must reuse/fork `rf-glass` (HyperGlass) with WGC/DXGI + DirectComposition and re-run contrast/aesthetic QA on live desktops before locking material values. The material wash is an app-level legibility layer on top of HyperGlass, not an upstream rf-glass parameter.
2. **Quick Look scope.** Only quick-lookable file/image/video/document items open in Quick Look; app results intentionally use the preview pane instead. If parity work expects app Quick Look, add an app info card and include apps in `canQuickLookItem`.
3. **Preview trigger.** The reference macOS search preview-pane trigger is not fully documented in public coverage; this design defines explicit selection + `→` / `Tab` / Preview button and documents it here for parity reconciliation.
4. **Keyboard mapping.** Prototype uses Windows mapping from the crew decision; native global hotkey hook and shortcut recorder still need implementation and testing against Windows 11 system shortcuts.
5. **Clipboard retention.** 30 min / 8 hours / 7 days are offered, default 8 hours, matching public coverage of a time-limited clipboard history; exact macOS behavior should be checked by the parity owner.
6. **Prototype art.** App tiles, file art, document pages, and wallpapers are original placeholders illustrating layout; native build replaces file/folder/app result art with real Windows shell icons (type associations for documents, per-path icons for folders/executables/shortcuts, shortcut IconLocation/exe/AUMID resolution for applications, optical size normalization) — thumbnails remain out of scope — while keeping the layout; the drawn badges/tiles stay as fallback.
7. **Reference stage.** All measurements are for 1440 × 900 @1× (2× renders). 4K, 125–200% scaling, and portrait displays are native implementation QA items.
8. **Motion on hardware.** Durations/easings and the selection-lens four-edge spring are implemented in JS/CSS and verified in Chromium; native `RectSpring`/DirectComposition frame pacing is untested here. `reduceMotion` snaps the lens and removes glide/stagger.

---

## 14. File map

| Path | Contents |
| --- | --- |
| `design/design-tokens.json` | Authoritative tokens: palettes, typography, geometry, HyperGlass material (provenance, LookParams, regular look, lens, optics, shadow, spring, tone, materials/washes, accessibility overrides, prototype approximation, fallback), motion, elevation, keyboard, measured contrast notes. |
| `design/tokens.css` | Generated CSS variables (do not edit by hand; regenerate from JSON with `proto/gen_tokens.py`). |
| `design/shell-token-bridge.css` | Maps the SPOT-2 shell's `--spot-*` component variables onto the HyperGlass tokens, with integration notes for radius, height cap, soft shadow, tone, rf-glass reuse and summon timing. |
| `design/spec.md` | This specification. |
| `design/prototype/index.html` | Self-contained interactive prototype (~474 KB: all scenes, HyperGlass WebGL1 shader, LookParams sliders, datasets, Design Lab). |
| `design/icons/` | Original standalone SVGs: `sift-app.svg`, `sift-tray.svg`, 4 mode icons, 36+ glyphs, and `icons.json` manifest. |
| `design/renders/` | Note on generating visual captures from the prototype (generated images are kept outside the repository). |
| `design/README.md` | Delivery overview, file map and how to open/regenerate. |

---

## 15. Attribution and license notice

The HyperGlass optical model, parameter names/presets and native capture approach are taken from **rf-glass** in [gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles), commit `7adc402`:

> **rf-glass (HyperGlass)** · MIT License · Copyright © Özer Güzel / gelenmedya
> Optical model after **tomacco/amazing-glass**, MIT License · Copyright © 2026 Ivan Tomac; shader written from its numbers/formulas.

RF-glass's MIT license permits reuse, modification and redistribution provided the copyright notice and permission notice are included in all copies or substantial portions of the software. The intended native integration is a reuse/fork of `crates/rf-glass` and must keep this notice in the forked crate and repository. The browser prototype in `design/prototype/index.html` (source `proto/glass.js`) is an original WebGL1 approximation of that model and carries the same attribution in its header. All Sift chrome, iconography, layout, copy, procedural wallpapers, preview art and data are original work for this project; no Apple artwork, fonts, wallpapers or SF Symbols are included.

*End of specification.*
