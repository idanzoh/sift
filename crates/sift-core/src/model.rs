//! Shared data model mirrored by `src/lib/types.ts`.
//!
//! Every type here is serialized as camelCase JSON across the Tauri IPC boundary. When a type
//! changes, update the TypeScript mirror in the same commit.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Broad bucket a result belongs to. Drives grouping, icons, filtering (`kind:` filters) and
/// which preview/actions are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResultCategory {
    Application,
    SystemSetting,
    File,
    Folder,
    Document,
    Calculation,
    UnitConversion,
    CurrencyConversion,
    Stock,
    Dictionary,
    WebSearch,
    Contact,
    Email,
    CalendarEvent,
    Reminder,
    Note,
    Message,
    Music,
    Clipboard,
    QuickKey,
    Command,
    Snippet,
    Window,
    BrowserTab,
    Other,
}

impl ResultCategory {
    pub const ALL: &'static [ResultCategory] = &[
        ResultCategory::Application,
        ResultCategory::SystemSetting,
        ResultCategory::File,
        ResultCategory::Folder,
        ResultCategory::Document,
        ResultCategory::Calculation,
        ResultCategory::UnitConversion,
        ResultCategory::CurrencyConversion,
        ResultCategory::Stock,
        ResultCategory::Dictionary,
        ResultCategory::WebSearch,
        ResultCategory::Contact,
        ResultCategory::Email,
        ResultCategory::CalendarEvent,
        ResultCategory::Reminder,
        ResultCategory::Note,
        ResultCategory::Message,
        ResultCategory::Music,
        ResultCategory::Clipboard,
        ResultCategory::QuickKey,
        ResultCategory::Command,
        ResultCategory::Snippet,
        ResultCategory::Window,
        ResultCategory::BrowserTab,
        ResultCategory::Other,
    ];

    /// Parse the camelCase/canonical string form emitted by [`Self::as_str`].
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == value)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            ResultCategory::Application => "application",
            ResultCategory::SystemSetting => "systemSetting",
            ResultCategory::File => "file",
            ResultCategory::Folder => "folder",
            ResultCategory::Document => "document",
            ResultCategory::Calculation => "calculation",
            ResultCategory::UnitConversion => "unitConversion",
            ResultCategory::CurrencyConversion => "currencyConversion",
            ResultCategory::Stock => "stock",
            ResultCategory::Dictionary => "dictionary",
            ResultCategory::WebSearch => "webSearch",
            ResultCategory::Contact => "contact",
            ResultCategory::Email => "email",
            ResultCategory::CalendarEvent => "calendarEvent",
            ResultCategory::Reminder => "reminder",
            ResultCategory::Note => "note",
            ResultCategory::Message => "message",
            ResultCategory::Music => "music",
            ResultCategory::Clipboard => "clipboard",
            ResultCategory::QuickKey => "quickKey",
            ResultCategory::Command => "command",
            ResultCategory::Snippet => "snippet",
            ResultCategory::Window => "window",
            ResultCategory::BrowserTab => "browserTab",
            ResultCategory::Other => "other",
        }
    }
}

/// How the overlay should draw a result's icon. File-system icons are resolved lazily by the
/// shell; semantic symbols are resolved by the frontend icon map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum IconRef {
    App { path: String },
    File { path: String },
    Symbol { name: String },
    DataUrl { data_url: String },
}

/// Semantic tone of an [`IconState`] annotation. Drives the tile tint; the frontend always pairs
/// it with a non-color cue (glyph/badge and accessible label) so state never relies on color alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum IconTone {
    /// Good news / rising (e.g. a stock that is up).
    Positive,
    /// Bad news / falling (e.g. a stock that is down).
    Negative,
    /// Unchanged, idle or informational state.
    #[default]
    Neutral,
    /// Needs attention (e.g. muted audio, degraded status).
    Warning,
    /// Data is from a stale/offline cache rather than live.
    Stale,
}

/// Optional direction of change paired with an [`IconState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IconDirection {
    Up,
    Down,
    Flat,
}

