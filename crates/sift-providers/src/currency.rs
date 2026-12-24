//! Currency conversions (`100 USD to EUR`, `$100 in EUR`, `300 krone in euros`) with ECB daily
//! reference rates (Frankfurter, keyless) as primary source, `open.er-api.com` for currencies the
//! ECB does not publish (e.g. ILS), an on-disk cache under `%APPDATA%\Sift\cache`, offline
//! fallback with an "updated <date>" label, and background (never search-path) network refresh.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::net::HttpClient;
use crate::util::{
    encode_payload, format_number, format_sig, locale_region, now_unix, parse_number,
    read_json_file, write_json_file,
};

pub const PROVIDER_ID: &str = "currency";

const FRANKFURTER_URL: &str = "https://api.frankfurter.dev/v1/latest?base=EUR";
const ERAPI_URL: &str = "https://open.er-api.com/v6/latest/USD";
const ECB_SOURCE: &str = "ECB reference rates via frankfurter.app";
const ERAPI_SOURCE: &str = "open.er-api.com";
const CACHE_TTL_SECS: u64 = 12 * 3600;

struct CurrencyDef {
    code: &'static str,
    name: &'static str,
    plural: &'static str,
    minor: u8,
}

macro_rules! cur {
    ($code:expr, $name:expr, $plural:expr, $minor:expr) => {
        CurrencyDef {
            code: $code,
            name: $name,
            plural: $plural,
            minor: $minor,
        }
    };
}

static CURRENCIES: &[CurrencyDef] = &[
    cur!("USD", "US dollar", "US dollars", 2),
    cur!("EUR", "euro", "euros", 2),
    cur!("GBP", "British pound", "British pounds", 2),
    cur!("JPY", "Japanese yen", "Japanese yen", 0),
    cur!("CNY", "Chinese yuan", "Chinese yuan", 2),
    cur!("AUD", "Australian dollar", "Australian dollars", 2),
    cur!("CAD", "Canadian dollar", "Canadian dollars", 2),
    cur!("CHF", "Swiss franc", "Swiss francs", 2),
    cur!("HKD", "Hong Kong dollar", "Hong Kong dollars", 2),
    cur!("SGD", "Singapore dollar", "Singapore dollars", 2),
    cur!("NZD", "New Zealand dollar", "New Zealand dollars", 2),
    cur!("SEK", "Swedish krona", "Swedish kronor", 2),
    cur!("NOK", "Norwegian krone", "Norwegian kroner", 2),
    cur!("DKK", "Danish krone", "Danish kroner", 2),
    cur!("ISK", "Icelandic krona", "Icelandic kronur", 0),
    cur!("PLN", "Polish zloty", "Polish zlotys", 2),
    cur!("CZK", "Czech koruna", "Czech korunas", 2),
    cur!("HUF", "Hungarian forint", "Hungarian forints", 2),
    cur!("RON", "Romanian leu", "Romanian lei", 2),
    cur!("BGN", "Bulgarian lev", "Bulgarian leva", 2),
    cur!("TRY", "Turkish lira", "Turkish lira", 2),
    cur!("RUB", "Russian ruble", "Russian rubles", 2),
    cur!("UAH", "Ukrainian hryvnia", "Ukrainian hryvnias", 2),
    cur!("INR", "Indian rupee", "Indian rupees", 2),
    cur!("IDR", "Indonesian rupiah", "Indonesian rupiah", 0),
    cur!("MYR", "Malaysian ringgit", "Malaysian ringgit", 2),
    cur!("PHP", "Philippine peso", "Philippine pesos", 2),
    cur!("THB", "Thai baht", "Thai baht", 2),
    cur!("VND", "Vietnamese dong", "Vietnamese dong", 0),
    cur!("KRW", "South Korean won", "South Korean won", 0),
    cur!("TWD", "New Taiwan dollar", "New Taiwan dollars", 2),
    cur!("ILS", "Israeli new shekel", "Israeli new shekels", 2),
    cur!("AED", "UAE dirham", "UAE dirhams", 2),
    cur!("SAR", "Saudi riyal", "Saudi riyals", 2),
    cur!("QAR", "Qatari riyal", "Qatari riyals", 2),
    cur!("KWD", "Kuwaiti dinar", "Kuwaiti dinars", 3),
    cur!("BHD", "Bahraini dinar", "Bahraini dinars", 3),
    cur!("OMR", "Omani rial", "Omani rials", 3),
    cur!("JOD", "Jordanian dinar", "Jordanian dinars", 3),
    cur!("EGP", "Egyptian pound", "Egyptian pounds", 2),
    cur!("ZAR", "South African rand", "South African rand", 2),
    cur!("NGN", "Nigerian naira", "Nigerian naira", 2),
    cur!("KES", "Kenyan shilling", "Kenyan shillings", 2),
    cur!("GHS", "Ghanaian cedi", "Ghanaian cedis", 2),
    cur!("MAD", "Moroccan dirham", "Moroccan dirhams", 2),
    cur!("TND", "Tunisian dinar", "Tunisian dinars", 3),
    cur!("DZD", "Algerian dinar", "Algerian dinars", 2),
    cur!("BRL", "Brazilian real", "Brazilian reais", 2),
    cur!("MXN", "Mexican peso", "Mexican pesos", 2),
    cur!("ARS", "Argentine peso", "Argentine pesos", 2),
    cur!("CLP", "Chilean peso", "Chilean pesos", 0),
    cur!("COP", "Colombian peso", "Colombian pesos", 2),
    cur!("PEN", "Peruvian sol", "Peruvian soles", 2),
    cur!("UYU", "Uruguayan peso", "Uruguayan pesos", 2),
    cur!("PKR", "Pakistani rupee", "Pakistani rupees", 2),
    cur!("BDT", "Bangladeshi taka", "Bangladeshi taka", 2),
    cur!("LKR", "Sri Lankan rupee", "Sri Lankan rupees", 2),
    cur!("NPR", "Nepalese rupee", "Nepalese rupees", 2),
    cur!("KZT", "Kazakhstani tenge", "Kazakhstani tenge", 2),
    cur!("GEL", "Georgian lari", "Georgian lari", 2),
    cur!("AMD", "Armenian dram", "Armenian drams", 2),
    cur!("AZN", "Azerbaijani manat", "Azerbaijani manat", 2),
    cur!("RSD", "Serbian dinar", "Serbian dinars", 2),
    cur!(
        "BAM",
        "Bosnian convertible mark",
        "Bosnian convertible marks",
        2
    ),
    cur!("MKD", "Macedonian denar", "Macedonian denars", 2),
    cur!("ALL", "Albanian lek", "Albanian leks", 2),
    cur!("MDL", "Moldovan leu", "Moldovan lei", 2),
    cur!("BYN", "Belarusian ruble", "Belarusian rubles", 2),
    cur!("IRR", "Iranian rial", "Iranian rials", 2),
    cur!("IQD", "Iraqi dinar", "Iraqi dinars", 3),
    cur!("LBP", "Lebanese pound", "Lebanese pounds", 2),
    cur!("SYP", "Syrian pound", "Syrian pounds", 2),
    cur!("YER", "Yemeni rial", "Yemeni rials", 2),
    cur!("ETB", "Ethiopian birr", "Ethiopian birr", 2),
    cur!("TZS", "Tanzanian shilling", "Tanzanian shillings", 2),
    cur!("UGX", "Ugandan shilling", "Ugandan shillings", 0),
    cur!("ZMW", "Zambian kwacha", "Zambian kwacha", 2),
    cur!("BWP", "Botswana pula", "Botswana pula", 2),
    cur!("MZN", "Mozambican metical", "Mozambican meticais", 2),
    cur!("AOA", "Angolan kwanza", "Angolan kwanzas", 2),
    cur!("FJD", "Fijian dollar", "Fijian dollars", 2),
    cur!("PGK", "Papua New Guinean kina", "Papua New Guinean kina", 2),
    cur!("BND", "Brunei dollar", "Brunei dollars", 2),
    cur!("MVR", "Maldivian rufiyaa", "Maldivian rufiyaa", 2),
    cur!("MMK", "Myanmar kyat", "Myanmar kyats", 2),
    cur!("KHR", "Cambodian riel", "Cambodian riels", 2),
    cur!("LAK", "Lao kip", "Lao kip", 2),
    cur!("MNT", "Mongolian tugrik", "Mongolian tugriks", 2),
];

