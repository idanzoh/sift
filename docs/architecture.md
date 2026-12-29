# Architecture — Sift for Windows

Status: foundation scaffold (SPOT-2), 2026-12-22; updated for the HyperGlass (`rf-glass`) glass
reuse and aligned with the merged feature-parity audit
([docs/feature-parity.md](feature-parity.md), the engineering source of truth
for feature IDs, keybindings and §5.1 module ownership). Stack and glass decisions live in
[ADR 0001](adr/0001-stack.md); attribution in [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md).

## 1. Goals and principles

1. **1:1 reference-launcher parity** behind one instantly summoned floating panel on Windows 11.
2. **Rust owns the engine**: indexing, ranking, providers, actions, Windows interop and persistence
   are Rust crates with no UI dependencies.
3. **One typed boundary**: the React/TypeScript frontend talks to Rust through a small, explicitly
   typed command/event surface; shared types are mirrored in `crates/sift-core/src/model.rs`
   and `src/lib/types.ts` (updated together in the same commit).
4. **Fast by construction**: a resident tray process with a pre-warmed hidden webview, a dedicated
   `RegisterHotKey` thread, and no window creation or navigation on the summon path.
5. **Extensible by traits**: every launcher capability plugs in as a `ResultProvider`,
   `ActionExecutor`, `PreviewProvider` or `Indexer`; adding one never touches the shell.
6. **Degrade gracefully**: hotkey conflicts fall back and are reported; missing GPU/DWM features or
   corrupted config never block startup.

## 2. Repository layout and ownership map

```
sift/
├─ Cargo.toml                    Cargo workspace (crates/* + src-tauri)
├─ package.json / vite.config.ts React + TypeScript + Vite frontend
├─ index.html                    overlay entry (window label "overlay")
├─ settings.html                 settings entry (window label "settings")
├─ crates/
│  ├─ sift-core/            OWNER: core/indexer thread
│  │  └─ src/{model,query,engine,provider,config,search_engines,hotkey,paths,error}.rs
│  ├─ sift-providers/       OWNER: providers thread
│  │  └─ src/{lib,placeholder}.rs
│  ├─ sift-plugins/         OWNER: provider plugin framework thread
│  │  └─ src/{manifest,protocol,client,runtime,manager,provider,error}.rs  (plugin host)
│  ├─ sift-plugin-sdk/      OWNER: provider plugin framework thread
│  │  └─ src/{lib,manifest}.rs   (SDK for third-party plugins)
│  └─ sift-platform/        OWNER: foundation/platform (Win32 interop + glass)
│     └─ src/{hotkey,windowing,screen,startup,shell,icons}.rs
│  └─ rf-glass/                  VENDORED HyperGlass engine (MIT, rustyfiles 7adc402; attribution kept)
│     ├─ Cargo.toml (standalone), build.rs (HLSL → DXBC), LICENSE
│     └─ src/{lib,engine,gpu,glass.hlsl,capture,wgc,cover,rest,luma,lens,spring,geom,crossproc,reveal,…}.rs
├─ src-tauri/                    OWNER: foundation/app shell (Tauri 2 app)
│  ├─ tauri.conf.json, capabilities/default.json, icons/
│  └─ src/{lib,main,overlay,commands,tray,state,logging}.rs
├─ src/                          OWNER: frontend/design implementation
│  ├─ lib/{types,ipc}.ts         TS mirror of the IPC contract
│  ├─ lib/{icons.tsx,fileIcons.ts} item icon renderer + batched Windows shell-icon resolver
│  ├─ styles/{tokens,base,file-icons}.css  design tokens + shell-icon presentation
│  ├─ components/                GlassPanel, SearchBar, ResultList, PanelFooter, Icons
│  ├─ overlay/                   overlay window entry + CSS
│  └─ settings/                  settings window entry + CSS
├─ examples/plugins/hello/       OWNER: provider plugin framework thread (standalone plugin template)
├─ design/                       OWNER: design thread (tokens, prototypes, specs)
├─ docs/                         architecture, ADRs, feature-parity audit (shared; ADRs per decision)
├─ THIRD_PARTY_NOTICES.md        vendored rf-glass (MIT) attribution
└─ .github/workflows/ci.yml      windows-latest CI
```

| Path | Owner thread | Notes |
| --- | --- | --- |
| `crates/sift-core` | Core/indexer | Indexer, search engine, query parsing, ranking, config store, domain model, traits. No Win32, no UI. |
| `crates/sift-providers` | Providers | All result providers, actions, previews, clipboard history, Quick Keys, connectors. One module per provider. |
| `crates/sift-plugins` | Provider plugin framework | Out-of-process provider plugin host: manifest validation/discovery, NDJSON JSON-RPC transport, process lifecycle, timeouts, crash restart, engine registration (`plugin:<id>`). |
| `crates/sift-plugin-sdk` | Provider plugin framework | Rust SDK for building third-party plugins: `Plugin` trait, `serve()` loop, item/action helpers, re-exports of the shared result model. |
| `examples/plugins/hello` | Provider plugin framework | Standalone minimal plugin (template) built with the SDK. |
| `crates/sift-platform` | Foundation/platform | All `unsafe` Win32 code: hotkeys, window styles/regions, DWM/acrylic fallback, foreground restore, startup registry, BitBlt capture. Target module map in parity §5.1 (`window.rs`, `tray.rs`, `clipboard.rs`, `shell.rs`, `ocr.rs`, `pdf.rs`, `uia.rs`, …) — see §4.1 below for current file → planned module mapping. |
| `crates/rf-glass` | Vendored upstream (do not edit engine code without an upstream-sync note) | HyperGlass: WGC/DXGI screen capture, HLSL glass shader, DirectComposition layer, lenses/shape/shadow/look, visibility throttling. MIT (gelenmedya/rustyfiles `7adc402`); see `THIRD_PARTY_NOTICES.md`. |
| `src-tauri` | Foundation/app shell | Tauri app, IPC commands, tray, single instance, overlay lifecycle, HyperGlass → acrylic glass fallback, hotkey policy/fallback, logging. Planned module split per parity §5.1 (`commands/{search,browse,…}.rs`, `windows.rs`, `events.rs`, …). |
| `src` | Frontend/design implementation | React + TS + Vite. Design thread supplies tokens/components; implementation threads wire provider UI. |
| `design` | Design | Glass design system, tokens, prototypes. |
| `docs` | Shared | `architecture.md`, `adr/*`, future specs. |

## 3. Process and threading model

Single process, single instance (enforced by `tauri-plugin-single-instance`; a second launch
toggles the existing overlay).

