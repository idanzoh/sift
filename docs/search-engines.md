# Search engine providers

Web search engines are first-class providers in Sift. A single data-driven catalog
(`crates/sift-core/src/search_engines.rs`) holds the shipped built-ins, user-defined custom
engines and engines contributed by plugins. Each engine has a stable id, display label,
keyword/bang aliases, a search URL template, an optional suggestion endpoint, a brand tint for its
monogram tile and a short description.

Sift builds keyword-scoped search rows, live suggestions and a preview card from this
catalog. It **never scrapes search result pages** (no Google/Bing HTML parsing): rows open the
engine's own results page in your default browser. The only network traffic is the autocomplete
request to the selected engine's public suggestion endpoint when suggestions are enabled (query
text only, cached locally for 10 minutes, stripped in offline mode).

## Built-in engines

| Engine | Keyword / bang aliases | Search URL template | Suggestions |
| --- | --- | --- | --- |
| Google | `g`, `google` (`!g`, `!google`) | `https://www.google.com/search?q={query}` | Google Suggest |
| Bing *(default)* | `bing` | `https://www.bing.com/search?q={query}` | Bing OpenSearch (`osjson.aspx`) |
| DuckDuckGo | `ddg`, `duckduckgo`, `duck` | `https://duckduckgo.com/?q={query}` | DuckDuckGo autocomplete |
| Brave | `brave` | `https://search.brave.com/search?q={query}` | Brave suggest API |
| Startpage | `startpage` | `https://www.startpage.com/sp/search?query={query}` | — |
| Ecosia | `ecosia` | `https://www.ecosia.org/search?q={query}` | — |
| Yahoo | `yahoo` | `https://search.yahoo.com/search?p={query}` | — |
| Yandex | `yandex` | `https://yandex.com/search/?text={query}` | — |
| Wikipedia | `w`, `wiki`, `wikipedia` | `https://en.wikipedia.org/w/index.php?search={query}` | Wikipedia OpenSearch API |
| YouTube | `yt`, `youtube` | `https://www.youtube.com/results?search_query={query}` | Google suggest (`ds=yt`) |
| GitHub | `gh`, `github` | `https://github.com/search?q={query}` | — |
| Stack Overflow | `so`, `stackoverflow` | `https://stackoverflow.com/search?q={query}` | — |

Tiles are brand-tinted monogram tiles (engine initial on a soft colour gradient) — no third-party
trademarked logo artwork is bundled. Defaults: Bing is the default engine, all 12 built-ins are
enabled, live suggestions are **off** (privacy-first), Wikipedia cards are **on**. The legacy
`WebEngine` enum (`google`/`bing`/`duckduckgo`/`brave`) still parses/serializes old `web.json`
files and `SIFT_SEARCH_ENGINE` values.

## Query behaviour

- **Plain queries** (`weather tel aviv`) keep the default-engine fallback row
  (“Search the web for …”, Enter opens the search URL), up to 6 suggestions from the default
  engine when suggestions are on, and cached Wikipedia cards when enabled.
- **Keyword / bang queries** — a leading keyword or bang switches the engine for that query:

  | Input | Row | Opens |
  | --- | --- | --- |
  | `g rust async` | “Search Google for “rust async”” | `https://www.google.com/search?q=rust+async` |
  | `!g rust async` | same, subtitle shows `!g` | same URL |
  | `yt lofi` | “Search YouTube for “lofi”” | `https://www.youtube.com/results?search_query=lofi` |
  | `gh sift-kit` | “Search GitHub for “sift-kit”” | `https://github.com/search?q=sift-kit` |
  | `so rust async fn` | “Search Stack Overflow for …” | `https://stackoverflow.com/search?q=rust+async+fn` |
  | `w rust language` | “Search Wikipedia for …” | `https://en.wikipedia.org/w/index.php?search=rust+language` |

  The engine's search row comes first (Enter opens it in the default browser) followed by up to 6
  live suggestions from **that** engine when suggestions are enabled; suggestions are cached per
  engine + query, so Google's cache is never shown for Bing. There is never a duplicate
  default-engine fallback row in the same result list. Keyword matching is case-insensitive on
  the first whitespace-delimited token only; a quoted first token (`"g force"`) or a keyword later
  in the query is plain text. Explicit keyword queries are not hidden by the plain-query
  `showWebFallback` setting. A disabled engine's keyword falls through to a normal plain query.
