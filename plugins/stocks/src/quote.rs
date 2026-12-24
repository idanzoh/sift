//! Quote model, `$TICKER` parsing, Yahoo Finance chart payload parsing, formatting and time
//! helpers. No I/O happens here so every rule is unit-testable against fixtures.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub const SOURCE: &str = "Yahoo Finance";
pub const QUOTE_PAGE: &str = "https://finance.yahoo.com/quote/";
pub const SPARKLINE_MAX_POINTS: usize = 60;
const MAX_TICKER_LEN: usize = 12;

/// One live (or cached) quote. Field names match `PreviewData::Stock` in
/// `crates/sift-core/src/model.rs` (camelCase JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange: Option<String>,
    pub currency: String,
    pub price: f64,
    pub change: f64,
    pub change_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_close: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fifty_two_week_high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fifty_two_week_low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_cap: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sparkline: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub stale: bool,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Yahoo explicitly reports the symbol does not exist (never serve stale data for it).
    UnknownSymbol,
    /// Missing required fields, malformed payload or an upstream error (stale fallback allowed).
    Unavailable(String),
}

const QUALIFIERS: &[&str] = &["stock", "stocks", "price", "quote", "share", "shares", "chart"];

/// Extract the ticker from a `$TICKER` query such as `$NVDA`, `$nvda price`, `$BRK.B stock`.
/// Returns `None` for anything that is not a single dollar-prefixed ticker (plus an optional
/// trailing qualifier) so regular Sift search keeps handling everything else.
pub fn parse_ticker(raw: &str) -> Option<String> {
    let mut ticker: Option<String> = None;
    let mut qualifiers = 0usize;
    for token in raw.split_whitespace() {
        if let Some(rest) = token.strip_prefix('$') {
            if ticker.is_some() {
                return None;
            }
            ticker = Some(normalize_ticker(rest)?);
        } else if QUALIFIERS.contains(&token.to_ascii_lowercase().as_str()) {
            qualifiers += 1;
        } else {
            return None;
        }
    }
    if qualifiers > 1 {
        return None;
    }
    ticker
}

