# Sift provider plugins — developer guide

Sift for Windows ships a set of fast, in-process providers (applications, files, calculator,
units, currency, timezone, web, dictionary, settings, commands). This guide covers how to extend
Sift with your **own** provider, packaged as a **plugin**.

Plugins are the supported path for third-party and custom providers. They share the exact same
result model as built-ins, so anything a plugin returns renders identically to a built-in result.

---

## 1. How plugins work

A plugin is a folder containing:

```
<plugin-folder>/
  plugin.json          manifest (id, name, entry executable, timeout, …)
  <entry executable>   your program, plus any assets it needs
```

At startup (and on demand) Sift discovers plugin folders, validates their manifests, and spawns
each enabled plugin as a **child process**. The plugin stays resident and talks to the host over
**newline-delimited JSON-RPC 2.0** on stdin/stdout:

- One JSON object per line, UTF-8, flush after every line.
- Host → plugin: `{"jsonrpc":"2.0","id":N,"method":"…","params":{…}}`.
- Plugin → host: `{"jsonrpc":"2.0","id":N,"result":{…}}` or
  `{"jsonrpc":"2.0","id":N,"error":{"code":…,"message":"…"}}`.
- `id` is an integer the host assigns per request; the plugin echoes it back.
- stderr is captured into the host log under the `sift_plugins` target.

This process isolation means a plugin crash or hang can never take Sift down: a timed-out or
crashed plugin yields no results for that query, is marked failed in Settings, and is restarted with
bounded backoff.

Methods the host calls (each is a JSON-RPC request):

| Method | Purpose | Called |
| --- | --- | --- |
| `initialize` | handshake + per-plugin writable data dir | once after spawn |
| `query` | ask the plugin for results | every search keystroke |
| `preview` | resolve a deferred/absent preview | only when an item's inline preview is `none`/`deferred` |
| `action` | run a plugin-owned `Custom` action | when the user invokes a `custom` action |
| `shutdown` | tell the plugin to exit | app exit / disable / reload |

---

## 2. Ten-minute quick start (Rust + SDK)

The fastest way to build a plugin is the Rust SDK. A full working example lives at
[`examples/plugins/hello/`](../examples/plugins/hello/).

1. **Copy the template**

   ```powershell
   Copy-Item -Recurse examples\plugins\hello my-plugin
   cd my-plugin
   ```

2. **Open `src/main.rs` and implement the `Plugin` trait.** The only required method is `query`;
   `initialize`, `preview`, `action` and `shutdown` have defaults.

   ```rust
   use sift_plugin_sdk::{
       copy_text_action, custom_action, symbol_icon, InitResult, InitializeParams, Plugin,
       PreviewData, QueryParams, ResultCategory, ResultItem, serve,
   };

   struct MyPlugin;

   impl Plugin for MyPlugin {
       fn initialize(&mut self, _p: &InitializeParams) -> InitResult {
           InitResult::ok("My Plugin", vec!["other".to_string()])
       }

       fn query(&mut self, params: &QueryParams) -> Vec<ResultItem> {
           if params.raw.trim().eq_ignore_ascii_case("ping") {
               let mut item = ResultItem::new(
                   "myp:ping",             // id MUST start with "<plugin-id>:"
                   "Pong!",                // title
                   ResultCategory::Other,  // category
                   symbol_icon("sparkle"), // icon
                   0.9,                    // score
                   "myp",                  // provider (defaults to the plugin id if empty)
               )
               .with_subtitle("An example plugin result")
               .with_action(custom_action("myp:ping:again", "Ping again", "ping"))
               .with_action(copy_text_action("myp:ping:copy", "Copy", "Pong!"));
               item.preview = PreviewData::Text {
                   title: "Pong!".into(),
                   body: "Inline preview.".into(),
                   language: None,
               };
               vec![item]
           } else {
               vec![]
           }
       }
   }

   fn main() {
       serve(MyPlugin); // runs the NDJSON/JSON-RPC loop for you
   }
   ```

3. **Edit `plugin.json`** (id, name, version, entry) and **`Cargo.toml`** (bin name must match
   `entry`). The template is a standalone Cargo package with its own `[workspace]` table, so it
   builds independently of the app.

4. **Build**

   ```powershell
   cargo build --release
   ```