fn currency_def(code: &str) -> Option<&'static CurrencyDef> {
    let upper = code.to_ascii_uppercase();
    CURRENCIES.iter().find(|c| c.code == upper)
}

/// Map a single currency token (code, symbol, name or plural) to an ISO 4217 code.
pub fn parse_currency_word(token: &str) -> Option<String> {
    let t = token
        .trim()
        .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | '?' | '!'));
    if t.is_empty() {
        return None;
    }
    let region = locale_region();
    let lower = t.to_lowercase();
    // ISO code (exact registry membership).
    if t.chars().count() == 3 && t.chars().all(|c| c.is_alphabetic()) {
        if let Some(def) = currency_def(t) {
            return Some(def.code.to_string());
        }
    }
    // Symbols.
    let symbol = match t {
        "$" | "＄" => Some(dollar_by_region(&region)),
        "US$" | "USD$" => Some("USD"),
        "C$" | "CA$" => Some("CAD"),
        "A$" | "AU$" => Some("AUD"),
        "NZ$" => Some("NZD"),
        "HK$" => Some("HKD"),
        "S$" => Some("SGD"),
        "NT$" => Some("TWD"),
        "R$" => Some("BRL"),
        "MX$" => Some("MXN"),
        "€" => Some("EUR"),
        "£" => Some("GBP"),
        "¥" | "￥" => Some(if region == "CN" { "CNY" } else { "JPY" }),
        "₹" => Some("INR"),
        "₩" => Some("KRW"),
        "₽" => Some("RUB"),
        "₺" => Some("TRY"),
        "₪" => Some("ILS"),
        "₫" => Some("VND"),
        "฿" => Some("THB"),
        "₱" => Some("PHP"),
        "₴" => Some("UAH"),
        "₦" => Some("NGN"),
        "zł" | "zl" => Some("PLN"),
        "Kč" | "Kc" => Some("CZK"),
        "Ft" => Some("HUF"),
        "lei" => Some("RON"),
        "лв" => Some("BGN"),
        "Rp" => Some("IDR"),
        "RM" => Some("MYR"),
        "kr" => Some(krone_by_region(&region)),
        _ => None,
    };
    if let Some(code) = symbol {
        return Some(code.to_string());
    }
    // Words and names.
    let code = match lower.as_str() {
        "euro" | "euros" => "EUR",
        "dollar" | "dollars" => dollar_by_region(&region),
        "pound" | "pounds" | "sterling" => "GBP",
        "yen" => "JPY",
        "yuan" | "renminbi" => "CNY",
        "won" => "KRW",
        "rupee" | "rupees" => "INR",
        "shekel" | "shekels" => "ILS",
        "franc" | "francs" => "CHF",
        "peso" | "pesos" => match region.as_str() {
            "MX" => "MXN",
            "AR" => "ARS",
            "CO" => "COP",
            "CL" => "CLP",
            "PH" => "PHP",
            _ => "MXN",
        },
        "krona" | "kronor" => "SEK",
        "krone" | "kroner" => krone_by_region(&region),
        "lira" => "TRY",
        "ruble" | "rubles" | "rouble" | "roubles" => "RUB",
        "hryvnia" | "hryvnias" => "UAH",
        "baht" => "THB",
        "ringgit" => "MYR",
        "rupiah" => "IDR",
        "riyal" | "riyals" => "SAR",
        "dirham" | "dirhams" => "AED",
        "rand" => "ZAR",
        "real" | "reais" => "BRL",
        "zloty" | "zlotys" => "PLN",
        "koruna" | "korunas" => "CZK",
        "forint" | "forints" => "HUF",
        "leu" => "RON",
        "lev" | "leva" => "BGN",
        "dong" => "VND",
        _ => {
            // Names registered in the table ("US dollar", etc.).
            if let Some(def) = CURRENCIES
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(t) || c.plural.eq_ignore_ascii_case(t))
            {
                return Some(def.code.to_string());
            }
            return None;
        }
    };
    Some(code.to_string())
}

