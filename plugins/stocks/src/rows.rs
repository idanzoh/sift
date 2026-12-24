//! Stock query parsing (`$watchlist`, `$portfolio`, `$pos NVDA 10 @ 120.50`) and the result-item
//! builders for quote rows, watchlist rows, position rows, empty states and the portfolio
//! summary. Base quote rows always start from [`Quote::item_json`] so they share its contract
//! (and any state fields other work attaches there).

use serde_json::{json, Map, Value};

use crate::portfolio::{
    format_money_fixed, format_shares, format_signed_money, format_signed_percent, summary_headline,
    PortfolioSummary, PositionMetrics,
};
use crate::quote::{normalize_ticker, parse_ticker, Quote, QUOTE_PAGE};
use crate::store::{validate_avg_cost, validate_shares};

pub const SCORE_QUOTE: f32 = 0.96;
pub const SCORE_SUMMARY: f32 = 0.97;
pub const SCORE_LIST_ROW: f32 = 0.90;

pub const HANDLER_WATCHLIST: &str = "watchlist";
pub const HANDLER_POSITION: &str = "position";

pub const WATCHLIST_EMPTY_ID: &str = "stocks:watchlist:empty";
pub const PORTFOLIO_SUMMARY_ID: &str = "stocks:portfolio:summary";
pub const PORTFOLIO_ADD_ACTION: &str = "stocks:portfolio:position-add";
pub const POSITION_ERROR_ID: &str = "stocks:pos:error";

const WATCHLIST_ALIASES: &[&str] = &["$watchlist", "$watch", "$wl"];
const PORTFOLIO_ALIASES: &[&str] = &["$portfolio", "$portfolios", "$positions", "$port", "$pos", "$holdings"];
const POSITION_COMMANDS: &[&str] = &["$pos", "$position"];

#[derive(Debug, Clone, PartialEq)]
pub enum StockQuery {
    Quote(String),
    Watchlist,
    Portfolio,
    PositionSet { symbol: String, shares: f64, avg_cost: f64 },
    PositionShow(String),
    PositionError(String),
    None,
}

/// Parse the raw query the host forwarded into one of the Stocks plugin's query shapes.
/// Anything that is neither a `$TICKER` quote nor one of the watchlist/portfolio forms is
/// [`StockQuery::None`] so other providers keep handling it.
pub fn parse_stock_query(raw: &str) -> StockQuery {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return StockQuery::None;
    }
    let head = tokens[0].to_ascii_lowercase();
    if tokens.len() == 1 {
        if WATCHLIST_ALIASES.contains(&head.as_str()) {
            return StockQuery::Watchlist;
        }
        if PORTFOLIO_ALIASES.contains(&head.as_str()) {
            return StockQuery::Portfolio;
        }
        return match parse_ticker(raw) {
            Some(symbol) => StockQuery::Quote(symbol),
            None => StockQuery::None,
        };
    }
    if POSITION_COMMANDS.contains(&head.as_str()) {
        return parse_position_command(&tokens[1..]);
    }
    if WATCHLIST_ALIASES.contains(&head.as_str()) || PORTFOLIO_ALIASES.contains(&head.as_str()) {
        return StockQuery::None;
    }
    match parse_ticker(raw) {
        Some(symbol) => StockQuery::Quote(symbol),
        None => StockQuery::None,
    }
}

fn parse_position_command(args: &[&str]) -> StockQuery {
    let Some(ticker_token) = args.first() else {
        return StockQuery::Portfolio;
    };
    let Some(symbol) = normalize_ticker(ticker_token) else {
        return StockQuery::PositionError(
            "Enter a valid ticker symbol, e.g. $pos NVDA 10 @ 120.50".into(),
        );
    };
    if args.len() == 1 {
        return StockQuery::PositionShow(symbol);
    }
    let usage = || StockQuery::PositionError("Use: $pos NVDA 10 @ 120.50".into());
    if args.len() == 2 && args[1].contains('@') {
        let (shares, cost) = args[1].split_once('@').unwrap();
        return finish_position(symbol, shares, cost);
    }
    if args.len() == 3 {
        return finish_position(symbol, args[1], args[2]);
    }
    if args.len() == 4 && args[2] == "@" {
        return finish_position(symbol, args[1], args[3]);
    }
    usage()
}

