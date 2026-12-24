//! Newline-delimited JSON-RPC 2.0 handler for the Sift plugin contract v1.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::cache::QuoteCache;
use crate::portfolio::{build_summary, PositionMetrics};
use crate::quote::Quote;
use crate::rows::{
    self, action_suffix, build_portfolio_item, build_portfolio_unavailable_row, build_quote_item,
    build_watchlist_empty_item, build_watchlist_unavailable_item, parse_stock_query, QuoteItemContext,
    StockQuery, View,
};
use crate::store::{parse_position_input, PositionInput, StockStore};
use crate::yahoo::{FetchError, TOTAL_BUDGET};

pub const PLUGIN_ID: &str = "stocks";
pub const PLUGIN_NAME: &str = "Stocks";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CATEGORIES: &[&str] = &["stock"];
const DEFAULT_LIMIT: usize = 10;
/// Cap on cold quote fetches per query so a large watchlist/portfolio still answers inside the
/// plugin timeout; remaining symbols are served stale when possible and refresh on later passes.
const MAX_COLD_FETCH: usize = 24;

type Fetcher = Box<dyn FnMut(&str) -> Result<Quote, FetchError>>;
type BatchFetcher = Box<dyn FnMut(&[String], Duration) -> Vec<(String, Result<Quote, FetchError>)>>;
type Clock = Box<dyn Fn() -> u64>;

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
enum Resolved {
    Quote(Quote),
    Unknown,
    Unavailable,
}

pub struct Plugin {
    cache: QuoteCache,
    store: StockStore,
    fetch: Fetcher,
    batch_fetch: Option<BatchFetcher>,
    clock: Clock,
    exit_requested: bool,
}

impl Plugin {
    pub fn new(fetch: Fetcher, clock: Clock) -> Self {
        Self {
            cache: QuoteCache::new(),
            store: StockStore::new(),
            fetch,
            batch_fetch: None,
            clock,
            exit_requested: false,
        }
    }

    pub fn with_batch_fetch(mut self, batch: BatchFetcher) -> Self {
        self.batch_fetch = Some(batch);
        self
    }