| Thread | Responsibility |
| --- | --- |
| Tauri main thread (event loop) | Window creation/show/hide/focus, tray/menu events, `on_window_event` handlers, synchronous Tauri commands. |
| Hotkey thread (`sift-hotkey`) | Owns `RegisterHotKey` + `GetMessageW` pump; calls `overlay::toggle`. Never blocks. |
| `rf-glass` engine thread | One thread for the process, started by the first `rf_glass::attach_with`; owns the D3D11 device, DirectComposition device, per-window swap chain and the screen-capture session (Windows.Graphics.Capture or DXGI Desktop Duplication); idles on its channel while the overlay is hidden; all glass API calls from any other thread are cheap channel posts. |
| Tauri IPC / async runtime | Invokes async commands (`#[tauri::command] pub fn` run on the main thread unless `async fn`; current commands are short and non-blocking). |
| Delayed re-assert workers | Two short-lived threads after summon (40 ms / 200 ms) that re-apply the native tool-window style, plus acrylic fallback state / rounded region when active, after tao processes `show()`. |
| Debug glass probe | Debug builds only: after `show()`, polls `rf_glass::present_seq` (up to 3 s, 50 ms steps) and logs time to first glass frame with state/capture mode/luma. |
| WebView2 threads | Chromium multi-process rendering: overlay window (`index.html`) and settings window (`settings.html`). |
| Future: indexer threads, provider workers | Owned by `sift-core` / `sift-providers`; results streamed to the UI later. |

## 4. Overlay lifecycle

1. **Launch** (`lib.rs::run`): create data dir, init logger, load config (create/migrate/recover),
   register providers in `SearchEngine`, build app.
2. **Setup**: create tray icon; `overlay::prepare` records the overlay HWND and sets up the glass
   material — by default attaches **HyperGlass** (`rf_glass::attach_with` with `dark: true`,
   radius 28 CSS px × scale, `cut_corners: true`, `shape: None`, `shadow: None`,
   `set_rim_cap(28.0)`), adds the `rf-glass` class to `<html>` so `.glass-panel` is transparent over
   the real glass; if attach fails it detaches and falls back to acrylic (`apply_legacy_glass`).
   `register_hotkey_from_config` registers the configured binding or the first free fallback
   (`Ctrl+Space`, `Ctrl+Alt+Space`, `Alt+Shift+Space`, `Ctrl+Shift+Space`) and records
   attempts/warnings. The window stays hidden until summoned.
3. **Summon** (`overlay::summon`, from hotkey thread, tray, or second instance):
   - record the previous foreground HWND (ignoring our own process windows);
   - if HyperGlass reported `GlassState::Failed`, switch to the acrylic fallback first;
   - resolve target monitor + placement mode from `appearance.openAt` (config v5):
     - `activeDisplay` (default): monitor of the previously foreground window's center (parity
       F-WIN-05: "open on the active display"), falling back to the monitor under the pointer,
       then the window's current / primary monitor; panel centered horizontally in the work area,
       top at 14% of leftover height (96 logical-px floor, clamped above the taskbar);
     - `nearPointer`: monitor under the Windows cursor (`GetCursorPos` physical px, negative
       origins and mixed DPI included); panel horizontally centered on the pointer's x (clamped
       with a 14 logical-px margin), 16 logical px below the pointer, flipped above when it would
       overflow the bottom and clamped into the work area (never under the taskbar);
     - `lastPosition`: read `%APPDATA%\Sift\last-position.json` (top-left physical px +
       captured scale/topology); if the point lies in an attached monitor's work area, reopen
       there (clamped into that work area), else fall back to `activeDisplay`.
     Anchored modes (`nearPointer`, `lastPosition`) store a fixed panel top-left anchor in the
     session's placement state: the panel's top-left stays put as it grows/shrinks (clamped to the
     work area) while the window envelope still fits every panel size.
   - scale = monitor DPI scale factor; the window is moved/sized to the placement envelope while
     hidden before `show()` so the first visible frame is at its final position; refresh the
     HyperGlass corner radius for the monitor scale (`rf_glass::set_options`);
   - `show()` + `set_focus()`; in HyperGlass mode call `rf_glass::shown(hwnd)` to request a fresh
     glass frame; re-assert the tool-window style (and acrylic/DWM/region when in fallback)
     immediately, again after 40 ms/200 ms, and on `WindowEvent::Focused(true)`;
   - acrylic fallback only: snapshot the backdrop behind the panel (`screen::capture_rect`,
     BitBlt/CAPTUREBLT, overlay excluded via `WDA_EXCLUDEFROMCAPTURE` unless
     `SIFT_NO_CAPTURE_EXCLUSION=1`) and record `BackdropInfo { width, height, captureMs }`;
   - emit `sift://summoned` with `{ showMs, backdropCaptureMs }`; frontend clears state and
     focuses the input.
4. **Content sizing**: the frontend's `ResizeObserver` reports the panel content height via
   `set_overlay_panel_height`; Rust resizes the glass window (fixed top edge). HyperGlass follows
   the window size and corner shape on its engine thread (no region update); the acrylic fallback
   re-clips the rounded region. Compact bar ≈ 66 logical px; grows with results/footer/toast up to
   520 px.
5. **Dismiss**:
   - `Esc`, hotkey toggle, tray, or an executed action → `dismiss_overlay` / `toggle`: hide and
     restore the previous foreground window (`SetForegroundWindow` + `AttachThreadInput` fallback);
   - focus loss (user clicked another window outside the panel, or switched away) →
     `WindowEvent::Focused(false)` → hide **without** stealing focus back;
   - "Open Settings" action / `Ctrl+,` → hide overlay without restore, then show/focus the
     Settings window (window/taskbar title is exactly **Settings**);
   - whenever the overlay is hidden after being visible (any placement mode), the panel's current
     top-left is written to `%APPDATA%\Sift\last-position.json` (atomic tmp+rename) together
     with the captured DPI scale and monitor topology; transient resummon/resizes are not saved.

### Glass pipeline (HyperGlass primary, acrylic fallback)

```
Tauri overlay window  transparent: true, noRedirectionBitmap: true (WS_EX_NOREDIRECTIONBITMAP,
                      WS_EX_TOOLWINDOW, WS_EX_TOPMOST), decorations: false, shadow: false
 ┌──────────────────────────────────────────────────────────────────────────────┐
 │ WebView2 windowed content (wry; DefaultBackgroundColor alpha 0)               │  ← text/UI on top
 │   html.rf-glass → .glass-panel { background: transparent; }                   │
 ├─────────────────────────────────────────────────────────────── DWM composes ──┤
 │ rf-glass DirectComposition target on the same HWND, topmost = false          │
 │   swap chain (BGRA8 premultiplied) ← glass.hlsl ← crop/blur mip ← capture    │  ← HyperGlass behind
 │   capture: Windows.Graphics.Capture session (own window in exclusion list)   │
 │            or DXGI Desktop Duplication + WDA_EXCLUDEFROMCAPTURE              │
 └──────────────────────────────────────────────────────────────────────────────┘
 fallback on attach failure / GlassState::Failed / SIFT_LEGACY_GLASS=1:
   SetWindowRgn rounded region + SetWindowCompositionAttribute acrylic (+ DWM blur) + CSS tokens
```

