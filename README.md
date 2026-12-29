# Sift for Windows

A fast Windows search launcher with a refractive glass interface, built in Rust with a Tauri 2 shell and a React + TypeScript + Vite frontend.

> **Status: working desktop app.** The Windows shell runs on device: global hotkey with conflict
> fallback, floating **HyperGlass** overlay (true refracted, mip-blurred live desktop via vendored
> `rf-glass` — MIT, from rustyfiles — with an automatic acrylic fallback), SQLite FTS5 file/app
> search with background indexing, built-in providers (apps, settings, system actions,
> calculator/units/currency/timezone, dictionary, web search engines), a provider **plugin**
> framework with the Stocks plugin, and a HyperGlass **Settings** window (Sift, Appearance &
> material, Actions, Clipboard history, Quick Keys, Search engines, Plugins, Privacy & indexing,
> About) backed by a typed versioned config store. The engineering source of truth for features and
> crate/module ownership is the [feature-parity audit](docs/feature-parity.md).

## What works today

- **Global hotkey** — configurable (default `Alt+Space`, e.g. `Ctrl+Alt+Shift+K`). If the binding is
  already owned by another app (Win32 error 1409), Sift falls back through
  `Ctrl+Space` → `Ctrl+Alt+Space` → `Alt+Shift+Space` → `Ctrl+Shift+Space` (parity K-01 / F-KEY-02),
  reports the active binding in Settings, and logs every attempt.
- **Floating overlay** — frameless, always-on-top, hidden from the taskbar and Alt-Tab, with three
  **Settings → Sift → Open Sift at** modes stored in `config.json`
  (`appearance.openAt`, config v5):
  - **Center of active display** (default) — centered horizontally on the active display (monitor
    of the window that was foreground before the hotkey, else the monitor under the pointer; parity
    F-WIN-05), upper-third anchored, per-monitor DPI scaling.
  - **Near pointer** — opens on the monitor under the Windows cursor, horizontally centered on the
    pointer 16 logical px below it (flips above near the bottom edge, clamped inside the work area
    with a 14 px side margin and kept above the taskbar).
  - **Last position** — reopens at the panel's last top-left position (remembered on every dismiss
    in `%APPDATA%\Sift\last-position.json`, physical px + scale/topology; clamped into the
    work area, falling back to active display if that monitor is gone).

  Grows from a 66 px compact bar to results/footer as you type inside a fixed envelope so the
  panel's anchor stays put while it grows. Dismisses on `Esc`, hotkey toggle, or clicking outside;
  `Esc`/toggle restore focus to the previously active window, clicking outside does not steal focus
  back. `Ctrl+,` opens Settings (parity K-21).
- **HyperGlass overlay surface** — the primary glass is live **HyperGlass** from the vendored
  `rf-glass` crate (MIT, gelenmedya/rustyfiles `7adc402`; see
  [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)): a Windows.Graphics.Capture session (or DXGI
  Desktop Duplication fallback) captures the desktop behind the panel, one HLSL shader renders
  cropped, mip-blurred, refracted glass with rim light/tint into a DirectComposition swap chain
  behind the transparent WebView2 content. The overlay window is created with
  `transparent: true` + `noRedirectionBitmap: true`, rendered with antialiased rounded corners and
  no hard window-region clip. Measured on device: first glass frame 50 ms after a warm summon
  (≈302 ms on the very first summon after launch); overlay stays visible to screenshots/recordings
  via the Windows.Graphics.Capture exclusion list.
- **Automatic glass fallback** — if HyperGlass fails to attach or reports `GlassState::Failed`,
  the overlay switches to the acrylic path (`SetWindowRgn` rounded region +
  `SetWindowCompositionAttribute` acrylic blur + CSS glass tokens) and logs/surfaces a warning.
  `SIFT_LEGACY_GLASS=1` forces the acrylic path for A/B debugging.
- **Tray** — Open Sift, Settings…, Quit; left click toggles the overlay. Single-instance: a
  second launch summons the existing overlay and exits.