fn dollar_by_region(region: &str) -> &'static str {
    match region {
        "CA" => "CAD",
        "AU" => "AUD",
        "NZ" => "NZD",
        "HK" => "HKD",
        "SG" => "SGD",
        "MX" => "MXN",
        "TW" => "TWD",
        _ => "USD",
    }
}

fn krone_by_region(region: &str) -> &'static str {
    match region {
        "SE" => "SEK",
        "NO" => "NOK",
        "IS" => "ISK",
        _ => "DKK",
    }
}

const SYMBOL_PREFIXES: &[&str] = &[
    "US$", "C$", "A$", "NZ$", "HK$", "S$", "NT$", "R$", "MX$", "$", "€", "£", "¥", "￥", "₹", "₩",
    "₽", "₺", "₪", "₫", "฿", "₱", "₴", "₦",
];

struct Money {
    amount: f64,
    code: String,
}

fn parse_money(text: &str) -> Option<Money> {
    let mut tokens: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
    if tokens.is_empty() {
        return None;
    }
    // Symbol prefix glued to a number (`$100`, `€200`, `US$50`).
    for (i, token) in tokens.iter().enumerate() {
        for sym in SYMBOL_PREFIXES {
            if let Some(rest) = token.strip_prefix(sym) {
                let rest_clean = rest.trim_matches(|c: char| c == ',' || c == '_');
                if let Some(amount) = parse_number(rest_clean) {
                    if let Some(code) = parse_currency_word(sym) {
                        tokens.remove(i);
                        return Some(Money { amount, code });
                    }
                }
            }
        }
    }
    // Number first (`100 USD`, `100`, `-50 EUR`), possibly with suffix symbol glued (`100€`).
    let mut amount: Option<f64> = None;
    let mut number_index: Option<usize> = None;
    for (i, token) in tokens.iter().enumerate() {
        if let Some(value) = parse_number(token) {
            amount = Some(value);
            number_index = Some(i);
            break;
        }
        // `100€`, `100kr` suffix glued to number.
        let chars: Vec<char> = token.chars().collect();
        let mut split = 0usize;
        if !chars.is_empty() && (chars[0] == '-' || chars[0] == '+') {
            split = 1;
        }
        while split < chars.len()
            && (chars[split].is_ascii_digit() || chars[split] == '.' || chars[split] == ',')
        {
            split += 1;
        }
        if split > 0 && split < chars.len() {
            let (num_part, sym_part): (String, String) = (
                chars[..split].iter().collect(),
                chars[split..].iter().collect(),
            );
            if let (Some(value), Some(code)) =
                (parse_number(&num_part), parse_currency_word(&sym_part))
            {
                tokens.remove(i);
                return Some(Money {
                    amount: value,
                    code,
                });
            }
        }
    }
    let value = amount?;
    let idx = number_index?;
    tokens.remove(idx);
    // `100 €` / `100 kr` / `100 lei`: symbol as its own token is handled by `parse_currency_word`.
    if tokens.is_empty() {
        return None;
    }
    let code = resolve_currency_tokens(&tokens)?;
    Some(Money {
        amount: value,
        code,
    })
}