- The overlay window is exactly panel-sized (680 × 66→520 logical) and is created with
  `noRedirectionBitmap: true`; tao then skips its `DwmEnableBlurBehindWindow` call and keeps
  `WS_EX_NOREDIRECTIONBITMAP` through re-styling. The WebView2 page's transparent pixels reveal the
  DirectComposition glass behind it; the page's own text and controls render above the glass.
- HyperGlass settings are fixed for now: `LookParams::DEFAULT`, dark tint, corner radius 28 CSS px
  × monitor scale, rim cap 28 CSS px. `appearance.glassIntensity`, theme → tint, and Clear/Tinted
  (parity 26.1) are design/glass milestone items; `rf_glass::backdrop_luma(hwnd)` is available for
  luma-driven light/dark tint and text tokens.
- Visibility and power: HyperGlass only draws for glass that is seen (hidden/minimised/cloaked/
  covered windows are skipped), throttles to 20 fps when not in front, closes the capture session
  for a monitor with no seen glass after a grace period (reopened on demand), and keeps no capture
  while the overlay stays hidden.
- Fallback: `prepare`/`summon`/`reassert_overlay_styles` check `rf_glass::state(hwnd)`; a
  `GlassState::Failed(reason)` detaches HyperGlass, removes the `rf-glass` class, logs and pushes a
  Settings warning, and applies the acrylic path. `SIFT_LEGACY_GLASS=1` forces acrylic from
  the start. The capture-to-frontend tier (render the BitBlt snapshot through
  `rf_glass::render_offscreen_shape`) is documented in ADR 0001 as the next fallback before solid
  CSS, not implemented yet.
- Privacy: HyperGlass captures only the screen behind the panel and puts our own window in the
  capture exclusion list; in WGC Session mode (this device) the overlay remains visible to
  screenshots/recordings, in DXGI mode it is marked `WDA_EXCLUDEFROMCAPTURE`. Protected/DRM content
  captures black. Nothing is written to disk.

### Multi-monitor and DPI

- Monitor selection targets the display of the previously active window (parity F-WIN-05), falling
  back to the pointer's monitor when there is no usable foreground window; both are logged
  (`overlay positioned on monitor … (active window|pointer)`).
- Work area (taskbar-excluded), not raw monitor bounds, drives horizontal centering and the
  vertical anchor; the panel is clamped above the work-area bottom.
- All window API calls use physical pixels: logical panel width/height/radius × monitor scale
  factor; the HyperGlass corner radius is refreshed for the target monitor on summon.
- Verified on a 3440×1440 primary + 1080×1920 portrait secondary (both 100 % scale on the build
  device; non-100 % DPI is implemented but not exercised on this device).

## 5. Shared data model

Defined in `crates/sift-core/src/model.rs`, mirrored in `src/lib/types.ts`. JSON is camelCase
across IPC.

- `SearchQuery` — `{ raw, text, terms, phrases, filters, limit }`, built by `query::ParsedQuery`
  from raw input: quoted phrases stay together, `kind:`/`type:` map to
  `QueryFilter::Category` or `QueryFilter::Extension`, `in:` maps to `QueryFilter::Scope`.
- `ResultCategory` — `application`, `systemSetting`, `file`, `folder`, `document`, `calculation`,
  `unitConversion`, `currencyConversion`, `dictionary`, `webSearch`, `contact`, `email`,
  `calendarEvent`, `reminder`, `note`, `message`, `music`, `clipboard`, `quickKey`, `command`,
  `snippet`, `window`, `browserTab`, `other`.
- `IconRef` — `{ type: "app" | "file", path }`, `{ type: "symbol", name }`,
  `{ type: "dataUrl", dataUrl }`.
- `ResultItem` — `{ id, title?, subtitle?, category, icon, score, provider, badge?, actions,
  preview, metadata? }`. `metadata` carries provider extras (`ext`, `scope`, `kind`) used by
  filters.
- `ResultAction` — `{ id, title, kind, shortcut?, isPrimary }` with `ActionKind`: `open`,
  `openWith`, `revealInExplorer`, `copyText`, `openUrl`, `runCommand`, `custom { handler }`.
- `PreviewData` — `none | text | file | url | calculation | deferred { previewId } | error`.
- `SearchResponse` — `{ requestId, query, items, elapsedMs, isPartial, totalCandidates }`;
  `requestId` lets the overlay drop stale responses.
- `ActionOutcome` — `{ status: executed | stub | failed, message?, dismissOverlay }`.
- `AppConfig` (versioned, v1) — see §9.

Example `SearchResponse` item:

```json
{
  "id": "placeholder.open-settings",
  "title": "Open Sift Settings",
  "subtitle": "Placeholder quick key · opens the Settings window",
  "category": "systemSetting",
  "icon": { "type": "symbol", "name": "gear" },
  "score": 0.95,
  "provider": "placeholder",
  "actions": [
    {
      "id": "app.open-settings",
      "title": "Open Settings",
      "kind": { "type": "custom", "handler": "app.open-settings" },
      "shortcut": "Enter",
      "isPrimary": true
    }
  ],
  "preview": { "type": "none" },
  "metadata": { "kind": "settings" }
}
```

## 6. IPC protocol

Transport: Tauri 2 `invoke` commands + events. No HTTP, no remote content, no `withGlobalTauri`.

### Commands (`src-tauri/src/commands.rs`, typed wrappers in `src/lib/ipc.ts`)