5. **Install** (see [§3](#3-installing-a-plugin)) and test.

The SDK re-exports the app's result model (`ResultItem`, `ResultAction`, `ActionKind`, `IconRef`,
`IconState`, `IconTone`, `IconDirection`, `PreviewData`, `ActionOutcome`, `ActionStatus`,
`ResultCategory`) from `sift_core::model`, so your types can never drift from the host
schema.

---

## 3. Installing a plugin

Plugins are installed as folders under the Sift data directory:

```
%APPDATA%\Sift\plugins\<plugin-id>\plugin.json
%APPDATA%\Sift\plugins\<plugin-id>\<entry executable>
```

```powershell
$dir = "$env:APPDATA\Sift\plugins\hello"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item target\release\sift-plugin-hello.exe $dir\
Copy-Item plugin.json $dir\
```

Then open **Settings → Plugins → Reload** (or restart Sift). The plugin appears with a
Running/Stopped/Failed/Disabled status, an enable/disable toggle, its declared categories and
permissions, and any load error.

For development you can point Sift at a folder of plugins without copying into `%APPDATA%`:

```powershell
$env:SIFT_PLUGINS_DIR = "C:\dev\sift-plugins\my-plugin"
```

`SIFT_PLUGINS_DIR` (the pre-rename variable name is also accepted) is a `;`-separated list of discovery roots; they are scanned before the
default `%APPDATA%\Sift\plugins` root and win on duplicate ids.

---

## 4. Manifest reference (`plugin.json`)

```json
{
  "manifestVersion": 1,
  "id": "stocks",
  "name": "Stocks",
  "version": "0.1.0",
  "description": "Live stock quotes for $TICKER queries",
  "author": "Sift",
  "entry": "sift-plugin-stocks.exe",
  "args": [],
  "categories": ["stock"],
  "permissions": ["network"],
  "timeoutMs": 1500
}
```

| Field | Required | Default | Notes |
| --- | --- | --- | --- |
| `manifestVersion` | no | `1` | Must be `1`. |
| `id` | **yes** | — | `[a-z0-9][a-z0-9-_]*`, unique across all plugins. Becomes the item-id prefix (`<id>:…`). |
| `name` | **yes** | — | Human-readable name shown in Settings. |
| `version` | **yes** | — | Semver-like (`major.minor[.patch]`, optional `-pre`/`+build`). |
| `description` | no | — | Shown in Settings. |
| `author` | no | — | Shown in Settings. |
| `entry` | **yes** | — | Executable path **relative to the plugin folder**; must not contain `..` and must exist. |
| `args` | no | `[]` | Extra argv passed to the entry on spawn. |
| `categories` | no | `[]` | Informational category strings (e.g. `"stock"`). Mapped to the result model where known, else `other`. |
| `permissions` | no | `[]` | Informational permission labels (e.g. `"network"`), shown as chips in Settings. Not enforced in v1. |
| `timeoutMs` | no | `1500` | Per-request timeout, clamped to `100…5000`. |
| `searchEngine` | no | — | Optional keyword-scoped search engine provider — see [Search engine plugins](#search-engine-plugins) below. |

Invalid manifests are ignored with a logged warning and appear in Settings as **Invalid** with the
reason — they never crash the app.

### Search engine plugins

A plugin can contribute a first-class search engine provider by adding an optional `searchEngine`
block to its manifest. The host registers it in the same engine catalog as Sift's built-in
and custom engines: it appears read-only under **Settings → Search engines**, follows the plugin's
enabled/disabled state, and answers leading keyword/bang queries with a search row and (optionally)
live suggestions. `manifestVersion` stays `1`; manifests without the block behave exactly as
before.

```json
{
  "manifestVersion": 1,
  "id": "mdn",
  "name": "MDN",
  "version": "0.1.0",
  "description": "Search MDN Web Docs",
  "entry": "sift-plugin-mdn.exe",
  "searchEngine": {
    "keyword": "mdn",
    "urlTemplate": "https://developer.mozilla.org/en-US/search?q={query}",
    "suggestionUrl": "https://developer.mozilla.org/suggest?q={query}",
    "color": "#1B1B1B"
  }
}
```

| Field | Required | Notes |
| --- | --- | --- |
| `keyword` | **yes** | 1–16 lowercase ASCII letters or digits, starting with a letter. The user types `mdn <query>` or `!mdn <query>`. Must not collide with a built-in engine keyword (`g`, `yt`, `gh`, `w`, `so`, …) or Sift's query syntax keywords (`kind`, `date`, `size`, …). |
| `urlTemplate` | **yes** | `http://` or `https://` URL template containing `{query}` or `%s`. The query is URL-encoded (spaces become `+`, `&` → `%26`, UTF-8 percent-encoded) and substituted in every placeholder. |
| `suggestionUrl` | no | Optional JSON/OpenSearch-style autocomplete endpoint with `{query}`/`%s`. Sift parses `["query", ["s1", "s2", …]]` and DuckDuckGo's object list. Omit it to show only the search row. |
| `color` | no | Brand tint (`#RGB` or `#RRGGBB`) for the engine's monogram tile. Defaults to `#5B5BD6`. No logo artwork is rendered — only the plugin's initial on a tinted tile. |

Behaviour:

- The display name is the manifest `name`; the description is the manifest `description`
  (fallback: “Search engine from the <name> plugin”).
- Typing `mdn fetch api` or `!mdn fetch api` shows the MDN search row first (Enter opens the
  template URL in the default browser; secondary action copies the search link) and up to 6 live
  suggestions from `suggestionUrl` when **Search suggestions** is enabled in Settings.
- Typing just `mdn` shows the hint row “MDN — type to search” instead of searching an empty query.
- The engine is a URL-template provider: the host builds the row and preview card itself and does
  **not** scrape result pages or call your plugin process for these queries. Your plugin can still
  answer normal queries via the JSON-RPC protocol as before.
- Plugin engines are read-only in Settings and follow the plugin's enable/disable toggle on the
  Plugins tab. If two plugins declare the same keyword, the first in plugin-id order wins; a
  keyword colliding with a built-in engine, custom engine or query keyword makes the manifest
  invalid (shown as **Invalid** with the reason) and the plugin is not loaded.
- Removing the `searchEngine` block (or uninstalling/disabling the plugin) removes the engine from
  the catalog on the next reload/launch.

---



## 5. Protocol reference

### `initialize`

Host → plugin:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "initialize",
  "params": {
    "protocolVersion": 1,
    "pluginId": "stocks",
    "hostVersion": "0.1.0",
    "dataDir": "C:\\Users\\you\\AppData\\Roaming\\Sift\\plugin-data\\stocks"
  }
}
```

Plugin → host:

```json
{ "jsonrpc": "2.0", "id": 1, "result": { "ok": true, "name": "Stocks", "categories": ["stock"] } }
```

`dataDir` is an absolute, writable, per-plugin directory the plugin can use for caches/state. The
host creates it before calling `initialize`.

### `query`

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "query",
  "params": { "requestId": 42, "raw": "$NVDA", "limit": 12 }
}
```

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "result": { "items": [ { "…": "one ResultItem per result (see §6)" } ] }
}
```

- `raw` is the **exact** text the user typed (query operators and filters included).
- `limit` is the maximum number of items the host wants.
- Return `{ "items": [] }` when the query does not apply — normal search then continues with other
  providers.
- Every item id **must** start with `"<plugin-id>:"` (e.g. `stocks:NVDA`). The host drops and logs
  items that don't. `item.provider` defaults to `<plugin-id>` when missing.
- A plugin owns text matching: the host never re-filters plugin items by the raw text, so a `$NVDA`
  query works even though `$NVDA` never appears in the result title.

### `preview`

Called only when an item's inline `preview` is `none`/`deferred`.

```json
{
  "jsonrpc": "2.0",
  "id": 3,
  "method": "preview",
  "params": { "itemId": "stocks:NVDA", "item": { "…": "the ResultItem" } }
}
```

```json
{ "jsonrpc": "2.0", "id": 3, "result": { "preview": { "type": "stock", "…": "a PreviewData" } } }
```

### `action`

Called for `ActionKind::Custom` actions owned by the plugin.

```json
{
  "jsonrpc": "2.0",
  "id": 4,
  "method": "action",
  "params": { "itemId": "stocks:NVDA", "actionId": "stocks:NVDA:watchlist-add", "item": { "…": "the ResultItem" } }
}
```

```json
{
  "jsonrpc": "2.0",
  "id": 4,
  "result": { "outcome": { "status": "executed", "message": "Added NVDA to Watchlist", "dismissOverlay": false } }
}
```

Parameterised custom actions may also receive an optional `input` JSON value (object, array,
string, …) forwarded by the host from `perform_action`'s `input` argument — for example an
inline editor's form values. Omit or `null` `input` when the action takes no arguments; older
hosts never send the key.

```json
{
  "jsonrpc": "2.0",
  "id": 5,
  "method": "action",
  "params": {
    "itemId": "stocks:NVDA",
    "actionId": "stocks:NVDA:position-edit",
    "item": { "…": "the ResultItem" },
    "input": { "shares": 10.5, "avgCost": 120.5, "note": "Core holding" }
  }
}
```

### `shutdown`

```json
{ "jsonrpc": "2.0", "id": 5, "method": "shutdown", "params": {} }
```

```json
{ "jsonrpc": "2.0", "id": 5, "result": { "ok": true } }
```

Reply then exit. The host kills the process after a short grace period if it does not exit.

Errors use the standard JSON-RPC shape: `{"jsonrpc":"2.0","id":N,"error":{"code":…,"message":"…"}}`.
An error on `query` simply yields no results for that request (and may mark the plugin failed).

---

## 6. Result model reference

All field names are **camelCase** and mirror `crates/sift-core/src/model.rs`. `type` fields are
serde **tags** (the `type` key selects the variant).

### `ResultItem`

```jsonc
{
  "id": "stocks:NVDA",          // string, MUST be "<plugin-id>:…"
  "title": "NVDA · $123.45",    // string
  "subtitle": "NVIDIA · +2.31", // string, optional
  "category": "other",          // one of the ResultCategory strings below
  "icon": { "type": "symbol", "name": "chart" },
  "iconState": { "tone": "positive", "direction": "up", "label": "+2.31 (+1.91%)" }, // optional live state
  "score": 0.96,                // number (f32); higher ranks first
  "provider": "stocks",         // defaults to the plugin id when empty
  "badge": "Stock",             // optional short badge, e.g. "Top Hit"
  "actions": [ /* ResultAction… */ ],
  "preview": { "type": "text", "…": "PreviewData" },
  "snippet": "…",               // optional content-match snippet
  "metadata": { "symbol": "NVDA" } // optional string→string map (filtering/rendering hints)
}
```

`category` is a `ResultCategory` string: `application`, `systemSetting`, `file`, `folder`,
`document`, `calculation`, `unitConversion`, `currencyConversion`, `dictionary`, `webSearch`,
`contact`, `email`, `calendarEvent`, `reminder`, `note`, `message`, `music`, `clipboard`,
`quickKey`, `command`, `snippet`, `window`, `browserTab`, `other`. Use `other` for generic plugins;
unknown future categories are accepted (the host does not hard-code them).

### `IconRef` (tagged by `type`)

```jsonc
{ "type": "app",     "path": "C:\\…\\app.exe" }
{ "type": "file",    "path": "C:\\…\\file.png" }
{ "type": "symbol",  "name": "chart" }          // resolved by the frontend icon map
{ "type": "dataUrl", "dataUrl": "data:image/png;base64,…" }
```

### `IconState` (optional live icon state)

`ResultItem.iconState` is an optional, backward-compatible annotation that makes the result's icon
tile show **live state** instead of static artwork. Omit it (or send `null`) for the default static
treatment — existing plugins and older payloads are unaffected. Any plugin can attach it to any
result; the overlay tints the tile with the semantic tone, draws a small corner state badge with a
non-color cue, and exposes the label to screen readers/tooltips.

```jsonc
{
  "iconState": {
    "tone": "positive",          // "positive" | "negative" | "neutral" | "warning" | "stale"
    "direction": "up",           // optional: "up" | "down" | "flat"
    "label": "+2.31 (+1.91%)"    // optional short label for tooltips / accessibility
  }
}
```

| Tone | Meaning | Badge (non-color cue) | Typical tile |
| --- | --- | --- | --- |
| `positive` | Good news / rising / on | ▲ up arrow (or direction) | green tint |
| `negative` | Bad news / falling / off | ▼ down arrow (or direction) | red tint |
| `neutral` | Unchanged / idle / informational | − flat mark (or direction) | slate tint |
| `warning` | Needs attention (e.g. muted audio) | ! warning mark | amber tint |
| `stale` | Data from a stale/offline cache | ◷ clock | muted amber tint |

- `direction` refines the badge (up/down/flat arrow) and is announced with the tone; `stale` and
  `warning` always show their clock / warning mark.
- `label` is a short human-readable detail such as `-6.51 (-4.60%)` or `Muted`; it is included in
  the accessible name (`Negative, falling: -6.51 (-4.60%)`) and tooltip.
- Built-in stock rows (`category: "stock"`) render dedicated positive/negative/flat/stale tile
  variants; other categories receive a tinted ring + corner badge over their regular icon.
- State must describe real, current data from your provider. Unknown tone strings are rejected by
  the host schema — stick to the five tones above.

Rust SDK snippet (the `with_icon_state` helper is re-exported by `sift_plugin_sdk`):

```rust
use sift_plugin_sdk::{
    symbol_icon, with_icon_state, IconDirection, IconState, ResultCategory, ResultItem,
};