fn resolve_currency_tokens(tokens: &[String]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() == 1 {
        return parse_currency_word(&tokens[0]);
    }
    let joined: String = tokens.join(" ").to_lowercase();
    let region = locale_region();
    let code = match joined.as_str() {
        "us dollar" | "us dollars" => "USD",
        "canadian dollar" | "canadian dollars" => "CAD",
        "australian dollar" | "australian dollars" => "AUD",
        "new zealand dollar" | "new zealand dollars" => "NZD",
        "hong kong dollar" | "hong kong dollars" => "HKD",
        "singapore dollar" | "singapore dollars" => "SGD",
        "pound sterling" | "pounds sterling" | "british pound" | "british pounds" => "GBP",
        "swiss franc" | "swiss francs" => "CHF",
        "japanese yen" => "JPY",
        "chinese yuan" | "chinese renminbi" => "CNY",
        "south korean won" | "korean won" => "KRW",
        "indian rupee" | "indian rupees" => "INR",
        "israeli shekel"
        | "israeli shekels"
        | "new shekel"
        | "new shekels"
        | "israeli new shekel"
        | "israeli new shekels" => "ILS",
        "turkish lira" => "TRY",
        "russian ruble" | "russian rubles" | "russian rouble" | "russian roubles" => "RUB",
        "ukrainian hryvnia" | "ukrainian hryvnias" => "UAH",
        "south african rand" => "ZAR",
        "brazilian real" | "brazilian reais" => "BRL",
        "mexican peso" | "mexican pesos" => "MXN",
        "polish zloty" | "polish zlotys" => "PLN",
        "czech koruna" | "czech korunas" => "CZK",
        "hungarian forint" | "hungarian forints" => "HUF",
        "romanian leu" | "romanian lei" => "RON",
        "bulgarian lev" | "bulgarian leva" => "BGN",
        "thai baht" => "THB",
        "indonesian rupiah" => "IDR",
        "malaysian ringgit" => "MYR",
        "philippine peso" | "philippine pesos" => "PHP",
        "vietnamese dong" => "VND",
        "saudi riyal" | "saudi riyals" => "SAR",
        "uae dirham" | "uae dirhams" | "emirati dirham" | "emirati dirhams" => "AED",
        "danish krone" | "danish kroner" => "DKK",
        "norwegian krone" | "norwegian kroner" => "NOK",
        "swedish krona" | "swedish kronor" => "SEK",
        "icelandic krona" => "ISK",
        "new israeli shekel" | "new israeli shekels" => "ILS",
        _ => {
            // Try symbol on first token, or region-based words.
            if let Some(code) = parse_currency_word(&tokens[0]) {
                return Some(code);
            }
            let _ = region;
            return None;
        }
    };
    Some(code.to_string())
}

fn parse_target_currency(text: &str) -> Option<String> {
    let tokens: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
    if tokens.is_empty() {
        return None;
    }
    resolve_currency_tokens(&tokens)
}

fn split_money_conversion(text: &str) -> Option<(Money, String, String)> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() < 3 {
        return None;
    }
    for idx in (1..tokens.len() - 1).rev() {
        let sep = tokens[idx].to_lowercase();
        if !matches!(sep.as_str(), "in" | "to" | "as" | "into") {
            continue;
        }
        let left = tokens[..idx].join(" ");
        let right = tokens[idx + 1..].join(" ");
        if let (Some(money), Some(code)) = (parse_money(&left), parse_target_currency(&right)) {
            return Some((money, code, right));
        }
    }
    None
}

/// EUR-based rate table (`rates[code]` = units of `code` per 1 EUR).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RateTable {
    #[serde(default = "default_base")]
    pub base: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub fetched_at: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub rates: BTreeMap<String, f64>,
    #[serde(default)]
    pub extra_sources: BTreeMap<String, String>,
}

fn default_base() -> String {
    "EUR".into()
}

impl RateTable {
    pub fn units_per_eur(&self, code: &str) -> Option<f64> {
        let upper = code.to_ascii_uppercase();
        if upper == "EUR" {
            return Some(1.0);
        }
        self.rates
            .get(&upper)
            .copied()
            .filter(|r| *r > 0.0 && r.is_finite())
    }

    pub fn cross_rate(&self, from: &str, to: &str) -> Option<f64> {
        let f = self.units_per_eur(from)?;
        let t = self.units_per_eur(to)?;
        Some(t / f)
    }

    pub fn convert(&self, amount: f64, from: &str, to: &str) -> Option<f64> {
        self.cross_rate(from, to).map(|r| amount * r)
    }