| Command | Args (JS camelCase) | Returns | Notes |
| --- | --- | --- | --- |
| `search` | `{ query, requestId }` | `SearchResponse` | Synchronous fan-out to providers, filter, rank, truncate. |
| `perform_action` | `{ itemId, actionId }` | `ActionOutcome` | Executes primary/contextual action. |
| `get_preview` | `{ itemId }` | `PreviewData` | Preview pane / Quick Look payload. |
| `get_file_icons` | `{ items: [{ path, ext?, kind? }], size }` | `{ [path]: dataUrl }` | Batch-resolves Windows shell icons for visible file/folder/image results on a blocking worker; `size` is snapped to 64/128/256 px. Failures are omitted (frontend keeps its drawn badge). |
| `get_app_icons` | `{ items: [{ path }], size }` | `{ [path]: dataUrl }` | Batch-resolves Windows shell icons for application results (`IconRef::App { path }`: `.lnk` shortcuts, `.exe`/icon containers, packaged AUMIDs) on a blocking worker; `size` is snapped to 64/128/256 px. Failures are omitted (frontend keeps its drawn application tile). |
| `get_config` | — | `AppConfig` | Current in-memory config. |
| `get_runtime_status` | — | `RuntimeStatus` | Effective hotkey/attempts, startup state, paths, providers, last backdrop, warnings. |
| `set_hotkey` | `{ binding }` | `RuntimeStatus` (or error string) | Parses/normalizes binding, registers, persists, emits `config://changed`. Keeps old binding on failure. |
| `set_start_with_windows` | `{ enabled }` | `RuntimeStatus` (or error string) | Writes/deletes `HKCU\…\Run\Sift` = `"<exe>" --autostart`; persists; emits config event. |
| `set_overlay_panel_height` | `{ height }` | — | Frontend reports logical panel height; shell resizes window + rounded region. |
| `dismiss_overlay` | — | — | Hide + restore previous foreground window. |
| `open_settings` | — | — | Hide overlay, show/focus Settings. |
| `quit_app` | — | — | Exit process. |

### File, folder & application icons (Windows shell)

`IconRef::File { path }` results carry a real filesystem path in `PreviewData::File.path` and
`metadata.path`; `src/overlay/Overlay.tsx` maps that into `SpotItem.path` (plus `fileType` from
`metadata.ext`/the path). Any result whose `icon` is `IconRef::File` — including file-indexed
`.exe`/`.lnk` results (category `application`), music, contact/email/event files and documents —
is treated as file-backed (`kind: "file"` unless folder) so it renders the shell icon.
`IconRef::App { path }` application results keep `path` in `SpotItem.iconPath` (`path` is the
Start Menu `.lnk`, the executable, or `shell:AppsFolder\…`/AUMID) and render the real OS icon in
rows, the Apps list/grid, the preview hero tile, Quick Look and the query hint, falling back to
the drawn `AppIcon` tile only until resolution or when extraction fails (`ms-settings:` items,
protocol URIs, broken shortcuts). `ItemIcon` keeps the drawn document/folder/image badge or app
tile as its immediate placeholder. `useFileIcon` and `useAppIcon` (`src/lib/fileIcons.ts`)
coalesce all visible requests into one `get_file_icons` / `get_app_icons` call per kind and
pixel-size bucket (`iconRequestSize`: `ceil(logicalSize * devicePixelRatio * 1.35)` → 64 / 128 /
256, so 40 px rows use 64 px and the 52 px list / 86 px preview tile use 128 px sources), cache
results (including misses) in memory, and ignore stale responses/clean up on unmount. Rows
(40 px), the 52 px app/file lists, Quick Look (20/54 px), the Files-mode grid cards (72 px) and
the 86 px preview tile share the same component, so they all get the shell icon without layout
shift; web/harness previews (`isTauriRuntime()` false) keep drawn badges. Application icons stay
as transparent PNGs rendered bare inside the 40/52/86 px footprint (no framed badge box).

When a file-backed result also carries a live-state `iconState` (SPOT-19), `ItemIcon`'s state
wrapper composes with it: the shell icon renders inside `.icon-state` with its tone ring/tint
(`.icon-state-tint`) and corner glyph badge, so state and OS icons work together (a file-backed
tile with a state gets both the real shell icon and the semantic tone badge).

Shortcut (`.lnk`) file results keep the real path in `SpotItem.path`, `metadata.path`,
`PreviewData::File.path` and the Open / Show in File Explorer / Copy Path actions, but present a
friendly display like Explorer: `FileIndexProvider` (`build_result_item` and `recent`) strips the
`.lnk` extension from the result title (`rustyfiles.lnk` → `rustyfiles`) and labels it
`Shortcut · Application`; `src/lib/shortcuts.ts` does the same for row/grid badges
(`Shortcut · Application` instead of `LNK`), preview and Quick Look Kind/Format facts
(`Shortcut` / `Application`), the visible Location path (`.lnk` suffix hidden), and highlight
queries (a `rustyfiles.lnk` query highlights the visible `rustyfiles` title). Search matching is
unchanged and still accepts the full filename including `.lnk`.

Backend (`crates/sift-platform/src/icons.rs`, commands in `src-tauri/src/commands.rs`):

- **Per-extension type icon (fast, no disk touch):** `SHGetFileInfoW` with
  `SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX` on a synthetic name (`sift.<ext>`, or
  `folder` with `FILE_ATTRIBUTE_DIRECTORY`) and `SHGetImageList(SHIL_JUMBO)` → `IImageList::GetIcon`
  (256 px system image list), falling back to `SHIL_EXTRALARGE` (48 px) and then a 32 px
  `SHGFI_ICON | SHGFI_LARGEICON`. Cached for the process lifetime by `(folder? | ext, size)`
  (max 256 entries). The icon follows the user's Windows associations.
- **Per-path lookup:** for folders and extensions that may embed/customize their icon (`exe`,
  `lnk`, `ico`, `cur`, `ani`, `msi`, `msc`, `cpl`, `scr`, `dll`, `sys`, `com`, `pif`, `url`,
  `appref-ms`, `library-ms`, `website`, `theme`) plus extension-less files, `.exe`/icon containers
  use icon-index-aware extraction (`SHDefExtractIconW`, then `PrivateExtractIconsW`), `.lnk`
  resolves through its `IconLocation`/target, and everything else uses
  `IShellItemImageFactory::GetImage` with `SIIGBF_ICONONLY` on the real path. Missing paths or
  failed extraction fall back to the extension/type icon; missing folders fall back to the
  standard folder type icon. Results are cached in a FIFO path cache (max 512 entries); failures
  are cached as misses so typing/scrolling does not re-extract.
- **Application icons (`resolve_app_batch` / `get_app_icons`):** `IconRef::App { path }` is
  classified into shortcut (`*.lnk`), icon resource (`.exe`, `.dll`, `.ico`, `.cpl`, …), AUMID
  (`shell:AppsFolder\…`, bare `Package!App` or `Microsoft.AutoGenerated.{GUID}`, known-folder
  entries like `{1AC14E77-…}\MdSched.exe`), existing file/folder (shell item), or unsupported
  (`ms-settings:`, URLs, missing paths). Shortcuts parse through `shell::resolve_shortcut`
  (`IShellLinkW` → target, `icon_path` + `icon_index`, AUMID): the shortcut's `IconLocation`
  (environment-expanded path + index, ignored when it points back at a `.lnk`) wins, then the
  resolved target, then the packaged AUMID, then the shell-rendered `.lnk` item. Executables and
  icon containers extract at the requested size with `SHDefExtractIconW` (large icon size =
  bucket, correct 256/128/48/32 variant selection), then `PrivateExtractIconsW`, then the shell
  item. Packaged apps resolve through `SHCreateItemFromParsingName("shell:AppsFolder\…")` +
  `IShellItemImageFactory::GetImage`; known-folder-relative IDs resolve the GUID with
  `SHGetKnownFolderPath` and extract the file. App icons are cached in a bounded FIFO (max 512
  entries) keyed by `(lowercase path, size)` with misses cached too.