- **Keyword-only input** (`g`, `!yt`, `g `) shows a short hint row — “Google — type to search”
  with subtitle “Type a query after g to search Google” — with no open action, so an empty query
  is never sent to an engine.
- **Row actions**: primary Open in browser (`Enter`), secondary **Copy search link**.
- **Preview card** (`PreviewData::SearchEngine`, rendered by `src/overlay/EngineCard.tsx`):
  monogram tile + engine name, keyword/bang chips, the query and resolved URL, an
  “Open in <engine>” primary button, Copy search link, and up to 4 other enabled engines in
  catalog order as one-click switch buttons (opens the same query in that engine via the default
  browser). Hint rows get a card explaining the keyword instead.
- Direct URL / domain detection and blocked-scheme refusal are unchanged.

URL templates use `{query}` or `%s`; every placeholder is replaced in a single pass with the
URL-encoded query (spaces → `+`, `&` → `%26`, UTF-8 bytes percent-encoded, so `café` →
`caf%C3%A9`). Query text that itself looks like a placeholder is encoded, never re-substituted.

## Engine tiles

`EngineTile` (`src/lib/icons.tsx`) renders the engine's initial (or up to 2-character custom
initial) on a brand-tinted rounded tile with a soft highlight — the same monogram approach used by
the stock tile. Result rows, the preview card, quick-switch buttons and Settings all share it.

## Settings → Search engines

The Settings tab (HyperGlass visual language, `src/settings/SettingsApp.tsx`, styles in
`src/styles/engines.css`) provides:

- **Default search engine** picker (enabled engines).
- **Search suggestions** and **Wikipedia cards** toggles (replacing the hidden `web.json` knobs).
- **Engines** list in catalog order: tile, name, Default / Custom / Plugin / Off tags, keywords
  and description; enable/disable switch; move up/down for built-ins and custom engines. Plugin
  engines are read-only and follow their plugin's enabled state.
- **Custom engines**: add, edit and delete with name, keyword, search URL (`{query}` or `%s`
  required), optional suggestion URL, tile colour and optional 1–2 character initial. Validation
  errors from the backend are shown inline in the form:
  - keyword must be 1–16 lowercase ASCII letters/digits starting with a letter;
  - keywords must be unique across custom engines and cannot collide with any built-in engine
    keyword, a plugin engine keyword, or Sift's query syntax keywords (`kind`, `date`,
    `size`, `in`, `and`/`or`/`not`, …);
  - IDs are generated as `custom:<slug>` and stay stable across edits;
  - URL templates must be `http(s)://` and contain `{query}` or `%s`;
  - tile colours must be `#RGB`/`#RRGGBB`; initials 1–2 alphanumerics.
- **Reset to defaults** restores Bing, all built-ins enabled, suggestions off, Wikipedia cards
  on, no custom engines, default order.

Changes are persisted immediately and apply to the next query without restarting: the web provider
reads `AppConfig.search_engines` from the per-query `ProviderContext`, and the Settings commands
emit `config://changed`.

### IPC commands (typed, no free-form string payloads)

| Command | Payload | Result |
| --- | --- | --- |
| `list_search_engines` | — | `SearchEngineCatalog` (ordered `engines` with `source`/`enabled`/`isDefault`/`readOnly`, effective `defaultEngine`/`suggestions`/`wikipedia`, normalised `config`) |
| `set_search_engines` | `{ config: SearchEnginesConfig }` | `SearchEngineCatalog` (or validation error string) |
| `open_url` | `{ url }` | Opens an `http(s)`/`mailto` link in the default browser (used by preview quick-switch buttons) |

## Configuration (added in config v4, current schema v5) and migration

`AppConfig.search_engines` (`SearchEnginesConfig`, camelCase JSON):

```json
{
  "version": 5,
  "searchEngines": {
    "defaultEngine": "bing",
    "suggestions": false,
    "wikipedia": true,
    "disabled": [],
    "order": ["google", "bing", "duckduckgo", "brave", "startpage", "ecosia", "yahoo", "yandex", "wikipedia", "youtube", "github", "stackoverflow"],
    "custom": [
      {
        "id": "custom:mdn",
        "name": "MDN Web Docs",
        "keyword": "mdn",
        "searchUrl": "https://developer.mozilla.org/en-US/search?q=%s",
        "suggestUrl": null,
        "color": "#1B1B1B",
        "initial": "M"
      }
    ]
  }
}
```