/// Optional live-state annotation attached to a result's icon (`ResultItem.iconState`).
///
/// Backward-compatible: omit it (or send `null`) for the static icon treatment. Third-party
/// plugins may attach it to any result; the overlay tints the icon tile with the semantic tone
/// and draws a small corner state badge (arrow, flat mark, clock for stale, warning mark) plus an
/// accessible label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IconState {
    /// Semantic tone of the state (`positive`, `negative`, `neutral`, `warning`, `stale`).
    #[serde(default)]
    pub tone: IconTone,
    /// Optional movement direction (`up`, `down`, `flat`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<IconDirection>,
    /// Optional short human-readable label for tooltips / accessibility (e.g. `-6.51 (-4.60%)`,
    /// `Muted`). Keep it terse — the badge itself is glyph-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl IconState {
    pub fn new(tone: IconTone) -> Self {
        Self {
            tone,
            direction: None,
            label: None,
        }
    }

    pub fn positive() -> Self {
        Self::new(IconTone::Positive)
    }

    pub fn negative() -> Self {
        Self::new(IconTone::Negative)
    }

    pub fn neutral() -> Self {
        Self::new(IconTone::Neutral)
    }

    pub fn warning() -> Self {
        Self::new(IconTone::Warning)
    }

    pub fn stale() -> Self {
        Self::new(IconTone::Stale)
    }

    pub fn with_direction(mut self, direction: IconDirection) -> Self {
        self.direction = Some(direction);
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// A concrete action the user can invoke on a result (Enter, Cmd+1..9, context menu, Quick Look
/// actions). Providers decide which actions apply; the shell executes them through an
/// [`crate::provider::ActionExecutor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultAction {
    pub id: String,
    pub title: String,
    pub kind: ActionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ActionKind {
    Open,
    OpenWith { application: String },
    RevealInExplorer,
    CopyText { text: String },
    OpenUrl { url: String },
    RunCommand { program: String, args: Vec<String> },
    Custom { handler: String },
}

/// Alternative engine shown on the search-engine preview card for one-click switching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EngineSwitchOption {
    pub id: String,
    pub label: String,
    pub keyword: String,
    pub color: String,
    pub initial: String,
    /// The same query already substituted into this engine's search template.
    pub url: String,
}

/// Preview pane payload (Sift preview / Quick Look). Providers either return the data
/// inline or return [`PreviewData::Deferred`] with a key the shell resolves asynchronously.
/// `Stock` carries fractional prices, so the enum only derives `PartialEq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PreviewData {
    #[default]
    None,
    Text {
        title: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
    },
    File {
        path: String,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modified_unix: Option<u64>,
    },
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Calculation {
        expression: String,
        result: String,
    },
    /// Live quote card for a `$TICKER` result (emitted by the Stocks plugin and rendered by the
    /// overlay preview pane). Optional fields are omitted when the source does not provide them.
    Stock {
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exchange: Option<String>,
        currency: String,
        price: f64,
        change: f64,
        change_percent: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_close: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_high: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_low: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fifty_two_week_high: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fifty_two_week_low: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        market_cap: Option<f64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sparkline: Vec<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_at: Option<String>,
        #[serde(default)]
        stale: bool,
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    /// Search-engine row card (web fallback, keyword/bang search row or suggestion): engine tile
    /// and name, the query, keyword hint, open/copy actions and optional quick-switch engines.
    SearchEngine {
        engine_id: String,
        engine_label: String,
        keyword: String,
        color: String,
        initial: String,
        #[serde(default)]
        query: String,
        #[serde(default)]
        url: String,
        /// `search` (default fallback or keyword row), `suggestion`, or `hint` (keyword only).
        #[serde(default)]
        kind: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        switches: Vec<EngineSwitchOption>,
    },
    Deferred {
        preview_id: String,
    },
    Error {
        message: String,
    },
}

/// One ranked result produced by a provider and rendered by the overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub category: ResultCategory,
    pub icon: IconRef,
    /// Optional live-state annotation for the icon (e.g. stock up/down, stale quote, muted audio).
    /// Absent means the icon renders in its static/default form (backward compatible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_state: Option<IconState>,
    pub score: f32,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default)]
    pub actions: Vec<ResultAction>,
    #[serde(default)]
    pub preview: PreviewData,
    /// Optional content-match snippet (files & content index results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Provider-specific extras (e.g. `ext`, `scope`, `bundleId`, `path`). Used for filtering
    /// (`kind:pdf`, `in:downloads`) and rendering without widening the core model.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl ResultItem {
    /// A minimal result with no actions/preview, for providers building rows incrementally.
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: ResultCategory,
        icon: IconRef,
        score: f32,
        provider: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            category,
            icon,
            icon_state: None,
            score,
            provider: provider.into(),
            badge: None,
            actions: Vec::new(),
            preview: PreviewData::None,
            snippet: None,
            metadata: BTreeMap::new(),
        }
    }

    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn with_action(mut self, action: ResultAction) -> Self {
        self.actions.push(action);
        self
    }

    pub fn with_icon_state(mut self, state: IconState) -> Self {
        self.icon_state = Some(state);
        self
    }

    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    pub fn with_snippet(mut self, snippet: impl Into<String>) -> Self {
        self.snippet = Some(snippet.into());
        self
    }
}