fn finish_position(symbol: String, shares_token: &str, cost_token: &str) -> StockQuery {
    let Some(shares_raw) = parse_decimal(shares_token) else {
        return StockQuery::PositionError("Shares must be a positive number".into());
    };
    let shares = match validate_shares(shares_raw) {
        Ok(value) => value,
        Err(message) => return StockQuery::PositionError(message),
    };
    let Some(cost_raw) = parse_decimal(cost_token) else {
        return StockQuery::PositionError("Average cost must be a positive number".into());
    };
    let avg_cost = match validate_avg_cost(cost_raw) {
        Ok(value) => value,
        Err(message) => return StockQuery::PositionError(message),
    };
    StockQuery::PositionSet {
        symbol,
        shares,
        avg_cost,
    }
}

fn parse_decimal(token: &str) -> Option<f64> {
    let trimmed = token.trim().trim_start_matches(['$', '€', '£']).trim();
    let cleaned = trimmed.replace(',', "");
    let cleaned = cleaned.strip_prefix('+').unwrap_or(&cleaned);
    if cleaned.is_empty() || !cleaned.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') {
        return None;
    }
    cleaned.parse::<f64>().ok().filter(|v| v.is_finite())
}

// --- Action ids ------------------------------------------------------------------------------

pub fn action_id(symbol: &str, suffix: &str) -> String {
    format!("stocks:{symbol}:{suffix}")
}

pub fn action_suffix(action_id: &str) -> &str {
    action_id.rsplit(':').next().unwrap_or("")
}

/// Extract the ticker segment from `stocks:<SYMBOL>:<suffix>` (not from summary items).
pub fn symbol_from_action_id(action_id: &str) -> Option<String> {
    let rest = action_id.strip_prefix("stocks:")?;
    let (symbol, suffix) = rest.rsplit_once(':')?;
    if suffix.is_empty() {
        return None;
    }
    let symbol = symbol.trim();
    if symbol.is_empty() || symbol.eq_ignore_ascii_case("portfolio") || symbol.eq_ignore_ascii_case("watchlist") {
        return None;
    }
    normalize_ticker(symbol)
}

pub fn custom_action(id: impl Into<String>, title: impl Into<String>, handler: &str, is_primary: bool) -> Value {
    json!({
        "id": id.into(),
        "title": title.into(),
        "kind": { "type": "custom", "handler": handler },
        "isPrimary": is_primary,
    })
}

fn open_action(symbol: &str) -> Value {
    json!({
        "id": action_id(symbol, "open"),
        "title": "Open in Yahoo Finance",
        "kind": { "type": "openUrl", "url": format!("{QUOTE_PAGE}{symbol}") },
        "isPrimary": true,
    })
}

fn copy_action(symbol: &str, suffix: &str, title: &str, text: String) -> Value {
    json!({
        "id": action_id(symbol, suffix),
        "title": title,
        "kind": { "type": "copyText", "text": text },
        "isPrimary": false,
    })
}

// --- Item builders ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Quote,
    Watchlist,
    Position,
    PortfolioRow,
    Portfolio,
    WatchlistEmpty,
    PositionError,
}

impl View {
    pub fn as_str(self) -> &'static str {
        match self {
            View::Quote => "quote",
            View::Watchlist => "watchlist",
            View::Position => "position",
            View::PortfolioRow => "positionRow",
            View::Portfolio => "portfolio",
            View::WatchlistEmpty => "watchlistEmpty",
            View::PositionError => "positionError",
        }
    }
}

pub struct QuoteItemContext<'a> {
    pub view: View,
    pub watchlisted: bool,
    pub watch_index: Option<usize>,
    pub watch_count: usize,
    pub position: Option<&'a PositionMetrics>,
    pub diagnostic: Option<&'a str>,
    pub score: f32,
    pub include_watch_move: bool,
}

