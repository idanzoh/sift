//! Persistent watchlist and portfolio positions stored as versioned JSON files under the
//! plugin data dir, written atomically (temp file + rename). Corrupted or unsupported files
//! fall back to safe defaults, keep a diagnostic, and are backed up beside the original.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::quote::normalize_ticker;

pub const WATCHLIST_FILE: &str = "watchlist.json";
pub const POSITIONS_FILE: &str = "positions.json";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_WATCHLIST: usize = 50;
pub const MAX_POSITIONS: usize = 50;
const MAX_NOTE_LEN: usize = 80;
const MAX_UNITS: f64 = 1_000_000_000_000.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchlistEntry {
    pub symbol: String,
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatchlistFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    updated_at: u64,
    #[serde(default)]
    items: Vec<WatchlistEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub symbol: String,
    pub shares: f64,
    pub avg_cost: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PositionsFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    updated_at: u64,
    #[serde(default)]
    positions: Vec<Position>,
}

fn default_version() -> u32 {
    SCHEMA_VERSION
}

/// Validated input for creating or editing a position.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionInput {
    pub symbol: String,
    pub shares: f64,
    pub avg_cost: f64,
    /// `None` keeps an existing note; `Some("")` clears it.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StockStore {
    dir: Option<PathBuf>,
    watchlist: Vec<WatchlistEntry>,
    positions: Vec<Position>,
    watchlist_diagnostic: Option<String>,
    positions_diagnostic: Option<String>,
}