let item = with_icon_state(
    ResultItem::new(
        "myp:usage",
        "Storage 82% full",
        ResultCategory::Other,
        symbol_icon("sparkle"),
        0.9,
        "myp",
    ),
    IconState::warning()
        .with_direction(IconDirection::Flat)
        .with_label("82% used"),
);
```

Or, using the `ResultItem` builder: `.with_icon_state(IconState::positive().with_direction(IconDirection::Up))`.
For a raw JSON payload (any language), add the `iconState` object shown above next to `icon`.

### `ResultAction`

```jsonc
{
  "id": "stocks:NVDA:open",
  "title": "Open in Yahoo Finance",
  "kind": { "type": "openUrl", "url": "https://finance.yahoo.com/quote/NVDA" },
  "shortcut": "⌘1",     // optional display hint
  "isPrimary": true     // the Enter/primary action
}
```

`kind` is an `ActionKind` (tagged by `type`):

```jsonc
{ "type": "open" }                                   // open a file-backed result
{ "type": "openWith", "application": "C:\\…\\app.exe" }
{ "type": "revealInExplorer" }
{ "type": "copyText", "text": "NVDA $123.45" }
{ "type": "openUrl", "url": "https://…" }
{ "type": "runCommand", "program": "cmd.exe", "args": ["/c", "…"] }
{ "type": "custom", "handler": "any-string" }        // routed to your `action` RPC
```

### `PreviewData` (tagged by `type`)

```jsonc
{ "type": "none" }
{ "type": "text", "title": "…", "body": "…", "language": "rust" }
{ "type": "file", "path": "…", "kind": "pdf", "sizeBytes": 1234, "modifiedUnix": 1700000000 }
{ "type": "url", "url": "https://…", "title": "…" }
{ "type": "calculation", "expression": "6*7", "result": "42" }
{ "type": "deferred", "previewId": "stocks:NVDA" }   // host calls your `preview` RPC
{ "type": "error", "message": "…" }
```

### `ActionOutcome`

```jsonc
{ "status": "executed", "message": "…", "dismissOverlay": false }
```

`status` is `"executed" | "stub" | "failed"`; `message` is optional; `dismissOverlay` controls
whether the overlay closes after the action.

---

## 7. Action routing

- **Native kinds** (`open`, `openWith`, `revealInExplorer`, `copyText`, `openUrl`, `runCommand`)
  on plugin items are executed **by the host** — no RPC needed.
- **`Custom` actions** are routed to the owning plugin's `action` RPC with the full item and the
  optional `input` JSON passed to `perform_action` (useful for dialog/form values).
- `open` / `openWith` / `revealInExplorer` require the item to be **file-backed** — set
  `metadata.path` to a real path. They are rejected otherwise.
- `runCommand` is **rejected for plugin items in v1** (security).
- `copyText` and `openUrl` always work.

The host remembers the items each plugin returned for a recent query and uses them to resolve the
action, so you don't need any persistent registry.

---

## 8. Previews

Prefer shipping the preview **inline** in each `ResultItem` (`preview` field) — it renders with zero
extra round-trips. The host only calls your `preview` RPC when an item's inline preview is
`none`/`deferred`. A `deferred` preview is useful when building the preview is expensive and should
only happen for the highlighted result.

---

## 9. Permissions & security

- Plugins run **as the current user, with no sandbox in v1**. A plugin can do anything the user can.
  **Only install plugins you trust.**
- `permissions` in `plugin.json` are **informational**: they are shown as chips in Settings so users
  can see what a plugin claims to need, but they are not enforced yet.
- `runCommand` actions from plugins are refused; native `open`/`openWith`/`revealInExplorer` require
  a file-backed result.
- Keep `entry` inside the plugin folder (the host rejects `..` paths) and treat a plugin folder as
  code you chose to run.

---

## 10. Performance & caching

The search path is latency-sensitive. Plugins are queried on **every keystroke** (debounced), so:

- Target **< 150 ms** per cached query; the host's hard timeout is your manifest `timeoutMs`
  (default 1500 ms, max 5000 ms). A plugin that misses the deadline yields no results for that
  query and never blocks other providers.
- **Cache aggressively** in your process. Your per-plugin `dataDir` (from `initialize`) is the place
  for anything you want to persist across restarts.
- Do network/disk work only when a query actually matches, and cap your concurrency to one in-flight
  fetch at a time. Serve stale cached data (flagged as such) rather than nothing while offline.
- Don't buffer stdout: flush after every response line. Keep responses small — return only the
  `limit` items requested.
- Close stdin cleanly on `shutdown`/EOF so the host doesn't have to kill you.

---

## 11. Debugging

- Plugin **stderr** is captured into `%APPDATA%\Sift\logs\sift.log` under the
  `sift_plugins` target; the host logs discovery, spawn, timeouts, crashes and dropped items
  there too.
- `SIFT_PLUGINS_DIR` (see [§3](#3-installing-a-plugin)) points the host at a dev folder.
- You can test a plugin standalone by piping NDJSON lines into its executable and checking the
  responses, e.g.:

  ```powershell
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"hello","hostVersion":"0.1.0","dataDir":"C:\\temp"}}' | .\sift-plugin-hello.exe
  ```

- `SIFT_ACTIONS_DRY_RUN=1` makes built-in actions log instead of executing (does not affect
  plugin `Custom` actions).

---

## 12. Sharing & publishing

A plugin is just a folder. To share it, zip the folder (manifest + executable + assets) and tell
users to extract it to `%APPDATA%\Sift\plugins\<id>\` and hit **Reload** in Settings. There is
no signing/verification or package registry in v1 — trust is manual.

---

## 13. FAQ

**Do I have to use Rust?** No. The protocol is JSON-RPC over stdio; any language works. See
[§14](#14-language-agnostic-minimal-example-python).

**Can a plugin add new result categories/previews?** Plugin *items* use the shared result model.
New `ResultCategory`/`PreviewData` variants are added in the core model (and deserialize
generically), so existing plugins keep working when new variants land — but a plugin can only emit
variants the host knows how to render. For most plugins `other` + `text`/`url` previews are plenty.

**Why isn't my plugin showing?** Check Settings → Plugins for a status/error. Common causes: invalid
manifest (bad id/version/entry), `entry` not present, plugin id duplicated by another folder, or the
plugin is disabled (toggle it back on).

**My plugin keeps restarting.** It is crashing (or timing out) — read the `sift_plugins` lines
in the log. The host restarts with exponential backoff (capped at 60 s).

**Does my plugin block search?** No. It runs out of process; its query is bounded by `timeoutMs`.
A slow plugin contributes nothing for that query instead of stalling the UI.

---

## 14. Language-agnostic minimal example (Python)

A minimal plugin that answers `ping` with one result, no SDK required:

```python
import json, sys

