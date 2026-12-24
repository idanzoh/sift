# Stocks — Sift plugin

First-party Sift plugin that answers dollar-prefixed ticker queries with live stock quotes,
a persistent **watchlist**, and **portfolio positions** with live P/L — all rendered in the
overlay's glass preview card.

```
$NVDA            → NVDA · $134.93   NVIDIA Corporation · -6.51 (-4.60%)
$aapl            → AAPL · $341.54   Apple Inc. · -0.47 (-0.14%)
$MSFT stock      → MSFT · $458.91   Microsoft Corporation · +0.15 (+0.03%)
$BRK.B           → BRK-B · $584.17  Berkshire Hathaway Inc. · +6.43 (+1.11%)
$SAP.DE price    → SAP.DE · €187.48 SAP SE · -2.68 (-1.41%)
$watchlist       → your watched tickers as live quote rows (aliases $watch, $wl)
$portfolio       → positions + totals card (aliases $positions, $pos, $port, $holdings)
$pos NVDA 10 @ 120.50 → saves/updates a position and shows its live quote
```

Only the dollar-prefixed forms trigger the plugin. Plain `NVDA`, `$100 to EUR`, `$NVDA EUR` or
anything else returns no items so regular Sift search, calculators and web fallbacks keep
handling those queries. One optional trailing qualifier is accepted on a quote: `stock`, `stocks`,
`price`, `quote`, `share`, `shares`, `chart` (before or after the ticker, e.g. `$NVDA stock`).

## Install

