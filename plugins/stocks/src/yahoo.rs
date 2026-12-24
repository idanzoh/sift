//! Yahoo Finance chart API client (keyless, unofficial) with symbol-variant fallback and a hard
//! time budget so a query never outlives the host's `timeoutMs`.

use std::time::{Duration, Instant};

use crate::quote::{parse_chart, ParseError, Quote};

pub const CHART_ENDPOINT: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Overall budget for one `fetch_quote` call across all symbol variants.
pub const TOTAL_BUDGET: Duration = Duration::from_millis(1250);
/// Upper bound on concurrent chart requests for a watchlist/portfolio quote batch.
pub const MAX_BATCH_WORKERS: usize = 6;
/// Upper bound for a single HTTP attempt.
const ATTEMPT_TIMEOUT: Duration = Duration::from_millis(1050);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(650);
const MIN_ATTEMPT: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// Yahoo says the symbol has no data; never fall back to a stale quote for it.
    UnknownSymbol,
    /// Transport, HTTP or payload problem; a cached stale quote may be served instead.
    Unavailable(String),
}

pub fn chart_url(symbol: &str) -> String {
    format!("{CHART_ENDPOINT}{symbol}?range=1d&interval=5m&includePrePost=false")
}

/// Symbols to try, in order. Yahoo lists class shares with a dash (`BRK-B`), while people type
/// `$BRK.B`, so class-share dots are tried dashed first and the literal ticker second.
pub fn symbol_candidates(ticker: &str) -> Vec<String> {
    let ticker = ticker.trim().to_ascii_uppercase();
    match class_share_dashed(&ticker) {
        Some(dashed) => vec![dashed, ticker],
        None => vec![ticker],
    }
}

fn class_share_dashed(ticker: &str) -> Option<String> {
    let (base, class) = ticker.split_once('.')?;
    if !(1..=5).contains(&base.len()) || !base.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if class.len() == 1 && matches!(class, "A" | "B") {
        Some(format!("{base}-{class}"))
    } else {
        None
    }
}

pub fn fetch_quote(ticker: &str) -> Result<Quote, FetchError> {
    fetch_quote_with_budget(ticker, TOTAL_BUDGET)
}

/// Like [`fetch_quote`] with an explicit overall time budget (clamped to at most [`TOTAL_BUDGET`]
/// per attempt pattern), used by batched watchlist/portfolio lookups.
pub fn fetch_quote_with_budget(ticker: &str, budget: Duration) -> Result<Quote, FetchError> {
    let deadline = Instant::now() + budget.min(TOTAL_BUDGET);
    let candidates = symbol_candidates(ticker);
    let mut saw_unknown = false;
    let mut last_unavailable: Option<FetchError> = None;
    for candidate in &candidates {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining < MIN_ATTEMPT {
            break;
        }
        let remaining = remaining.min(TOTAL_BUDGET);
        match fetch_symbol(candidate, ticker, remaining.min(ATTEMPT_TIMEOUT)) {
            Ok(quote) => return Ok(quote),
            Err(FetchError::UnknownSymbol) => saw_unknown = true,
            Err(err) => last_unavailable = Some(err),
        }
    }
    if let Some(err) = last_unavailable {
        return Err(err);
    }
    if saw_unknown {
        return Err(FetchError::UnknownSymbol);
    }
    Err(FetchError::Unavailable("time budget exhausted before any attempt".into()))
}

/// Fetch several symbols concurrently (bounded workers) inside one overall budget. Results
/// arrive as `(symbol, result)` pairs; symbols whose worker misses the deadline are simply
/// omitted so the caller can degrade to cached/stale/unavailable state without blocking past
/// the plugin timeout.
pub fn fetch_quotes_batch(symbols: &[String], budget: Duration) -> Vec<(String, Result<Quote, FetchError>)> {
    if symbols.is_empty() {
        return Vec::new();
    }
    let deadline = Instant::now() + budget.min(TOTAL_BUDGET);
    let queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>> =
        std::sync::Arc::new(std::sync::Mutex::new(symbols.iter().cloned().collect()));
    let (sender, receiver) = std::sync::mpsc::channel::<(String, Result<Quote, FetchError>)>();
    let workers = symbols.len().min(MAX_BATCH_WORKERS);
    for _ in 0..workers {
        let queue = queue.clone();
        let sender = sender.clone();
        std::thread::spawn(move || loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining < MIN_ATTEMPT {
                break;
            }
            let symbol = {
                let mut guard = queue.lock().unwrap_or_else(|p| p.into_inner());
                guard.pop_front()
            };
            let Some(symbol) = symbol else {
                break;
            };
            let result = fetch_quote_with_budget(&symbol, remaining);
            if sender.send((symbol, result)).is_err() {
                break;
            }
        });
    }
    drop(sender);
    let mut out = Vec::with_capacity(symbols.len());
    let total = symbols.len();
    while out.len() < total {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(pair) => out.push(pair),
            Err(_) => break,
        }
    }
    out
}