def respond(req, result=None, error=None):
    msg = {"jsonrpc": "2.0", "id": req.get("id")}
    if error:
        msg["error"] = {"code": -32603, "message": error}
    else:
        msg["result"] = result
    print(json.dumps(msg), flush=True)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
    except json.JSONDecodeError:
        continue
    m = req.get("method")
    if m == "initialize":
        respond(req, {"ok": True, "name": "Ping", "categories": ["other"]})
    elif m == "query":
        raw = req.get("params", {}).get("raw", "")
        if raw.strip().lower() == "ping":
            respond(req, {"items": [{
                "id": "ping:pong",
                "title": "Pong!",
                "subtitle": "A Python plugin",
                "category": "other",
                "icon": {"type": "symbol", "name": "sparkle"},
                "score": 0.9,
                "provider": "ping",
                "actions": [{
                    "id": "ping:pong:copy",
                    "title": "Copy",
                    "kind": {"type": "copyText", "text": "Pong!"},
                    "isPrimary": False,
                }],
                "preview": {"type": "text", "title": "Pong!", "body": "From Python."},
            }]})
        else:
            respond(req, {"items": []})
    elif m == "preview":
        respond(req, {"preview": {"type": "text", "title": "Pong!", "body": "Resolved."}})
    elif m == "action":
        respond(req, {"outcome": {"status": "executed", "message": "done", "dismissOverlay": False}})
    elif m == "shutdown":
        respond(req, {"ok": True})
        break
```

Install it with a `plugin.json` whose `entry` is a small wrapper that runs
`python "<folder>\ping.py"` (e.g. a `.cmd` shim on Windows), drop it into
`%APPDATA%\Sift\plugins\ping\`, and Reload.