pub fn normalize_ticker(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['(', '"', '\''])
        .trim_end_matches(['.', ',', ';', ':', '?', '!', ')', '"', '\'']);
    if trimmed.is_empty() || trimmed.len() > MAX_TICKER_LEN {
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    let starts_with_letter = first.is_ascii_alphabetic();
    // Numeric tickers exist on Asian exchanges (`7203.T`, `0700.HK`) but must carry a letter
    // exchange suffix so amounts like `$100` or `$1.5` are never treated as tickers.
    let numeric_exchange_code = first.is_ascii_digit()
        && trimmed.rsplit_once('.').is_some_and(|(code, suffix)| {
            !code.is_empty()
                && code.bytes().all(|b| b.is_ascii_digit())
                && (1..=3).contains(&suffix.len())
                && suffix.bytes().all(|b| b.is_ascii_alphabetic())
        });
    if !starts_with_letter && !numeric_exchange_code {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    if trimmed.contains("..") || trimmed.contains("--") || trimmed.contains(".-") || trimmed.contains("-.") {
        return None;
    }
    if trimmed.ends_with('.') || trimmed.ends_with('-') {
        return None;
    }
    Some(trimmed.to_ascii_uppercase())
}

/// Parse a Yahoo Finance `v8/finance/chart` response into a quote.
pub fn parse_chart(body: &str, requested_symbol: &str) -> Result<Quote, ParseError> {
    let root: Value =
        serde_json::from_str(body).map_err(|err| ParseError::Unavailable(format!("invalid JSON: {err}")))?;
    let chart = root
        .get("chart")
        .ok_or_else(|| ParseError::Unavailable("missing chart object".into()))?;
    if let Some(err) = chart.get("error").filter(|v| !v.is_null()) {
        let code = err.get("code").and_then(Value::as_str).unwrap_or("");
        let desc = err.get("description").and_then(Value::as_str).unwrap_or("");
        let lower = desc.to_ascii_lowercase();
        if code.eq_ignore_ascii_case("Not Found") || lower.contains("no data found") || lower.contains("delisted") {
            return Err(ParseError::UnknownSymbol);
        }
        return Err(ParseError::Unavailable(format!("yahoo error: {code} {desc}").trim().to_string()));
    }
    let result = chart
        .get("result")
        .and_then(Value::as_array)
        .and_then(|results| results.first())
        .ok_or_else(|| ParseError::Unavailable("empty chart result".into()))?;
    let meta = result
        .get("meta")
        .ok_or_else(|| ParseError::Unavailable("missing chart meta".into()))?;

    let closes: Vec<Option<f64>> = result
        .pointer("/indicators/quote/0/close")
        .and_then(Value::as_array)
        .map(|values| values.iter().map(|v| finite(v.as_f64())).collect())
        .unwrap_or_default();

    let price = num(meta, "regularMarketPrice")
        .or_else(|| closes.iter().rev().flatten().next().copied())
        .filter(|p| *p > 0.0)
        .ok_or_else(|| ParseError::Unavailable("missing regularMarketPrice".into()))?;
    let previous_close = num(meta, "chartPreviousClose")
        .or_else(|| num(meta, "previousClose"))
        .filter(|p| *p > 0.0)
        .ok_or_else(|| ParseError::Unavailable("missing previous close".into()))?;
    let currency = meta_str(meta, "currency")
        .map(|c| c.to_ascii_uppercase())
        .ok_or_else(|| ParseError::Unavailable("missing currency".into()))?;

    let symbol = meta_str(meta, "symbol")
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| requested_symbol.to_ascii_uppercase());
    let name = meta_str(meta, "longName").or_else(|| meta_str(meta, "shortName"));
    let exchange = meta_str(meta, "fullExchangeName").or_else(|| meta_str(meta, "exchangeName"));

    let raw_change = price - previous_close;
    let raw_percent = raw_change / previous_close * 100.0;
    let price = round_n(price, 4);
    let change = round_n(raw_change, 4);
    let change_percent = round_n(raw_percent, 2);

    let points: Vec<f64> = closes
        .iter()
        .flatten()
        .map(|v| round_n(*v, 4))
        .collect();
    let sparkline = downsample(&points, SPARKLINE_MAX_POINTS);

    let updated_at = meta
        .get("regularMarketTime")
        .and_then(Value::as_i64)
        .filter(|secs| *secs > 0)
        .map(iso8601_utc);

    Ok(Quote {
        url: Some(format!("{QUOTE_PAGE}{symbol}")),
        symbol,
        name,
        exchange,
        currency,
        price,
        change,
        change_percent,
        previous_close: Some(round_n(previous_close, 4)),
        day_high: num(meta, "regularMarketDayHigh").filter(|v| *v > 0.0).map(|v| round_n(v, 4)),
        day_low: num(meta, "regularMarketDayLow").filter(|v| *v > 0.0).map(|v| round_n(v, 4)),
        fifty_two_week_high: num(meta, "fiftyTwoWeekHigh").filter(|v| *v > 0.0).map(|v| round_n(v, 4)),
        fifty_two_week_low: num(meta, "fiftyTwoWeekLow").filter(|v| *v > 0.0).map(|v| round_n(v, 4)),
        volume: num(meta, "regularMarketVolume").filter(|v| *v >= 0.0).map(|v| v as u64),
        market_cap: None,
        sparkline,
        updated_at,
        stale: false,
        source: SOURCE.to_string(),
    })
}

/// Keep at most `max` evenly spaced points, always preserving the first and the last one.
pub fn downsample(points: &[f64], max: usize) -> Vec<f64> {
    if points.len() <= max || max < 2 {
        return points.to_vec();
    }
    let span = max - 1;
    let last = points.len() - 1;
    (0..max)
        .map(|i| (i * last + span / 2) / span)
        .map(|idx| points[idx.min(last)])
        .collect()
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

fn num(obj: &Value, key: &str) -> Option<f64> {
    obj.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn meta_str(meta: &Value, key: &str) -> Option<String> {
    meta.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn round_n(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value * factor).round() / factor
}

/// Whole seconds since the Unix epoch formatted as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso8601_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day) — Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year + i64::from(month <= 2), month, day)
}

// --- Formatting -----------------------------------------------------------------------------

/// Prices below 1 unit keep four decimals so sub-dollar quotes stay meaningful.
pub fn decimals_for(price: f64) -> usize {
    if price != 0.0 && price.abs() < 1.0 {
        4
    } else {
        2
    }
}

pub fn money_symbol(currency: &str) -> Option<&'static str> {
    match currency.trim().to_ascii_uppercase().as_str() {
        "USD" => Some("$"),
        "EUR" => Some("€"),
        "GBP" => Some("£"),
        _ => None,
    }
}