/// Build a live quote row/card from the plugin's base `Quote::item_json()` and layer the
/// watchlist/position metadata and actions on top.
pub fn build_quote_item(quote: &Quote, ctx: &QuoteItemContext) -> Value {
    let mut item = quote.item_json();
    item["iconState"] = quote.icon_state_json();
    let symbol = quote.symbol.clone();
    let mut actions = item["actions"].as_array().cloned().unwrap_or_default();
    actions.push(custom_action(
        action_id(&symbol, if ctx.watchlisted { "watchlist-remove" } else { "watchlist-add" }),
        if ctx.watchlisted { "Remove from Watchlist".to_string() } else { format!("Add {symbol} to Watchlist") },
        HANDLER_WATCHLIST,
        false,
    ));
    if ctx.include_watch_move && ctx.watchlisted {
        let count = ctx.watch_count;
        let index = ctx.watch_index.unwrap_or(0);
        if index > 1 {
            actions.push(custom_action(action_id(&symbol, "watchlist-up"), "Move Up", HANDLER_WATCHLIST, false));
        }
        if index > 0 && index < count {
            actions.push(custom_action(action_id(&symbol, "watchlist-down"), "Move Down", HANDLER_WATCHLIST, false));
        }
    }
    match ctx.position {
        Some(_) => {
            actions.push(custom_action(action_id(&symbol, "position-edit"), "Edit Position", HANDLER_POSITION, false));
            actions.push(custom_action(action_id(&symbol, "position-remove"), "Remove Position", HANDLER_POSITION, false));
        }
        None => {
            actions.push(custom_action(action_id(&symbol, "position-add"), "Add Position", HANDLER_POSITION, false));
        }
    }
    item["actions"] = Value::Array(actions);
    item["score"] = json!(ctx.score);

    if let Some(metrics) = ctx.position {
        if ctx.view == View::PortfolioRow {
            item["id"] = json!(format!("stocks:position:{symbol}"));
            item["title"] = json!(match metrics.market_value {
                Some(value) => format!("{symbol} · {}", format_money_fixed(value, &metrics.currency, 2)),
                None => format!("{symbol} · {} sh", format_shares(metrics.shares)),
            });
            item["subtitle"] = json!(metrics.row_subtitle());
            item["badge"] = json!("Position");
        } else {
            item["badge"] = json!("Stock");
        }
    }
    if ctx.view == View::Position {
        item["badge"] = json!("Position");
    }

    if let Some(meta) = item.get_mut("metadata").and_then(Value::as_object_mut) {
        meta.insert("view".into(), json!(ctx.view.as_str()));
        meta.insert("watchlisted".into(), json!(ctx.watchlisted.to_string()));
        meta.insert("watchlistCount".into(), json!(ctx.watch_count.to_string()));
        if let Some(index) = ctx.watch_index {
            meta.insert("watchlistIndex".into(), json!(index.to_string()));
        }
        if let Some(diag) = ctx.diagnostic {
            meta.insert("diagnostic".into(), json!(diag));
        }
        if let Some(row_meta) = match ctx.view {
            View::Watchlist => Some("Watchlist"),
            View::PortfolioRow => Some("Position"),
            View::Position => Some("Position"),
            _ => None,
        } {
            meta.insert("rowMeta".into(), json!(row_meta));
        }
        if let Some(metrics) = ctx.position {
            for (key, value) in metrics.metadata() {
                meta.insert(key, json!(value));
            }
        }
    }
    item
}

pub fn build_watchlist_empty_item(diagnostic: Option<&str>) -> Value {
    let mut meta = Map::new();
    meta.insert("view".into(), json!(View::WatchlistEmpty.as_str()));
    meta.insert("rowMeta".into(), json!("Watchlist"));
    meta.insert("watchlisted".into(), json!("false"));
    meta.insert("watchlistCount".into(), json!("0"));
    if let Some(diag) = diagnostic {
        meta.insert("diagnostic".into(), json!(diag));
    }
    let body = match diagnostic {
        Some(_) => "Your watchlist file was unreadable and has been reset — the original was backed up beside it. Search for a stock like $NVDA, open its preview card and choose Add to Watchlist to start again.".to_string(),
        None => "Track the stocks you care about. Search for a ticker like $NVDA, open its preview card and choose Add to Watchlist — then type $watchlist to see live quotes for everything you follow.".to_string(),
    };
    json!({
        "id": WATCHLIST_EMPTY_ID,
        "title": "Your watchlist is empty",
        "subtitle": "Search $NVDA and add it to your watchlist",
        "category": "stock",
        "icon": { "type": "symbol", "name": "chart" },
        "score": SCORE_LIST_ROW,
        "provider": "stocks",
        "badge": "Watchlist",
        "actions": [],
        "preview": { "type": "text", "title": "Watchlist", "body": body },
        "metadata": Value::Object(meta),
    })
}