Requires Rust (stable) on the build machine. From the repo root in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-stocks-plugin.ps1
```

The script builds this crate in release mode and copies `sift-plugin-stocks.exe` plus
`plugin.json` into `%APPDATA%\Sift\plugins\stocks\`. Options:

| Parameter | Meaning |
|---|---|
| `-PluginsDir <dir>` | Install to another plugins root (default: `%SIFT_PLUGINS_DIR%` first entry, else `%SIFT_DATA_DIR%\plugins`, else `%APPDATA%\Sift\plugins`) |
| `-SkipBuild` | Reuse the already built release exe |
| `-TargetDir <dir>` | Build into a specific `CARGO_TARGET_DIR` |

Manual install:

```powershell
cd plugins\stocks
cargo build --release
New-Item -ItemType Directory -Force "$env:APPDATA\Sift\plugins\stocks" | Out-Null
Copy-Item target\release\sift-plugin-stocks.exe "$env:APPDATA\Sift\plugins\stocks\"
Copy-Item plugin.json "$env:APPDATA\Sift\plugins\stocks\"
```

Sift discovers `<data-dir>\plugins\stocks\plugin.json` and spawns the executable. Enable or
disable it from Settings → Plugins.

## Manifest (`plugin.json`)

```json
{
  "manifestVersion": 1,
  "id": "stocks",
  "name": "Stocks",
  "version": "0.1.0",
  "description": "Live stock quotes, watchlist and portfolio positions for $TICKER queries",
  "author": "Sift",
  "entry": "sift-plugin-stocks.exe",
  "args": [],
  "categories": ["stock"],
  "permissions": ["network"],
  "timeoutMs": 1500
}
```

`permissions: ["network"]` is accurate: the plugin calls Yahoo Finance over HTTPS for uncached
tickers only. It stores its quote cache, watchlist and positions in `dataDir`.

## Queries

| Query | Result |
|---|---|
| `$NVDA`, `$nvda price`, `$BRK.B stock` | One live quote row (`stocks:<SYMBOL>`, score 0.96). When the symbol is held, the card adds a **Your position** section (shares, avg cost, market value, total P/L $ and %, day P/L, cost basis). When watched, the row/card shows a star and watchlist count. |
| `$watchlist`, `$watch`, `$wl` | Watched symbols in saved order as live quote rows (score 0.90, top hit = first symbol). Each row/card offers **Remove from Watchlist**, and **Move Up / Move Down** where applicable; cards also offer Add/Edit Position. When empty: a friendly *Your watchlist is empty* row with instructions, not a dead end. |
| `$portfolio`, `$positions`, `$pos`, `$port`, `$holdings` | Top hit is the portfolio summary row (`stocks:portfolio:summary`, score 0.97) rendered as a Portfolio card: market value, day change, total P/L, cost basis per currency, plus an **Add Position** button. Remaining rows are positions (`stocks:position:<SYMBOL>`, score 0.90) showing symbol, shares, market value, total P/L ($ and %) and day P/L; row preview is the symbol's quote card with its position section and Edit/Remove buttons. Empty state still shows the card with **Add Position** and the `$pos` syntax hint. |
| `$pos NVDA 10 @ 120.50` | Validates and saves/upserts the position (fractional shares allowed), then returns the symbol's quote card with the saved position. Also accepts `$position …`, `$pos NVDA 10 120.50`, `$pos NVDA 10@120.50`, currency symbols (`@ $120.50`) and thousands separators. Invalid values return a friendly **Invalid position** row and save nothing. |
| `$pos NVDA` | Shows the NVDA quote/position item (view `position`) so you can add or edit it from the card. |

Editor flow (mouse or keyboard): **Add Position** / **Add NVDA Position** / **Edit Position**
buttons in the card (or Enter on an add/edit action) open a compact glass dialog rendered by the
overlay. Ticker (add only), shares, average cost and optional note are validated inline;
**Enter** saves, **Esc** cancels without closing the overlay, and **Remove** deletes a held
position. Saving calls the plugin's `action` RPC with an `input` object, so the plugin stays the
single owner of the data.

## Storage (`<dataDir>`, default `%APPDATA%\Sift\plugin-data\stocks\`)

| File | Schema |
|---|---|
| `watchlist.json` | `{ "version": 1, "updatedAt": 1766…, "items": [ { "symbol": "NVDA", "addedAt": 1766… } ] }` — ordered, uppercase, unique; max 50 symbols. |
| `positions.json` | `{ "version": 1, "updatedAt": 1766…, "positions": [ { "symbol": "NVDA", "shares": 10.5, "avgCost": 120.5, "note": "Core", "currency": "USD", "updatedAt": 1766… } ] }` — unique per symbol, max 50; `note` and `currency` omitted when absent. |
| `quotes-cache.json` | Quote cache (see Caching). |

- **Atomic writes**: every save writes a sibling `*.json.tmp` file and renames it over the
  target; a failed save rolls the in-memory mutation back and returns a failed outcome.
- **Validation**: tickers are normalized with the same rules as `$TICKER` (`NVDA`, `BRK.B`,
  `7203.T`, optional leading `$`); shares and average cost must be finite and greater than zero
  (up to 10^12); notes are trimmed to 80 characters.
- **Corruption / unknown schema**: an unreadable file or a future `version` is renamed to
  `<name>.corrupt-<unix>` and the plugin starts from safe defaults. A diagnostic is logged to
  stderr and surfaced in the empty-state row/card (and in metadata as `diagnostic`) until the
  next successful save. Individual invalid or duplicate entries are skipped with a diagnostic.
- Positions remember the listing currency learned from a live/stale quote (`positionCurrency`),
  so a position saved offline groups correctly once its quote resolves.

## P/L rules

Raw numbers stay in metadata (`position*` keys as decimal strings); formatting rounds only for
display. Mirrored in `src/lib/stock.ts`.

| Metric | Rule |
|---|---|
| Cost basis | `shares × avgCost` |
| Market value | `shares × price` (only when a quote exists; never invented) |
| Total P/L | `market value − cost basis`; total P/L % = `total P/L ÷ cost basis × 100` |
| Day P/L | `shares × quote.change` (change from previous close); day P/L % = `day P/L ÷ (shares × previousClose) × 100` |
| Fractional shares | supported throughout (e.g. `0.5` shares) |
| Rounding | money `$`/`€`/`£`/`CODE` to 2 decimals for P/L; shares up to 4 decimals with trailing zeros trimmed; percents to 2 decimals; sign decided on the displayed rounded value (`+$0.00` never appears) |
| Multi-currency | positions are grouped by currency (`USD`, `EUR`, …). Totals are computed **per currency and never summed across currencies**; the `$portfolio` headline says `N currencies` and the card shows one section per currency. |
| Unpriced positions | shown with shares/avg cost/cost basis and "quote unavailable"; excluded from market value and P/L totals, counted in `unpricedCount`, and the card states "Totals cover X of Y positions". Positions with no known currency group under `Currency unknown`. |
| Stale quotes | served inside the 24 h window with `stale: true`; the card/rows mark them cached. |

## Protocol (plugin contract v1)

The plugin is a child process speaking newline-delimited JSON-RPC 2.0 over stdin/stdout (UTF-8,
one JSON object per line, flushed after every line). Diagnostics go to stderr. The request
budget is 1250 ms worst case, inside the manifest's `timeoutMs: 1500`.

| Method | Result |
|---|---|
| `initialize` `{protocolVersion, pluginId, hostVersion, dataDir}` | `{ok: true, name: "Stocks", version: "0.1.0", categories: ["stock"]}`. Attaches `dataDir` for the quote cache, watchlist and positions. |
| `query` `{requestId, raw, limit}` | `{items: [ResultItem]}` — quote list/position rows/summary or `[]` when the query does not apply. `limit: 0` returns `[]`; list queries respect `limit` while totals/counts cover the whole list. |
| `preview` `{itemId, item}` | `{preview: PreviewData}` — echoes `item.preview` (items carry their preview inline); falls back to cached quote preview or `{"type": "none"}`. |
| `action` `{itemId, actionId, item, input?}` | `{outcome: {status, message?, dismissOverlay: false}}`. Native actions (`openUrl`/`copyText`) run in the host and answer `stub` if called anyway. Custom watchlist/position actions mutate the store and answer `executed`/`failed`. `input` carries dialog form values for position add/edit/remove. |
| `shutdown` `{}` | `{ok: true}` then exits with code 0. Closing stdin also exits cleanly. |

Unknown methods return JSON-RPC error `-32601`, bad params `-32602`, unparsable frames `-32700`.

### Custom actions

| Action id suffix | Input | Effect |
|---|---|---|
| `stocks:<SYM>:watchlist-add` | — | Append `<SYM>` to the watchlist (idempotent). |
| `stocks:<SYM>:watchlist-remove` | — | Remove `<SYM>` from the watchlist. |
| `stocks:<SYM>:watchlist-up` / `watchlist-down` | — | Move `<SYM>` one place earlier/later; persisted. |
| `stocks:<SYM>:position-add` / `position-edit` | `{symbol, shares, avgCost, note?}` | Validate and upsert a position. From the editor, `symbol` can come from input (summary card) or the item; the dialog always sends the full form. |
| `stocks:<SYM>:position-remove` | `{symbol?}` | Delete the position. |

Action labels reflect state: `Add NVDA to Watchlist` ↔ `Remove from Watchlist`,
`Add Position` ↔ `Edit Position` (+ `Remove Position`, `Move Up`/`Move Down` on watchlist rows).
After a successful action the overlay re-runs the current query so stars, labels and P/L refresh.

### Result metadata added for watchlist/portfolio

All existing quote metadata stays (`symbol`, `direction`, `currency`, `exchange`, `price`,
`change`, `changePercent`, `stale`). Additional string keys:

- `view`: `quote` · `watchlist` · `position` · `positionRow` · `portfolio` · `watchlistEmpty` · `positionError`
- `watchlisted`: `"true"|"false"`, `watchlistCount`, `watchlistIndex` (1-based), `rowMeta`
- Position: `position`, `positionSymbol`, `positionShares`, `positionAvgCost`, `positionCostBasis`,
  `positionCurrency`, `positionPriced`, `positionStale`, `positionNote`, `positionMarketValue`,
  `positionTotalPl`, `positionTotalPlPercent`, `positionDayPl`, `positionDayPlPercent`
- Portfolio summary: `portfolioSummary` (JSON string of `{groupCount, positionCount, pricedCount,
  unpricedCount, multiCurrency, groups: [...], diagnostic?}`), `positionCount`, `pricedCount`,
  `unpricedCount`
- `diagnostic` when a store file was recovered/skipped entries; `unavailable` reason on unpriced rows.

`$watchlist` / `$portfolio` rows are regular `category: "stock"` items with `"type": "stock"`
previews, so they inherit the stock row/card rendering and quote state fields. The portfolio
summary card also uses a stock-typed preview (`symbol: "Portfolio"`) and `metadata.view:
"portfolio"` switches `StockCard` to the aggregate card.

### Result item (quote)

```json
{
  "id": "stocks:NVDA",
  "title": "NVDA · $134.93",
  "subtitle": "NVIDIA Corporation · -6.51 (-4.60%)",
  "category": "stock",
  "icon": { "type": "symbol", "name": "chart" },
  "iconState": { "tone": "negative", "direction": "down", "label": "-6.51 (-4.60%)" },
  "score": 0.96,
  "provider": "stocks",
  "badge": "Stock",
  "actions": [
    { "id": "stocks:NVDA:open", "title": "Open in Yahoo Finance", "kind": { "type": "openUrl", "url": "https://finance.yahoo.com/quote/NVDA" }, "isPrimary": true },
    { "id": "stocks:NVDA:copy-quote", "title": "Copy Quote", "kind": { "type": "copyText", "text": "NVDA $134.93 -6.51 (-4.60%)" }, "isPrimary": false },
    { "id": "stocks:NVDA:copy-price", "title": "Copy Price", "kind": { "type": "copyText", "text": "134.93 USD" }, "isPrimary": false },
    { "id": "stocks:NVDA:watchlist-add", "title": "Add NVDA to Watchlist", "kind": { "type": "custom", "handler": "watchlist" }, "isPrimary": false },
    { "id": "stocks:NVDA:position-add", "title": "Add Position", "kind": { "type": "custom", "handler": "position" }, "isPrimary": false }
  ],
  "preview": {
    "type": "stock",
    "symbol": "NVDA",
    "name": "NVIDIA Corporation",
    "exchange": "NasdaqGS",
    "currency": "USD",
    "price": 134.93,
    "change": -6.51,
    "changePercent": -4.6,
    "previousClose": 141.44,
    "dayHigh": 136.45,
    "dayLow": 133.89,
    "fiftyTwoWeekHigh": 243.37,
    "fiftyTwoWeekLow": 118.25,
    "volume": 203071043,
    "sparkline": [135.025, 135.275, "…"],
    "updatedAt": "2026-12-22T21:00:00Z",
    "stale": false,
    "source": "Yahoo Finance",
    "url": "https://finance.yahoo.com/quote/NVDA"
  },
  "metadata": {
    "symbol": "NVDA",
    "direction": "down",
    "currency": "USD",
    "exchange": "NasdaqGS",
    "price": "134.93",
    "change": "6.51",
    "changePercent": "4.60",
    "view": "quote",
    "watchlisted": "false",
    "watchlistCount": "0"
  }
}
```

`title` uses `$`/`€`/`£` for USD/EUR/GBP and `123.45 CHF` style for every other currency.
`metadata.change` / `metadata.changePercent` are unsigned magnitudes; `metadata.direction` is
`up`, `down` or `flat` (an extra `metadata.stale = "true"` is added for cached quotes).
`iconState` is the live icon annotation read by the overlay: `tone` is `positive` when the quote is
up, `negative` when down, `neutral` when flat, and `stale` when the quote comes from the offline
cache (with `direction` still reflecting the move); `label` carries the signed change text.
Watchlist rows and portfolio position rows inherit the quote's `iconState`; the portfolio summary
uses its first priced currency group's day move (`positive` / `negative` / `neutral`) and omits it
when nothing is priced.
`sparkline` is optional and may be empty; optional preview fields are omitted when Yahoo does
not provide them (`marketCap` is always omitted — the chart endpoint does not carry it).

## Data source & batching

- Yahoo Finance chart API (free, keyless, **unofficial**):
  `https://query1.finance.yahoo.com/v8/finance/chart/{SYMBOL}?range=1d&interval=5m&includePrePost=false`
  with a browser-like User-Agent. One request on a cache miss, two at most (class shares).