fn group_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `1234.5` with 2 decimals → `1,234.50` (absolute value; the sign is handled by callers).
pub fn format_grouped(value: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, value.abs());
    match text.split_once('.') {
        Some((int_part, frac)) => format!("{}.{}", group_digits(int_part), frac),
        None => group_digits(&text),
    }
}

/// `1234.5` with 2 decimals → `1234.50` (no grouping, no sign) for copyable/metadata values.
pub fn format_plain(value: f64, decimals: usize) -> String {
    format!("{:.*}", decimals, value.abs())
}

/// `$123.45` for USD, `€123.45` EUR, `£123.45` GBP, `123.45 CHF` for everything else.
pub fn format_money(value: f64, currency: &str) -> String {
    let decimals = decimals_for(value);
    let sign = if value < 0.0 { "-" } else { "" };
    let number = format_grouped(value, decimals);
    match money_symbol(currency) {
        Some(symbol) => format!("{sign}{symbol}{number}"),
        None => format!("{sign}{number} {}", currency.trim().to_ascii_uppercase()),
    }
}

fn change_sign(change: f64, change_percent: f64, decimals: usize) -> &'static str {
    let shown_change = round_n(change, decimals as i32);
    let shown_percent = round_n(change_percent, 2);
    if shown_change > 0.0 || (shown_change == 0.0 && shown_percent > 0.0) {
        "+"
    } else if shown_change < 0.0 || (shown_change == 0.0 && shown_percent < 0.0) {
        "-"
    } else {
        ""
    }
}

/// `+2.31 (+1.91%)`, `-6.51 (-4.60%)`, or `0.00 (0.00%)`.
pub fn format_change(change: f64, change_percent: f64, decimals: usize) -> String {
    let sign = change_sign(change, change_percent, decimals);
    format!(
        "{sign}{} ({sign}{}%)",
        format_grouped(change, decimals),
        format_grouped(change_percent, 2)
    )
}

/// `up`, `down` or `flat` from the change as it will be displayed.
pub fn direction(change: f64, change_percent: f64, decimals: usize) -> &'static str {
    match change_sign(change, change_percent, decimals) {
        "+" => "up",
        "-" => "down",
        _ => "flat",
    }
}

pub fn change_text(quote: &Quote) -> String {
    format_change(quote.change, quote.change_percent, decimals_for(quote.price))
}

impl Quote {
    /// Payload for `preview` — `PreviewData::Stock` (tagged `"type": "stock"`).
    pub fn preview_json(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or_else(|_| json!({}));
        if let Some(obj) = value.as_object_mut() {
            obj.insert("type".into(), Value::String("stock".into()));
        }
        value
    }

    /// Stable provider-side result id (`stocks:NVDA`).
    pub fn item_id(&self) -> String {
        format!("stocks:{}", self.symbol)
    }

    /// `ResultItem.iconState`: semantic tone from the quote's direction (positive/negative/neutral)
    /// or `stale` when the quote comes from the offline cache, plus the direction and delta label.
    pub fn icon_state_json(&self) -> Value {
        let decimals = decimals_for(self.price);
        let dir = direction(self.change, self.change_percent, decimals);
        let tone = if self.stale {
            "stale"
        } else {
            match dir {
                "up" => "positive",
                "down" => "negative",
                _ => "neutral",
            }
        };
        json!({
            "tone": tone,
            "direction": dir,
            "label": change_text(self),
        })
    }