pub fn build_watchlist_unavailable_item(
    symbol: &str,
    index: usize,
    count: usize,
    reason: &str,
    watchlisted_position: Option<&PositionMetrics>,
    diagnostic: Option<&str>,
) -> Value {
    let mut actions = vec![open_action(symbol)];
    actions.push(custom_action(action_id(symbol, "watchlist-remove"), "Remove from Watchlist", HANDLER_WATCHLIST, false));
    if index > 1 {
        actions.push(custom_action(action_id(symbol, "watchlist-up"), "Move Up", HANDLER_WATCHLIST, false));
    }
    if index < count {
        actions.push(custom_action(action_id(symbol, "watchlist-down"), "Move Down", HANDLER_WATCHLIST, false));
    }
    if watchlisted_position.is_some() {
        actions.push(custom_action(action_id(symbol, "position-edit"), "Edit Position", HANDLER_POSITION, false));
        actions.push(custom_action(action_id(symbol, "position-remove"), "Remove Position", HANDLER_POSITION, false));
    } else {
        actions.push(custom_action(action_id(symbol, "position-add"), "Add Position", HANDLER_POSITION, false));
    }
    let mut meta = Map::new();
    meta.insert("view".into(), json!(View::Watchlist.as_str()));
    meta.insert("rowMeta".into(), json!("Watchlist"));
    meta.insert("watchlisted".into(), json!("true"));
    meta.insert("watchlistIndex".into(), json!(index.to_string()));
    meta.insert("watchlistCount".into(), json!(count.to_string()));
    meta.insert("unavailable".into(), json!(reason));
    if let Some(diag) = diagnostic {
        meta.insert("diagnostic".into(), json!(diag));
    }
    if let Some(metrics) = watchlisted_position {
        meta.insert("position".into(), json!("true"));
        for (key, value) in metrics.metadata() {
            meta.insert(key, json!(value));
        }
    }
    json!({
        "id": format!("stocks:{symbol}"),
        "title": format!("{symbol} · unavailable"),
        "subtitle": reason,
        "category": "stock",
        "icon": { "type": "symbol", "name": "chart" },
        "score": SCORE_LIST_ROW,
        "provider": "stocks",
        "badge": "Watchlist",
        "actions": actions,
        "preview": {
            "type": "text",
            "title": format!("{symbol} · no live quote"),
            "body": format!("{reason}. The watchlist entry is still saved — try again once a quote is available, or remove it with the button below.")
        },
        "metadata": Value::Object(meta),
    })
}

fn portfolio_icon_state(summary: &PortfolioSummary) -> Option<Value> {
    let group = summary.groups.iter().find(|group| group.market_value.is_some())?;
    let day_pl = group.day_pl?;
    let day_pct = group.day_pl_percent.unwrap_or(0.0);
    let day_rounded = (day_pl * 100.0).round() / 100.0;
    let direction = if day_rounded > 0.0 {
        "up"
    } else if day_rounded < 0.0 {
        "down"
    } else {
        "flat"
    };
    let tone = if group.stale {
        "stale"
    } else {
        match direction {
            "up" => "positive",
            "down" => "negative",
            _ => "neutral",
        }
    };
    Some(json!({
        "tone": tone,
        "direction": direction,
        "label": format!(
            "{} ({})",
            format_signed_money(day_pl, &group.currency),
            format_signed_percent(day_pct)
        ),
    }))
}

pub fn build_portfolio_item(summary: &PortfolioSummary) -> Value {
    let (title, subtitle) = summary_headline(summary);
    let (currency, price, change, change_percent) = summary
        .groups
        .iter()
        .find(|group| group.market_value.is_some())
        .map(|group| {
            (
                group.currency.clone(),
                group.market_value.unwrap_or(0.0),
                group.day_pl.unwrap_or(0.0),
                group.day_pl_percent.unwrap_or(0.0),
            )
        })
        .unwrap_or_else(|| ("USD".into(), 0.0, 0.0, 0.0));
    let mut meta = Map::new();
    meta.insert("view".into(), json!(View::Portfolio.as_str()));
    meta.insert("rowMeta".into(), json!("Portfolio"));
    meta.insert("watchlisted".into(), json!("false"));
    meta.insert("watchlistCount".into(), json!("0"));
    meta.insert("positionCount".into(), json!(summary.position_count.to_string()));
    meta.insert("pricedCount".into(), json!(summary.priced_count.to_string()));
    meta.insert("unpricedCount".into(), json!(summary.unpriced_count.to_string()));
    if let Some(diag) = &summary.diagnostic {
        meta.insert("diagnostic".into(), json!(diag));
    }
    meta.insert(
        "portfolioSummary".into(),
        json!(serde_json::to_string(summary).unwrap_or_else(|_| "{}".into())),
    );
    let mut item = json!({
        "id": PORTFOLIO_SUMMARY_ID,
        "title": title,
        "subtitle": subtitle,
        "category": "stock",
        "icon": { "type": "symbol", "name": "chart" },
        "score": SCORE_SUMMARY,
        "provider": "stocks",
        "badge": "Portfolio",
        "actions": [custom_action(PORTFOLIO_ADD_ACTION, "Add Position", HANDLER_POSITION, true)],
        "preview": {
            "type": "stock",
            "symbol": "Portfolio",
            "currency": currency,
            "price": price,
            "change": change,
            "changePercent": change_percent,
            "source": "Yahoo Finance",
            "stale": false,
        },
        "metadata": Value::Object(meta),
    });
    if let Some(state) = portfolio_icon_state(summary) {
        item["iconState"] = state;
    }
    item
}