- **Quality & optical sizing:** icons are drawn with `DrawIconEx` onto two 32bpp DIB sections
  (black and white backgrounds), then straight-alpha RGBA is solved from the two renders (works
  for both 32bpp alpha icons and legacy masks, with no black-box halo); `IShellItemImageFactory`
  HBITMAPs are read via `GetDIBits` and converted BGRA→RGBA. `normalize_icon_rgba` finds the visible
  alpha bounds, centers the content and, when the source icon has padding, scales it (aspect
  preserved, premultiplied-alpha area/bilinear resampling) until its major axis fills 94% of the
  output tile — so padded `.ico`/shell resources share the same optical size as Explorer/Start
  without clipping. Type icons are drawn at the 256 px jumbo size and normalized down to the
  requested bucket; PNG encoding uses the workspace's existing `png` crate and a tiny built-in
  base64 encoder; the returned data URLs are `data:image/png;base64,…` (typically a few KB).
  Shell/COM/GDI failures return `None`/are omitted — never panic.

### Events (`src-tauri/src/overlay.rs`)

| Event | Payload | Listeners |
| --- | --- | --- |
| `sift://summoned` | `{ showMs, backdropCaptureMs }` | Overlay: reset query/results, focus input. |
| `config://changed` | `AppConfig` | Settings + overlay (future live theme). |

### Errors

Commands return `Result<T, String>` where recoverable user-facing failures are expected (invalid
hotkey, registration conflict, registry error, save error); internal errors are logged through the
`log` façade. IPC payload validation happens in Rust (hotkey parse, config sanitize, numeric
clamps).

### Security

- `tauri.conf.json`: `withGlobalTauri: false`, `devtools: false` on both windows, CSP restricts
  scripts to `'self'`, `connect-src` limited to `'self' ipc: http://ipc.localhost` (dev adds the
  Vite HMR origin via `devCsp`).
- `capabilities/default.json`: both windows get only `core:default` (events + read-only window/app
  info). All privileged operations go through the app commands above.
- No remote URLs are loaded in app windows; web previews later must render in sandboxed iframes or
  captured thumbnails.
- Screen snapshots for the glass backdrop stay in memory.

## 7. Engine, provider, action, preview and indexer contracts

All in `crates/sift-core/src/provider.rs` and `engine.rs`:

```rust
pub trait ResultProvider: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn categories(&self) -> &[ResultCategory];
    fn query(&self, ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem>;
    fn warm_up(&self) -> CoreResult<()> { Ok(()) }
}

pub trait ActionExecutor: Send + Sync {
    fn id(&self) -> &str;
    fn execute(&self, ctx: &ProviderContext<'_>, item: Option<&ResultItem>, action: &ResultAction) -> ActionOutcome;
}

pub trait PreviewProvider: Send + Sync {
    fn id(&self) -> &str;
    fn preview(&self, ctx: &ProviderContext<'_>, item: &ResultItem) -> PreviewData;
}

pub trait Indexer: Send + Sync {
    fn id(&self) -> &str;
    fn status(&self) -> IndexStatus;
    fn start(&self) -> CoreResult<()>;
    fn stop(&self);
    fn rebuild(&self) -> CoreResult<()>;
    fn search(&self, query: &SearchQuery, limit: usize) -> Vec<ResultItem>;
}
```

- `SearchEngine` (`SearchEngine::new`, `register`, `search`) parses the query, calls every provider
  with `ProviderContext { config, request_id }`, applies filters (`Category` matches
  `item.category`; `Extension` matches `metadata.ext` comma list or `metadata.kind`; `Scope`
  matches `metadata.scope`), sorts by score descending (stable), truncates to
  `config.search.maxResults` (clamped 1..50).
- Per-provider latency budget: ≤ 10 ms synchronous; slow sources (content index, network, mail) will
  be async and stream partial results (the `isPartial` flag and `requestId` already exist in the
  response).
- Providers must be pure/in-process and thread-safe; they return `ResultItem`s with `actions` and
  inline or `Deferred` previews. Action execution dispatches by `ActionKind`/handler id to the
  registered `ActionExecutor`s (the foundation shell handles placeholder ids directly; the
  providers thread introduces the registry and moves dispatch there).

### Provider plugins (out of process)

Third-party providers are loaded as **plugins** — folders under `<data-dir>/plugins/<id>/` (or
`SIFT_PLUGINS_DIR`) containing a `plugin.json` manifest and an executable. Each plugin runs as
a child process speaking newline-delimited JSON-RPC 2.0 over stdin/stdout; `crates/sift-plugins`
discovers them, spawns them (no console window, cwd = plugin dir), enforces per-request timeouts,
restarts crashed plugins with bounded backoff, and registers each enabled plugin into the engine as
a `ResultProvider` with id `plugin:<id>` (the provider marks `filters_itself() == true` so a query
like `$NVDA` whose raw text never appears in the result title is not re-filtered). Plugin items use
the same `ResultItem`/`ActionKind`/`PreviewData` model as built-ins; native action kinds are executed
by the host, `Custom` actions and `deferred` previews route back to the plugin over RPC.

The Rust SDK (`crates/sift-plugin-sdk`) and the `examples/plugins/hello` template make building
a plugin a matter of implementing one trait. The full contract, manifest reference and a
language-agnostic raw-protocol example live in [`plugin-development.md`](./plugin-development.md).

### Planned provider modules (providers thread)