impl StockStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn watchlist_diagnostic(&self) -> Option<&str> {
        self.watchlist_diagnostic.as_deref()
    }

    pub fn positions_diagnostic(&self) -> Option<&str> {
        self.positions_diagnostic.as_deref()
    }

    pub fn watchlist_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join(WATCHLIST_FILE))
    }

    pub fn positions_path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join(POSITIONS_FILE))
    }

    /// Point the store at a writable directory and load any persisted state from it.
    pub fn attach_data_dir(&mut self, dir: &Path) {
        self.dir = Some(dir.to_path_buf());
        self.watchlist = Vec::new();
        self.positions = Vec::new();
        self.watchlist_diagnostic = None;
        self.positions_diagnostic = None;
        self.load_watchlist();
        self.load_positions();
    }

    fn load_watchlist(&mut self) {
        let Some(path) = self.watchlist_path() else {
            return;
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                self.watchlist_diagnostic =
                    Some(format!("{} could not be read ({err}); starting with an empty watchlist", WATCHLIST_FILE));
                return;
            }
        };
        match serde_json::from_str::<WatchlistFile>(&text) {
            Ok(file) if file.version <= SCHEMA_VERSION => {
                let mut seen = Vec::new();
                let mut skipped = 0usize;
                for entry in file.items {
                    let Some(symbol) = normalize_ticker(&entry.symbol) else {
                        skipped += 1;
                        continue;
                    };
                    if seen.contains(&symbol) || seen.len() >= MAX_WATCHLIST {
                        skipped += 1;
                        continue;
                    }
                    seen.push(symbol.clone());
                    self.watchlist.push(WatchlistEntry {
                        symbol,
                        added_at: entry.added_at,
                    });
                }
                if skipped > 0 {
                    self.watchlist_diagnostic = Some(format!(
                        "{WATCHLIST_FILE} had {skipped} invalid or duplicate entr{} skipped",
                        if skipped == 1 { "y" } else { "ies" }
                    ));
                }
            }
            Ok(file) => {
                self.watchlist_diagnostic =
                    Some(self.reset_corrupt(&path, &format!("unsupported version {}", file.version)));
            }
            Err(err) => {
                self.watchlist_diagnostic = Some(self.reset_corrupt(&path, &format!("unreadable ({err})")));
            }
        }
    }

    fn load_positions(&mut self) {
        let Some(path) = self.positions_path() else {
            return;
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                self.positions_diagnostic =
                    Some(format!("{} could not be read ({err}); starting with no positions", POSITIONS_FILE));
                return;
            }
        };
        match serde_json::from_str::<PositionsFile>(&text) {
            Ok(file) if file.version <= SCHEMA_VERSION => {
                let mut seen = Vec::new();
                let mut skipped = 0usize;
                for position in file.positions {
                    let Some(symbol) = normalize_ticker(&position.symbol) else {
                        skipped += 1;
                        continue;
                    };
                    if validate_shares(position.shares).is_err()
                        || validate_avg_cost(position.avg_cost).is_err()
                        || position.note.as_deref().is_some_and(|note| note.chars().count() > MAX_NOTE_LEN)
                        || seen.contains(&symbol)
                        || seen.len() >= MAX_POSITIONS
                    {
                        skipped += 1;
                        continue;
                    }
                    seen.push(symbol.clone());
                    let note = position
                        .note
                        .map(|note| note.trim().to_string())
                        .filter(|note| !note.is_empty());
                    let currency = position
                        .currency
                        .map(|c| c.trim().to_ascii_uppercase())
                        .filter(|c| !c.is_empty());
                    self.positions.push(Position {
                        symbol,
                        shares: position.shares,
                        avg_cost: position.avg_cost,
                        note,
                        currency,
                        updated_at: position.updated_at,
                    });
                }
                if skipped > 0 {
                    self.positions_diagnostic = Some(format!(
                        "{POSITIONS_FILE} had {skipped} invalid or duplicate position{} skipped",
                        if skipped == 1 { "" } else { "s" }
                    ));
                }
            }
            Ok(file) => {
                self.positions_diagnostic =
                    Some(self.reset_corrupt(&path, &format!("unsupported version {}", file.version)));
            }
            Err(err) => {
                self.positions_diagnostic = Some(self.reset_corrupt(&path, &format!("unreadable ({err})")));
            }
        }
    }

    fn reset_corrupt(&self, path: &Path, reason: &str) -> String {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = path.with_file_name(format!("{name}.corrupt-{stamp}"));
        let backup_note = match fs::rename(path, &backup) {
            Ok(()) => format!("backed up as {}", backup.file_name().unwrap_or_default().to_string_lossy()),
            Err(_) => "could not back up the original file".into(),
        };
        let message = format!("{name} was {reason}; {backup_note} and started fresh");
        eprintln!("[stocks] {message}");
        message
    }

    pub fn watchlist(&self) -> &[WatchlistEntry] {
        &self.watchlist
    }

    pub fn is_watched(&self, symbol: &str) -> bool {
        let symbol = symbol.trim().to_ascii_uppercase();
        self.watchlist.iter().any(|entry| entry.symbol == symbol)
    }

    /// 1-based position inside the watchlist, if present.
    pub fn watchlist_index(&self, symbol: &str) -> Option<usize> {
        let symbol = symbol.trim().to_ascii_uppercase();
        self.watchlist.iter().position(|entry| entry.symbol == symbol).map(|i| i + 1)
    }

    /// Append a ticker to the watchlist. Returns `Ok(true)` when it was newly added,
    /// `Ok(false)` when it was already present.
    pub fn add_watchlist(&mut self, raw_symbol: &str, now: u64) -> Result<bool, String> {
        let symbol = validate_symbol(raw_symbol)?;
        if self.is_watched(&symbol) {
            return Ok(false);
        }
        if self.watchlist.len() >= MAX_WATCHLIST {
            return Err(format!("Watchlist is full ({MAX_WATCHLIST} symbols max)"));
        }
        self.watchlist.push(WatchlistEntry { symbol, added_at: now });
        Ok(true)
    }

    pub fn remove_watchlist(&mut self, raw_symbol: &str) -> Result<bool, String> {
        let symbol = validate_symbol(raw_symbol)?;
        let before = self.watchlist.len();
        self.watchlist.retain(|entry| entry.symbol != symbol);
        Ok(self.watchlist.len() != before)
    }

    /// Move a watched symbol by `delta` places (`-1` up, `+1` down). Returns true when the
    /// order changed.
    pub fn move_watchlist(&mut self, raw_symbol: &str, delta: i32) -> Result<bool, String> {
        let symbol = validate_symbol(raw_symbol)?;
        let Some(index) = self.watchlist.iter().position(|entry| entry.symbol == symbol) else {
            return Err(format!("{symbol} is not on your watchlist"));
        };
        let target = index as i64 + delta as i64;
        if target < 0 || target >= self.watchlist.len() as i64 || delta == 0 {
            return Ok(false);
        }
        self.watchlist.swap(index, target as usize);
        Ok(true)
    }

    pub fn positions(&self) -> &[Position] {
        &self.positions
    }

    pub fn position(&self, symbol: &str) -> Option<&Position> {
        let symbol = symbol.trim().to_ascii_uppercase();
        self.positions.iter().find(|position| position.symbol == symbol)
    }

    pub fn upsert_position(&mut self, input: PositionInput, now: u64, currency_hint: Option<&str>) -> Result<Position, String> {
        let symbol = validate_symbol(&input.symbol)?;
        let shares = validate_shares(input.shares)?;
        let avg_cost = validate_avg_cost(input.avg_cost)?;
        let note_provided = input.note.is_some();
        let note = match input.note {
            Some(note) => {
                let trimmed = note.trim();
                if trimmed.chars().count() > MAX_NOTE_LEN {
                    return Err(format!("Note is too long ({MAX_NOTE_LEN} characters max)"));
                }
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            None => None,
        };
        let hint = currency_hint
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty());
        if let Some(existing) = self.positions.iter_mut().find(|position| position.symbol == symbol) {
            existing.shares = shares;
            existing.avg_cost = avg_cost;
            if note_provided {
                existing.note = note;
            }
            if existing.currency.is_none() {
                existing.currency = hint;
            }
            existing.updated_at = now;
            return Ok(existing.clone());
        }
        if self.positions.len() >= MAX_POSITIONS {
            return Err(format!("Portfolio is full ({MAX_POSITIONS} positions max)"));
        }
        let position = Position {
            symbol,
            shares,
            avg_cost,
            note,
            currency: hint,
            updated_at: now,
        };
        self.positions.push(position.clone());
        Ok(position)
    }

    pub fn remove_position(&mut self, raw_symbol: &str) -> Result<bool, String> {
        let symbol = validate_symbol(raw_symbol)?;
        let before = self.positions.len();
        self.positions.retain(|position| position.symbol != symbol);
        Ok(self.positions.len() != before)
    }

    /// Remember the quote currency for a held symbol once it resolves (never overwrites a known
    /// currency). Returns true when the stored currency changed.
    pub fn set_position_currency(&mut self, raw_symbol: &str, currency: &str) -> bool {
        let symbol = raw_symbol.trim().to_ascii_uppercase();
        let currency = currency.trim().to_ascii_uppercase();
        if currency.is_empty() {
            return false;
        }
        let Some(position) = self.positions.iter_mut().find(|position| position.symbol == symbol) else {
            return false;
        };
        if position.currency.as_deref() == Some(currency.as_str()) {
            return false;
        }
        position.currency = Some(currency);
        true
    }

    pub fn save_watchlist(&mut self, now: u64) -> Result<(), String> {
        let Some(path) = self.watchlist_path() else {
            return Ok(());
        };
        let file = WatchlistFile {
            version: SCHEMA_VERSION,
            updated_at: now,
            items: self.watchlist.clone(),
        };
        let text = serde_json::to_string_pretty(&file).map_err(|err| format!("serializing {WATCHLIST_FILE}: {err}"))?;
        write_atomic(&path, &text)?;
        self.watchlist_diagnostic = None;
        Ok(())
    }

    pub fn save_positions(&mut self, now: u64) -> Result<(), String> {
        let Some(path) = self.positions_path() else {
            return Ok(());
        };
        let file = PositionsFile {
            version: SCHEMA_VERSION,
            updated_at: now,
            positions: self.positions.clone(),
        };
        let text = serde_json::to_string_pretty(&file).map_err(|err| format!("serializing {POSITIONS_FILE}: {err}"))?;
        write_atomic(&path, &text)?;
        self.positions_diagnostic = None;
        Ok(())
    }
}