    /// The `ResultItem` emitted for a `query` response.
    pub fn item_json(&self) -> Value {
        let decimals = decimals_for(self.price);
        let symbol = self.symbol.as_str();
        let currency = self.currency.as_str();
        let price_money = format_money(self.price, currency);
        let change = change_text(self);
        let title = format!("{symbol} · {price_money}");
        let subtitle = match self.name.as_deref() {
            Some(name) if !name.is_empty() => format!("{name} · {change}"),
            _ => change.clone(),
        };
        let url = format!("{QUOTE_PAGE}{symbol}");
        let copy_quote = format!("{symbol} {price_money} {change}");
        let copy_price = format!("{} {}", format_plain(self.price, decimals), currency);

        let mut metadata = Map::new();
        metadata.insert("symbol".into(), json!(symbol));
        metadata.insert("direction".into(), json!(direction(self.change, self.change_percent, decimals)));
        metadata.insert("currency".into(), json!(currency));
        if let Some(exchange) = self.exchange.as_deref() {
            metadata.insert("exchange".into(), json!(exchange));
        }
        metadata.insert("price".into(), json!(format_plain(self.price, decimals)));
        metadata.insert("change".into(), json!(format_grouped(self.change, decimals)));
        metadata.insert("changePercent".into(), json!(format_grouped(self.change_percent, 2)));
        if self.stale {
            metadata.insert("stale".into(), json!("true"));
        }

        json!({
            "id": self.item_id(),
            "title": title,
            "subtitle": subtitle,
            "category": "stock",
            "icon": { "type": "symbol", "name": "chart" },
            "iconState": self.icon_state_json(),
            "score": 0.96,
            "provider": "stocks",
            "badge": "Stock",
            "actions": [
                {
                    "id": format!("stocks:{symbol}:open"),
                    "title": "Open in Yahoo Finance",
                    "kind": { "type": "openUrl", "url": url },
                    "isPrimary": true
                },
                {
                    "id": format!("stocks:{symbol}:copy-quote"),
                    "title": "Copy Quote",
                    "kind": { "type": "copyText", "text": copy_quote },
                    "isPrimary": false
                },
                {
                    "id": format!("stocks:{symbol}:copy-price"),
                    "title": "Copy Price",
                    "kind": { "type": "copyText", "text": copy_price },
                    "isPrimary": false
                }
            ],
            "preview": self.preview_json(),
            "metadata": Value::Object(metadata),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NVDA_FIXTURE: &str = include_str!("../tests/fixtures/chart_nvda.json");
    const SAP_FIXTURE: &str = include_str!("../tests/fixtures/chart_sap_de.json");
    const NOT_FOUND_FIXTURE: &str = include_str!("../tests/fixtures/chart_not_found.json");

    fn sample_quote() -> Quote {
        Quote {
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
            market_cap: None,
            sparkline: vec![120.9, 121.2, 122.0, 123.45],
            updated_at: Some("2026-12-23T07:05:00Z".into()),
            stale: false,
            source: SOURCE.into(),
            url: Some("https://finance.yahoo.com/quote/NVDA".into()),
        }
    }

    #[test]
    fn parses_plain_tickers_case_insensitively() {
        assert_eq!(parse_ticker("$NVDA").as_deref(), Some("NVDA"));
        assert_eq!(parse_ticker("$nvda").as_deref(), Some("NVDA"));
        assert_eq!(parse_ticker("  $aapl  ").as_deref(), Some("AAPL"));
        assert_eq!(parse_ticker("$MSFT").as_deref(), Some("MSFT"));
        assert_eq!(parse_ticker("$BRK.B").as_deref(), Some("BRK.B"));
        assert_eq!(parse_ticker("$brk-b").as_deref(), Some("BRK-B"));
        assert_eq!(parse_ticker("$F").as_deref(), Some("F"));
        assert_eq!(parse_ticker("$7203.T").as_deref(), Some("7203.T"));
    }

    #[test]
    fn accepts_one_trailing_qualifier() {
        for raw in ["$NVDA stock", "$NVDA price", "$nvda quote", "$NVDA share", "$NVDA shares", "$NVDA chart", "$nvda STOCK", "price $NVDA"] {
            assert_eq!(parse_ticker(raw).as_deref(), Some("NVDA"), "raw: {raw}");
        }
    }

    #[test]
    fn strips_sentence_punctuation() {
        assert_eq!(parse_ticker("$NVDA.").as_deref(), Some("NVDA"));
        assert_eq!(parse_ticker("$NVDA?").as_deref(), Some("NVDA"));
        assert_eq!(parse_ticker("$BRK.B,").as_deref(), Some("BRK.B"));
        assert_eq!(parse_ticker("\"$AAPL\"").as_deref(), None);
    }

    #[test]
    fn rejects_non_ticker_queries() {
        for raw in [
            "",
            "   ",
            "NVDA",
            "nvda stock",
            "$",
            "$100",
            "$1,000",
            "$100 usd",
            "$1.5M",
            "$1.5",
            "$2026",
            "$NVDA EUR",
            "$NVDA stock price",
            "$NVDA and $AAPL",
            "price of $NVDA",
            "$$NVDA",
            "$NVDA$AAPL",
            "$BRK..B",
            "$BRK.-B",
            "$BRK-",
            "$NVDA-A-",
            "$A2345678901234",
            "apple $AAPL",
            "hello",
            "100 USD to EUR",
        ] {
            assert_eq!(parse_ticker(raw), None, "raw: {raw:?}");
        }
    }

    #[test]
    fn parses_live_nvda_fixture() {
        let quote = parse_chart(NVDA_FIXTURE, "NVDA").expect("nvda fixture parses");
        assert_eq!(quote.symbol, "NVDA");
        assert_eq!(quote.name.as_deref(), Some("NVIDIA Corporation"));
        assert_eq!(quote.exchange.as_deref(), Some("NasdaqGS"));
        assert_eq!(quote.currency, "USD");
        assert_eq!(quote.source, "Yahoo Finance");
        assert!(!quote.stale);
        assert_eq!(quote.url.as_deref(), Some("https://finance.yahoo.com/quote/NVDA"));
        // Values are derived from the payload, never hard-coded guesses.
        let meta_price = 134.93;
        let meta_prev = 141.44;
        assert_eq!(quote.price, meta_price);
        assert_eq!(quote.previous_close, Some(meta_prev));
        assert_eq!(quote.change, round_n(meta_price - meta_prev, 4));
        assert_eq!(quote.change_percent, round_n((meta_price - meta_prev) / meta_prev * 100.0, 2));
        assert_eq!(quote.change, -6.51);
        assert_eq!(quote.change_percent, -4.60);
        assert_eq!(direction(quote.change, quote.change_percent, 2), "down");
        assert_eq!(quote.day_high, Some(136.45));
        assert_eq!(quote.day_low, Some(133.89));
        assert_eq!(quote.fifty_two_week_high, Some(243.37));
        assert_eq!(quote.fifty_two_week_low, Some(118.25));
        assert_eq!(quote.volume, Some(203_071_043));
        assert_eq!(quote.updated_at.as_deref(), Some("2026-12-22T21:00:00Z"));
        assert_eq!(quote.sparkline.len(), SPARKLINE_MAX_POINTS);
        assert_eq!(quote.sparkline.first().copied(), Some(135.025));
        assert_eq!(quote.sparkline.last().copied(), Some(134.93));
        assert_eq!(quote.market_cap, None);
    }

    #[test]
    fn parses_euro_fixture() {
        let quote = parse_chart(SAP_FIXTURE, "SAP.DE").expect("sap fixture parses");
        assert_eq!(quote.currency, "EUR");
        assert_eq!(quote.symbol, "SAP.DE");
        assert_eq!(quote.name.as_deref(), Some("SAP SE"));
        assert_eq!(quote.exchange.as_deref(), Some("XETRA"));
        assert_eq!(quote.price, 187.48);
        assert_eq!(quote.change, -2.68);
        assert_eq!(quote.change_percent, -1.41);
        assert_eq!(format_money(quote.price, &quote.currency), "€187.48");
        assert_eq!(format_change(quote.change, quote.change_percent, 2), "-2.68 (-1.41%)");
        assert_eq!(quote.updated_at.as_deref(), Some("2026-12-22T16:36:54Z"));
    }

    #[test]
    fn unknown_symbol_fixture_is_not_found() {
        assert_eq!(parse_chart(NOT_FOUND_FIXTURE, "ZZZZ"), Err(ParseError::UnknownSymbol));
    }

    #[test]
    fn error_payload_in_200_body_is_classified() {
        let body = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
        assert_eq!(parse_chart(body, "ZZZZ"), Err(ParseError::UnknownSymbol));
        let body = r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"Invalid range"}}}"#;
        assert!(matches!(parse_chart(body, "NVDA"), Err(ParseError::Unavailable(_))));
        let body = r#"{"chart":{"result":null,"error":null}}"#;
        assert!(matches!(parse_chart(body, "NVDA"), Err(ParseError::Unavailable(_))));
    }