| Capability | Where | Notes |
| --- | --- | --- |
| Applications (Start-menu + UWP + running) | `sift-providers::apps` | Uses Start-menu shortcuts + registry App Paths + UWP package info; icons via `IconRef::App`/`File`. |
| Files & folders | `sift-providers::files` | Indexer-backed metadata search + live filesystem fallback; `kind:`/`in:` filters; reveal in Explorer, Open With, copy path. |
| Content index (docs, PDF, media, code) | `sift-core` indexer + `providers::content` | **SQLite FTS5 first** with `rusqlite` (bundled, FTS5); Tantivy only behind the parity audit's exit criteria (§4.2). Non-elevated `ReadDirectoryChangesW` + periodic reconcile by default; USN Journal is an optional elevated helper (P2, never auto-elevated; §4.3). Persistent index in `%APPDATA%\Sift\index` (or `store/` folder per §5.1). |
| System Settings / Control Panel | `sift-providers::settings` | `ms-settings:` URIs, Control Panel applets, registry-backed toggles. |
| Calculator | `sift-providers::calculator` | Inline arithmetic, parentheses, functions/constants; preview shows expression + result; Enter copies. |
| Units & measurements | `sift-providers::units` | Length, mass, temperature, speed, data, time, angles, pressure, energy… natural-language units and conversions. |
| Currency | `sift-providers::currency` | Live + cached ECB/other rates; offline cached fallback. |
| Dictionary / thesaurus / spelling | `sift-providers::dictionary` | Definitions, synonyms, Word of the Day; offline dictionaries + optional web. |
| Web search & websites | `sift-providers::web` + `sift-core::search_engines` | Data-driven search engine providers (built-ins, custom, plugin `searchEngine`), keyword/bang rows, suggestions, direct URL open, Wikipedia cards — see [search-engines.md](search-engines.md). |
| Contacts | `sift-providers::contacts` | Windows Contacts / People API; actions: email, call, copy. |
| Mail | `sift-providers::mail` | Windows Mail/Outlook/Thunderbird connectors; search + open message; `from:`/`to:` filters. |
| Calendar & reminders | `sift-providers::calendar` | Events/reminders from Windows calendar stores/ICS; actions to open/join. |
| Notes & messages | `sift-providers::notes` | Apple Notes/Reminders analog: OneNote/Sticky Notes; SMS/Teams/WhatsApp connectors — **opt-in / off by default** and behind the connector framework (§4.16, parity §6.2 ledger); native file fallbacks first (Markdown notes, .eml/.msg, VCF, ICS). |
| Music & media | `sift-providers::music` | Local library + media controls/actions. |
| Clipboard history | `sift-providers::clipboard` | Win32 clipboard listener (`AddClipboardFormatListener` on a message-only window, parity §4.9), persisted history (config `clipboard.maxItems`, DPAPI/AES-GCM at rest per §4.9), search + paste. **Opt-in: default off** (`clipboard.historyEnabled: false`, `search.includeClipboardHistory: false`) until the user consents. |
| Quick Keys | `sift-providers::quick_keys` | User-defined phrase/prefix shortcuts that launch apps, run commands, open URLs or insert snippets. |
| Snippets & commands | `sift-providers::snippets` | Text expansion, shell/command runner, system commands (sleep, lock, empty recycle bin…). |
| Windows & browser tabs | `sift-providers::windows` | Switch windows / browser tabs via UI Automation. |
| Previews & Quick Look | `sift-providers::preview` | Text/code, images, PDF, Office docs, URL thumbnails, calculation details; `PreviewData::Deferred` + async resolution. |
| Actions & shortcuts | providers + shell dispatcher | Primary Enter action, contextual actions (Ctrl+Enter reveal, Alt+Enter etc.), copy variants. |
| Settings | `src/settings` + commands | All config sections with typed persistence. |
| Connectors | providers + connector framework | Calendar/contacts/mail/notes/messages/third-party accounts with per-connector enable + permissions. |

## 8. Plugin path

- **Built-in providers first**: each provider is a self-contained module implementing
  `ResultProvider` (+ optional `ActionExecutor`/`PreviewProvider`) and is registered in
  `sift-providers::register_builtin`. This is the path for all reference-launcher parity features.
- **Third-party extensions later**: a provider plugin is a separate crate compiled in, or an
  out-of-process/WASM component that speaks the same JSON model (`ResultItem`, `PreviewData`,
  `ResultAction`) over a narrow host interface. Out-of-process isolation is preferred for
  untrusted connectors because it keeps failures and secrets out of the shell; WASM is an option
  for pure computation providers (calculator, converters). Connectors are configuration +
  credential + sync workers that feed indexers/providers rather than a separate UI.
- Providers are addressed by stable string ids; `RuntimeStatus.providers` exposes loaded ids.

## 9. Data locations and config schema

```
%APPDATA%\Sift\            (override: SIFT_DATA_DIR, plus the pre-rename alias; first launch migrates the previous folder)
├─ config.json                  typed, versioned settings (atomic writes; current schema v5)
├─ last-position.json           last overlay top-left (physical px + scale/topology) for openAt=lastPosition
├─ logs\sift.log           rotating file log (2 MiB → sift.log.1)
├─ index\                       search index (core thread)
└─ cache\                       icons, thumbnails, backdrop frames
```

`config.json` (current version 5; unknown fields ignored, missing fields defaulted, invalid
`openAt` falls back to `activeDisplay`, numeric values clamped):

```json
{
  "version": 5,
  "hotkey": "Alt+Space",
  "startup": { "startWithWindows": false },
  "appearance": {
    "theme": "system",
    "panelWidth": 680,
    "verticalAnchorPercent": 18.0,
    "glassIntensity": 0.72,
    "reduceTransparency": false,
    "accent": null,
    "openAt": "activeDisplay"
  },
  "search": {
    "maxResults": 12,
    "debounceMs": 30,
    "showWebFallback": true,
    "fuzzyMatching": true,
    "includeClipboardHistory": false
  },
  "indexing": {
    "enabled": true,
    "indexApplications": true,
    "indexContent": false,
    "includeHiddenFiles": false,
    "roots": [],
    "excludedPaths": []
  },
  "preview": { "quickLookEnabled": true, "previewDelayMs": 180 },
  "clipboard": { "historyEnabled": false, "maxItems": 200, "captureImages": false },
  "quickKeys": { "enabled": true }
}
```

- **Load policy** (`ConfigStore::load`): missing file → defaults written; older version → migrated
  via `migrate_value` and rewritten (migration ladder: v1→v2 search/indexing knobs, v2→v3 plugins,
  v3→v4 searchEngines with legacy `web.json`, **v4→v5 `appearance.openAt` defaulting to
  `activeDisplay`**); invalid JSON / invalid hotkey / non-object → original backed up as
  `config.corrupt-<unix>.json`, defaults written, warning surfaced in `RuntimeStatus.warnings`;
  unreadable file → in-memory defaults. Settings → Sift → "Open Sift at" reads
  `appearance.openAt` from `get_config` and saves via the typed `set_open_at` command
  (`activeDisplay` | `nearPointer` | `lastPosition`), which persists config.json and emits
  `config://changed`; a pre-wiring localStorage choice is migrated once on first load.
- **Save policy**: sanitize (clamp ranges, stamp version) → pretty JSON + newline → write
  `config.json.tmp` → atomic rename.
- **Hotkey strings**: `Modifier+…+Key` with Ctrl/Alt/Shift/Win aliases (Option, Cmd, Control,
  Super…), keys Space/Enter/Tab/Esc/F1–F24/A–Z/0–9/navigation/punctuation. At least one modifier is
  required. Serialized as a human-readable string.