    pub fn source_for(&self, from: &str, to: &str) -> String {
        for code in [from.to_ascii_uppercase(), to.to_ascii_uppercase()] {
            if let Some(source) = self.extra_sources.get(&code) {
                return source.clone();
            }
        }
        self.source.clone()
    }

    /// Parse Frankfurter's `/v1/latest?base=EUR` response.
    pub fn from_frankfurter(value: &serde_json::Value) -> Option<Self> {
        let base = value
            .get("base")
            .and_then(|v| v.as_str())
            .unwrap_or("EUR")
            .to_ascii_uppercase();
        if base != "EUR" {
            return None;
        }
        let date = value
            .get("date")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let rates_obj = value.get("rates")?.as_object()?;
        let mut rates = BTreeMap::new();
        for (code, rate) in rates_obj {
            if let Some(r) = rate.as_f64() {
                if r > 0.0 && r.is_finite() {
                    rates.insert(code.to_ascii_uppercase(), r);
                }
            }
        }
        if rates.is_empty() {
            return None;
        }
        Some(Self {
            base: "EUR".into(),
            date,
            fetched_at: now_unix(),
            source: ECB_SOURCE.into(),
            rates,
            extra_sources: BTreeMap::new(),
        })
    }

    /// Merge missing currencies from `open.er-api.com/v6/latest/USD` (e.g. ILS).
    pub fn merge_erapi(&mut self, value: &serde_json::Value) -> bool {
        let Some(rates_obj) = value.get("rates").and_then(|v| v.as_object()) else {
            return false;
        };
        let usd_per_eur = match self.units_per_eur("USD") {
            Some(r) => r,
            None => return false,
        };
        // er-api rates are units per 1 USD; 1 EUR = usd_per_eur USD, so units per EUR = r * usd_per_eur.
        let mut added = false;
        for (code, rate) in rates_obj {
            let upper = code.to_ascii_uppercase();
            if upper == "EUR" || self.rates.contains_key(&upper) {
                continue;
            }
            if let Some(r) = rate.as_f64() {
                if r > 0.0 && r.is_finite() {
                    self.rates.insert(upper.clone(), r * usd_per_eur);
                    self.extra_sources.insert(upper, ERAPI_SOURCE.into());
                    added = true;
                }
            }
        }
        let date = value
            .get("time_last_update_unix")
            .and_then(|v| v.as_u64())
            .and_then(|secs| chrono::DateTime::from_timestamp(secs as i64, 0))
            .map(|dt| dt.format("%Y-%m-%d").to_string());
        if added {
            if let Some(date) = date {
                if self.date.is_empty() {
                    self.date = date;
                }
            }
            if !self.source.contains(ERAPI_SOURCE) {
                self.source = format!("{ECB_SOURCE} + {ERAPI_SOURCE}");
            }
        }
        added
    }

    /// Build a EUR-based table from an er-api USD-based response alone.
    pub fn from_erapi(value: &serde_json::Value) -> Option<Self> {
        let rates_obj = value.get("rates")?.as_object()?;
        let mut per_usd = BTreeMap::new();
        for (code, rate) in rates_obj {
            if let Some(r) = rate.as_f64() {
                if r > 0.0 && r.is_finite() {
                    per_usd.insert(code.to_ascii_uppercase(), r);
                }
            }
        }
        let eur_per_usd = *per_usd.get("EUR")?;
        let mut rates = BTreeMap::new();
        let mut extra_sources = BTreeMap::new();
        for (code, r) in &per_usd {
            if code == "EUR" {
                continue;
            }
            rates.insert(code.clone(), r / eur_per_usd);
            extra_sources.insert(code.clone(), ERAPI_SOURCE.into());
        }
        if rates.is_empty() {
            return None;
        }
        let date = value
            .get("time_last_update_unix")
            .and_then(|v| v.as_u64())
            .and_then(|secs| chrono::DateTime::from_timestamp(secs as i64, 0))
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        Some(Self {
            base: "EUR".into(),
            date,
            fetched_at: now_unix(),
            source: ERAPI_SOURCE.into(),
            rates,
            extra_sources,
        })
    }
}

pub fn cache_path() -> std::path::PathBuf {
    crate::util::cache_dir("currency-rates.json")
}

pub fn load_cached_rates() -> Option<RateTable> {
    read_json_file::<RateTable>(&cache_path()).filter(|t| !t.rates.is_empty())
}

pub fn save_cached_rates(table: &RateTable) -> bool {
    write_json_file(&cache_path(), table)
}

/// Fetch fresh rates (blocking; only called from the background refresh worker or tests/tools).
pub fn fetch_rates_blocking(timeout: Duration) -> Result<RateTable, String> {
    let client = HttpClient::new(timeout);
    let primary = client
        .get_json(FRANKFURTER_URL)
        .ok()
        .and_then(|v| RateTable::from_frankfurter(&v));
    match primary {
        Some(mut table) => {
            if let Ok(er) = client.get_json(ERAPI_URL) {
                table.merge_erapi(&er);
            }
            Ok(table)
        }
        None => {
            let er = client.get_json(ERAPI_URL)?;
            RateTable::from_erapi(&er)
                .ok_or_else(|| "rate sources returned no usable rates".to_string())
        }
    }
}