- Parsed from `chart.result[0]`: `meta.symbol`, `longName`/`shortName`,
  `fullExchangeName`/`exchangeName`, `currency`, `regularMarketPrice`, `chartPreviousClose`
  (fallback `previousClose`), `regularMarketDayHigh`/`Low`, `fiftyTwoWeekHigh`/`Low`,
  `regularMarketVolume`, `regularMarketTime`; the sparkline comes from
  `indicators.quote[0].close`, dropping nulls and downsampling to 60 points.
- Derived, never fabricated: `change = price − previousClose`,
  `changePercent = change / previousClose × 100` (rounded to 4 / 2 decimals). If Yahoo omits the
  currency, price or previous close the quote is treated as unavailable rather than guessed.
- **Watchlist / portfolio batching**: fresh cache hits (< 60 s) are used first with no network.
  All remaining symbols are fetched in **one batched call** with at most 6 worker threads and a
  single 1250 ms overall budget (cold fetch capped at 24 symbols per query; later queries pick up
  the rest or use stale quotes). Yahoo chart calls remain per-symbol inside that pool because the
  keyless `v7/finance/quote` endpoint requires cookies/crumbs; no sequential N-request loop.
- **Class shares**: Yahoo lists them with a dash (`BRK-B`, `BF-B`); the plugin tries the dashed
  symbol first and the literal ticker second, so both `$BRK.B` and `$BRK-B` work and return the
  canonical Yahoo symbol `BRK-B`. Other dotted tickers such as `$SAP.DE` are requested as typed.