- **Environment overrides** (dev/tooling; pre-rename variable names are accepted as fallbacks): `SIFT_DATA_DIR` isolates config/logs;
  `SIFT_LEGACY_GLASS=1` forces the acrylic/DWM fallback instead of HyperGlass;
  `SIFT_NO_CAPTURE_EXCLUSION=1` lets desktop screenshots include the overlay in acrylic mode
  (HyperGlass WGC Session mode is already capturable and DXGI mode hides the overlay by design);
  `SIFT_PLAIN_WINDOW=1` skips native overlay styling for A/B debugging.
- **Parity-aligned defaults:** `clipboard.historyEnabled: false` and
  `search.includeClipboardHistory: false` (opt-in consent, parity F-CLIP); the overlay also opens on
  the active window's monitor by default (`appearance.openAt: "activeDisplay"`, F-WIN-05; Near
  pointer and Last position are opt-in in Settings) and `Ctrl+,` opens Settings (K-21). Glass
  settings mapping (`appearance.glassIntensity` / theme → `rf-glass::LookParams` / `set_dark`) is
  not wired yet.

## 10. Logging and error handling

- Logging façade: `log` crate. `src-tauri/src/logging.rs` installs a lightweight logger writing to
  stderr and `%APPDATA%\Sift\logs\sift.log` (UTC ISO-8601 timestamps, 2 MiB rotation).
  Level: Debug in debug builds, Info in release. Key events logged: startup/config load outcome,
  provider registration, tray creation, overlay HWND style/glass mode (`glass=rf-glass(HyperGlass)`
  or `glass=acrylic`)/affinity state, HyperGlass capture mode and first-frame latency (debug builds:
  `rf-glass first frame presented after X ms`), acrylic fallback switches and warnings, hotkey
  registration and fallbacks, summon latency and backdrop capture time (acrylic only), panel
  resizes, active-display vs pointer monitor choice, dismiss/focus restore, hotkey changes, startup
  toggle, quit. `rf-glass` logs its own engine/capture lifecycle under the `rf_glass` target.
- Errors: `sift_core::CoreError` (config/io/serde/hotkey/provider), per-module errors in
  `sift-platform` (`HotkeyError`, `StartupError`, `ScreenError`), Tauri command errors as
  user-facing strings. No panics on expected failure paths (conflicts, missing files, bad config,
  registry failures, capture failures are all values).

## 11. Performance budgets (from ADR 0001)

| Metric | Budget | Measured on device (debug build, 100 % DPI) |
| --- | --- | --- |
| Hotkey → overlay shown (`showMs`, event emitted) | < 100 ms p95 | HyperGlass: 6.0–16.3 ms (occasional ~35 ms); acrylic fallback: 29.7–75.1 ms |
| Hotkey → first HyperGlass frame (debug probe) | ≤ 100 ms warm | 50–51 ms warm (also after idle session close/reopen); 302 ms on the very first summon after launch |
| Backdrop snapshot (`BitBlt` of panel rect, acrylic fallback only) | ≤ 16 ms | 5.5–25.5 ms (typically 8–16 ms) |
| HyperGlass capture pacing | throttle when unseen/behind | 16.7 ms while active (144 Hz display), 50 ms at rest; capture session closed after grace when monitor has no seen glass |
| Search round trip (placeholder provider) | ≤ 16 ms | not instrumented in UI yet; `elapsedMs` returned |
| Hidden webview pre-warm | always | overlay + settings webviews created hidden at launch |
| Idle CPU / memory | < 0.5 % / ≤ 200 MB | not measured yet |

## 12. Testing and CI

- Unit tests (`cargo test --workspace`): **238 tests** currently — shell/core/platform/providers
  (44): config defaults/roundtrip/migration/corrupt recovery/clamping (core 34 incl. query/engine/
  hotkey/paths), platform (5: hotkey VK mapping, startup command quoting, capture rect validation,
  zero-handle guards incl. `window_center`), placeholder provider (3), app log timestamp (2); plus
  **194 vendored `rf-glass` tests** (build-time/runtime shader bytecode equivalence, geometry,
  looks, lenses, springs, offscreen WARP rendering; ~4 s locally). `crates/rf-glass/build.rs`
  compiles `glass.hlsl` through `d3dcompiler_47.dll` at build time (runtime compile fallback).
- Frontend: `npm run build` runs `tsc --noEmit` + Vite production build (multi-entry).
- CI (`.github/workflows/ci.yml`, `windows-latest`): `npm ci` → `npm run build` →
  `cargo check --workspace --all-targets` → `cargo test --workspace` →
  `npm run tauri build -- --no-bundle` (debug assets embedded, no installer).
- On-device verification for this scaffold is recorded in the SPOT-2 completion report.

## 13. Known limitations of the scaffold

- Providers are a single placeholder (`placeholder`): "settings" opens the Settings window; any
  other query returns a web-search placeholder whose Enter shows a stub toast.
- Preview pane / Quick Look UI is not built; `get_preview` returns placeholder text for placeholder
  ids.
- No indexing, no persistence beyond config, no clipboard/Quick Keys/connectors yet (clipboard
  defaults kept off per parity first-use consent).
- Glass visuals use placeholder text tokens over real HyperGlass refraction: `glassIntensity` /
  Clear-Tinted variants are not mapped to `rf-glass::LookParams` yet; light/dark tint and foreground
  should follow `rf_glass::backdrop_luma` (white placeholder text is low-contrast over bright
  content); no outer drop shadow (`shape: None, shadow: None`); T0 solid (reduce transparency, RDP,
  high contrast) and the T3 capture-to-frontend fallback are documented but not implemented.
- HyperGlass is a vendored upstream crate (`crates/rf-glass`, MIT): engine code unmodified, sync
  manually; release builds use `panic = "abort"` as upstream does; one unreproduced process
  fast-fail seen during early SPOT-2 testing (dump `%LOCALAPPDATA%\CrashDumps\sift-app.exe.6392.dmp`,
  not reproduced in extensive subsequent runs — watch during the glass milestone).
- No installer or code signing; `--no-bundle` builds only.
- Focus/UIPI validation with elevated foreground windows and the full §4.10 foreground recipe are
  still open (R-09); Settings window Esc-to-close (F-KEY-11) is not implemented yet.
- Verified monitors on the build device both run at 100 % scale (96 DPI); mixed-DPI behavior is
  implemented (logical × monitor scale, HyperGlass radius refreshed on summon) but not exercised
  there.

## 14. Parity alignment with the SPOT-4 feature audit