pub struct CurrencyProvider {
    rates: Arc<Mutex<Option<RateTable>>>,
    refreshing: Arc<AtomicBool>,
    online: bool,
}

impl Default for CurrencyProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CurrencyProvider {
    /// Production constructor: loads the on-disk cache and refreshes stale rates on a background
    /// thread (never blocks the search path). Uses no network when offline.
    pub fn new() -> Self {
        let online = !crate::util::offline_enabled();
        let cached = load_cached_rates();
        let provider = Self {
            rates: Arc::new(Mutex::new(cached)),
            refreshing: Arc::new(AtomicBool::new(false)),
            online,
        };
        provider.maybe_refresh_background();
        provider
    }

    /// Offline constructor (cache only, no network thread) — used by tests and offline mode.
    pub fn offline() -> Self {
        Self {
            rates: Arc::new(Mutex::new(load_cached_rates())),
            refreshing: Arc::new(AtomicBool::new(false)),
            online: false,
        }
    }

    /// Deterministic constructor with fixed rates (tests, fixtures).
    pub fn with_rates(table: RateTable) -> Self {
        Self {
            rates: Arc::new(Mutex::new(Some(table))),
            refreshing: Arc::new(AtomicBool::new(false)),
            online: false,
        }
    }

    fn maybe_refresh_background(&self) {
        if !self.online {
            return;
        }
        let stale = {
            let guard = self.rates.lock().unwrap_or_else(|p| p.into_inner());
            match guard.as_ref() {
                Some(table) => now_unix().saturating_sub(table.fetched_at) > CACHE_TTL_SECS,
                None => true,
            }
        };
        if !stale {
            return;
        }
        if self.refreshing.swap(true, Ordering::SeqCst) {
            return;
        }
        let rates = Arc::clone(&self.rates);
        let refreshing = Arc::clone(&self.refreshing);
        std::thread::Builder::new()
            .name("sift-currency-refresh".into())
            .spawn(move || {
                let result = fetch_rates_blocking(Duration::from_secs(4));
                match result {
                    Ok(table) => {
                        save_cached_rates(&table);
                        *rates.lock().unwrap_or_else(|p| p.into_inner()) = Some(table);
                    }
                    Err(err) => {
                        log::debug!("currency refresh failed (keeping cached rates): {err}")
                    }
                }
                refreshing.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    fn current_rates(&self) -> Option<RateTable> {
        let guard = self.rates.lock().unwrap_or_else(|p| p.into_inner());
        guard.clone()
    }
}

fn minor_units(code: &str) -> usize {
    currency_def(code).map(|d| d.minor as usize).unwrap_or(2)
}

fn format_money(amount: f64, code: &str) -> String {
    let decimals = minor_units(code);
    let rounded = format!("{:.*}", decimals, amount);
    grouped_number(&rounded)
}

fn grouped_number(s: &str) -> String {
    let (sign, rest) = match s.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", s),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let mut grouped = String::new();
    let len = int_part.len();
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    match frac_part {
        Some(frac) => format!("{sign}{grouped}.{frac}"),
        None => format!("{sign}{grouped}"),
    }
}

fn copy_action(text: &str, title: &str, primary: bool) -> ResultAction {
    let action_id = format!("sp.copy:{}", encode_payload(text));
    ResultAction {
        id: action_id.clone(),
        title: title.to_string(),
        kind: ActionKind::CopyText {
            text: text.to_string(),
        },
        shortcut: if primary { Some("Enter".into()) } else { None },
        is_primary: primary,
    }
}

impl ResultProvider for CurrencyProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Currency"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::CurrencyConversion]
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() || raw.chars().count() > 256 {
            return Vec::new();
        }
        let lower = raw.to_lowercase();
        if ![" in ", " to ", " as ", " into "]
            .iter()
            .any(|sep| lower.contains(sep))
        {
            // Single money expression without a target isn't a conversion card.
            return Vec::new();
        }
        let Some((money, target_code, _right)) = split_money_conversion(raw) else {
            return Vec::new();
        };
        if !money.amount.is_finite() {
            return Vec::new();
        }
        let Some(table) = self.current_rates() else {
            return Vec::new();
        };
        let Some(converted) = table.convert(money.amount, &money.code, &target_code) else {
            return Vec::new();
        };
        let Some(rate) = table.cross_rate(&money.code, &target_code) else {
            return Vec::new();
        };
        let inverse = table.cross_rate(&target_code, &money.code).unwrap_or(0.0);
        let source = table.source_for(&money.code, &target_code);
        let date = if table.date.is_empty() {
            "unknown date".to_string()
        } else {
            table.date.clone()
        };
        let rate_display = format_sig(rate, 6);
        let inverse_display = format_sig(inverse, 6);
        let rate_line = format!(
            "1 {} = {} {} · {}, {}",
            money.code, rate_display, target_code, source, date
        );
        let display = format!("{} {}", format_money(converted, &target_code), target_code);
        let equation = format!(
            "{} {} = {}",
            format_number(money.amount),
            money.code,
            display
        );
        let copy_value = format!("{} {}", format_number(converted), target_code);
        let converted_precise = format_sig(converted, 12);
        let copy_full = format!("{} {}", converted_precise, target_code);
        let id = format!("currency:{}", encode_payload(&copy_full));
        let mut item = ResultItem::new(
            id,
            equation.clone(),
            ResultCategory::CurrencyConversion,
            IconRef::Symbol {
                name: "currency".into(),
            },
            0.90,
            PROVIDER_ID,
        )
        .with_action(copy_action(&copy_full, "Copy Result", true))
        .with_action(copy_action(&rate_line, "Copy Exchange Rate", false))
        .with_metadata("kind", "currency")
        .with_metadata("from", money.code.clone())
        .with_metadata("to", target_code.clone())
        .with_metadata("amount", format_number(money.amount))
        .with_metadata("converted", copy_value)
        .with_metadata("rate", rate_display)
        .with_metadata("inverseRate", inverse_display)
        .with_metadata("rateDate", date.clone())
        .with_metadata("updated", date)
        .with_metadata("source", source);
        item.badge = Some("Currency".into());
        item.preview = PreviewData::Calculation {
            expression: raw.to_string(),
            result: equation,
        };
        vec![item]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn provider() -> CurrencyProvider {
        let frankfurter: serde_json::Value = serde_json::from_str(
            r#"{
                "amount": 1.0,
                "base": "EUR",
                "date": "2026-12-22",
                "rates": {
                    "USD": 1.17, "GBP": 0.85, "JPY": 170.0, "DKK": 7.46,
                    "SEK": 11.0, "NOK": 11.5, "CHF": 0.93, "CAD": 1.61,
                    "AUD": 1.84, "CNY": 8.25, "INR": 105.0, "PLN": 4.26
                }
            }"#,
        )
        .unwrap();
        let erapi: serde_json::Value = serde_json::from_str(
            r#"{
                "result": "success",
                "base_code": "USD",
                "time_last_update_unix": 1766361600,
                "rates": {
                    "USD": 1.0, "EUR": 0.85, "ILS": 3.6, "USDX": 1.0,
                    "GBP": 0.72, "JPY": 144.5
                }
            }"#,
        )
        .unwrap();
        let mut table = RateTable::from_frankfurter(&frankfurter).expect("frankfurter fixture");
        table.fetched_at = 1_700_000_000;
        table.merge_erapi(&erapi);
        CurrencyProvider::with_rates(table)
    }