/// Count for one UI filter chip (e.g. `pdf`, `image`, `document`) across all matching results
/// before pagination/truncation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFacet {
    /// Canonical kind / facet id usable as `kind:<id>` or as the `category` search option.
    pub id: String,
    pub label: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<ResultCategory>,
}

/// Grouping summary for the UI section headers / Show More footers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSection {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<ResultCategory>,
    /// Total matches in this section before paging (provider-reported when available).
    pub total: usize,
    /// Items from this section included in the current response page.
    pub shown: usize,
    pub has_more: bool,
    pub item_ids: Vec<String>,
}

/// Response to one `search` IPC call. `request_id` lets the frontend discard stale responses.
/// Fields added after the foundation scaffold are additive with defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub request_id: u64,
    pub query: String,
    pub items: Vec<ResultItem>,
    pub elapsed_ms: f64,
    pub is_partial: bool,
    pub total_candidates: usize,
    /// Category/kind counts for the dynamic filter chips.
    #[serde(default)]
    pub facets: Vec<SearchFacet>,
    /// Section grouping over `items` (files, applications, documents, …).
    #[serde(default)]
    pub sections: Vec<SearchSection>,
    /// Id of the item pinned/highlighted as Top Hit (also carries `badge = "Top Hit"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_hit_id: Option<String>,
    /// True when a newer `request_id` superseded this search before it finished.
    #[serde(default)]
    pub cancelled: bool,
    /// Non-fatal query diagnostics (e.g. invalid `date:`/`size:` values) for inline help.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionStatus {
    Executed,
    Stub,
    Failed,
}

/// Outcome of invoking a [`ResultAction`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOutcome {
    pub status: ActionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub dismiss_overlay: bool,
}

impl ActionOutcome {
    pub fn executed(message: impl Into<String>, dismiss_overlay: bool) -> Self {
        Self {
            status: ActionStatus::Executed,
            message: Some(message.into()),
            dismiss_overlay,
        }
    }