fn fetch_symbol(symbol: &str, requested: &str, timeout: Duration) -> Result<Quote, FetchError> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT.min(timeout))
        .timeout(timeout)
        .redirects(2)
        .user_agent(BROWSER_UA)
        .build();
    let url = chart_url(symbol);
    let response = agent
        .get(&url)
        .set("Accept", "application/json,text/plain,*/*")
        .set("Accept-Language", "en-US,en;q=0.9")
        .call();
    match response {
        Ok(resp) => {
            let body = resp
                .into_string()
                .map_err(|err| FetchError::Unavailable(format!("reading response failed: {err}")))?;
            parse_chart(&body, requested).map_err(|err| match err {
                ParseError::UnknownSymbol => FetchError::UnknownSymbol,
                ParseError::Unavailable(message) => FetchError::Unavailable(message),
            })
        }
        Err(ureq::Error::Status(status, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            classify_http_error(status, &body)
        }
        Err(ureq::Error::Transport(transport)) => {
            Err(FetchError::Unavailable(format!("network error: {transport}")))
        }
    }
}

/// Map a non-2xx Yahoo response to [`FetchError`]: "no data"/404 is a definitive unknown symbol,
/// everything else (rate limits, 5xx, auth walls) allows the stale fallback.
pub fn classify_http_error(status: u16, body: &str) -> Result<Quote, FetchError> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(err) = value
            .get("chart")
            .and_then(|chart| chart.get("error"))
            .filter(|err| !err.is_null())
        {
            let description = err
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if description.contains("no data found")
                || description.contains("delisted")
                || description.contains("invalid symbol")
            {
                return Err(FetchError::UnknownSymbol);
            }
        }
    }
    if status == 404 {
        return Err(FetchError::UnknownSymbol);
    }
    if status == 429 {
        return Err(FetchError::Unavailable("Yahoo Finance rate limit (HTTP 429)".into()));
    }
    Err(FetchError::Unavailable(format!("Yahoo Finance returned HTTP {status}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_url_shape() {
        assert_eq!(
            chart_url("NVDA"),
            "https://query1.finance.yahoo.com/v8/finance/chart/NVDA?range=1d&interval=5m&includePrePost=false"
        );
    }

    #[test]
    fn class_share_dots_resolve_to_yahoo_dash_symbols_first() {
        assert_eq!(symbol_candidates("brk.b"), vec!["BRK-B", "BRK.B"]);
        assert_eq!(symbol_candidates("BRK.B"), vec!["BRK-B", "BRK.B"]);
        assert_eq!(symbol_candidates("BRK.A"), vec!["BRK-A", "BRK.A"]);
        assert_eq!(symbol_candidates("BF.B"), vec!["BF-B", "BF.B"]);
        assert_eq!(symbol_candidates("BRK-B"), vec!["BRK-B"]);
        assert_eq!(symbol_candidates("NVDA"), vec!["NVDA"]);
        assert_eq!(symbol_candidates("nvda"), vec!["NVDA"]);
        assert_eq!(symbol_candidates("SAP.DE"), vec!["SAP.DE"]);
        assert_eq!(symbol_candidates("7203.T"), vec!["7203.T"]);
        assert_eq!(symbol_candidates("BRK.C"), vec!["BRK.C"]);
    }

    #[test]
    fn http_errors_are_classified() {
        let not_found = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
        assert_eq!(classify_http_error(404, not_found), Err(FetchError::UnknownSymbol));
        assert_eq!(classify_http_error(404, ""), Err(FetchError::UnknownSymbol));
        assert_eq!(
            classify_http_error(400, r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"Invalid symbol"}}}"#),
            Err(FetchError::UnknownSymbol)
        );
        assert!(matches!(classify_http_error(429, ""), Err(FetchError::Unavailable(_))));
        assert!(matches!(classify_http_error(500, "oops"), Err(FetchError::Unavailable(_))));
        assert!(matches!(classify_http_error(403, ""), Err(FetchError::Unavailable(_))));
        assert!(matches!(
            classify_http_error(400, r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"Invalid range"}}}"#),
            Err(FetchError::Unavailable(_))
        ));
    }

    #[test]
    fn budget_constants_fit_the_manifest_timeout() {
        assert!(TOTAL_BUDGET <= Duration::from_millis(1500));
        assert!(ATTEMPT_TIMEOUT <= TOTAL_BUDGET);
        assert!(CONNECT_TIMEOUT <= ATTEMPT_TIMEOUT);
        assert!(MAX_BATCH_WORKERS >= 2 && MAX_BATCH_WORKERS <= 8);
    }

    #[test]
    fn empty_batch_returns_without_spawning_work() {
        assert!(fetch_quotes_batch(&[], TOTAL_BUDGET).is_empty());
    }
}