    #[test]
    fn malformed_or_missing_fields_are_unavailable() {
        for body in [
            "",
            "not json",
            "{}",
            r#"{"chart":{}}"#,
            r#"{"chart":{"result":[]}}"#,
            r#"{"chart":{"result":[{}]}}"#,
            r#"{"chart":{"result":[{"meta":{}}]}}"#,
        ] {
            assert!(matches!(parse_chart(body, "NVDA"), Err(ParseError::Unavailable(_))), "body: {body}");
        }
        // No price anywhere.
        let no_price = r#"{"chart":{"result":[{"meta":{"currency":"USD","chartPreviousClose":10.0},"indicators":{"quote":[{"close":[null,null]}]}}]}}"#;
        assert!(matches!(parse_chart(no_price, "X"), Err(ParseError::Unavailable(_))));
        // No previous close → change cannot be computed honestly.
        let no_prev = r#"{"chart":{"result":[{"meta":{"currency":"USD","regularMarketPrice":10.0}}]}}"#;
        assert!(matches!(parse_chart(no_prev, "X"), Err(ParseError::Unavailable(_))));
        // No currency → unavailable rather than guessing USD.
        let no_currency = r#"{"chart":{"result":[{"meta":{"regularMarketPrice":10.0,"chartPreviousClose":9.0}}]}}"#;
        assert!(matches!(parse_chart(no_currency, "X"), Err(ParseError::Unavailable(_))));
        // Zero previous close would divide by zero.
        let zero_prev = r#"{"chart":{"result":[{"meta":{"currency":"USD","regularMarketPrice":10.0,"chartPreviousClose":0}}]}}"#;
        assert!(matches!(parse_chart(zero_prev, "X"), Err(ParseError::Unavailable(_))));
    }