    pub fn stub(message: impl Into<String>) -> Self {
        Self {
            status: ActionStatus::Stub,
            message: Some(message.into()),
            dismiss_overlay: false,
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            status: ActionStatus::Failed,
            message: Some(message.into()),
            dismiss_overlay: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn full_stock_preview() -> PreviewData {
        PreviewData::Stock {
            symbol: "NVDA".into(),
            name: Some("NVIDIA Corporation".into()),
            exchange: Some("NasdaqGS".into()),
            currency: "USD".into(),
            price: 123.45,
            change: 2.31,
            change_percent: 1.91,
            previous_close: Some(121.14),
            day_high: Some(124.0),
            day_low: Some(120.9),
            fifty_two_week_high: Some(140.76),
            fifty_two_week_low: Some(39.23),
            volume: Some(123_456_789),
            market_cap: Some(3_010_000_000_000.0),
            sparkline: vec![120.9, 121.2, 122.0, 123.45],
            updated_at: Some("2026-12-23T07:05:00Z".into()),
            stale: false,
            source: "Yahoo Finance".into(),
            url: Some("https://finance.yahoo.com/quote/NVDA".into()),
        }
    }

    #[test]
    fn stock_category_is_camel_case_and_registered() {
        assert_eq!(serde_json::to_string(&ResultCategory::Stock).unwrap(), "\"stock\"");
        assert_eq!(ResultCategory::parse("stock"), Some(ResultCategory::Stock));
        assert_eq!(ResultCategory::Stock.as_str(), "stock");
        assert!(ResultCategory::ALL.contains(&ResultCategory::Stock));
        let round: ResultCategory = serde_json::from_str("\"stock\"").unwrap();
        assert_eq!(round, ResultCategory::Stock);
        // Every category round-trips through parse/as_str.
        for category in ResultCategory::ALL {
            assert_eq!(ResultCategory::parse(category.as_str()), Some(*category));
        }
    }

    #[test]
    fn stock_preview_serializes_camel_case_with_type_tag() {
        let value = serde_json::to_value(full_stock_preview()).unwrap();
        assert_eq!(value["type"], "stock");
        assert_eq!(value["symbol"], "NVDA");
        assert_eq!(value["name"], "NVIDIA Corporation");
        assert_eq!(value["exchange"], "NasdaqGS");
        assert_eq!(value["currency"], "USD");
        assert_eq!(value["price"], 123.45);
        assert_eq!(value["change"], 2.31);
        assert_eq!(value["changePercent"], 1.91);
        assert_eq!(value["previousClose"], 121.14);
        assert_eq!(value["dayHigh"], 124.0);
        assert_eq!(value["dayLow"], 120.9);
        assert_eq!(value["fiftyTwoWeekHigh"], 140.76);
        assert_eq!(value["fiftyTwoWeekLow"], 39.23);
        assert_eq!(value["volume"], 123_456_789u64);
        assert_eq!(value["marketCap"], 3_010_000_000_000.0);
        assert_eq!(value["sparkline"], json!([120.9, 121.2, 122.0, 123.45]));
        assert_eq!(value["updatedAt"], "2026-12-23T07:05:00Z");
        assert_eq!(value["stale"], false);
        assert_eq!(value["source"], "Yahoo Finance");
        assert_eq!(value["url"], "https://finance.yahoo.com/quote/NVDA");
        for key in [
            "change_percent",
            "previous_close",
            "day_high",
            "day_low",
            "fifty_two_week_high",
            "fifty_two_week_low",
            "market_cap",
            "updated_at",
        ] {
            assert!(value.get(key).is_none(), "snake_case key {key} must not be emitted");
        }
    }

    #[test]
    fn stock_preview_round_trips_with_and_without_optional_fields() {
        let full = full_stock_preview();
        let json_text = serde_json::to_string(&full).unwrap();
        let back: PreviewData = serde_json::from_str(&json_text).unwrap();
        assert_eq!(back, full);

        let minimal = json!({
            "type": "stock",
            "symbol": "SAP.DE",
            "currency": "EUR",
            "price": 187.48,
            "change": -2.68,
            "changePercent": -1.41,
            "stale": true,
            "source": "Yahoo Finance"
        });
        let parsed: PreviewData = serde_json::from_value(minimal).unwrap();
        match &parsed {
            PreviewData::Stock {
                symbol,
                name,
                exchange,
                price,
                change,
                change_percent,
                previous_close,
                sparkline,
                updated_at,
                stale,
                url,
                ..
            } => {
                assert_eq!(symbol, "SAP.DE");
                assert_eq!(*name, None);
                assert_eq!(*exchange, None);
                assert_eq!(*price, 187.48);
                assert_eq!(*change, -2.68);
                assert_eq!(*change_percent, -1.41);
                assert_eq!(*previous_close, None);
                assert!(sparkline.is_empty());
                assert_eq!(*updated_at, None);
                assert!(*stale);
                assert_eq!(*url, None);
            }
            other => panic!("expected stock preview, got {other:?}"),
        }
        // Missing optional fields are omitted again when re-serialized.
        let reserialized = serde_json::to_value(&parsed).unwrap();
        for key in ["name", "exchange", "previousClose", "sparkline", "updatedAt", "url"] {
            assert!(reserialized.get(key).is_none(), "optional key {key} should be omitted");
        }
    }

    #[test]
    fn search_engine_preview_serializes_camel_case_and_round_trips() {
        let preview = PreviewData::SearchEngine {
            engine_id: "google".into(),
            engine_label: "Google".into(),
            keyword: "g".into(),
            color: "#4285F4".into(),
            initial: "G".into(),
            query: "rust async".into(),
            url: "https://www.google.com/search?q=rust+async".into(),
            kind: "search".into(),
            switches: vec![EngineSwitchOption {
                id: "bing".into(),
                label: "Bing".into(),
                keyword: "bing".into(),
                color: "#008373".into(),
                initial: "B".into(),
                url: "https://www.bing.com/search?q=rust+async".into(),
            }],
        };
        let value = serde_json::to_value(&preview).unwrap();
        assert_eq!(value["type"], "searchEngine");
        assert_eq!(value["engineId"], "google");
        assert_eq!(value["engineLabel"], "Google");
        assert_eq!(value["keyword"], "g");
        assert_eq!(value["color"], "#4285F4");
        assert_eq!(value["initial"], "G");
        assert_eq!(value["query"], "rust async");
        assert_eq!(value["kind"], "search");
        assert_eq!(value["switches"][0]["label"], "Bing");
        assert_eq!(value["switches"][0]["url"], "https://www.bing.com/search?q=rust+async");
        let back: PreviewData = serde_json::from_value(value).unwrap();
        assert_eq!(back, preview);
        // Minimal hint card omits empty switches/query defaults tolerate missing fields.
        let minimal: PreviewData = serde_json::from_value(json!({
            "type": "searchEngine",
            "engineId": "youtube",
            "engineLabel": "YouTube",
            "keyword": "yt",
            "color": "#FF0033",
            "initial": "Y",
            "kind": "hint"
        }))
        .unwrap();
        match minimal {
            PreviewData::SearchEngine { query, url, switches, .. } => {
                assert!(query.is_empty());
                assert!(url.is_empty());
                assert!(switches.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn plugin_stock_item_deserializes_into_core_model() {
        let item = json!({
            "id": "stocks:NVDA",
            "title": "NVDA · $123.45",
            "subtitle": "NVIDIA Corporation · +2.31 (+1.91%)",
            "category": "stock",
            "icon": { "type": "symbol", "name": "chart" },
            "score": 0.96,
            "provider": "stocks",
            "badge": "Stock",
            "actions": [
                { "id": "stocks:NVDA:open", "title": "Open in Yahoo Finance", "kind": { "type": "openUrl", "url": "https://finance.yahoo.com/quote/NVDA" }, "isPrimary": true },
                { "id": "stocks:NVDA:copy-quote", "title": "Copy Quote", "kind": { "type": "copyText", "text": "NVDA $123.45 +2.31 (+1.91%)" } },
                { "id": "stocks:NVDA:copy-price", "title": "Copy Price", "kind": { "type": "copyText", "text": "123.45 USD" } }
            ],
            "preview": {
                "type": "stock",
                "symbol": "NVDA",
                "name": "NVIDIA Corporation",
                "exchange": "NasdaqGS",
                "currency": "USD",
                "price": 123.45,
                "change": 2.31,
                "changePercent": 1.91,
                "previousClose": 121.14,
                "dayHigh": 124.0,
                "dayLow": 120.9,
                "fiftyTwoWeekHigh": 140.76,
                "fiftyTwoWeekLow": 39.23,
                "volume": 123456789,
                "marketCap": 3010000000000.0,
                "sparkline": [120.9, 121.2, 122.0, 123.45],
                "updatedAt": "2026-12-23T07:05:00Z",
                "stale": false,
                "source": "Yahoo Finance",
                "url": "https://finance.yahoo.com/quote/NVDA"
            },
            "metadata": { "symbol": "NVDA", "direction": "up", "currency": "USD", "exchange": "NasdaqGS", "price": "123.45", "change": "2.31", "changePercent": "1.91" }
        });
        let parsed: ResultItem = serde_json::from_value(item.clone()).unwrap();
        assert_eq!(parsed.id, "stocks:NVDA");
        assert_eq!(parsed.category, ResultCategory::Stock);
        assert_eq!(parsed.icon, IconRef::Symbol { name: "chart".into() });
        assert_eq!(parsed.provider, "stocks");
        assert_eq!(parsed.badge.as_deref(), Some("Stock"));
        assert_eq!(parsed.actions.len(), 3);
        assert_eq!(
            parsed.actions[0].kind,
            ActionKind::OpenUrl { url: "https://finance.yahoo.com/quote/NVDA".into() }
        );
        assert_eq!(parsed.actions[2].kind, ActionKind::CopyText { text: "123.45 USD".into() });
        assert_eq!(parsed.metadata.get("direction").map(String::as_str), Some("up"));
        assert_eq!(parsed.preview, full_stock_preview());
        // Old plugin payloads without `iconState` parse into the static (None) state.
        assert_eq!(parsed.icon_state, None);
        // Re-serializing keeps the contract shape (and adds the default `isPrimary: false`).
        let round = serde_json::to_value(&parsed).unwrap();
        assert_eq!(round["category"], "stock");
        assert_eq!(round["score"], 0.96f32);
        assert_eq!(round["preview"]["type"], "stock");
        assert_eq!(round["actions"][1]["isPrimary"], false);
        assert!(round.get("iconState").is_none(), "absent state stays omitted");
        let reparsed: ResultItem = serde_json::from_value(round).unwrap();
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn icon_state_serializes_camel_case_and_round_trips() {
        let state = IconState::positive()
            .with_direction(IconDirection::Up)
            .with_label("+2.31 (+1.91%)");
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(
            value,
            json!({"tone": "positive", "direction": "up", "label": "+2.31 (+1.91%)"})
        );
        assert_eq!(serde_json::from_value::<IconState>(value).unwrap(), state);

        let stale = IconState::stale();
        let value = serde_json::to_value(&stale).unwrap();
        assert_eq!(value, json!({"tone": "stale"}));
        assert!(value.get("direction").is_none());
        assert!(value.get("label").is_none());
        assert_eq!(serde_json::from_value::<IconState>(value).unwrap(), stale);

        for (tone, text) in [
            (IconTone::Positive, "\"positive\""),
            (IconTone::Negative, "\"negative\""),
            (IconTone::Neutral, "\"neutral\""),
            (IconTone::Warning, "\"warning\""),
            (IconTone::Stale, "\"stale\""),
        ] {
            assert_eq!(serde_json::to_string(&tone).unwrap(), text);
            assert_eq!(serde_json::from_str::<IconTone>(text).unwrap(), tone);
        }
        for (direction, text) in [
            (IconDirection::Up, "\"up\""),
            (IconDirection::Down, "\"down\""),
            (IconDirection::Flat, "\"flat\""),
        ] {
            assert_eq!(serde_json::to_string(&direction).unwrap(), text);
            assert_eq!(serde_json::from_str::<IconDirection>(text).unwrap(), direction);
        }
        // A tone is required in practice but defaults to neutral when omitted; unknown tones fail.
        let minimal: IconState = serde_json::from_value(json!({})).unwrap();
        assert_eq!(minimal, IconState::neutral());
        assert!(serde_json::from_value::<IconState>(json!({"tone": "sideways"})).is_err());
    }

    #[test]
    fn result_item_icon_state_is_optional_and_backward_compatible() {
        let legacy = json!({
            "id": "legacy:row",
            "title": "Legacy row",
            "category": "other",
            "icon": { "type": "symbol", "name": "sparkle" },
            "score": 0.5,
            "provider": "legacy"
        });
        let mut parsed: ResultItem = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.icon_state, None);
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert!(serialized.get("iconState").is_none(), "static results omit iconState");

        parsed.icon_state = Some(
            IconState::negative()
                .with_direction(IconDirection::Down)
                .with_label("-6.51 (-4.60%)"),
        );
        let round = serde_json::to_value(&parsed).unwrap();
        assert_eq!(
            round["iconState"],
            json!({"tone": "negative", "direction": "down", "label": "-6.51 (-4.60%)"})
        );
        let reparsed: ResultItem = serde_json::from_value(round).unwrap();
        assert_eq!(reparsed, parsed);

        let built = ResultItem::new(
            "x:y",
            "Y",
            ResultCategory::Other,
            IconRef::Symbol { name: "chart".into() },
            1.0,
            "x",
        )
        .with_icon_state(IconState::stale());
        assert_eq!(built.icon_state, Some(IconState::stale()));
    }

    #[test]
    fn plugin_stock_item_with_icon_state_deserializes() {
        let item = json!({
            "id": "stocks:NVDA",
            "title": "NVDA · $134.93",
            "category": "stock",
            "icon": { "type": "symbol", "name": "chart" },
            "iconState": { "tone": "negative", "direction": "down", "label": "-6.51 (-4.60%)" },
            "score": 0.96,
            "provider": "stocks"
        });
        let parsed: ResultItem = serde_json::from_value(item).unwrap();
        assert_eq!(
            parsed.icon_state,
            Some(
                IconState::negative()
                    .with_direction(IconDirection::Down)
                    .with_label("-6.51 (-4.60%)")
            )
        );
    }
}