    fn search(text: &str) -> Vec<ResultItem> {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse(text);
        let query = SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        };
        provider().query(&ctx, &query)
    }

    #[test]
    fn registry_covers_major_and_secondary_currencies() {
        assert!(CURRENCIES.len() >= 70);
        assert_eq!(parse_currency_word("USD").as_deref(), Some("USD"));
        assert_eq!(parse_currency_word("eur").as_deref(), Some("EUR"));
        assert_eq!(parse_currency_word("euros").as_deref(), Some("EUR"));
        assert_eq!(parse_currency_word("yen").as_deref(), Some("JPY"));
        assert_eq!(parse_currency_word("₪").as_deref(), Some("ILS"));
        assert_eq!(parse_currency_word("₩").as_deref(), Some("KRW"));
        assert_eq!(parse_currency_word("kronor").as_deref(), Some("SEK"));
        assert_eq!(parse_currency_word("lei").as_deref(), Some("RON"));
        assert_eq!(parse_currency_word("pounds").as_deref(), Some("GBP"));
        assert_eq!(parse_currency_word("notacurrency"), None);
    }

    #[test]
    fn parses_money_in_various_shapes() {
        let m = parse_money("100 USD").unwrap();
        assert_eq!((m.amount, m.code.as_str()), (100.0, "USD"));
        let m = parse_money("$100").unwrap();
        assert_eq!((m.amount, m.code.as_str()), (100.0, "USD"));
        let m = parse_money("€200").unwrap();
        assert_eq!((m.amount, m.code.as_str()), (200.0, "EUR"));
        let m = parse_money("100 yen").unwrap();
        assert_eq!((m.amount, m.code.as_str()), (100.0, "JPY"));
        let m = parse_money("300 krone").unwrap();
        assert_eq!(m.amount, 300.0);
        assert!(matches!(m.code.as_str(), "DKK" | "NOK" | "SEK"));
        assert!(parse_money("hello").is_none());
        assert!(parse_money("100").is_none());
    }

    #[test]
    fn fixed_rate_conversions() {
        let items = search("100 USD to EUR");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.title, "100 USD = 85.47 EUR");
        assert!(item.subtitle.is_none());
        assert_eq!(item.category, ResultCategory::CurrencyConversion);
        assert_eq!(item.metadata.get("from").map(String::as_str), Some("USD"));
        assert_eq!(item.metadata.get("to").map(String::as_str), Some("EUR"));
        assert_eq!(
            item.metadata.get("rateDate").map(String::as_str),
            Some("2026-12-22")
        );
        assert_eq!(
            item.metadata.get("source").map(String::as_str),
            Some("ECB reference rates via frankfurter.app + open.er-api.com")
        );

        let items = search("€200 in USD");
        assert_eq!(items[0].title, "200 EUR = 234.00 USD");

        let items = search("$100 in EUR");
        assert_eq!(items[0].title, "100 USD = 85.47 EUR");

        let items = search("100 yen in dollars");
        assert_eq!(items[0].title, "100 JPY = 0.69 USD");

        let items = search("300 krone in euros");
        assert!(items[0].title.contains(" = "));
        assert!(items[0].title.ends_with(" EUR") || items[0].title.ends_with(" USD"));

        let items = search("100 GBP to JPY");
        assert_eq!(items[0].title, "100 GBP = 20,000 JPY");
    }

    #[test]
    fn cross_rates_and_merged_secondary_source() {
        let items = search("100 ILS to EUR");
        assert_eq!(items.len(), 1);
        // 1 USD = 0.85 EUR from er-api; ILS per USD 3.6 → ILS per EUR = 3.6 * 1.17 (USD per EUR from ECB)? No:
        // merge uses USD per EUR from ECB (1.17), so ILS per EUR = 3.6 * 1.17 = 4.212.
        assert_eq!(items[0].title, "100 ILS = 23.74 EUR");
        assert_eq!(
            items[0].metadata.get("source").map(String::as_str),
            Some("open.er-api.com")
        );
        let items = search("100 USD to ILS");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "100 USD = 360.00 ILS");
    }

    #[test]
    fn conversion_is_single_line_equation() {
        let items = search("5 USD to ILS");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.title, "5 USD = 18.00 ILS");
        assert!(item.subtitle.is_none());
        assert_eq!(item.actions.len(), 2);
        assert_eq!(item.actions[0].title, "Copy Result");
        match &item.actions[0].kind {
            ActionKind::CopyText { text } => assert_eq!(text, "18 ILS"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(item.actions[1].title, "Copy Exchange Rate");
        match &item.actions[1].kind {
            ActionKind::CopyText { text } => {
                assert_eq!(text, "1 USD = 3.6 ILS · open.er-api.com, 2026-12-22");
            }
            other => panic!("unexpected {other:?}"),
        }
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "5 USD to ILS");
                assert_eq!(result, "5 USD = 18.00 ILS");
                assert!(!result.contains('\n'));
            }
            other => panic!("unexpected preview {other:?}"),
        }
    }

    #[test]
    fn missing_rates_fall_through_and_items_have_actions() {
        assert!(search("100 USD to XYZ").is_empty());
        assert!(search("100 USD").is_empty());
        assert!(search("hello world").is_empty());
        assert!(search("100 USD to EUR").len() == 1);
        let offline = CurrencyProvider::with_rates(RateTable::default());
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse("100 USD to EUR");
        let query = SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        };
        assert!(offline.query(&ctx, &query).is_empty());

        let items = search("100 USD to EUR");
        let item = &items[0];
        assert_eq!(item.actions.len(), 2);
        assert_eq!(item.actions[0].title, "Copy Result");
        assert!(item.subtitle.is_none());
        assert!(matches!(item.preview, PreviewData::Calculation { .. }));
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "100 USD to EUR");
                assert_eq!(result, "100 USD = 85.47 EUR");
                assert!(!result.contains('\n'));
            }
            other => panic!("unexpected preview {other:?}"),
        }
        assert_eq!(
            item.metadata.get("rate").map(String::as_str),
            Some("0.854701")
        );
        assert_eq!(
            item.metadata.get("inverseRate").map(String::as_str),
            Some("1.17")
        );
        assert_eq!(
            item.metadata.get("updated").map(String::as_str),
            Some("2026-12-22")
        );
    }

    #[test]
    fn erapi_only_builds_eur_table() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"result":"success","base_code":"USD","time_last_update_unix":1766361600,"rates":{"USD":1.0,"EUR":0.5,"ILS":2.0}}"#,
        )
        .unwrap();
        let table = RateTable::from_erapi(&value).expect("table");
        assert!((table.units_per_eur("USD").unwrap() - 2.0).abs() < 1e-9);
        assert!((table.units_per_eur("ILS").unwrap() - 4.0).abs() < 1e-9);
        assert!((table.cross_rate("ILS", "USD").unwrap() - 0.5).abs() < 1e-9);
        assert!((table.cross_rate("USD", "ILS").unwrap() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn cache_roundtrip_serializes() {
        let table = RateTable::from_frankfurter(
            &serde_json::from_str::<serde_json::Value>(
                r#"{"base":"EUR","date":"2026-12-22","rates":{"USD":1.17}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let json = serde_json::to_string(&table).unwrap();
        let parsed: RateTable = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.date, "2026-12-22");
        assert_eq!(parsed.units_per_eur("USD"), Some(1.17));
    }
}
