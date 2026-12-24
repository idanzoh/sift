# Third-party notices

## rf-glass (HyperGlass)

- **Vendored at:** `crates/rf-glass/` (source, HLSL shader, build script, LICENSE).
- **Upstream:** [gelenmedya/rustyfiles](https://github.com/gelenmedya/rustyfiles), crate `crates/rf-glass`,
  commit `7adc402`.
- **License:** MIT — Copyright (c) 2026 Özer Güzel (gelenmedya). The full license text is in
  [`crates/rf-glass/LICENSE`](crates/rf-glass/LICENSE).
- **What it does here:** captures the screen behind the Sift overlay (Windows.Graphics.Capture
  session with window exclusion where allowed, else DXGI Desktop Duplication +
  `WDA_EXCLUDEFROMCAPTURE`), and draws the refracted, mip-blurred HyperGlass backdrop into a
  DirectComposition swap chain behind the transparent WebView2 content. Used as the primary overlay
  glass surface (`src-tauri/src/overlay.rs`).
- **Changes from upstream:** the crate is vendored unmodified in its rendering/engine code; only
  `Cargo.toml` was rewritten to be a standalone workspace member (concrete `log` /
  `crossbeam-channel` / `windows` 0.62.2 / `windows-core` 0.62 / `windows-collections` 0.3
  dependencies instead of workspace inheritance, with the minimal `windows` feature set needed by
  `rf-glass`).
- **Upstream credits:** the optical model and presets are after `tomacco/amazing-glass` (MIT); the
  shader was written by rustyfiles from numbers and formulas, not copied code.

## Inter (UI typeface)

- **Bundled at:** `public/fonts/` — `inter-latin.woff2`, `inter-latin-ext.woff2`,
  `inter-cyrillic.woff2`, `inter-cyrillic-ext.woff2`, `inter-greek.woff2`, `inter-greek-ext.woff2`,
  `inter-vietnamese.woff2`, plus the full license text in `public/fonts/OFL.txt`.
- **Upstream:** [Inter](https://rsms.me/inter/) by Rasmus Andersson / The Inter Project Authors,
  served by [Google Fonts](https://fonts.google.com/specimen/Inter) (CSS API v2,
  `family=Inter:opsz,wght@14..32,100..900`, static-fetched 2026-12-22). The `.woff2` files are the
  unmodified Google Fonts web subsets (variable `opsz` 14–32 / `wght` 100–900).
- **License:** SIL Open Font License, Version 1.1 — Copyright 2020 The Inter Project Authors
  (https://github.com/rsms/inter). Full text in [`public/fonts/OFL.txt`](public/fonts/OFL.txt).
- **What it does here:** the UI typeface for the Sift overlay and Settings windows, declared via
  `@font-face` in `src/styles/fonts.css` and referenced first in the `--font-text` / `--font-display`
  tokens. Bundled locally; the app makes no runtime network request for fonts (CSP `font-src 'self'`).

## Other dependencies

Rust crates and npm packages are listed in `Cargo.lock` and `package-lock.json`; their licenses
apply as published. Tauri 2, tao, wry, WebView2 bindings, React, TypeScript and Vite are used
under their respective MIT / Apache-2.0 licenses.