pub fn build_portfolio_unavailable_row(
    metrics: &PositionMetrics,
    watchlisted: bool,
    watch_index: Option<usize>,
    watch_count: usize,
    reason: &str,
    diagnostic: Option<&str>,
) -> Value {
    let symbol = metrics.symbol.clone();
    let mut actions = vec![custom_action(
        action_id(&symbol, "position-edit"),
        "Edit Position",
        HANDLER_POSITION,
        true,
    )];
    actions.push(custom_action(action_id(&symbol, "position-remove"), "Remove Position", HANDLER_POSITION, false));
    actions.push(custom_action(
        action_id(&symbol, if watchlisted { "watchlist-remove" } else { "watchlist-add" }),
        if watchlisted { "Remove from Watchlist".to_string() } else { format!("Add {symbol} to Watchlist") },
        HANDLER_WATCHLIST,
        false,
    ));
    actions.push(open_action(&symbol));
    actions.push(copy_action(
        &symbol,
        "copy-position",
        "Copy Position",
        format!(
            "{symbol} {} sh @ {}",
            format_shares(metrics.shares),
            format_money_fixed(metrics.avg_cost, &metrics.currency, 2)
        ),
    ));
    let mut meta = Map::new();
    meta.insert("view".into(), json!(View::PortfolioRow.as_str()));
    meta.insert("rowMeta".into(), json!("Position"));
    meta.insert("watchlisted".into(), json!(watchlisted.to_string()));
    meta.insert("watchlistCount".into(), json!(watch_count.to_string()));
    if let Some(index) = watch_index {
        meta.insert("watchlistIndex".into(), json!(index.to_string()));
    }
    meta.insert("unavailable".into(), json!(reason));
    if let Some(diag) = diagnostic {
        meta.insert("diagnostic".into(), json!(diag));
    }
    for (key, value) in metrics.metadata() {
        meta.insert(key, json!(value));
    }
    let note_line = metrics
        .note
        .as_deref()
        .filter(|note| !note.is_empty())
        .map(|note| format!("\nNote: {note}"))
        .unwrap_or_default();
    json!({
        "id": format!("stocks:position:{symbol}"),
        "title": format!("{symbol} · {} sh", format_shares(metrics.shares)),
        "subtitle": metrics.row_subtitle(),
        "category": "stock",
        "icon": { "type": "symbol", "name": "chart" },
        "score": SCORE_LIST_ROW,
        "provider": "stocks",
        "badge": "Position",
        "actions": actions,
        "preview": {
            "type": "text",
            "title": format!("{symbol} position"),
            "body": format!(
                "Shares: {}\nAverage cost: {}\nCost basis: {}\n{reason} — market value and P/L will appear once a quote is available.{note_line}",
                format_shares(metrics.shares),
                format_money_fixed(metrics.avg_cost, &metrics.currency, 2),
                format_money_fixed(metrics.cost_basis, &metrics.currency, 2),
            )
        },
        "metadata": Value::Object(meta),
    })
}

