# Design — glass design system

Owned by the design thread. Drop tokens, component specs, icons and interactive
prototypes here.

## How the shell consumes design work today

- **HyperGlass is live.** The primary overlay glass is the vendored `rf-glass` engine (MIT,
  gelenmedya/rustyfiles): it captures the screen behind the panel and draws refracted, mip-blurred
  glass with rim light and tint into a DirectComposition layer behind the transparent WebView2 page
  (see ADR 0001 and `docs/architecture.md` §4). When HyperGlass is active the shell adds the
  `rf-glass` class on `<html>`; `.rf-glass .glass-panel` is transparent (no fill/border/shadow), so
  the placeholder glass tokens do **not** paint there — the real glass is behind the page. When the
  acrylic fallback is active the class is absent and the CSS tokens render the panel over the OS
  acrylic backdrop.
  - Design implication: tokens for text, selection, dividers, controls, radius and spacing still
    apply in both modes; the panel's own background/edge/shadow should be light over HyperGlass.
  - `rf_glass::backdrop_luma(hwnd)` reports the brightness behind the glass (0–1, observed 0.11 over
    a dark desktop and 0.87 over a bright window); the shell can expose it to switch light/dark tint
    (`rf_glass::set_dark`) and foreground tokens (rustyfiles' dock switches above 0.58 / below 0.46)
    — planned with the design milestone. White placeholder text over bright content is known
    low-contrast.
  - `rf-glass` supports a glass `shape` inside a larger transparent window plus a soft `shadow`
    (`GlassOptions::shape` / `shadow`); today the overlay window is exactly panel-sized
    (`shape: None, shadow: None`), so a drop shadow needs a margin window if the design wants one.

- `src/styles/tokens.css` holds **placeholder** tokens. Variable names are the contract the shell
  components use (`--spot-glass-bg`, `--spot-glass-stroke`, `--spot-glass-inner-highlight`,
  `--spot-radius-panel` (28px, mirrored by `PANEL_RADIUS` in `src-tauri/src/overlay.rs`),
  `--spot-radius-row`, `--spot-text-*`, `--spot-selection-bg`, `--spot-accent`,
  `--spot-search-height`, `--spot-row-height`, `--spot-font-ui`, …). Replace the values (and add
  new tokens) without touching component code.
- `src/components/` (`GlassPanel`, `SearchBar`, `ResultList`, `PanelFooter`, `Icons`) are the
  placeholder component shells. Higher-fidelity components can replace their internals as long as
  the overlay's layout contract holds:
  - the outer `.glass-panel` fills the OS window and is rounded to the panel radius; in HyperGlass
    mode the OS/DirectComposition glass supplies the rounded antialiased panel (keep the panel
    transparent via `.rf-glass`), in acrylic fallback mode the Rust shell clips the window to that
    radius and supplies the live acrylic backdrop behind it;
  - a `.panel-content` element inside the panel wraps all content (search row, results, footer) so
    its `ResizeObserver` can report the natural panel height to the shell (`set_overlay_panel_height`)
    — the window grows/shrinks to match, between 66 px and 520 px logical.
- Glass topology available to the design: (a) **HyperGlass** — a DirectComposition glass layer drawn
  by `rf-glass` behind the transparent WebView2 page: refraction band along the outline, thin rim
  light, mip-blurred frosted centre, tint, antialiased rounded corners, optional lenses/shape/shadow;
  or (b) the **acrylic fallback** — frameless OS window sized to the panel, rounded and clipped by
  `SetWindowRgn`, live acrylic blur of the desktop behind (`SetWindowCompositionAttribute`, tint
  `0x01141418`), plus a BitBlt backdrop snapshot in memory. Outer drop shadow is not drawn today —
  HyperGlass's `shadow` + shape margin is the path if the design needs it.

## Handoff expectations

- Design tokens (CSS custom properties) targeting `src/styles/tokens.css`.
- Component specs/prototypes for: overlay compact bar, results list + selection, category icons,
  preview pane + Quick Look, actions bar/footer, calculator/conversion/dictionary result layouts,
  settings window sections, clipboard history, Quick Keys.
- Motion specs (summon materialise ≤ 140 ms, selection/hover, expand/collapse when results appear).
- Contrast/accessibility notes for the `reduceTransparency` and `theme: light` variants.

## Delivered — glass design v0.1.0

Material: **HyperGlass**, adapted from `rf-glass` in [gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles) commit `7adc402` — MIT, © Özer Güzel / gelenmedya; optical model after tomacco/amazing-glass (MIT, © 2026 Ivan Tomac). The intended native glass layer is a reuse/fork of `crates/rf-glass` with Windows.Graphics.Capture / DXGI + D3D11 + DirectComposition; the browser prototype approximates the model in WebGL1 and approximates the mip chain with three pre-blurred textures.

- `design-tokens.json` — authoritative tokens: palettes, typography, geometry, HyperGlass material (provenance, LookParams `frost/tint/refraction/saturation`, regular look, clear lens, optics, `Shadow::SOFT`, four-edge spring, backdrop-luma adaptive tone, Clear/Tinted/Opaque presets + washes, reduced/HC overrides, prototype approximation, CSS fallback), motion, elevation, keyboard, measured contrast notes.
- `tokens.css` — generated CSS variables; regenerate with `proto/gen_tokens.py` (or `python gen_tokens.py` in the design build workspace) after editing the JSON.
- `shell-token-bridge.css` — maps the `--spot-*` contract above onto the HyperGlass tokens, plus the integration deltas below.
- `spec.md` — full visual specification: research basis, HyperGlass provenance/optics/LookParams/lens/spring/tone, layout metrics, components, motion, keyboard, measured contrast (28 views × 658 runs, min median 5.29:1), Windows 11 / Tauri + WebView2 handoff, attribution.
- `prototype/index.html` — self-contained interactive prototype (~474 KB): 30 scenes, 3 wallpapers, Auto/Light/Dark adaptive tone, 3 materials (Clear/Tinted/Opaque), the four LookParams sliders, clear-lens selection on four-edge springs, reduced-transparency/high-contrast/reduced-motion, Settings, Quick Look, Quick Keys, clipboard, calculator, dictionary, composer, Design Lab. Deep links: `?scene=home&wallpaper=alpine&material=clear&tone=auto&lab=0`; `theme=` without `tone=` forces a theme.
- `icons/` — 42 original standalone SVGs (`sift-app.svg`, `sift-tray.svg`, 4 mode icons, 36 glyphs) + `icons.json`.
- `renders/` — note on external design captures; generated images are kept outside the repository (see `renders/README.md`).

### Integration deltas for the shell

1. Panel radius is **32 px** (currently `PANEL_RADIUS = 28` in `src-tauri/src/overlay.rs` and `--spot-radius-panel: 28px`); update both or override the bridge variable until bumped.
2. Overlay height cap becomes **698 px** for results + preview (currently 66–520 px logical); Quick Look is a separate 820 × 642 surface and Settings is 1032 × 708.
3. Glass layer: **reuse or fork `crates/rf-glass` (HyperGlass, MIT)** with Windows.Graphics.Capture / DXGI capture and DirectComposition behind the WebView2 window; keep the LookParams names/presets and apply the design surface wash (and 0.75× lens wash) as an app-level overlay or optional fork uniform. Preserve © Özer Güzel / gelenmedya + tomacco/amazing-glass notices.
4. Outer shadow: HyperGlass `Shadow::SOFT` is `0 4px 22px rgba(0,0,0,.26)` with 26 px reach — reserve ~28 px transparent margin or let DWM draw it.
5. First usable frame + focus **≤ 140 ms**; the prototype spring is visual settle only.
6. Set `data-theme` (effective light/dark), `data-material`, `data-tone="auto|theme"` and high-contrast attributes from Rust; with Auto tone on, derive the effective theme from rf-glass backdrop luma using the 0.58 / 0.46 thresholds + hysteresis + 300 ms ease. `tokens.css` follows `prefers-color-scheme` until attributes are set.
7. Production defaults per parity ruling: Clipboard History and Messages connectors start **OFF** until opt-in; prototype simulations are for review only.