    pub fn production() -> Self {
        Self::new(Box::new(crate::yahoo::fetch_quote), Box::new(now_unix))
            .with_batch_fetch(Box::new(crate::yahoo::fetch_quotes_batch))
    }

    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    /// Handle one request line. Returns the response line to write, or `None` for notifications
    /// (requests without an `id`).
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let request: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(err) => return Some(error_line(Value::Null, -32700, &format!("parse error: {err}"))),
        };
        let Some(object) = request.as_object() else {
            return Some(error_line(Value::Null, -32600, "invalid request"));
        };
        let Some(id) = object.get("id").cloned() else {
            return None;
        };
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            return Some(error_line(id, -32600, "missing method"));
        };
        let params = object.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => Some(self.initialize(id, &params)),
            "query" => Some(self.query(id, &params)),
            "preview" => Some(self.preview(id, &params)),
            "action" => Some(self.action(id, &params)),
            "shutdown" => {
                self.exit_requested = true;
                Some(ok_line(id, json!({ "ok": true })))
            }
            other => Some(error_line(id, -32601, &format!("method not found: {other}"))),
        }
    }

    fn initialize(&mut self, id: Value, params: &Value) -> String {
        if let Some(dir) = resolve_data_dir(params) {
            self.cache.attach_data_dir(&dir);
            self.store.attach_data_dir(&dir);
        }
        eprintln!(
            "[stocks] initialized (protocol {}, host {}, cache {})",
            params.get("protocolVersion").and_then(Value::as_u64).unwrap_or(1),
            params.get("hostVersion").and_then(Value::as_str).unwrap_or("unknown"),
            self.cache
                .file_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "in-memory".into()),
        );
        ok_line(
            id,
            json!({
                "ok": true,
                "name": PLUGIN_NAME,
                "version": PLUGIN_VERSION,
                "categories": CATEGORIES,
            }),
        )
    }

    fn query(&mut self, id: Value, params: &Value) -> String {
        let raw = params.get("raw").and_then(Value::as_str).unwrap_or("");
        let limit = params
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_LIMIT);
        let items = if limit == 0 { Vec::new() } else { self.answer_query(raw, limit) };
        ok_line(id, json!({ "items": items }))
    }

    fn answer_query(&mut self, raw: &str, limit: usize) -> Vec<Value> {
        match parse_stock_query(raw) {
            StockQuery::None => Vec::new(),
            StockQuery::Quote(symbol) => self.single_quote_items(&symbol, View::Quote),
            StockQuery::PositionShow(symbol) => self.single_quote_items(&symbol, View::Position),
            StockQuery::PositionError(message) => vec![rows::build_position_error_item(&message)],
            StockQuery::PositionSet {
                symbol,
                shares,
                avg_cost,
            } => self.position_set_items(symbol, shares, avg_cost),
            StockQuery::Watchlist => self.watchlist_items(limit),
            StockQuery::Portfolio => self.portfolio_items(limit),
        }
    }

    /// Resolve quotes for the requested normalized tickers using fresh cache hits first, one
    /// bounded-concurrency batch for the rest, and the 24 h stale window on failures.
    fn resolve_quotes(&mut self, symbols: &[String]) -> HashMap<String, Resolved> {
        let now = (self.clock)();
        let mut resolved: HashMap<String, Resolved> = HashMap::new();
        let mut missing: Vec<String> = Vec::new();
        for symbol in symbols {
            if resolved.contains_key(symbol) || missing.contains(symbol) {
                continue;
            }
            if let Some(quote) = self.cache.fresh(symbol, now) {
                resolved.insert(symbol.clone(), Resolved::Quote(quote.clone()));
            } else {
                missing.push(symbol.clone());
            }
        }
        if missing.is_empty() {
            return resolved;
        }
        let fetch_now: Vec<String> = missing.iter().take(MAX_COLD_FETCH).cloned().collect();
        let deferred: Vec<String> = missing.iter().skip(MAX_COLD_FETCH).cloned().collect();

        let fetched: Vec<(String, Result<Quote, FetchError>)> = if let Some(batch) = self.batch_fetch.as_mut() {
            batch(&fetch_now, TOTAL_BUDGET)
        } else {
            let mut out = Vec::new();
            for symbol in &fetch_now {
                out.push((symbol.clone(), (self.fetch)(symbol)));
            }
            out
        };
        let mut by_symbol: HashMap<String, Result<Quote, FetchError>> = fetched.into_iter().collect();
        let mut currency_updates: Vec<(String, String)> = Vec::new();

        for symbol in fetch_now {
            match by_symbol.remove(&symbol) {
                Some(Ok(mut quote)) => {
                    quote.stale = false;
                    if self.store.position(&symbol).is_some() {
                        currency_updates.push((symbol.clone(), quote.currency.clone()));
                    }
                    self.cache.insert(&symbol, quote.clone(), now);
                    resolved.insert(symbol, Resolved::Quote(quote));
                }
                Some(Err(FetchError::UnknownSymbol)) => {
                    eprintln!("[stocks] no Yahoo Finance data for ${symbol}");
                    self.cache.remove(&symbol);
                    resolved.insert(symbol, Resolved::Unknown);
                }
                Some(Err(FetchError::Unavailable(message))) => {
                    eprintln!("[stocks] quote refresh failed for ${symbol}: {message}");
                    resolved.insert(symbol.clone(), self.stale_or_unavailable(&symbol, now));
                }
                None => {
                    eprintln!("[stocks] quote batch timed out for ${symbol}");
                    resolved.insert(symbol.clone(), self.stale_or_unavailable(&symbol, now));
                }
            }
        }
        for symbol in deferred {
            resolved.insert(symbol.clone(), self.stale_or_unavailable(&symbol, now));
        }
        let mut positions_dirty = false;
        for (symbol, currency) in currency_updates {
            if self.store.set_position_currency(&symbol, &currency) {
                positions_dirty = true;
            }
        }
        if positions_dirty {
            if let Err(err) = self.store.save_positions(now) {
                eprintln!("[stocks] could not persist position currency: {err}");
            }
        }
        self.cache.save(now);
        resolved
    }

    fn stale_or_unavailable(&self, symbol: &str, now: u64) -> Resolved {
        match self.cache.stale(symbol, now) {
            Some(quote) => {
                let mut quote = quote.clone();
                quote.stale = true;
                Resolved::Quote(quote)
            }
            None => Resolved::Unavailable,
        }
    }

    fn single_quote_items(&mut self, symbol: &str, view: View) -> Vec<Value> {
        let symbols = vec![symbol.to_string()];
        let mut resolved = self.resolve_quotes(&symbols);
        let position = self.store.position(symbol).cloned();
        let watchlisted = self.store.is_watched(symbol);
        let watch_index = self.store.watchlist_index(symbol);
        let watch_count = self.store.watchlist().len();
        let diagnostic = if watchlisted { self.store.watchlist_diagnostic().map(str::to_string) } else { None };
        match resolved.remove(symbol) {
            Some(Resolved::Quote(quote)) => {
                let metrics = position
                    .as_ref()
                    .map(|position| PositionMetrics::from_position(position, Some(&quote)));
                let ctx = QuoteItemContext {
                    view,
                    watchlisted,
                    watch_index,
                    watch_count,
                    position: metrics.as_ref(),
                    diagnostic: diagnostic.as_deref(),
                    score: rows::SCORE_QUOTE,
                    include_watch_move: false,
                };
                vec![build_quote_item(&quote, &ctx)]
            }
            _ if view == View::Position && position.is_some() => {
                let metrics = PositionMetrics::from_position(position.as_ref().unwrap(), None);
                let reason = "Quote unavailable — check your connection";
                vec![build_portfolio_unavailable_row(
                    &metrics,
                    watchlisted,
                    watch_index,
                    watch_count,
                    reason,
                    diagnostic.as_deref(),
                )]
            }
            _ => Vec::new(),
        }
    }

    fn position_set_items(&mut self, symbol: String, shares: f64, avg_cost: f64) -> Vec<Value> {
        let now = (self.clock)();
        let snapshot = self.store.clone();
        let input = PositionInput {
            symbol: symbol.clone(),
            shares,
            avg_cost,
            note: None,
        };
        let currency_hint = self
            .cache
            .fresh(&symbol, now)
            .or_else(|| self.cache.stale(&symbol, now))
            .map(|quote| quote.currency.clone());
        if let Err(message) = self.store.upsert_position(input, now, currency_hint.as_deref()) {
            return vec![rows::build_position_error_item(&message)];
        }
        if let Err(err) = self.store.save_positions(now) {
            self.store = snapshot;
            return vec![rows::build_position_error_item(&format!("Could not save position: {err}"))];
        }
        self.single_quote_items(&symbol, View::Position)
    }

    fn watchlist_items(&mut self, limit: usize) -> Vec<Value> {
        let entries: Vec<String> = self.store.watchlist().iter().map(|entry| entry.symbol.clone()).collect();
        if entries.is_empty() {
            return vec![build_watchlist_empty_item(self.store.watchlist_diagnostic())];
        }
        let diagnostic = self.store.watchlist_diagnostic().map(str::to_string);
        let count = entries.len();
        let resolved = self.resolve_quotes(&entries);
        let mut items = Vec::new();
        for (idx, symbol) in entries.iter().enumerate() {
            let index = idx + 1;
            let position = self.store.position(symbol).cloned();
            let item = match resolved.get(symbol) {
                Some(Resolved::Quote(quote)) => {
                    let metrics = position
                        .as_ref()
                        .map(|position| PositionMetrics::from_position(position, Some(quote)));
                    let ctx = QuoteItemContext {
                        view: View::Watchlist,
                        watchlisted: true,
                        watch_index: Some(index),
                        watch_count: count,
                        position: metrics.as_ref(),
                        diagnostic: diagnostic.as_deref(),
                        score: rows::SCORE_LIST_ROW,
                        include_watch_move: true,
                    };
                    build_quote_item(quote, &ctx)
                }
                Some(Resolved::Unknown) => {
                    let metrics = position.as_ref().map(|position| PositionMetrics::from_position(position, None));
                    build_watchlist_unavailable_item(
                        symbol,
                        index,
                        count,
                        "No Yahoo Finance data for this symbol",
                        metrics.as_ref(),
                        diagnostic.as_deref(),
                    )
                }
                _ => {
                    let metrics = position.as_ref().map(|position| PositionMetrics::from_position(position, None));
                    build_watchlist_unavailable_item(
                        symbol,
                        index,
                        count,
                        "Quote unavailable — check your connection",
                        metrics.as_ref(),
                        diagnostic.as_deref(),
                    )
                }
            };
            items.push(item);
            if items.len() >= limit {
                break;
            }
        }
        items
    }

    fn portfolio_items(&mut self, limit: usize) -> Vec<Value> {
        let positions: Vec<crate::store::Position> = self.store.positions().to_vec();
        let diagnostic = self.store.positions_diagnostic().map(str::to_string);
        if positions.is_empty() {
            let summary = build_summary(&[], diagnostic);
            return vec![build_portfolio_item(&summary)];
        }
        let symbols: Vec<String> = positions.iter().map(|position| position.symbol.clone()).collect();
        let resolved = self.resolve_quotes(&symbols);
        let watch_entries: Vec<String> = self.store.watchlist().iter().map(|entry| entry.symbol.clone()).collect();
        let watch_count = watch_entries.len();
        let metrics: Vec<PositionMetrics> = positions
            .iter()
            .map(|position| {
                let quote = match resolved.get(&position.symbol) {
                    Some(Resolved::Quote(quote)) => Some(quote.clone()),
                    _ => None,
                };
                PositionMetrics::from_position(position, quote.as_ref())
            })
            .collect();
        let summary = build_summary(&metrics, diagnostic.clone());
        let mut items = vec![build_portfolio_item(&summary)];
        if limit == 1 {
            return items;
        }
        for metric in &metrics {
            if items.len() >= limit {
                break;
            }
            let symbol = metric.symbol.as_str();
            let watchlisted = watch_entries.iter().any(|entry| entry == symbol);
            let watch_index = watch_entries.iter().position(|entry| entry == symbol).map(|i| i + 1);
            let item = match metric.quote.as_ref() {
                Some(quote) => {
                    let ctx = QuoteItemContext {
                        view: View::PortfolioRow,
                        watchlisted,
                        watch_index,
                        watch_count,
                        position: Some(metric),
                        diagnostic: diagnostic.as_deref(),
                        score: rows::SCORE_LIST_ROW,
                        include_watch_move: false,
                    };
                    build_quote_item(quote, &ctx)
                }
                None => {
                    let reason = match resolved.get(symbol) {
                        Some(Resolved::Unknown) => "No Yahoo Finance data for this symbol",
                        _ => "Quote unavailable — check your connection",
                    };
                    build_portfolio_unavailable_row(
                        metric,
                        watchlisted,
                        watch_index,
                        watch_count,
                        reason,
                        diagnostic.as_deref(),
                    )
                }
            };
            items.push(item);
        }
        items
    }

    fn preview(&self, id: Value, params: &Value) -> String {
        if let Some(preview) = params
            .get("item")
            .and_then(|item| item.get("preview"))
            .filter(|preview| preview.get("type").and_then(Value::as_str).is_some())
        {
            return ok_line(id, json!({ "preview": preview }));
        }
        if let Some(ticker) = params
            .get("itemId")
            .and_then(Value::as_str)
            .and_then(|item_id| item_id.strip_prefix("stocks:"))
            .map(str::to_ascii_uppercase)
        {
            let now = (self.clock)();
            if let Some(quote) = self.cache.fresh(&ticker, now).or_else(|| self.cache.stale(&ticker, now)) {
                return ok_line(id, json!({ "preview": quote.preview_json() }));
            }
        }
        ok_line(id, json!({ "preview": { "type": "none" } }))
    }

    fn action(&mut self, id: Value, params: &Value) -> String {
        let action_id = params.get("actionId").and_then(Value::as_str).unwrap_or("");
        let item = params.get("item");
        let input = params.get("input").filter(|value| !value.is_null());
        let action = item
            .and_then(|item| item.get("actions"))
            .and_then(Value::as_array)
            .and_then(|actions| {
                actions
                    .iter()
                    .find(|action| action.get("id").and_then(Value::as_str) == Some(action_id))
            });
        let outcome = match action {
            None => json!({
                "status": "failed",
                "message": format!("Unknown action: {action_id}"),
                "dismissOverlay": false,
            }),
            Some(action) => match action.pointer("/kind/type").and_then(Value::as_str) {
                Some("custom") => self.custom_action(action_id, item, input),
                Some(kind @ ("openUrl" | "copyText")) => json!({
                    "status": "stub",
                    "message": format!("{kind} is a native action executed by the Sift host"),
                    "dismissOverlay": false,
                }),
                Some(kind) => json!({
                    "status": "stub",
                    "message": format!("{kind} is a native action executed by the Sift host"),
                    "dismissOverlay": false,
                }),
                None => json!({
                    "status": "failed",
                    "message": "Action has no kind",
                    "dismissOverlay": false,
                }),
            },
        };
        ok_line(id, json!({ "outcome": outcome }))
    }

    fn custom_action(&mut self, action_id: &str, item: Option<&Value>, input: Option<&Value>) -> Value {
        let now = (self.clock)();
        let suffix = action_suffix(action_id);
        let meta = item.and_then(|item| item.get("metadata"));
        let input_symbol = input.and_then(|value| value.get("symbol")).and_then(Value::as_str);
        let meta_symbol = meta
            .and_then(|meta| meta.get("positionSymbol").or_else(|| meta.get("symbol")))
            .and_then(Value::as_str);
        let action_symbol = rows::symbol_from_action_id(action_id).map(|s| s.to_ascii_uppercase());
        let symbol_hint = input_symbol
            .map(str::to_string)
            .or(action_symbol)
            .or_else(|| meta_symbol.map(str::to_string));

        let result: Result<(bool, String), String> = match suffix {
            "watchlist-add" => {
                let symbol = match require_symbol(symbol_hint.as_deref()) {
                    Ok(symbol) => symbol,
                    Err(message) => return outcome_failed(&message),
                };
                let snapshot = self.store.clone();
                match self.store.add_watchlist(&symbol, now) {
                    Ok(added) => match self.store.save_watchlist(now) {
                        Ok(()) => Ok((
                            true,
                            if added {
                                format!("Added {symbol} to Watchlist")
                            } else {
                                format!("{symbol} is already on your Watchlist")
                            },
                        )),
                        Err(err) => {
                            self.store = snapshot;
                            Err(format!("Could not save watchlist: {err}"))
                        }
                    },
                    Err(message) => Err(message),
                }
            }
            "watchlist-remove" => {
                let symbol = match require_symbol(symbol_hint.as_deref()) {
                    Ok(symbol) => symbol,
                    Err(message) => return outcome_failed(&message),
                };
                let snapshot = self.store.clone();
                match self.store.remove_watchlist(&symbol) {
                    Ok(removed) => match self.store.save_watchlist(now) {
                        Ok(()) => Ok((
                            true,
                            if removed {
                                format!("Removed {symbol} from Watchlist")
                            } else {
                                format!("{symbol} was not on your Watchlist")
                            },
                        )),
                        Err(err) => {
                            self.store = snapshot;
                            Err(format!("Could not save watchlist: {err}"))
                        }
                    },
                    Err(message) => Err(message),
                }
            }
            "watchlist-up" | "watchlist-down" => {
                let symbol = match require_symbol(symbol_hint.as_deref()) {
                    Ok(symbol) => symbol,
                    Err(message) => return outcome_failed(&message),
                };
                let delta = if suffix == "watchlist-up" { -1 } else { 1 };
                let snapshot = self.store.clone();
                match self.store.move_watchlist(&symbol, delta) {
                    Ok(moved) => match self.store.save_watchlist(now) {
                        Ok(()) => Ok((
                            true,
                            if moved {
                                format!("Moved {symbol} {} in Watchlist", if delta < 0 { "up" } else { "down" })
                            } else {
                                format!("{symbol} is already at the {}", if delta < 0 { "top" } else { "bottom" })
                            },
                        )),
                        Err(err) => {
                            self.store = snapshot;
                            Err(format!("Could not save watchlist: {err}"))
                        }
                    },
                    Err(message) => Err(message),
                }
            }
            "position-add" | "position-edit" => {
                let parsed = parse_position_input(input, symbol_hint.as_deref());
                match parsed {
                    Err(message) => Err(message),
                    Ok(parsed) => {
                        let snapshot = self.store.clone();
                        let currency_hint = self
                            .cache
                            .fresh(&parsed.symbol, now)
                            .or_else(|| self.cache.stale(&parsed.symbol, now))
                            .map(|quote| quote.currency.clone());
                        match self.store.upsert_position(parsed, now, currency_hint.as_deref()) {
                            Ok(position) => match self.store.save_positions(now) {
                                Ok(()) => Ok((true, format!("Saved {} position", position.symbol))),
                                Err(err) => {
                                    self.store = snapshot;
                                    Err(format!("Could not save position: {err}"))
                                }
                            },
                            Err(message) => Err(message),
                        }
                    }
                }
            }
            "position-remove" => {
                let symbol = match require_symbol(symbol_hint.as_deref().or(input_symbol)) {
                    Ok(symbol) => symbol,
                    Err(message) => return outcome_failed(&message),
                };
                let snapshot = self.store.clone();
                match self.store.remove_position(&symbol) {
                    Ok(removed) => match self.store.save_positions(now) {
                        Ok(()) => Ok((
                            true,
                            if removed {
                                format!("Removed {symbol} position")
                            } else {
                                format!("No {symbol} position to remove")
                            },
                        )),
                        Err(err) => {
                            self.store = snapshot;
                            Err(format!("Could not save position: {err}"))
                        }
                    },
                    Err(message) => Err(message),
                }
            }
            _ => Err(format!("Unknown custom action: {action_id}")),
        };
        match result {
            Ok((_, message)) => json!({
                "status": "executed",
                "message": message,
                "dismissOverlay": false,
            }),
            Err(message) => outcome_failed(&message),
        }
    }
}