- **Unknown symbol** (`$ZZZZ`, HTTP 404 / Yahoo "No data found"): a plain `$ZZZZ` query returns
  **no items** (normal empty state; cached data is dropped). In a watchlist/portfolio, the symbol
  stays listed as an honest *unavailable* row (`No Yahoo Finance data for this symbol`) so you can
  remove it; nothing is fabricated.
- **Network error / timeout / HTTP 429 / 5xx / malformed payload**: a cached quote younger than
  24 hours is served with `preview.stale: true` (card shows "Cached · as of …"); otherwise plain
  quotes return no items, and watchlist/portfolio rows show *Quote unavailable — check your
  connection* (portfolio totals exclude unpriced rows and say so). Diagnostics go to stderr.

## Caching

| Layer | Behaviour |
|---|---|
| Fresh TTL | 60 s in memory — repeat queries return in ~0 ms without network |
| Stale window | 24 h — only used when the network refresh fails (`stale: true`) |
| Persistence | `<dataDir>/quotes-cache.json` (atomic temp-file replace), pruned to 24 h / 300 entries on save; an unreadable file is ignored |
| Key | Normalized ticker as requested (e.g. `BRK.B`); the stored quote keeps Yahoo's canonical symbol |
| Batching | `$watchlist` / `$portfolio` fetch only cache misses, in one bounded-concurrency batch, and save the cache once per query |