- **Settings window** — change/apply the global hotkey (validated live), Start with Windows toggle
  (writes/removes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Sift` =
  `"<exe>" --autostart`), runtime status (active hotkey, attempts, providers, backdrop snapshot
  stats, paths, warnings) and placeholders for upcoming milestones.
- **Config store** — typed, versioned JSON at `%APPDATA%\Sift\config.json`, atomic writes,
  forward migration, corrupt-file backup + recovery.
- **Glass plumbing** — `sift-platform::screen::capture_rect` snapshots the physical panel rect
  on summon (BitBlt, overlay excluded from capture) for the upcoming refraction shader; summon and
  capture timings are logged.
- **Search providers & indexing** — background indexer over the user profile (SQLite FTS5,
  ReadDirectoryChangesW watcher, content extraction for PDF/OOXML/plain text/media metadata),
  ranked Universal Search with Top Hit, sections and filter chips; providers for applications,
  Windows settings, system commands, calculator/units, currency (ECB rates + cache), time zones,
  dictionary (WordNet pack), files and web search. Results open files/apps/settings/URLs with
  action routing (`open`, reveal, copy, system commands).
- **Search engine providers** — data-driven engine catalog replacing the old hardcoded 4-engine
  enum: built-ins Google (`g`), Bing (`bing`), DuckDuckGo (`ddg`), Brave (`brave`), Startpage,
  Ecosia, Yahoo, Yandex, Wikipedia (`w`), YouTube (`yt`), GitHub (`gh`) and Stack Overflow (`so`),
  each with keyword/bang aliases (`g rust async`, `!g rust async`, `yt lofi`, `gh repo`), URL
  templates, optional live suggestions, brand-tinted monogram tiles and a search preview card
  (Open in browser / Copy search link / quick engine switch). Plain queries keep the default-engine
  row + suggestions + Wikipedia cards; keyword-only input shows a hint row. **Settings → Search
  engines** picks the default engine, enables/disables and reorders engines, toggles suggestions
  and Wikipedia cards, adds/edits/validates custom URL-template engines and resets to defaults —
  persisted in config v5 (introduced in v4, migrated best-effort from legacy `web.json`;
  `SIFT_SEARCH_ENGINE` and `SIFT_WEB_SUGGESTIONS` still override). No search result
  pages are scraped. See [docs/search-engines.md](docs/search-engines.md).
- **Provider plugins** — out-of-process plugins under `%APPDATA%\Sift\plugins\<id>\`
  speaking NDJSON JSON-RPC 2.0 over stdio (`crates/sift-plugins`, Rust SDK
  `crates/sift-plugin-sdk`, `examples/plugins/hello`, Stocks plugin in `plugins/stocks`).
  A manifest can also declare an optional `searchEngine` block to contribute a keyword-scoped
  engine provider; see [docs/plugin-development.md](docs/plugin-development.md).
- **Stocks plugin (quotes + watchlist + portfolio)** — install with
  `powershell -ExecutionPolicy Bypass -File scripts\install-stocks-plugin.ps1`. `$NVDA` shows a
  live quote card and row (via the provider-plugin framework); `$watchlist` (`$wl`, `$watch`)
  lists saved tickers with a star and Add/Remove/Move actions; `$portfolio` (`$positions`,
  `$pos`) lists holdings with market value, total P/L and day P/L grouped per currency, and
  `$pos NVDA 10 @ 120.50` saves or edits a position from the keyboard. Add/Edit/Remove
  Position buttons in the card open an inline glass editor (Enter saves, Esc cancels). State is
  stored by the plugin under `%APPDATA%\Sift\plugin-data\stocks\`; see
  [plugins/stocks/README.md](plugins/stocks/README.md) for queries, schemas, actions and P/L rules.
- **Settings window** — HyperGlass frameless Settings with sidebar search and tabs for Sift,
  Appearance & material, Actions, Clipboard history, Quick Keys, Search engines, Plugins, Privacy &
  indexing and About, backed by typed config and live runtime status.
- **Live-state result icons** — a result's icon tile can reflect live state through the optional
  `ResultItem.iconState` annotation (`tone`: positive / negative / neutral / warning / stale, plus
  optional direction and label). Stock rows (`$NVDA`, …) show green/red/flat/stale variants with a
  direction arrow or clock badge; a muted Windows audio output marks the Sound / Volume Mixer
  settings tiles with a warning state; any plugin can attach `iconState` to a result (see
  [docs/plugin-development.md](docs/plugin-development.md)). State is never color-only — every
  state carries a glyph badge and accessible label.
- **Real Windows shell icons (files, folders and applications)** — file, image, folder and
  application results (rows, lists, the preview tile and Quick Look) use the actual Windows shell
  icon instead of a drawn badge or monogram tile. `sift-platform::icons` extracts extension icons
  through `SHGetFileInfoW(SHGFI_USEFILEATTRIBUTES)` + the jumbo system image list, per-path icons
  through `IShellItemImageFactory::GetImage`, and application icons from `.lnk` shortcuts
  (`IconLocation` path + index, then target, then AUMID, then the shell-rendered shortcut),
  `.exe`/icon containers (`SHDefExtractIconW` / `PrivateExtractIconsW`, icon-index aware), and
  packaged apps (`shell:AppsFolder\…` shell items incl. known-folder entries). Icons recover
  straight alpha via black/white GDI renders, trim transparent padding and center/scale content to
  fill the tile, encode PNG data URLs, and cache extension, per-path and application lookups in
  bounded process-lifetime caches. The overlay batches requests in async `get_file_icons` and
  `get_app_icons` IPC calls per size bucket (64/128/256 px), keeps the drawn fallback until the
  icon arrives (no layout shift), and falls back to it in web/harness previews or when extraction
  fails (e.g. `ms-settings:` items). Shortcut (`.lnk`) file results display the Explorer-style
  friendly title, `Shortcut · Application` type label and location with the `.lnk` suffix hidden,
  while opening, Show in File Explorer and Copy Path keep the real `.lnk` path.

## Repository layout

| Path | Owner | Purpose |
| --- | --- | --- |
| `crates/sift-core` | Core/indexer thread | Domain model, query parsing, search engine, provider/indexer traits, config store, hotkey bindings |
| `crates/sift-providers` | Providers thread | Result providers, actions, previews (apps, settings, calculator/units/currency, dictionary, web, contacts/mail/calendar/notes, clipboard history, Quick Keys, connectors) |
| `crates/sift-plugins` | Plugin host | Plugin discovery, `plugin.json` manifests, NDJSON JSON-RPC child processes, timeouts/restart, action/preview routing, plugin search engines |
| `crates/sift-plugin-sdk` | Plugin SDK | Rust trait + `serve()` loop for building plugins, typed result/action/preview re-exports |
| `crates/sift-platform` | Foundation/platform | Win32 interop: global hotkey, tool-window style, DWM/acrylic backdrop, rounded region, foreground restore, startup registry, screen capture, shell icons (`icons.rs`, `shell.rs`) |
| `crates/rf-glass` | Vendored upstream (MIT, gelenmedya/rustyfiles `7adc402`) | HyperGlass engine: screen capture (WGC/DXGI), HLSL glass shader, DirectComposition glass layer, lenses/shape/shadow/look; unmodified engine code, standalone `Cargo.toml` |
| `src-tauri` | Foundation/app shell | Tauri 2 app: overlay lifecycle, HyperGlass/acrylic glass modes, tray, single instance, IPC commands, logging |
| `src` | Frontend | React + TypeScript + Vite: overlay + settings entry points, components, IPC types |
| `design` | Design thread | Glass design system, tokens, prototypes |
| `docs` | Shared | [Architecture](docs/architecture.md), [ADR 0001 — Stack & glass material](docs/adr/0001-stack.md), [feature-parity audit](docs/feature-parity.md) (source of truth for feature IDs and module ownership) |
| `THIRD_PARTY_NOTICES.md` | Shared | Attribution for vendored `rf-glass` (MIT) |

## Prerequisites

- Windows 11 (x64). Verified on Windows 11 build 26300.
- Rust stable (MSVC toolchain), ≥ 1.92 — verified with rustc/cargo 1.100.1.
- Visual Studio 2022 / Build Tools with the Desktop development with C++ workload (MSVC + Windows SDK).
- Node.js ≥ 20.19 and npm — verified with Node 24.14.1 / npm 11.11 (no pnpm needed).
- WebView2 Runtime (preinstalled on Windows 11; verified with WebView2 159).

## Run and build

```powershell
npm install                # frontend dependencies (also installs the Tauri CLI)
npm run tauri dev          # dev: Vite dev server + debug Rust app
npm run tauri build        # production bundle (NSIS installer) under target/release/bundle
npm run tauri build -- --debug --no-bundle   # fast debug build with embedded assets → target/debug/sift-app.exe
```

Checks:

```powershell
npm run build              # tsc --noEmit + vite build (multi-entry: overlay + settings)
cargo check --workspace --all-targets
cargo test --workspace     # 459 unit/integration tests (194 vendored rf-glass + 265 app crates)
```

The first Rust build compiles the workspace dependencies (Tauri, wry, tao, windows-sys, rf-glass)
and compiles the glass shaders (`crates/rf-glass/build.rs` → `d3dcompiler_47.dll`) into the binary;
later builds are incremental. `target/debug/sift-app.exe` from `npm run tauri build -- --debug
--no-bundle` has the frontend embedded and can be started directly.

### Using the app

1. Start it (`npm run tauri dev`, or run `target\debug\sift-app.exe`). It starts hidden in the
   tray and registers the hotkey.
2. Press the hotkey. On this device `Alt+Space` was already registered by another application, so
   Sift automatically used `Ctrl+Space` and shows a warning in Settings → Runtime status.
3. Type `settings` and press `Enter`, or press `Ctrl+,`, to open the Settings window; change the
   hotkey there if desired (e.g. `Ctrl+Alt+K`).
4. `Esc`, the hotkey again, or clicking outside the panel closes the overlay.

### Environment variables (dev / tooling)

| Variable | Effect |
| --- | --- |
| `SIFT_DATA_DIR` | Overrides `%APPDATA%\Sift` for config/logs (isolated runs/tests). |
| `SIFT_LEGACY_GLASS=1` | Forces the acrylic/DWM fallback glass instead of HyperGlass (A/B debugging, or if `rf-glass` misbehaves on a machine). |
| `SIFT_NO_CAPTURE_EXCLUSION=1` | Legacy glass only: skips `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so desktop screenshots include the overlay. HyperGlass uses a Windows.Graphics.Capture exclusion list in Session mode (overlay stays capturable) and `WDA_EXCLUDEFROMCAPTURE` only in its DXGI Affinity fallback. |
| `SIFT_PLAIN_WINDOW=1` | Skips native overlay styling (glass material, Alt-Tab style, region) for A/B diagnostics. |
| `SIFT_SEARCH_ENGINE` | Overrides the default search engine at runtime (`google`/`g`, `bing`, `ddg`/`duckduckgo`, `brave`, or a built-in keyword/id). Wins over Settings → Search engines. |
| `SIFT_WEB_SUGGESTIONS=1` | Forces live search suggestions on (or `0` to force off), overriding the Settings toggle. |
| `SIFT_PLUGINS_DIR` | `;`-separated extra plugin discovery roots scanned before `%APPDATA%\Sift\plugins`. |
| `SIFT_OFFLINE=1` | Disables all network workers (web suggestions, Wikipedia, currency, plugins that fetch). |

The equivalent pre-rename environment variable names (same suffixes — for example `..._DATA_DIR`, `..._LEGACY_GLASS`, `..._PLUGINS_DIR`, `..._SEARCH_ENGINE`, `..._STOCKS_DATA_DIR`) are still honored as fallbacks when the `SIFT_*` variable is unset.

## Data locations

```
%APPDATA%\Sift\
  config.json          typed, versioned settings (v5: includes searchEngines + appearance.openAt; atomic writes, corrupt-file backup)
  last-position.json   last overlay top-left (physical px + scale/topology) for "Open at: Last position"
  web.json             legacy pre-v4 web engine file (migrated into config.json on load; safe to delete)
  plugins\<id>\        installed provider plugins (plugin.json + executable)
  plugin-data\<id>\    per-plugin writable data/cache directories
  logs\sift.log   rotating text log (2 MiB)
  index\               SQLite FTS5 search index + usage history
  cache\               web suggestion cache (web-suggest.json), Wikipedia cache (web-wiki.json), icons/thumbnails
  plugins\stocks\      installed first-party Stocks plugin (exe + manifest)
  plugin-data\stocks\  Stocks state: quotes-cache.json, watchlist.json, positions.json
```

**One-time migration from before the rename:** on first launch Sift migrates the previous app's
`%APPDATA%` folder (config.json, index, plugin-data, plugins, cache, logs) into `%APPDATA%\Sift`,
moving each entry with a copy-and-delete fallback and never overwriting entries that already exist
in the new folder. The previous WebView2 profile under `%LOCALAPPDATA%` (including `localStorage`
UI preferences) is moved to the Sift profile, `sift.ui.*` preference keys fall back to and copy
from the earlier `*.ui.*` keys, and the previous `HKCU\...\Run` startup value is renamed to `Sift`
(pointing at the new executable). The migration is skipped when `SIFT_DATA_DIR` (or its pre-rename
alias) selects an explicit data directory.

## Documentation

- [docs/architecture.md](docs/architecture.md) — crate layout, ownership map, IPC protocol, shared
  data model, provider/indexer traits, plugin path, data locations, config schema, logging, error
  handling, performance budgets, testing.
- [docs/search-engines.md](docs/search-engines.md) — search engine providers: built-in catalog and
  keywords/bangs, query/suggestion/preview behaviour, custom engines and validation, Settings,
  config v4 migration (still valid under v5) and plugin-contributed engines.
- [plugins/stocks/README.md](plugins/stocks/README.md) — Stocks plugin: `$TICKER` quotes,
  `$watchlist`/`$wl`, `$portfolio`/`$positions`/`$pos`, `$pos NVDA 10 @ 120.50`, action list,
  JSON storage schema and P/L math.
- [docs/plugin-development.md](docs/plugin-development.md) — build your own provider as a plugin:
  10-minute quick start, `plugin.json` manifest reference (including the optional `searchEngine`
  block), JSON-RPC protocol reference, action and preview routing, permissions/security, performance
  and debugging guidance, and a language-agnostic raw-protocol example.
- [docs/feature-parity.md](docs/feature-parity.md) — exhaustive Sift feature-parity audit
  (498 feature rows with IDs, master keybinding map, technical feasibility, module map and
  milestones); engineering source of truth.
- [docs/adr/0001-stack.md](docs/adr/0001-stack.md) — Tauri 2 vs native Rust UI vs WinUI, and the
  glass strategy on Windows: measured DWM/acrylic/region behavior on build 26300, the
  HyperGlass (`rf-glass`) reuse decision and Tauri/WebView2 layering spike, fallback ladder,
  attribution and dependency notes.
- [design/README.md](design/README.md) — design-thread handoff and token contract (including the
  `.rf-glass` HyperGlass hook).
- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) — vendored `rf-glass` (MIT) attribution.

## CI

`.github/workflows/ci.yml` runs on `windows-latest`: `npm ci` → `npm run build` →
`cargo check --workspace --all-targets` → `cargo test --workspace` →
`npm run tauri build -- --no-bundle --debug`.

## License

MIT — see [LICENSE](LICENSE), Copyright (c) 2026 Sift contributors. Vendored `crates/rf-glass` is
MIT, Copyright (c) 2026 Özer Güzel (gelenmedya) — see
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and `crates/rf-glass/LICENSE`.