`CONFIG_VERSION` is now **5**. Migration ladder:

- v0 → v1: schema stamp.
- v1 → v2: `search`/`indexing` knobs added with defaults.
- v2 → v3: `plugins` section added with defaults.
- **v3 → v4**: `searchEngines` section added. During `ConfigStore::load`, when the file is older
  than v4 and has no `searchEngines` key, the loader reads a sibling `web.json` (the pre-v4
  provider file) best-effort and migrates `engine` (`google`/`g`, `bing`, `duckduckgo`/`ddg`/`duck`,
  `brave` → catalog id), `suggestions` and `wikipedia`; a missing/corrupt/unknown `web.json` is
  ignored and defaults apply.
- **v4 → v5**: `appearance.openAt` added (`activeDisplay` | `nearPointer` | `lastPosition`, default
  `activeDisplay` = previous behavior) for Settings → Sift → "Open Sift at"; existing
  appearance/search/engine/plugin settings are preserved and invalid values fall back to
  `activeDisplay`.

The migrated config is written back atomically at the current version (v5).

Runtime environment overrides remain honoured and win over config values:
`SIFT_SEARCH_ENGINE` (legacy names or any built-in keyword/id) overrides the default engine,
`SIFT_WEB_SUGGESTIONS` (`1/true/yes/on`) overrides the suggestions toggle. The Settings tab
shows an “Env override active” note when the effective default differs from the saved picker.
`SIFT_OFFLINE=1` keeps the provider fully local (no suggestion fetches).

`AppConfig::sanitize` normalises the section on every load/save: lowercases keywords, assigns
generated custom ids, normalises colours/initials, keeps `order` covering built-ins + custom
engines (appending new custom engines), prunes unknown ids, and drops duplicate disabled entries.
If the configured default engine is disabled or missing, resolution falls back to the first
enabled engine in catalog order (or no engine row when every engine is disabled).

## Plugin-contributed engines

A plugin manifest can add an optional `searchEngine` block (`manifestVersion` stays 1):

```json
"searchEngine": {
  "keyword": "mdn",
  "urlTemplate": "https://developer.mozilla.org/en-US/search?q={query}",
  "suggestionUrl": "https://developer.mozilla.org/suggest?q={query}",
  "color": "#1B1B1B"
}
```

The engine is registered as `plugin:<plugin-id>` with the manifest `name` as label, labeled
“Plugin” and read-only in Settings; it follows the plugin's enabled/disabled state (disabling or
removing the plugin removes the engine). Validation in `PluginManifest::validate` rejects invalid
keywords, keywords reserved by Sift's query syntax, keywords already used by a built-in
engine, and invalid URL templates / suggestion URLs / colours (the plugin shows as **Invalid** with
the reason). Two plugins claiming the same keyword resolve by plugin-id order (first wins); a
custom engine cannot be saved with a keyword owned by an enabled plugin engine. See
[plugin-development.md](plugin-development.md#search-engine-plugins) for the full manifest
reference.

## Tests

- `crates/sift-core/src/search_engines.rs` — built-in catalog/keywords/URLs, encoding and
  template substitution, keyword validation/reserved words, custom validation (duplicates, built-in
  and plugin collisions, URL/colour/initial/name errors), ordering/enable-disable/default fallback,
  plugin engine registration + collision precedence, catalog snapshot, env override helper,
  quick-switch targets.
- `crates/sift-core/src/config.rs` — v3 → v4 migration with/without legacy `web.json`,
  v4 → v5 migration (`appearance.openAt`), corrupt/unknown legacy values, round-trip/sanitisation
  of `searchEngines` and `openAt`.
- `crates/sift-core/src/model.rs` — `PreviewData::SearchEngine` camelCase serialization.
- `crates/sift-providers/src/web.rs` — keyword/bang routing, hint rows, no duplicate default
  row, URL encoding, disabled-engine fallthrough, custom + plugin engine queries, per-engine
  suggestion cache isolation and 6-item cap, preview switch list, enable/order config, legacy
  `WebSettings` adapter, existing fallback/URL/Wikipedia/suggestion tests.
- `crates/sift-plugins/src/manifest.rs` — optional `searchEngine` parsing/validation and
  unchanged manifests without the block.
- `src-tauri/src/commands.rs` — search engine save validation, normalized catalog shape, stale or
  disabled default fallback.