`dataDir` comes from `initialize.params.dataDir`. When it is empty the plugin falls back to
`SIFT_STOCKS_DATA_DIR` (the pre-rename variable name is also accepted), then
`SIFT_DATA_DIR/plugin-data/stocks` (the pre-rename `SIFT_DATA_DIR` alias is accepted); with none of those it
keeps state in memory only (files are not persisted).

## Build, test, run

```powershell
cd plugins\stocks
cargo test            # 78 unit tests + 4 pipe tests (spawns the real exe; no network needed)
cargo build --release # target\release\sift-plugin-stocks.exe (~2 MB)
```

Drive it by hand (PowerShell), one JSON request per line:

```powershell
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":"C:\\Temp\\stocks-data"}}',
'{"jsonrpc":"2.0","id":2,"method":"query","params":{"requestId":1,"raw":"$pos NVDA 10 @ 120.50","limit":5}}',
'{"jsonrpc":"2.0","id":3,"method":"query","params":{"requestId":2,"raw":"$portfolio","limit":10}}',
'{"jsonrpc":"2.0","id":4,"method":"shutdown","params":{}}' | .\target\release\sift-plugin-stocks.exe
```

Action with dialog input (position from the portfolio summary item):

```powershell
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":"C:\\Temp\\stocks-data"}}',
'{"jsonrpc":"2.0","id":2,"method":"action","params":{"itemId":"stocks:portfolio:summary","actionId":"stocks:portfolio:position-add","item":{"id":"stocks:portfolio:summary","actions":[{"id":"stocks:portfolio:position-add","kind":{"type":"custom","handler":"position"}}]},"input":{"symbol":"NVDA","shares":"10.5","avgCost":120.5,"note":"Core"}}}',
'{"jsonrpc":"2.0","id":3,"method":"shutdown","params":{}}' | .\target\release\sift-plugin-stocks.exe
```

Tests cover ticker parsing (case, class shares, qualifiers, punctuation, non-tickers like `$100`),
watchlist/portfolio aliases and `$pos` syntax/validation, Yahoo payload parsing against captured
fixtures (`tests/fixtures/chart_*.json`, including the 404 body and missing fields),
change/percent formatting, sparkline downsampling, ISO-8601 timestamps, cache TTL/stale/persistence,
watchlist add/remove/move/order/caps and persistence, position add/edit/remove and validation,
P/L math (fractional shares, gains, losses, stale/unpriced, multi-currency grouping), portfolio
summary headlines and honest unpriced reporting, action outcomes incl. rollback/validation and
input parsing, store corruption backup + diagnostics, the JSON-RPC error surface and the real
process framing (empty states without network, action persistence over the pipe, shutdown, stdin
close, malformed line).

## Limitations

- Yahoo Finance's chart endpoint is unofficial and unauthenticated; it can change shape, rate
  limit (HTTP 429) or be blocked by a network. The plugin degrades to cached/stale/unavailable
  states and never shows made-up numbers.
- The chart endpoint has no market cap, so `marketCap` is never populated.
- P/L is stored per position (shares + average cost); taxes, fees, dividends and realized gains
  are out of scope. Multi-currency totals are never converted or summed — each currency is its
  own group.
- Company-name queries (`$NVIDIA`) are not resolved; use tickers.
- The 1.5 s host timeout bounds a cold query. Batched cold lookups have a 1250 ms shared budget
  and 24-symbol cap per query; larger cold lists show unpriced rows for deferred symbols and
  fill in on the next query as the cache warms.
- Quotes reflect the last regular market trade (`regularMarketTime`), so outside market hours the
  price is the previous close and `updatedAt` shows that close time.