pub fn build_position_error_item(message: &str) -> Value {
    let mut meta = Map::new();
    meta.insert("view".into(), json!(View::PositionError.as_str()));
    meta.insert("rowMeta".into(), json!("Position"));
    meta.insert("watchlisted".into(), json!("false"));
    json!({
        "id": POSITION_ERROR_ID,
        "title": "Invalid position",
        "subtitle": message,
        "category": "stock",
        "icon": { "type": "symbol", "name": "chart" },
        "score": SCORE_LIST_ROW,
        "provider": "stocks",
        "badge": "Position",
        "actions": [],
        "preview": {
            "type": "text",
            "title": "Position not saved",
            "body": format!("{message}\n\nUse: $pos NVDA 10 @ 120.50")
        },
        "metadata": Value::Object(meta),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_watchlist_and_portfolio_aliases() {
        for raw in ["$watchlist", "$WATCHLIST", "  $watch ", "$wl", "$WL"] {
            assert_eq!(parse_stock_query(raw), StockQuery::Watchlist, "raw: {raw}");
        }
        for raw in ["$portfolio", "$Portfolio", "$positions", "$pos", "$port", "  $holdings "] {
            assert_eq!(parse_stock_query(raw), StockQuery::Portfolio, "raw: {raw}");
        }
        assert_eq!(parse_stock_query("$nvda"), StockQuery::Quote("NVDA".into()));
        assert_eq!(parse_stock_query("$NVDA stock"), StockQuery::Quote("NVDA".into()));
        assert_eq!(parse_stock_query("$brk.b price"), StockQuery::Quote("BRK.B".into()));
        assert_eq!(parse_stock_query("$SAP.DE"), StockQuery::Quote("SAP.DE".into()));
    }

    #[test]
    fn parses_position_command_syntax() {
        assert_eq!(
            parse_stock_query("$pos NVDA 10 @ 120.50"),
            StockQuery::PositionSet { symbol: "NVDA".into(), shares: 10.0, avg_cost: 120.5 }
        );
        assert_eq!(
            parse_stock_query("$position nvda 1.25 118.4"),
            StockQuery::PositionSet { symbol: "NVDA".into(), shares: 1.25, avg_cost: 118.4 }
        );
        assert_eq!(
            parse_stock_query("$pos NVDA 10@120.5"),
            StockQuery::PositionSet { symbol: "NVDA".into(), shares: 10.0, avg_cost: 120.5 }
        );
        assert_eq!(
            parse_stock_query("$pos NVDA 5 @ $99.95"),
            StockQuery::PositionSet { symbol: "NVDA".into(), shares: 5.0, avg_cost: 99.95 }
        );
        assert_eq!(
            parse_stock_query("$pos NVDA 1,000 @ 1,200.5"),
            StockQuery::PositionSet { symbol: "NVDA".into(), shares: 1000.0, avg_cost: 1200.5 }
        );
        assert_eq!(parse_stock_query("$pos NVDA"), StockQuery::PositionShow("NVDA".into()));
        assert_eq!(parse_stock_query("$pos brk.b"), StockQuery::PositionShow("BRK.B".into()));
    }

    #[test]
    fn rejects_invalid_position_commands_with_friendly_errors() {
        assert!(matches!(parse_stock_query("$pos NVDA 0 @ 120"), StockQuery::PositionError(m) if m.contains("Shares")));
        assert!(matches!(parse_stock_query("$pos NVDA -5 @ 120"), StockQuery::PositionError(m) if m.contains("Shares")));
        assert!(matches!(parse_stock_query("$pos NVDA 10 @ -1"), StockQuery::PositionError(m) if m.contains("Average cost")));
        assert!(matches!(parse_stock_query("$pos NVDA ten @ 120"), StockQuery::PositionError(m) if m.contains("Shares")));
        assert!(matches!(parse_stock_query("$pos NVDA 10 @"), StockQuery::PositionError(m) if m.contains("Average cost")));
        assert!(matches!(parse_stock_query("$pos NVDA 10 @ 120 extra"), StockQuery::PositionError(m) if m.contains("Use:")));
        assert!(matches!(parse_stock_query("$pos $100 10 @ 120"), StockQuery::PositionError(m) if m.contains("ticker")));
    }

    #[test]
    fn non_stock_queries_stay_untouched() {
        for raw in ["", "  ", "nvda", "hello world", "$100 to EUR", "$watchlist extra", "$portfolio news", "apple $AAPL", "NVDA and AAPL"] {
            assert_eq!(parse_stock_query(raw), StockQuery::None, "raw: {raw}");
        }
    }

    #[test]
    fn action_ids_map_back_to_symbols() {
        assert_eq!(symbol_from_action_id("stocks:NVDA:watchlist-add").as_deref(), Some("NVDA"));
        assert_eq!(symbol_from_action_id("stocks:BRK.B:position-edit").as_deref(), Some("BRK.B"));
        assert_eq!(symbol_from_action_id("stocks:portfolio:position-add"), None);
        assert_eq!(symbol_from_action_id("stocks:watchlist:empty"), None);
        assert_eq!(action_suffix("stocks:NVDA:watchlist-remove"), "watchlist-remove");
    }
}