/// Write a file by writing a sibling temp file and renaming it over the destination.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("creating {}: {err}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|err| format!("writing {}: {err}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("replacing {}: {err}", path.display())
    })
}

pub fn validate_symbol(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix('$').unwrap_or(trimmed);
    normalize_ticker(trimmed).ok_or_else(|| "Enter a valid ticker symbol, e.g. NVDA or BRK.B".into())
}

pub fn validate_shares(value: f64) -> Result<f64, String> {
    if !value.is_finite() || value <= 0.0 || value > MAX_UNITS {
        return Err("Shares must be a positive number".into());
    }
    Ok(value)
}

pub fn validate_avg_cost(value: f64) -> Result<f64, String> {
    if !value.is_finite() || value <= 0.0 || value > MAX_UNITS {
        return Err("Average cost must be a positive number".into());
    }
    Ok(value)
}

fn parse_number_field(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let trimmed = s.trim().replace(',', "");
            let cleaned = trimmed.strip_prefix('+').unwrap_or(&trimmed);
            if cleaned.is_empty() || !cleaned.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-') {
                return None;
            }
            cleaned.parse::<f64>().ok()
        }
        _ => None,
    }
}

/// Parse the `input` object a host forwards with a custom action into a validated position.
/// Accepts numbers or numeric strings for `shares` / `avgCost`.
pub fn parse_position_input(input: Option<&Value>, symbol_hint: Option<&str>) -> Result<PositionInput, String> {
    let Some(object) = input.and_then(Value::as_object) else {
        return Err("Enter the number of shares and the average cost per share".into());
    };
    let raw_symbol = object
        .get("symbol")
        .and_then(Value::as_str)
        .or(symbol_hint)
        .unwrap_or("");
    let symbol = validate_symbol(raw_symbol)?;
    let Some(shares_value) = object.get("shares") else {
        return Err("Enter the number of shares".into());
    };
    let shares = parse_number_field(shares_value).ok_or_else(|| "Shares must be a positive number".to_string())?;
    let shares = validate_shares(shares)?;
    let cost_value = object
        .get("avgCost")
        .or_else(|| object.get("avg_cost"))
        .ok_or_else(|| "Enter the average cost per share".to_string())?;
    let avg_cost = parse_number_field(cost_value).ok_or_else(|| "Average cost must be a positive number".to_string())?;
    let avg_cost = validate_avg_cost(avg_cost)?;
    let note = match object.get("note") {
        Some(Value::String(note)) => Some(note.clone()),
        Some(Value::Null) | None => None,
        Some(_) => return Err("Note must be text".into()),
    };
    if let Some(note) = note.as_deref() {
        if note.trim().chars().count() > MAX_NOTE_LEN {
            return Err(format!("Note is too long ({MAX_NOTE_LEN} characters max)"));
        }
    }
    Ok(PositionInput {
        symbol,
        shares,
        avg_cost,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sift-stocks-store-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn watchlist_add_dedupe_order_and_persist() {
        let dir = temp_dir("watchlist");
        let mut store = StockStore::new();
        store.attach_data_dir(&dir);
        assert!(store.watchlist().is_empty());
        assert!(store.add_watchlist("nvda", 10).unwrap());
        assert!(!store.add_watchlist("NVDA", 11).unwrap(), "duplicate is a no-op");
        assert!(store.add_watchlist("$aapl", 12).unwrap());
        assert!(store.add_watchlist("SAP.DE", 13).unwrap());
        assert_eq!(
            store.watchlist().iter().map(|e| e.symbol.as_str()).collect::<Vec<_>>(),
            vec!["NVDA", "AAPL", "SAP.DE"]
        );
        assert_eq!(store.watchlist_index("aapl"), Some(2));
        assert_eq!(store.watchlist_index("MSFT"), None);

        store.save_watchlist(99).unwrap();
        let raw: Value = serde_json::from_str(&fs::read_to_string(dir.join(WATCHLIST_FILE)).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["updatedAt"], 99);
        assert_eq!(raw["items"][0]["symbol"], "NVDA");

        let mut reloaded = StockStore::new();
        reloaded.attach_data_dir(&dir);
        assert_eq!(reloaded.watchlist(), store.watchlist());
        assert!(!dir.join("watchlist.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn watchlist_move_remove_and_bounds() {
        let mut store = StockStore::new();
        store.add_watchlist("NVDA", 1).unwrap();
        store.add_watchlist("AAPL", 2).unwrap();
        store.add_watchlist("MSFT", 3).unwrap();
        assert!(store.move_watchlist("MSFT", -1).unwrap());
        assert_eq!(store.watchlist().iter().map(|e| e.symbol.as_str()).collect::<Vec<_>>(), vec!["NVDA", "MSFT", "AAPL"]);
        assert!(!store.move_watchlist("NVDA", -1).unwrap(), "already at top");
        assert!(!store.move_watchlist("AAPL", 1).unwrap(), "already at bottom");
        assert!(store.move_watchlist("NVDA", 1).unwrap());
        assert_eq!(store.watchlist().iter().map(|e| e.symbol.as_str()).collect::<Vec<_>>(), vec!["MSFT", "NVDA", "AAPL"]);
        assert!(store.remove_watchlist("nvda").unwrap());
        assert!(!store.remove_watchlist("NVDA").unwrap());
        assert_eq!(store.watchlist().len(), 2);
        assert!(store.move_watchlist("ZZZZ", 1).is_err());
        assert!(store.add_watchlist("$100", 1).is_err());
    }

    #[test]
    fn watchlist_cap_is_enforced() {
        let mut store = StockStore::new();
        for i in 0..MAX_WATCHLIST {
            store.add_watchlist(&format!("S{i}"), 1).unwrap();
        }
        assert!(store.add_watchlist("EXTRA", 1).unwrap_err().contains("full"));
    }

    #[test]
    fn positions_upsert_edit_remove_and_roundtrip() {
        let dir = temp_dir("positions");
        let mut store = StockStore::new();
        store.attach_data_dir(&dir);
        let input = PositionInput {
            symbol: "nvda".into(),
            shares: 10.5,
            avg_cost: 120.5,
            note: Some("  Core holding  ".into()),
        };
        let saved = store.upsert_position(input, 50, Some("usd")).unwrap();
        assert_eq!(saved.symbol, "NVDA");
        assert_eq!(saved.shares, 10.5);
        assert_eq!(saved.note.as_deref(), Some("Core holding"));
        assert_eq!(saved.currency.as_deref(), Some("USD"));
        assert_eq!(saved.updated_at, 50);

        // Editing keeps order and currency, clears the note when asked explicitly.
        let se = PositionInput {
            symbol: "SAP.DE".into(),
            shares: 2.0,
            avg_cost: 180.0,
            note: Some("EU software".into()),
        };
        store.upsert_position(se, 51, Some("EUR")).unwrap();
        let edited = store
            .upsert_position(
                PositionInput {
                    symbol: "NVDA".into(),
                    shares: 12.25,
                    avg_cost: 118.0,
                    note: Some(String::new()),
                },
                60,
                None,
            )
            .unwrap();
        assert_eq!(edited.shares, 12.25);
        assert_eq!(edited.avg_cost, 118.0);
        assert_eq!(edited.note, None);
        assert_eq!(edited.currency.as_deref(), Some("USD"));
        assert_eq!(edited.updated_at, 60);
        assert_eq!(store.positions().iter().map(|p| p.symbol.as_str()).collect::<Vec<_>>(), vec!["NVDA", "SAP.DE"]);

        store.save_positions(70).unwrap();
        let raw: Value = serde_json::from_str(&fs::read_to_string(dir.join(POSITIONS_FILE)).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["positions"][0]["avgCost"], 118.0);
        let mut reloaded = StockStore::new();
        reloaded.attach_data_dir(&dir);
        assert_eq!(reloaded.positions(), store.positions());
        assert!(store.remove_position("SAP.DE").unwrap());
        assert!(!store.remove_position("SAP.DE").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn position_validation_rejects_bad_values() {
        let mut store = StockStore::new();
        let base = PositionInput {
            symbol: "NVDA".into(),
            shares: 1.0,
            avg_cost: 10.0,
            note: None,
        };
        for (shares, cost, needle) in [
            (0.0, 10.0, "Shares"),
            (-1.0, 10.0, "Shares"),
            (f64::NAN, 10.0, "Shares"),
            (f64::INFINITY, 10.0, "Shares"),
            (1.0, 0.0, "Average cost"),
            (1.0, -2.0, "Average cost"),
            (1.0, f64::NAN, "Average cost"),
        ] {
            let mut input = base.clone();
            input.shares = shares;
            input.avg_cost = cost;
            let err = store.upsert_position(input, 1, None).unwrap_err();
            assert!(err.contains(needle), "err was {err:?}");
        }
        let mut bad_symbol = base.clone();
        bad_symbol.symbol = "$100".into();
        assert!(store.upsert_position(bad_symbol, 1, None).is_err());
        let mut long_note = base;
        long_note.note = Some("x".repeat(MAX_NOTE_LEN + 1));
        assert!(store.upsert_position(long_note, 1, None).unwrap_err().contains("too long"));
        assert!(store.positions().is_empty());
    }

    #[test]
    fn parses_action_input_from_numbers_or_strings() {
        let parsed = parse_position_input(
            Some(&json!({"symbol": " nvda ", "shares": "10.5", "avgCost": "120.50", "note": "Core"})),
            None,
        )
        .unwrap();
        assert_eq!(parsed.symbol, "NVDA");
        assert_eq!(parsed.shares, 10.5);
        assert_eq!(parsed.avg_cost, 120.5);
        assert_eq!(parsed.note.as_deref(), Some("Core"));

        let parsed = parse_position_input(Some(&json!({"shares": 2, "avgCost": 3.5})), Some("SAP.DE")).unwrap();
        assert_eq!(parsed.symbol, "SAP.DE");
        assert_eq!(parsed.note, None);

        assert!(parse_position_input(None, Some("NVDA")).is_err());
        assert!(parse_position_input(Some(&json!({"shares": "abc", "avgCost": 10})), Some("NVDA")).is_err());
        assert!(parse_position_input(Some(&json!({"shares": 0, "avgCost": 10})), Some("NVDA")).is_err());
        assert!(parse_position_input(Some(&json!({"shares": 1, "avgCost": -3})), Some("NVDA")).is_err());
        assert!(parse_position_input(Some(&json!({"shares": 1, "avgCost": 2})), None).is_err());
    }

    #[test]
    fn corrupt_files_fall_back_to_defaults_with_diagnostic_and_backup() {
        let dir = temp_dir("corrupt");
        fs::write(dir.join(WATCHLIST_FILE), "{not json").unwrap();
        fs::write(
            dir.join(POSITIONS_FILE),
            r#"{"version":1,"positions":[{"symbol":"NVDA","shares":10,"avgCost":120.5},{"symbol":"BAD","shares":-2,"avgCost":1}]}"#,
        )
        .unwrap();
        let mut store = StockStore::new();
        store.attach_data_dir(&dir);
        assert!(store.watchlist().is_empty());
        let wdiag = store.watchlist_diagnostic().unwrap().to_string();
        assert!(wdiag.contains("unreadable"), "{wdiag}");
        assert!(wdiag.contains("backed up"), "{wdiag}");
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("watchlist.json.corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        // Invalid individual position is skipped with a diagnostic; valid one survives.
        assert_eq!(store.positions().len(), 1);
        assert_eq!(store.positions()[0].symbol, "NVDA");
        assert!(store.positions_diagnostic().unwrap().contains("1 invalid"));

        // Saving clears the diagnostic for that file.
        store.add_watchlist("AAPL", 5).unwrap();
        store.save_watchlist(5).unwrap();
        assert!(store.watchlist_diagnostic().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_schema_version_starts_fresh_with_diagnostic() {
        let dir = temp_dir("version");
        fs::write(dir.join(WATCHLIST_FILE), r#"{"version":99,"items":[{"symbol":"NVDA"}]}"#).unwrap();
        let mut store = StockStore::new();
        store.attach_data_dir(&dir);
        assert!(store.watchlist().is_empty());
        assert!(store.watchlist_diagnostic().unwrap().contains("unsupported version 99"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn currency_hint_is_recorded_without_overwriting() {
        let mut store = StockStore::new();
        let p = store
            .upsert_position(
                PositionInput {
                    symbol: "SAP.DE".into(),
                    shares: 1.0,
                    avg_cost: 180.0,
                    note: None,
                },
                1,
                Some("EUR"),
            )
            .unwrap();
        assert_eq!(p.currency.as_deref(), Some("EUR"));
        assert!(!store.set_position_currency("SAP.DE", "EUR"));
        assert!(!store.set_position_currency("NVDA", "USD"));
        assert!(store.set_position_currency("SAP.DE", "USD"));
        assert_eq!(store.position("sap.de").unwrap().currency.as_deref(), Some("USD"));
    }
}