The merged audit ([docs/feature-parity.md](feature-parity.md), commit `188058c`)
is the source of truth for feature IDs, keybindings, feasibility and §5.1 module ownership. This
scaffold was reconciled with §0, §2, F-WIN, F-KEY, §4.1, §4.7–4.11, §5.1 and §5.4 without changing
feature IDs or scope.

### Adopted audit calls (2026-12-22)

- **Storage/search:** SQLite FTS5 first (`rusqlite` bundled + FTS5); Tantivy only behind the audit's
  exit criteria (§4.2). The current `sift-core::SearchEngine` is an in-memory placeholder.
- **Filesystem watching:** non-elevated `ReadDirectoryChangesW` + reconcile by default; the NTFS USN
  Journal needs an elevated volume handle → optional elevated helper over a named pipe (P2), never
  auto-elevate (§4.3, F-WIN-16).
- **Privacy defaults:** clipboard history is **off by default** (`clipboard.historyEnabled: false`,
  `search.includeClipboardHistory: false`) until the user opts in (parity F-CLIP first-use consent);
  Messages/social connectors and other Apple-only data sources are opt-in/off by default and follow
  the audit's connector / ADAPT / SCOPE-OUT ledger (§6.2).
- **Glass tiers:** T0 solid, T1 DWM acrylic, T2 captured-backdrop refraction, T3 native composition
  (§4.11). HyperGlass (`rf-glass`) provides the T2/T3 path live under the transparent WebView2
  window; the acrylic tier remains the automatic fallback (ADR 0001, revised fallback ladder).
- **Hotkey:** `Alt+Space` default is viable (PowerToys Run precedent; K-01/F-WIN-01). On this device
  another app already owns it → fallback order aligned to K-01/F-KEY-02: `Ctrl+Space` →
  `Ctrl+Alt+Space` → `Alt+Shift+Space` → `Ctrl+Shift+Space`. IME users (F-I18N-04) who own
  `Ctrl+Space` fall through automatically; conflict diagnostics are surfaced in Settings/log.
- **Focus/foreground & UIPI:** foreground save (before show) + restore on dismiss verified with
  `SetForegroundWindow`/`AttachThreadInput`; `RegisterHotKey`/UIPI delivery while an elevated window
  is foreground and the full §4.10 foreground recipe (incl. `AllowSetForegroundWindow`) are **not
  yet exercised** — WP-01 validation item (R-09).
- **Active display:** summon targets the display of the previously foreground window (F-WIN-05),
  falling back to the pointer monitor; verified with the pointer on DISPLAY1 and the active window
  on DISPLAY2.
- **Settings shortcut:** `Ctrl+,` opens Settings (K-21); `Esc` closes the overlay (dismiss; the full
  K-20 stack lands with Quick Look/action forms); `Esc` inside Settings is not wired yet (F-KEY-11).

### Module map: current files → parity §5.1 proposed modules

| Crate | Current (scaffold) | Parity §5.1 target | Timing |
| --- | --- | --- | --- |
| `sift-core` | `model.rs`, `query.rs`, `engine.rs`, `provider.rs`, `config.rs`, `hotkey.rs`, `paths.rs`, `error.rs` | `store/`, `index/`, `extract/`, `text/`, `query/`, `rank/`, `suggest/`, `search/`, `config/`, `error.rs` | Split as WP-03/WP-05 land; `query.rs`/`engine.rs` become `query/` + `search/` + `rank/`; `provider.rs` traits move to the §5.2 `Provider` contract in `search/`. |
| `sift-providers` | `lib.rs`, `placeholder.rs` | `providers/`, `apps/`, `settings/`, `fonts/`, `calculator/`, `dictionary/`, `web/`, `browser/`, `connectors/`, `actions/`, `clipboard/`, `preview/`, `images/`, `data/` | One module per provider as they are built; `register_builtin` stays the wiring point. |
| `sift-platform` | `hotkey.rs`, `windowing.rs`, `screen.rs`, `startup.rs`, `shell.rs`, `icons.rs`, `lib.rs` | `window.rs` (styles, foreground, monitor/DPI, virtual desktop, rounded/acrylic), `hotkey.rs`, `tray.rs`, `clipboard.rs`, `drag.rs`, `shell.rs`, `icons.rs`, `thumbs.rs`, `ocr.rs`, `pdf.rs`, `uia.rs`, `power.rs`, `startup.rs`, `single_instance.rs`, `paths.rs`, `winrt.rs`, `capture/` (glass backdrop, P1) | `windowing.rs` → `window.rs` (same API) when the platform grows; `screen.rs` is the BitBlt capture primitives (HyperGlass captures natively in `rf-glass`); `icons.rs` implements shell icons for files/folders and applications (extension + path lookups, `.lnk` IconLocation/exe/AUMID app resolution, optical normalization, PNG data URLs, caches). |
| `src-tauri` | `lib.rs`, `main.rs`, `overlay.rs`, `commands.rs`, `tray.rs`, `state.rs`, `logging.rs` | `main.rs`, `state.rs`, `windows.rs`, `commands/{search,browse,actions,clipboard,preview,settings,connectors,window,diagnostics}.rs`, `events.rs`, `updater.rs`, `tray.rs` | Split `commands.rs` per domain when the command count grows; `overlay.rs` becomes `windows.rs` / glass module. |
| `src` | `overlay/`, `settings/`, `components/{GlassPanel,SearchBar,ResultList,PanelFooter,Icons}`, `lib/{ipc,types}.ts`, `styles/{tokens,base}.css` | `components/{GlassSurface,SearchField,TokenChip,FilterChips,ModeStrip,ResultRow,SectionHeader,PreviewPane,Cards/*,QuickLook,ActionForm,QuickKeyPill,ContextMenu,Toast,EmptyState}`, `features/{search,browse,quicklook,settings,dictionary,onboarding}`, `stores/`, `i18n/` | Rename placeholder components (`GlassPanel`→`GlassSurface`, `SearchBar`→`SearchField`, `ResultList`→`ResultRow`/sections) with the UI build-out; token names stay stable per `design/README.md`. |
| `crates/rf-glass` | vendored HyperGlass crate | not in §5.1 (added after the audit) | Keep as a vendored MIT crate; glass-layer code lives here, not in `sift-platform`. |

Already implemented from the keybinding map (§2): K-01 `Alt+Space` (+ fallback chain), K-12 Enter
executes the primary action, K-20 `Esc` dismisses the overlay, K-21 `Ctrl+,` opens Settings. `Ctrl+Enter`
reveal (K-13), the full `Esc` stack (K-20) and the rest of §2 are future UI work. Dependency note: use the
already-present `windows` 0.62.2 (via tauri/tao/webview2-com and `rf-glass`) for WinRT/COM/DirectX
instead of §4.1's `windows` 0.101, which would compile a duplicate bindings generation (ADR 0001).