    #[test]
    fn optional_fields_degrade_gracefully() {
        let body = r#"{
            "chart": {"result": [{
                "meta": {
                    "currency": "chf", "symbol": "nesn.sw", "regularMarketPrice": 88.5,
                    "previousClose": 89.0, "regularMarketDayHigh": 0, "regularMarketTime": 0,
                    "shortName": "Nestlé S.A."
                },
                "indicators": {"quote": [{"close": [88.1, null, 88.5, null]}]}
            }]}
        }"#;
        let quote = parse_chart(body, "NESN.SW").expect("optional fields");
        assert_eq!(quote.symbol, "NESN.SW");
        assert_eq!(quote.currency, "CHF");
        assert_eq!(quote.name.as_deref(), Some("Nestlé S.A."));
        assert_eq!(quote.exchange, None);
        assert_eq!(quote.price, 88.5);
        assert_eq!(quote.previous_close, Some(89.0));
        assert_eq!(quote.change, -0.5);
        assert_eq!(quote.change_percent, -0.56);
        assert_eq!(quote.day_high, None);
        assert_eq!(quote.day_low, None);
        assert_eq!(quote.fifty_two_week_high, None);
        assert_eq!(quote.volume, None);
        assert_eq!(quote.updated_at, None);
        assert_eq!(quote.sparkline, vec![88.1, 88.5]);
    }

    #[test]
    fn price_falls_back_to_last_close_when_regular_market_price_missing() {
        let body = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"ABC","chartPreviousClose":10.0},"indicators":{"quote":[{"close":[10.2,null,10.5]}]}}]}}"#;
        let quote = parse_chart(body, "ABC").expect("fallback price");
        assert_eq!(quote.price, 10.5);
        assert_eq!(quote.change, 0.5);
        assert_eq!(quote.change_percent, 5.0);
    }

    #[test]
    fn downsample_preserves_endpoints_and_length() {
        let points: Vec<f64> = (0..79).map(|i| i as f64).collect();
        let out = downsample(&points, 60);
        assert_eq!(out.len(), 60);
        assert_eq!(out.first().copied(), Some(0.0));
        assert_eq!(out.last().copied(), Some(78.0));
        assert!(out.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(downsample(&points, 100), points);
        assert_eq!(downsample(&points[..2], 60), vec![0.0, 1.0]);
        assert_eq!(downsample(&[], 60), Vec::<f64>::new());
        assert_eq!(downsample(&points, 1), points);
    }

    #[test]
    fn iso8601_formatting() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_797_973_200), "2026-12-22T21:00:00Z");
        assert_eq!(iso8601_utc(1_797_957_414), "2026-12-22T16:36:54Z");
        assert_eq!(iso8601_utc(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(iso8601_utc(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn money_formatting_per_currency() {
        assert_eq!(format_money(123.45, "USD"), "$123.45");
        assert_eq!(format_money(1234.5, "USD"), "$1,234.50");
        assert_eq!(format_money(0.4521, "USD"), "$0.4521");
        assert_eq!(format_money(123.45, "EUR"), "€123.45");
        assert_eq!(format_money(123.45, "GBP"), "£123.45");
        assert_eq!(format_money(123.45, "CHF"), "123.45 CHF");
        assert_eq!(format_money(123.45, "ils"), "123.45 ILS");
        assert_eq!(format_money(1234567.891, "JPY"), "1,234,567.89 JPY");
    }

    #[test]
    fn change_formatting_signs_and_flat() {
        assert_eq!(format_change(2.31, 1.91, 2), "+2.31 (+1.91%)");
        assert_eq!(format_change(-6.51, -4.6023, 2), "-6.51 (-4.60%)");
        assert_eq!(format_change(0.0, 0.0, 2), "0.00 (0.00%)");
        assert_eq!(format_change(0.004, 0.0, 2), "0.00 (0.00%)");
        assert_eq!(format_change(0.0, 0.004, 2), "0.00 (0.00%)");
        assert_eq!(format_change(0.0, 0.02, 2), "+0.00 (+0.02%)");
        assert_eq!(format_change(0.0012, 0.26, 4), "+0.0012 (+0.26%)");
        assert_eq!(direction(2.31, 1.91, 2), "up");
        assert_eq!(direction(-0.01, -0.02, 2), "down");
        assert_eq!(direction(0.0, 0.0, 2), "flat");
    }

    #[test]
    fn builds_result_item_matching_the_contract() {
        let item = sample_quote().item_json();
        assert_eq!(item["id"], "stocks:NVDA");
        assert_eq!(item["title"], "NVDA · $123.45");
        assert_eq!(item["subtitle"], "NVIDIA Corporation · +2.31 (+1.91%)");
        assert_eq!(item["category"], "stock");
        assert_eq!(item["icon"], json!({"type": "symbol", "name": "chart"}));
        assert_eq!(
            item["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+2.31 (+1.91%)"})
        );
        assert_eq!(item["score"], 0.96);
        assert_eq!(item["provider"], "stocks");
        assert_eq!(item["badge"], "Stock");

        let actions = item["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0]["id"], "stocks:NVDA:open");
        assert_eq!(actions[0]["title"], "Open in Yahoo Finance");
        assert_eq!(actions[0]["kind"], json!({"type": "openUrl", "url": "https://finance.yahoo.com/quote/NVDA"}));
        assert_eq!(actions[0]["isPrimary"], true);
        assert_eq!(actions[1]["kind"], json!({"type": "copyText", "text": "NVDA $123.45 +2.31 (+1.91%)"}));
        assert_eq!(actions[2]["kind"], json!({"type": "copyText", "text": "123.45 USD"}));
        assert_eq!(actions[2]["isPrimary"], false);

        let preview = &item["preview"];
        assert_eq!(preview["type"], "stock");
        assert_eq!(preview["symbol"], "NVDA");
        assert_eq!(preview["name"], "NVIDIA Corporation");
        assert_eq!(preview["exchange"], "NasdaqGS");
        assert_eq!(preview["currency"], "USD");
        assert_eq!(preview["price"], 123.45);
        assert_eq!(preview["change"], 2.31);
        assert_eq!(preview["changePercent"], 1.91);
        assert_eq!(preview["previousClose"], 121.14);
        assert_eq!(preview["dayHigh"], 124.0);
        assert_eq!(preview["dayLow"], 120.9);
        assert_eq!(preview["fiftyTwoWeekHigh"], 140.76);
        assert_eq!(preview["fiftyTwoWeekLow"], 39.23);
        assert_eq!(preview["volume"], 123_456_789u64);
        assert_eq!(preview["sparkline"], json!([120.9, 121.2, 122.0, 123.45]));
        assert_eq!(preview["updatedAt"], "2026-12-23T07:05:00Z");
        assert_eq!(preview["stale"], false);
        assert_eq!(preview["source"], "Yahoo Finance");
        assert_eq!(preview["url"], "https://finance.yahoo.com/quote/NVDA");
        assert!(preview.get("marketCap").is_none());

        assert_eq!(
            item["metadata"],
            json!({
                "symbol": "NVDA",
                "direction": "up",
                "currency": "USD",
                "exchange": "NasdaqGS",
                "price": "123.45",
                "change": "2.31",
                "changePercent": "1.91"
            })
        );
    }

    #[test]
    fn item_degrades_without_name_or_exchange_and_marks_stale() {
        let mut quote = sample_quote();
        quote.name = None;
        quote.exchange = None;
        quote.stale = true;
        quote.change = -6.51;
        quote.change_percent = -4.60;
        let item = quote.item_json();
        assert_eq!(item["subtitle"], "-6.51 (-4.60%)");
        assert_eq!(item["metadata"]["direction"], "down");
        assert!(item["metadata"].get("exchange").is_none());
        assert_eq!(item["metadata"]["stale"], "true");
        assert_eq!(item["preview"]["stale"], true);
        assert_eq!(
            item["iconState"],
            json!({"tone": "stale", "direction": "down", "label": "-6.51 (-4.60%)"})
        );
    }

    #[test]
    fn icon_state_maps_direction_and_staleness_to_tones() {
        let up = sample_quote();
        assert_eq!(
            up.icon_state_json(),
            json!({"tone": "positive", "direction": "up", "label": "+2.31 (+1.91%)"})
        );
        assert_eq!(up.item_json()["iconState"]["tone"], "positive");

        let mut down = sample_quote();
        down.price = 134.93;
        down.change = -6.51;
        down.change_percent = -4.60;
        assert_eq!(
            down.icon_state_json(),
            json!({"tone": "negative", "direction": "down", "label": "-6.51 (-4.60%)"})
        );
        assert_eq!(down.item_json()["iconState"]["tone"], "negative");

        let mut flat = sample_quote();
        flat.change = 0.0;
        flat.change_percent = 0.0;
        assert_eq!(
            flat.icon_state_json(),
            json!({"tone": "neutral", "direction": "flat", "label": "0.00 (0.00%)"})
        );
        assert_eq!(flat.item_json()["iconState"]["tone"], "neutral");

        let mut stale = sample_quote();
        stale.stale = true;
        assert_eq!(
            stale.icon_state_json(),
            json!({"tone": "stale", "direction": "up", "label": "+2.31 (+1.91%)"})
        );
        assert_eq!(stale.item_json()["iconState"]["tone"], "stale");

        let mut stale_down = down;
        stale_down.stale = true;
        assert_eq!(
            stale_down.icon_state_json(),
            json!({"tone": "stale", "direction": "down", "label": "-6.51 (-4.60%)"})
        );
    }

    #[test]
    fn non_usd_item_formats_amounts_and_copy_text() {
        let quote = parse_chart(SAP_FIXTURE, "SAP.DE").unwrap();
        let item = quote.item_json();
        assert_eq!(item["id"], "stocks:SAP.DE");
        assert_eq!(item["title"], "SAP.DE · €187.48");
        assert_eq!(item["subtitle"], "SAP SE · -2.68 (-1.41%)");
        assert_eq!(item["actions"][1]["kind"]["text"], "SAP.DE €187.48 -2.68 (-1.41%)");
        assert_eq!(item["actions"][2]["kind"]["text"], "187.48 EUR");
        assert_eq!(item["metadata"]["exchange"], "XETRA");
        assert_eq!(item["metadata"]["direction"], "down");
    }

    #[test]
    fn quote_round_trips_through_cache_json() {
        let quote = sample_quote();
        let text = serde_json::to_string(&quote).unwrap();
        let back: Quote = serde_json::from_str(&text).unwrap();
        assert_eq!(back, quote);
    }
}