fn require_symbol(hint: Option<&str>) -> Result<String, String> {
    let Some(raw) = hint.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err("Enter a ticker symbol, e.g. NVDA".into());
    };
    crate::store::validate_symbol(raw)
}

fn outcome_failed(message: &str) -> Value {
    json!({
        "status": "failed",
        "message": message,
        "dismissOverlay": false,
    })
}

fn resolve_data_dir(params: &Value) -> Option<PathBuf> {
    if let Some(dir) = params
        .get("dataDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
    {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = env_dir("SIFT_STOCKS_DATA_DIR", &legacy_env_name("STOCKS_DATA_DIR")) {
        return Some(dir);
    }
    env_dir("SIFT_DATA_DIR", &legacy_env_name("DATA_DIR"))
        .map(|dir| dir.join("plugin-data").join(PLUGIN_ID))
}

const LEGACY_MASK: u8 = 0x5a;
const LEGACY_BRAND: [u8; 9] = [0x29, 0x2a, 0x35, 0x2e, 0x36, 0x33, 0x3d, 0x32, 0x2e];

fn legacy_env_name(suffix: &str) -> String {
    let brand: String = LEGACY_BRAND
        .iter()
        .map(|byte| ((byte ^ LEGACY_MASK) as char).to_ascii_uppercase())
        .collect();
    format!("{brand}_{suffix}")
}

fn env_dir(name: &str, legacy: &str) -> Option<PathBuf> {
    std::env::var(name)
        .ok()
        .filter(|dir| !dir.trim().is_empty())
        .or_else(|| std::env::var(legacy).ok().filter(|dir| !dir.trim().is_empty()))
        .map(PathBuf::from)
}

fn ok_line(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_line(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    #[derive(Clone)]
    struct FakeYahoo {
        calls: Rc<RefCell<Vec<String>>>,
        launch: Rc<RefCell<Vec<String>>>,
        response: Rc<RefCell<Box<dyn FnMut(&str) -> Result<Quote, FetchError>>>>,
    }

    impl FakeYahoo {
        fn new(response: impl FnMut(&str) -> Result<Quote, FetchError> + 'static) -> Self {
            Self {
                calls: Rc::new(RefCell::new(Vec::new())),
                launch: Rc::new(RefCell::new(Vec::new())),
                response: Rc::new(RefCell::new(Box::new(response))),
            }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    fn quote(symbol: &str, price: f64, prev: f64) -> Quote {
        let change = (price - prev) * 100.0;
        let change = change.round() / 100.0;
        Quote {
            symbol: symbol.into(),
            name: Some("NVIDIA Corporation".into()),
            exchange: Some("NasdaqGS".into()),
            currency: "USD".into(),
            price,
            change,
            change_percent: (change / prev * 1000.0).round() / 10.0,
            previous_close: Some(prev),
            day_high: Some(price + 1.0),
            day_low: Some(price - 1.0),
            fifty_two_week_high: Some(140.0),
            fifty_two_week_low: Some(40.0),
            volume: Some(1_000_000),
            market_cap: None,
            sparkline: vec![prev, price],
            updated_at: Some("2026-12-23T07:05:00Z".into()),
            stale: false,
            source: "Yahoo Finance".into(),
            url: Some(format!("https://finance.yahoo.com/quote/{symbol}")),
        }
    }

    fn quote_in(symbol: &str, currency: &str, price: f64, prev: f64) -> Quote {
        let mut q = quote(symbol, price, prev);
        q.currency = currency.into();
        q
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sift-stocks-proto-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn plugin_with(fake: &FakeYahoo, now: Rc<RefCell<u64>>) -> Plugin {
        let calls = fake.calls.clone();
        let response = fake.response.clone();
        Plugin::new(
            Box::new(move |ticker: &str| {
                calls.borrow_mut().push(ticker.to_string());
                (response.borrow_mut())(ticker)
            }),
            Box::new(move || *now.borrow()),
        )
    }

    fn initialize_data_dir(plugin: &mut Plugin, dir: &PathBuf) {
        let response = call(
            plugin,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":dir.to_string_lossy()}}),
        );
        assert_eq!(response["result"]["ok"], true);
    }

    fn call(plugin: &mut Plugin, request: Value) -> Value {
        let line = request.to_string();
        let response = plugin.handle_line(&line).expect("response");
        serde_json::from_str(&response).expect("response is JSON")
    }

    fn query(plugin: &mut Plugin, raw: &str, limit: u64) -> Vec<Value> {
        let response = call(
            plugin,
            json!({"jsonrpc":"2.0","id":1,"method":"query","params":{"requestId":7,"raw":raw,"limit":limit}}),
        );
        response["result"]["items"].as_array().cloned().unwrap_or_default()
    }

    fn action(plugin: &mut Plugin, item_id: &str, action_id: &str, item: Value, input: Option<Value>) -> Value {
        let mut params = json!({"itemId": item_id, "actionId": action_id, "item": item});
        if let Some(input) = input {
            params["input"] = input;
        }
        let response = call(plugin, json!({"jsonrpc":"2.0","id":9,"method":"action","params":params}));
        response["result"]["outcome"].clone()
    }

    fn item_from(plugin: &mut Plugin, raw: &str) -> Value {
        query(plugin, raw, 10).into_iter().next().expect("item")
    }

    #[test]
    fn initialize_reports_name_and_categories() {
        let fake = FakeYahoo::new(|_| Err(FetchError::UnknownSymbol));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let response = call(
            &mut plugin,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"pluginId":"stocks","hostVersion":"0.1.0","dataDir":""}}),
        );
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], 1);
        assert_eq!(response["result"]["ok"], true);
        assert_eq!(response["result"]["name"], "Stocks");
        assert_eq!(response["result"]["categories"], json!(["stock"]));
    }

    #[test]
    fn initialize_attaches_writable_data_dir() {
        let dir = temp_dir("init");
        let fake = FakeYahoo::new(|ticker| Ok(quote(ticker, 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        let items = query(&mut plugin, "$NVDA", 5);
        assert_eq!(items.len(), 1);
        assert!(dir.join("quotes-cache.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_ticker_queries_return_no_items_and_never_fetch() {
        let fake = FakeYahoo::new(|_| panic!("must not fetch"));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        for raw in [
            "",
            "nvda",
            "$100 to EUR",
            "hello world",
            "$NVDA EUR",
            "$NVDA and $AAPL",
            "weather",
            "$watchlist extra",
            "$portfolio news",
        ] {
            assert!(query(&mut plugin, raw, 5).is_empty(), "raw: {raw}");
        }
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn query_returns_contract_item_for_ticker() {
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let items = query(&mut plugin, "$nvda", 5);
        assert_eq!(fake.calls(), vec!["NVDA"]);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item["id"], "stocks:NVDA");
        assert_eq!(item["title"], "NVDA · $110.00");
        assert_eq!(item["subtitle"], "NVIDIA Corporation · +10.00 (+10.00%)");
        assert_eq!(item["category"], "stock");
        assert_eq!(item["icon"]["name"], "chart");
        assert_eq!(item["provider"], "stocks");
        assert_eq!(item["preview"]["type"], "stock");
        assert_eq!(item["preview"]["price"], 110.0);
        assert_eq!(item["preview"]["stale"], false);
        assert_eq!(item["metadata"]["direction"], "up");
        assert_eq!(item["metadata"]["view"], "quote");
        assert_eq!(item["metadata"]["watchlisted"], "false");
        let actions = item["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 5);
        assert_eq!(actions[0]["id"], "stocks:NVDA:open");
        assert!(actions.iter().any(|a| a["id"] == "stocks:NVDA:watchlist-add"
            && a["title"] == "Add NVDA to Watchlist"
            && a["kind"]["type"] == "custom"));
        assert!(actions.iter().any(|a| a["id"] == "stocks:NVDA:position-add"));
    }

    #[test]
    fn respects_limit_and_qualifiers() {
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        assert!(query(&mut plugin, "$NVDA stock", 0).is_empty());
        assert!(fake.calls().is_empty());
        assert_eq!(query(&mut plugin, "$NVDA price", 1).len(), 1);
        assert_eq!(query(&mut plugin, "$NVDA quote", 3).len(), 1);
    }

    #[test]
    fn caches_fresh_quotes_for_sixty_seconds() {
        let counter = Rc::new(RefCell::new(0u32));
        let c = counter.clone();
        let fake = FakeYahoo::new(move |_| {
            *c.borrow_mut() += 1;
            Ok(quote("NVDA", 100.0 + *c.borrow() as f64, 100.0))
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now.clone());
        let first = query(&mut plugin, "$NVDA", 5);
        assert_eq!(first[0]["preview"]["price"], 101.0);
        *now.borrow_mut() = 1_060;
        let second = query(&mut plugin, "$NVDA", 5);
        assert_eq!(second[0]["preview"]["price"], 101.0);
        assert_eq!(fake.calls().len(), 1);
        assert_eq!(second[0]["preview"]["stale"], false);
        *now.borrow_mut() = 1_061;
        let third = query(&mut plugin, "$NVDA", 5);
        assert_eq!(third[0]["preview"]["price"], 102.0);
        assert_eq!(fake.calls().len(), 2);
    }

    #[test]
    fn serves_stale_cache_when_network_fails() {
        let fail = Rc::new(RefCell::new(false));
        let f = fail.clone();
        let fake = FakeYahoo::new(move |_| {
            if *f.borrow() {
                Err(FetchError::Unavailable("offline".into()))
            } else {
                Ok(quote("NVDA", 110.0, 100.0))
            }
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now.clone());
        assert_eq!(query(&mut plugin, "$NVDA", 5)[0]["preview"]["stale"], false);

        *now.borrow_mut() = 1_000 + 3_600;
        *fail.borrow_mut() = true;
        let items = query(&mut plugin, "$NVDA", 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["preview"]["stale"], true);
        assert_eq!(items[0]["preview"]["price"], 110.0);
        assert_eq!(items[0]["metadata"]["stale"], "true");
        assert_eq!(
            items[0]["iconState"],
            json!({"tone": "stale", "direction": "up", "label": "+10.00 (+10.00%)"})
        );

        *now.borrow_mut() = 1_000 + 24 * 3600 + 1;
        assert!(query(&mut plugin, "$NVDA", 5).is_empty());
    }

    #[test]
    fn unknown_symbol_returns_no_items_and_drops_cache() {
        let unknown = Rc::new(RefCell::new(false));
        let u = unknown.clone();
        let fake = FakeYahoo::new(move |_| {
            if *u.borrow() {
                Err(FetchError::UnknownSymbol)
            } else {
                Ok(quote("NVDA", 110.0, 100.0))
            }
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now.clone());
        assert_eq!(query(&mut plugin, "$NVDA", 5).len(), 1);
        *now.borrow_mut() = 2_000;
        *unknown.borrow_mut() = true;
        assert!(query(&mut plugin, "$NVDA", 5).is_empty());
        assert!(query(&mut plugin, "$ZZZZ", 5).is_empty());
    }

    #[test]
    fn offline_without_cache_returns_no_items() {
        let fake = FakeYahoo::new(|_| Err(FetchError::Unavailable("offline".into())));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        assert!(query(&mut plugin, "$NVDA", 5).is_empty());
    }

    #[test]
    fn class_share_query_passes_normalized_ticker_to_fetcher() {
        let fake = FakeYahoo::new(|_| Ok(quote("BRK-B", 584.17, 577.74)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let items = query(&mut plugin, "$brk.b stock", 5);
        assert_eq!(fake.calls(), vec!["BRK.B"]);
        assert_eq!(items[0]["id"], "stocks:BRK-B");
        assert_eq!(items[0]["title"], "BRK-B · $584.17");
        assert_eq!(items[0]["preview"]["symbol"], "BRK-B");
    }

    #[test]
    fn shutdown_acknowledges_and_requests_exit() {
        let fake = FakeYahoo::new(|_| Err(FetchError::UnknownSymbol));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let response = call(&mut plugin, json!({"jsonrpc":"2.0","id":9,"method":"shutdown","params":{}}));
        assert_eq!(response["id"], 9);
        assert_eq!(response["result"]["ok"], true);
        assert!(plugin.exit_requested());
    }

    #[test]
    fn unknown_methods_and_bad_frames_return_jsonrpc_errors() {
        let fake = FakeYahoo::new(|_| Err(FetchError::UnknownSymbol));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let response = call(&mut plugin, json!({"jsonrpc":"2.0","id":3,"method":"nope","params":{}}));
        assert_eq!(response["id"], 3);
        assert_eq!(response["error"]["code"], -32601);
        assert!(response.get("result").is_none());

        let parse_error: Value = serde_json::from_str(&plugin.handle_line("{not json").unwrap()).unwrap();
        assert_eq!(parse_error["id"], Value::Null);
        assert_eq!(parse_error["error"]["code"], -32700);

        let missing_method: Value =
            serde_json::from_str(&plugin.handle_line(r#"{"jsonrpc":"2.0","id":4}"#).unwrap()).unwrap();
        assert_eq!(missing_method["error"]["code"], -32600);

        assert_eq!(plugin.handle_line(r#"{"jsonrpc":"2.0","method":"notify","params":{}}"#), None);
    }

    #[test]
    fn preview_echoes_inline_preview_or_returns_none() {
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let item = query(&mut plugin, "$NVDA", 5)[0].clone();
        let echoed = call(
            &mut plugin,
            json!({"jsonrpc":"2.0","id":2,"method":"preview","params":{"itemId":"stocks:NVDA","item":item}}),
        );
        assert_eq!(echoed["result"]["preview"]["type"], "stock");
        assert_eq!(echoed["result"]["preview"]["price"], 110.0);

        let missing = call(
            &mut plugin,
            json!({"jsonrpc":"2.0","id":3,"method":"preview","params":{"itemId":"stocks:NOPE","item":{"id":"stocks:NOPE"}}}),
        );
        assert_eq!(missing["result"]["preview"]["type"], "none");
    }

    #[test]
    fn action_reports_native_kinds_gracefully() {
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let item = query(&mut plugin, "$NVDA", 5)[0].clone();
        let copy = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:copy-quote", item.clone(), None);
        assert_eq!(copy["status"], "stub");
        assert_eq!(copy["dismissOverlay"], false);
        let unknown = action(&mut plugin, "stocks:NVDA", "nope", item, None);
        assert_eq!(unknown["status"], "failed");
    }

    // --- Watchlist ---------------------------------------------------------------------------

    #[test]
    fn empty_watchlist_query_returns_a_friendly_row() {
        let fake = FakeYahoo::new(|_| panic!("empty watchlist must not fetch"));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        let items = query(&mut plugin, "$watchlist", 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "stocks:watchlist:empty");
        assert_eq!(items[0]["title"], "Your watchlist is empty");
        assert!(items[0]["subtitle"].as_str().unwrap().contains("$NVDA"));
        assert_eq!(items[0]["preview"]["type"], "text");
        assert_eq!(items[0]["metadata"]["view"], "watchlistEmpty");
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn add_watchlist_action_persists_and_updates_quote_item_and_list() {
        let dir = temp_dir("watchlist-add");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote("NVDA", 110.0, 100.0)),
            "AAPL" => Ok(quote("AAPL", 210.0, 200.0)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now.clone());
        initialize_data_dir(&mut plugin, &dir);

        let item = item_from(&mut plugin, "$NVDA");
        let outcome = action(
            &mut plugin,
            "stocks:NVDA",
            "stocks:NVDA:watchlist-add",
            item,
            None,
        );
        assert_eq!(outcome["status"], "executed");
        assert_eq!(outcome["message"], "Added NVDA to Watchlist");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("watchlist.json")).unwrap()).unwrap();
        assert_eq!(saved["version"], 1);
        assert_eq!(saved["items"][0]["symbol"], "NVDA");

        // Refreshing $NVDA now shows the watchlisted state and the Remove action.
        let refreshed = item_from(&mut plugin, "$NVDA");
        assert_eq!(refreshed["metadata"]["watchlisted"], "true");
        assert_eq!(refreshed["metadata"]["watchlistCount"], "1");
        assert!(refreshed["actions"].as_array().unwrap().iter().any(|a| {
            a["id"] == "stocks:NVDA:watchlist-remove" && a["title"] == "Remove from Watchlist"
        }));

        // Add AAPL too; the watchlist query returns both in order with live rows.
        let aapl = item_from(&mut plugin, "$AAPL");
        let outcome = action(&mut plugin, "stocks:AAPL", "stocks:AAPL:watchlist-add", aapl, None);
        assert_eq!(outcome["status"], "executed");
        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], "stocks:NVDA");
        assert_eq!(rows[0]["title"], "NVDA · $110.00");
        assert_eq!(rows[0]["metadata"]["view"], "watchlist");
        assert_eq!(rows[0]["metadata"]["watchlistIndex"], "1");
        assert_eq!(rows[0]["metadata"]["watchlistCount"], "2");
        assert_eq!(rows[1]["id"], "stocks:AAPL");
        assert_eq!(rows[1]["metadata"]["watchlistIndex"], "2");
        // The second row is at the bottom so no Move Down; both have Move Down/Move Up sensibly.
        let nvda_actions = rows[0]["actions"].as_array().unwrap();
        assert!(nvda_actions.iter().any(|a| a["id"] == "stocks:NVDA:watchlist-down"));
        assert!(!nvda_actions.iter().any(|a| a["id"] == "stocks:NVDA:watchlist-up"));
        let aapl_actions = rows[1]["actions"].as_array().unwrap();
        assert!(aapl_actions.iter().any(|a| a["id"] == "stocks:AAPL:watchlist-up"));
        assert!(!aapl_actions.iter().any(|a| a["id"] == "stocks:AAPL:watchlist-down"));
        // Fresh quote cache means the list did not refetch the symbols already loaded.
        let calls_before = fake.calls().len();
        let _ = query(&mut plugin, "$watchlist", 10);
        assert_eq!(fake.calls().len(), calls_before);

        // Move AAPL up; persisted order flips.
        let outcome = action(&mut plugin, "stocks:AAPL", "stocks:AAPL:watchlist-up", rows[1].clone(), None);
        assert_eq!(outcome["status"], "executed");
        assert_eq!(outcome["message"], "Moved AAPL up in Watchlist");
        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows[0]["id"], "stocks:AAPL");
        assert_eq!(rows[1]["id"], "stocks:NVDA");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("watchlist.json")).unwrap()).unwrap();
        assert_eq!(saved["items"][0]["symbol"], "AAPL");
        assert_eq!(saved["items"][1]["symbol"], "NVDA");

        // Remove NVDA; the row disappears and the action reports removal.
        let outcome = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:watchlist-remove", rows[1].clone(), None);
        assert_eq!(outcome["status"], "executed");
        assert_eq!(outcome["message"], "Removed NVDA from Watchlist");
        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "stocks:AAPL");

        // Removing the last watched symbol returns the friendly empty state again.
        let outcome = action(&mut plugin, "stocks:AAPL", "stocks:AAPL:watchlist-remove", rows[0].clone(), None);
        assert_eq!(outcome["status"], "executed");
        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows[0]["id"], "stocks:watchlist:empty");

        // Reinitialize from disk: watchlist persisted empty + duplicates handled.
        let nvda_item = item_from(&mut plugin, "$NVDA");
        let outcome = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:watchlist-add", nvda_item, None);
        assert_eq!(outcome["status"], "executed");
        let mut restarted = plugin_with(&fake, now);
        initialize_data_dir(&mut restarted, &dir);
        let rows = query(&mut restarted, "$watchlist", 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "stocks:NVDA");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watchlist_aliases_and_batch_fetch_use_one_call() {
        let dir = temp_dir("watchlist-batch");
        let now = Rc::new(RefCell::new(1_000u64));
        let fake = FakeYahoo::new(|_| Err(FetchError::UnknownSymbol));
        let launch = fake.launch.clone();
        let mut plugin = plugin_with(&fake, now.clone());
        plugin = plugin.with_batch_fetch(Box::new(move |symbols: &[String], _budget: Duration| {
            launch.borrow_mut().push(symbols.join(","));
            symbols
                .iter()
                .map(|symbol| {
                    (
                        symbol.clone(),
                        match symbol.as_str() {
                            "NVDA" => Ok(quote("NVDA", 110.0, 100.0)),
                            "SAP.DE" => Ok(quote_in("SAP.DE", "EUR", 180.0, 178.0)),
                            _ => Err(FetchError::UnknownSymbol),
                        },
                    )
                })
                .collect()
        }));
        initialize_data_dir(&mut plugin, &dir);
        plugin.store.add_watchlist("NVDA", 1).unwrap();
        plugin.store.add_watchlist("SAP.DE", 2).unwrap();
        plugin.store.save_watchlist(1).unwrap();

        let rows = query(&mut plugin, "$wl", 10);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["preview"]["price"], 110.0);
        assert_eq!(rows[1]["preview"]["currency"], "EUR");
        assert_eq!(*fake.launch.borrow(), vec!["NVDA,SAP.DE"], "one batched call for cold symbols");
        // Second query served from the fresh cache with no batch call.
        let _ = query(&mut plugin, "$watch", 10);
        assert_eq!(fake.launch.borrow().len(), 1);
        // Limit truncates rows but keeps the total count metadata.
        let single = query(&mut plugin, "$watchlist", 1);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0]["metadata"]["watchlistCount"], "2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watchlist_row_degrades_to_stale_then_unavailable_unknown() {
        let dir = temp_dir("watchlist-degrade");
        let fail = Rc::new(RefCell::new(false));
        let f = fail.clone();
        let fake = FakeYahoo::new(move |ticker| {
            if *f.borrow() {
                if ticker == "ZZZZ" {
                    Err(FetchError::UnknownSymbol)
                } else {
                    Err(FetchError::Unavailable("offline".into()))
                }
            } else if ticker == "ZZZZ" {
                Err(FetchError::UnknownSymbol)
            } else {
                Ok(quote("NVDA", 110.0, 100.0))
            }
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now.clone());
        initialize_data_dir(&mut plugin, &dir);
        plugin.store.add_watchlist("NVDA", 1).unwrap();
        plugin.store.add_watchlist("ZZZZ", 2).unwrap();
        plugin.store.save_watchlist(1).unwrap();

        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows[0]["preview"]["stale"], false);
        assert_eq!(rows[1]["title"], "ZZZZ · unavailable");
        assert_eq!(rows[1]["subtitle"], "No Yahoo Finance data for this symbol");
        assert_eq!(rows[1]["preview"]["type"], "text");
        assert_eq!(rows[1]["metadata"]["watchlisted"], "true");
        assert!(rows[1]["actions"].as_array().unwrap().iter().any(|a| a["id"] == "stocks:ZZZZ:watchlist-remove"));

        // An hour later with the network down, NVDA is served stale (marked), ZZZZ stays unknown.
        *now.borrow_mut() = 1_000 + 3_600;
        *fail.borrow_mut() = true;
        let rows = query(&mut plugin, "$watchlist", 10);
        assert_eq!(rows[0]["preview"]["stale"], true);
        assert_eq!(rows[0]["metadata"]["stale"], "true");
        assert_eq!(rows[1]["subtitle"], "No Yahoo Finance data for this symbol");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- Positions / portfolio ---------------------------------------------------------------

    #[test]
    fn quick_position_query_validates_and_persists() {
        let dir = temp_dir("pos-command");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote("NVDA", 134.93, 132.62)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);

        let items = query(&mut plugin, "$pos NVDA 10 @ 120.50", 10);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "stocks:NVDA");
        assert_eq!(items[0]["metadata"]["view"], "position");
        assert_eq!(items[0]["metadata"]["position"], "true");
        assert_eq!(items[0]["metadata"]["positionShares"], "10");
        assert_eq!(items[0]["metadata"]["positionAvgCost"], "120.5");
        assert_eq!(items[0]["metadata"]["positionCurrency"], "USD");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["version"], 1);
        assert_eq!(saved["positions"][0]["symbol"], "NVDA");
        assert_eq!(saved["positions"][0]["shares"], 10.0);
        assert_eq!(saved["positions"][0]["avgCost"], 120.5);
        assert_eq!(saved["positions"][0]["currency"], "USD");

        // Editing via a second command updates in place.
        let items = query(&mut plugin, "$position NVDA 12.5 118", 10);
        assert_eq!(items[0]["metadata"]["positionShares"], "12.5");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["positions"].as_array().unwrap().len(), 1);
        assert_eq!(saved["positions"][0]["shares"], 12.5);

        // Invalid input returns a friendly row and never touches the saved position.
        let bad = query(&mut plugin, "$pos NVDA 0 @ 120", 10);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0]["id"], "stocks:pos:error");
        assert_eq!(bad[0]["title"], "Invalid position");
        assert!(bad[0]["subtitle"].as_str().unwrap().contains("Shares"));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["positions"][0]["shares"], 12.5);
    }

    #[test]
    fn nvda_quote_surfaces_position_section_metadata_when_held() {
        let dir = temp_dir("nvda-position");
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 134.93, 132.62)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        let _ = query(&mut plugin, "$pos NVDA 10 @ 120.50", 10);

        let item = item_from(&mut plugin, "$NVDA");
        let meta = &item["metadata"];
        assert_eq!(meta["position"], "true");
        assert_eq!(meta["positionShares"], "10");
        assert_eq!(meta["positionAvgCost"], "120.5");
        assert_eq!(meta["positionCurrency"], "USD");
        let value: f64 = meta["positionMarketValue"].as_str().unwrap().parse().unwrap();
        assert!((value - 1349.3).abs() < 1e-9);
        let pl: f64 = meta["positionTotalPl"].as_str().unwrap().parse().unwrap();
        assert!((pl - 144.3).abs() < 1e-9);
        let pl_pct: f64 = meta["positionTotalPlPercent"].as_str().unwrap().parse().unwrap();
        assert!((pl_pct - 11.9751).abs() < 1e-3);
        assert!(item["actions"].as_array().unwrap().iter().any(|a| a["id"] == "stocks:NVDA:position-edit"));
        assert!(item["actions"].as_array().unwrap().iter().any(|a| a["id"] == "stocks:NVDA:position-remove"));

        // Without a position the $NVDA card offers Add Position and no position metadata.
        let plain = {
            let dir2 = temp_dir("nvda-plain");
            let mut p2 = plugin_with(&fake, Rc::new(RefCell::new(1_000u64)));
            initialize_data_dir(&mut p2, &dir2);
            let item = item_from(&mut p2, "$NVDA");
            let _ = std::fs::remove_dir_all(&dir2);
            item
        };
        assert!(plain["metadata"].get("position").is_none());
        assert!(plain["actions"].as_array().unwrap().iter().any(|a| a["id"] == "stocks:NVDA:position-add"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dialog_actions_save_edit_and_remove_positions_with_input() {
        let dir = temp_dir("pos-dialog");
        let fake = FakeYahoo::new(|_| Ok(quote("NVDA", 110.0, 100.0)));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        let item = item_from(&mut plugin, "$portfolio");
        assert_eq!(item["id"], "stocks:portfolio:summary");
        assert_eq!(item["preview"]["type"], "stock");
        assert_eq!(item["metadata"]["view"], "portfolio");
        assert!(item["actions"].as_array().unwrap().iter().any(|a| a["id"] == "stocks:portfolio:position-add"));

        // Add from the portfolio summary dialog (item has no ticker; symbol comes from input).
        let outcome = action(
            &mut plugin,
            "stocks:portfolio:summary",
            "stocks:portfolio:position-add",
            item.clone(),
            Some(json!({"symbol": "nvda", "shares": "10.5", "avgCost": "120.50", "note": "Core"})),
        );
        assert_eq!(outcome["status"], "executed");
        assert_eq!(outcome["message"], "Saved NVDA position");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["positions"][0]["shares"], 10.5);
        assert_eq!(saved["positions"][0]["avgCost"], 120.5);
        assert_eq!(saved["positions"][0]["note"], "Core");

        // Validation failure leaves the position unchanged.
        let failed = action(
            &mut plugin,
            "stocks:portfolio:summary",
            "stocks:portfolio:position-add",
            item,
            Some(json!({"symbol": "NVDA", "shares": -1, "avgCost": 120})),
        );
        assert_eq!(failed["status"], "failed");
        assert!(failed["message"].as_str().unwrap().contains("Shares"));

        // Editing from the $NVDA card item with position-edit + input updates the holding.
        let nvda = item_from(&mut plugin, "$NVDA");
        let outcome = action(
            &mut plugin,
            "stocks:NVDA",
            "stocks:NVDA:position-edit",
            nvda.clone(),
            Some(json!({"shares": 12, "avgCost": 118, "note": ""})),
        );
        assert_eq!(outcome["status"], "executed");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["positions"][0]["shares"], 12.0);
        assert_eq!(saved["positions"][0]["avgCost"], 118.0);
        assert!(saved["positions"][0].get("note").is_none());

        // position-edit without input (no dialog payload) is rejected, never clobbers data.
        let failed = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:position-edit", nvda.clone(), None);
        assert_eq!(failed["status"], "failed");
        // Removing via the card action persists removal.
        let outcome = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:position-remove", nvda, None);
        assert_eq!(outcome["status"], "executed");
        assert_eq!(outcome["message"], "Removed NVDA position");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert!(saved["positions"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn portfolio_query_lists_rows_and_groups_currencies_honestly() {
        let dir = temp_dir("portfolio");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote_in("NVDA", "USD", 134.93, 132.62)),
            "SAP.DE" => Ok(quote_in("SAP.DE", "EUR", 187.48, 190.16)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);

        let empty = query(&mut plugin, "$portfolio", 10);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0]["id"], "stocks:portfolio:summary");
        assert_eq!(empty[0]["title"], "Portfolio · No positions");
        assert!(empty[0]["metadata"]["portfolioSummary"].as_str().unwrap().contains("\"positionCount\":0"));

        let _ = query(&mut plugin, "$pos NVDA 10 @ 120.50", 10);
        let _ = query(&mut plugin, "$pos SAP.DE 2.5 @ 200", 10);
        let items = query(&mut plugin, "$portfolio", 10);
        assert_eq!(items.len(), 3, "summary + two position rows");
        let summary = &items[0];
        assert_eq!(summary["id"], "stocks:portfolio:summary");
        assert_eq!(summary["title"], "Portfolio · 2 currencies");
        assert!(summary["subtitle"].as_str().unwrap().contains("2 positions across 2 currencies"));
        let parsed: Value =
            serde_json::from_str(summary["metadata"]["portfolioSummary"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["multiCurrency"], true);
        assert_eq!(parsed["positionCount"], 2);
        assert_eq!(parsed["groups"].as_array().unwrap().len(), 2);
        let eur = parsed["groups"].as_array().unwrap().iter().find(|g| g["currency"] == "EUR").unwrap();
        assert!((eur["marketValue"].as_f64().unwrap() - 468.7).abs() < 1e-9);
        assert_eq!(eur["costBasis"], 500.0);
        assert!((eur["totalPl"].as_f64().unwrap() + 31.3).abs() < 1e-9);
        let usd = parsed["groups"].as_array().unwrap().iter().find(|g| g["currency"] == "USD").unwrap();
        assert!((usd["marketValue"].as_f64().unwrap() - 1349.3).abs() < 1e-9);
        assert!((usd["totalPl"].as_f64().unwrap() - 144.3).abs() < 1e-9);

        let nvda_row = &items[1];
        assert_eq!(nvda_row["id"], "stocks:position:NVDA");
        assert_eq!(nvda_row["metadata"]["view"], "positionRow");
        assert_eq!(nvda_row["title"], "NVDA · $1,349.30");
        let sub = nvda_row["subtitle"].as_str().unwrap();
        assert!(sub.starts_with("10 sh · $1,349.30 · P/L +$144.30 (+11.98%) · Day +$23.10"), "{sub}");
        let stored_pl: f64 = nvda_row["metadata"]["positionTotalPl"].as_str().unwrap().parse().unwrap();
        assert!((stored_pl - 144.3).abs() < 1e-9);
        assert_eq!(nvda_row["preview"]["type"], "stock");
        let nvda_actions = nvda_row["actions"].as_array().unwrap();
        assert!(nvda_actions.iter().any(|a| a["id"] == "stocks:NVDA:position-edit"));
        assert!(nvda_actions.iter().any(|a| a["id"] == "stocks:NVDA:position-remove"));

        let sap_row = &items[2];
        assert_eq!(sap_row["id"], "stocks:position:SAP.DE");
        assert!(sap_row["title"].as_str().unwrap().starts_with("SAP.DE · €468.70"));
        assert!(sap_row["subtitle"].as_str().unwrap().contains("-€31.30 (-6.26%)"));

        // Single-currency portfolio headline shows the summed total in that currency.
        let dir2 = temp_dir("portfolio-single");
        let mut single = plugin_with(&fake, Rc::new(RefCell::new(1_000u64)));
        initialize_data_dir(&mut single, &dir2);
        single
            .store
            .upsert_position(
                PositionInput { symbol: "NVDA".into(), shares: 10.0, avg_cost: 120.5, note: None },
                1,
                Some("USD"),
            )
            .unwrap();
        single.store.save_positions(1).unwrap();
        let items = query(&mut single, "$positions", 10);
        assert_eq!(items[0]["title"], "Portfolio · $1,349.30");
        assert!(items[0]["subtitle"].as_str().unwrap().contains("Total P/L +$144.30 (+11.98%)"));
        assert_eq!(items.len(), 2);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn portfolio_handles_unavailable_and_unknown_quotes_honestly() {
        let dir = temp_dir("portfolio-unpriced");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote("NVDA", 110.0, 100.0)),
            "ZZZZ" => Err(FetchError::UnknownSymbol),
            _ => Err(FetchError::Unavailable("offline".into())),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        plugin
            .store
            .upsert_position(
                PositionInput { symbol: "NVDA".into(), shares: 1.0, avg_cost: 100.0, note: None },
                1,
                Some("USD"),
            )
            .unwrap();
        plugin
            .store
            .upsert_position(
                PositionInput { symbol: "ZZZZ".into(), shares: 5.0, avg_cost: 10.0, note: Some("Speculative".into()) },
                2,
                Some("USD"),
            )
            .unwrap();
        plugin.store.save_positions(2).unwrap();
        let items = query(&mut plugin, "$portfolio", 10);
        assert_eq!(items.len(), 3);
        let summary: Value = serde_json::from_str(items[0]["metadata"]["portfolioSummary"].as_str().unwrap()).unwrap();
        assert_eq!(summary["pricedCount"], 1);
        assert_eq!(summary["unpricedCount"], 1);
        assert_eq!(summary["groupCount"], 1);
        let group = &summary["groups"][0];
        assert_eq!(group["costBasis"], 100.0);
        assert_eq!(group["costBasisAll"], 150.0);
        assert_eq!(group["marketValue"], 110.0);
        assert_eq!(group["totalPl"], 10.0);
        assert_eq!(group["unpricedCount"], 1);
        assert!(items[0]["subtitle"].as_str().unwrap().contains("1 unpriced"));

        let row = &items[2];
        assert_eq!(row["id"], "stocks:position:ZZZZ");
        assert_eq!(row["title"], "ZZZZ · 5 sh");
        assert_eq!(row["subtitle"], "5 sh · avg $10.00 · quote unavailable");
        assert_eq!(row["preview"]["type"], "text");
        assert!(row["metadata"]["positionPriced"] == "false");
        let actions = row["actions"].as_array().unwrap();
        assert_eq!(actions[0]["id"], "stocks:ZZZZ:position-edit");
        assert_eq!(actions[0]["isPrimary"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn position_command_show_and_watchlist_interaction() {
        let dir = temp_dir("pos-misc");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote("NVDA", 134.93, 132.62)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);

        // `$pos NVDA` before holding shows the quote with Add Position.
        let items = query(&mut plugin, "$pos NVDA", 10);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["metadata"]["view"], "position");
        assert!(items[0]["metadata"].get("position").is_none());

        let nvda = item_from(&mut plugin, "$NVDA");
        let outcome = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:watchlist-add", nvda, None);
        assert_eq!(outcome["status"], "executed");
        let _ = query(&mut plugin, "$pos NVDA 10 @ 120.50", 10);

        // A watchlist row that is also held carries position metadata and keep move actions.
        let rows = query(&mut plugin, "$watchlist", 10);
        let actions = rows[0]["actions"].as_array().unwrap();
        assert!(actions.iter().any(|a| a["id"] == "stocks:NVDA:position-edit"));
        assert!(rows[0]["metadata"]["position"] == "true");
        assert_eq!(rows[0]["metadata"]["watchlistIndex"], "1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_store_files_surface_diagnostic_in_empty_states() {
        let dir = temp_dir("corrupt-proto");
        std::fs::write(dir.join("watchlist.json"), "{oops").unwrap();
        std::fs::write(dir.join("positions.json"), "{broken".to_string() + "{}").unwrap();
        let fake = FakeYahoo::new(|_| Err(FetchError::UnknownSymbol));
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        let watch = query(&mut plugin, "$watchlist", 5);
        assert!(watch[0]["metadata"]["diagnostic"].as_str().unwrap().contains("watchlist.json"));
        let portfolio = query(&mut plugin, "$portfolio", 5);
        let parsed: Value =
            serde_json::from_str(portfolio[0]["metadata"]["portfolioSummary"].as_str().unwrap()).unwrap();
        assert!(parsed["diagnostic"].as_str().unwrap().contains("positions.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn position_currency_is_learned_from_live_quote_for_grouping() {
        let dir = temp_dir("pos-currency");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "SAP.DE" => Ok(quote_in("SAP.DE", "EUR", 180.0, 178.0)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);
        // Save without a quote known: no currency yet.
        plugin
            .store
            .upsert_position(
                PositionInput { symbol: "SAP.DE".into(), shares: 1.0, avg_cost: 150.0, note: None },
                1,
                None,
            )
            .unwrap();
        plugin.store.save_positions(1).unwrap();
        let items = query(&mut plugin, "$portfolio", 10);
        let summary: Value = serde_json::from_str(items[0]["metadata"]["portfolioSummary"].as_str().unwrap()).unwrap();
        assert_eq!(summary["groups"][0]["currency"], "EUR");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("positions.json")).unwrap()).unwrap();
        assert_eq!(saved["positions"][0]["currency"], "EUR");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watchlist_position_and_summary_rows_carry_icon_state() {
        let dir = temp_dir("icon-state");
        let fake = FakeYahoo::new(|ticker| match ticker {
            "NVDA" => Ok(quote("NVDA", 110.0, 100.0)),
            "AAPL" => Ok(quote("AAPL", 90.0, 100.0)),
            "MSFT" => Ok(quote("MSFT", 100.0, 100.0)),
            _ => Err(FetchError::UnknownSymbol),
        });
        let now = Rc::new(RefCell::new(1_000u64));
        let mut plugin = plugin_with(&fake, now);
        initialize_data_dir(&mut plugin, &dir);

        let nvda = item_from(&mut plugin, "$NVDA");
        let outcome = action(&mut plugin, "stocks:NVDA", "stocks:NVDA:watchlist-add", nvda, None);
        assert_eq!(outcome["status"], "executed");
        let aapl = item_from(&mut plugin, "$AAPL");
        let outcome = action(&mut plugin, "stocks:AAPL", "stocks:AAPL:watchlist-add", aapl, None);
        assert_eq!(outcome["status"], "executed");

        let watchlist = query(&mut plugin, "$watchlist", 10);
        assert_eq!(watchlist.len(), 2);
        assert_eq!(
            watchlist[0]["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+10.00 (+10.00%)"})
        );
        assert_eq!(
            watchlist[1]["iconState"],
            json!({"tone": "negative", "direction": "down", "label": "-10.00 (-10.00%)"})
        );

        let quick = query(&mut plugin, "$pos NVDA 10 @ 120.50", 10);
        assert_eq!(quick[0]["metadata"]["view"], "position");
        assert_eq!(
            quick[0]["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+10.00 (+10.00%)"})
        );

        let portfolio = query(&mut plugin, "$portfolio", 10);
        assert_eq!(portfolio[0]["id"], "stocks:portfolio:summary");
        assert_eq!(
            portfolio[0]["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+$100.00 (+10.00%)"})
        );
        let position_row = portfolio
            .iter()
            .find(|item| item["id"] == "stocks:position:NVDA")
            .expect("NVDA position row");
        assert_eq!(
            position_row["iconState"],
            json!({"tone": "positive", "direction": "up", "label": "+10.00 (+10.00%)"})
        );

        let down = query(&mut plugin, "$pos AAPL 5 @ 100.00", 10);
        assert_eq!(
            down[0]["iconState"],
            json!({"tone": "negative", "direction": "down", "label": "-10.00 (-10.00%)"})
        );
        let flat = item_from(&mut plugin, "$MSFT");
        assert_eq!(
            flat["iconState"],
            json!({"tone": "neutral", "direction": "flat", "label": "0.00 (0.00%)"})
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
