//! Small shared helpers: payload encoding, URL/HTML utilities, number formatting and cache files.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::Serialize;

pub const B64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// URL-safe base64 without padding (used to embed payloads in result/action ids).
pub fn b64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    let mut chunk = input.chunks_exact(3);
    for bytes in &mut chunk {
        let n = ((bytes[0] as u32) << 16) | ((bytes[1] as u32) << 8) | bytes[2] as u32;
        out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(B64_ALPHABET[((n >> 6) & 63) as usize] as char);
        out.push(B64_ALPHABET[(n & 63) as usize] as char);
    }
    let rem = chunk.remainder();
    match rem.len() {
        1 => {
            let n = (rem[0] as u32) << 16;
            out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
        }
        2 => {
            let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(B64_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(B64_ALPHABET[((n >> 12) & 63) as usize] as char);
            out.push(B64_ALPHABET[((n >> 6) & 63) as usize] as char);
        }
        _ => {}
    }
    out
}

pub fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut i = 0;
    while i < bytes.len() {
        let mut vals = [0u8; 4];
        let take = (bytes.len() - i).min(4);
        for (slot, idx) in vals.iter_mut().zip(0..4) {
            *slot = if idx < take {
                let b = bytes[i + idx];
                match b {
                    b'A'..=b'Z' => b - b'A',
                    b'a'..=b'z' => b - b'a' + 26,
                    b'0'..=b'9' => b - b'0' + 52,
                    b'-' | b'+' => 62,
                    b'_' | b'/' => 63,
                    b'=' => 0,
                    _ => return None,
                }
            } else {
                0
            };
        }
        let n = ((vals[0] as u32) << 18)
            | ((vals[1] as u32) << 12)
            | ((vals[2] as u32) << 6)
            | (vals[3] as u32);
        out.push(((n >> 16) & 0xff) as u8);
        if take >= 3 {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if take >= 4 {
            out.push((n & 0xff) as u8);
        }
        i += take;
    }
    Some(out)
}

pub fn encode_payload(text: &str) -> String {
    b64_encode(text.as_bytes())
}

pub fn decode_payload(encoded: &str) -> Option<String> {
    String::from_utf8(b64_decode(encoded)?).ok()
}

/// Percent-encode a query string (spaces become `+`).
pub fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Percent-encode a URL path segment / Wikipedia title (spaces become `%20`).
pub fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Decode the handful of HTML entities that show up in search/Wikipedia snippets.
pub fn html_decode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch != '&' {
            out.push(ch);
            continue;
        }
        let rest = &input[idx + 1..];
        let Some(semi) = rest.find(';') else {
            out.push(ch);
            continue;
        };
        if semi > 10 {
            out.push(ch);
            continue;
        }
        let entity = &rest[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(decoded) = decoded {
            out.push(decoded);
            // Skip the entity we just consumed.
            for _ in 0..=semi {
                chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Lowercase, trim and collapse whitespace.
pub fn normalize(input: &str) -> String {
    input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Edit distance capped at `max` (returns `max + 1` once exceeded).
pub fn levenshtein_bounded(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > max {
            return max + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Format a float to `sig` significant digits, trimming trailing zeros and never using `-0`.
pub fn format_sig(value: f64, sig: usize) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".into()
        } else {
            "Infinity".into()
        };
    }
    if value == 0.0 {
        return "0".into();
    }
    let sig = sig.max(1);
    let abs = value.abs();
    let exp = abs.log10().floor() as i32;
    let sci_low = -(sig as i32 / 2 + 3);
    if exp >= sig as i32 || exp <= sci_low {
        let raw = format!("{:.*e}", sig - 1, value);
        return normalize_scientific(&raw);
    }
    let decimals = (sig as i32 - 1 - exp).max(0) as usize;
    let mut s = format!("{:.*}", decimals, value);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

fn normalize_scientific(raw: &str) -> String {
    let Some((mantissa, exponent)) = raw.split_once('e') else {
        return raw.to_string();
    };
    let mut m = mantissa.to_string();
    if m.contains('.') {
        while m.ends_with('0') {
            m.pop();
        }
        if m.ends_with('.') {
            m.pop();
        }
    }
    let exp: i32 = exponent.parse().unwrap_or(0);
    format!("{m}e{exp}")
}

/// Default display precision used across providers (12 significant digits, trailing zeros trimmed).
pub fn format_number(value: f64) -> String {
    format_sig(value, 12)
}

/// Parse a numeric token, accepting thousands separators (`1,000`, `1,234.5`) and decimal commas
/// (`1,5` when the comma is not a thousands group).
pub fn parse_number(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    let cleaned = cleaned.replace('−', "-").replace('–', "-");
    let mut out = String::with_capacity(cleaned.len());
    let chars: Vec<char> = cleaned.chars().collect();
    let mut i = 0;
    let mut seen_dot = false;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '0'..='9' => out.push(c),
            '-' | '+' if out.is_empty() => out.push(c),
            '.' if !seen_dot => {
                seen_dot = true;
                out.push('.');
            }
            ',' => {
                let digits_after = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let next_is_digit = chars.get(i + 1).is_some_and(|c| c.is_ascii_digit());
                if !next_is_digit {
                    return None;
                }
                if seen_dot {
                    // Comma after decimal point: ignore as grouping.
                } else if digits_after == 3
                    && (i == 0
                        || chars
                            .get(i.wrapping_sub(1))
                            .is_some_and(|c| c.is_ascii_digit()))
                {
                    // Thousands group.
                } else if digits_after != 3 {
                    seen_dot = true;
                    out.push('.');
                } else if chars[i + 1..].iter().skip(3).any(|c| c.is_ascii_digit()) {
                    // e.g. `1,2345` is not a thousands group.
                    seen_dot = true;
                    out.push('.');
                }
                // else: thousands group, skip comma
            }
            'e' | 'E' => {
                let rest: String = chars[i..].iter().collect();
                if rest[1..].starts_with(['+', '-']) {
                    if rest[2..].chars().all(|c| c.is_ascii_digit()) && !rest[2..].is_empty() {
                        out.push_str(&rest);
                        break;
                    }
                } else if rest[1..].chars().all(|c| c.is_ascii_digit()) && !rest[1..].is_empty() {
                    out.push_str(&rest);
                    break;
                }
                return None;
            }
            _ => return None,
        }
        i += 1;
    }
    if out.is_empty() || out == "-" || out == "+" || out == "." || out == "-." {
        return None;
    }
    out.parse::<f64>().ok().filter(|v| v.is_finite())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn data_dir() -> PathBuf {
    sift_core::paths::data_dir()
}

pub fn cache_dir(sub: &str) -> PathBuf {
    data_dir().join("cache").join(sub)
}

/// True when the user (or a test) asked for fully local operation via `SIFT_OFFLINE=1` (the
/// pre-rename variable name is also accepted).
pub fn offline_enabled() -> bool {
    sift_core::env::var("OFFLINE")
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// Region subtag of the current UI locale (e.g. `US`, `IL`), best effort.
pub fn locale_region() -> String {
    let locale = std::env::var("LC_ALL")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("LANG").ok().filter(|v| !v.is_empty()))
        .or_else(platform_locale)
        .unwrap_or_else(|| "en-US".into());
    let cleaned = locale
        .split('.')
        .next()
        .unwrap_or(&locale)
        .replace('_', "-");
    cleaned
        .rsplit('-')
        .next()
        .map(|r| r.to_ascii_uppercase())
        .filter(|r| r.len() == 2)
        .unwrap_or_else(|| "US".into())
}

fn platform_locale() -> Option<String> {
    #[cfg(windows)]
    {
        sift_platform::system::system_locale()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn read_json_file<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn write_json_file<T: Serialize>(path: &Path, value: &T) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let Ok(json) = serde_json::to_string(value) else {
        return false;
    };
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if fs::write(&tmp, json).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Extract the first JSON string from an array shape like `["query", ["s1", "s2"]]`.
pub fn json_string_array(value: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = value.as_array() {
        for item in arr {
            if let Some(s) = item.as_str() {
                out.push(s.to_string());
            } else if let Some(obj) = item.as_object() {
                for key in ["phrase", "query", "suggestion", "text"] {
                    if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
                        out.push(s.to_string());
                        break;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrips() {
        for sample in [
            "",
            "a",
            "ab",
            "abc",
            "hello world",
            "ms-settings:display",
            "日本語",
        ] {
            let encoded = encode_payload(sample);
            assert!(!encoded.contains('='));
            assert_eq!(decode_payload(&encoded).as_deref(), Some(sample));
        }
        assert!(b64_decode("!!!").is_none());
    }

    #[test]
    fn url_encoding_matches_query_rules() {
        assert_eq!(url_encode_query("weather tel aviv"), "weather+tel+aviv");
        assert_eq!(url_encode_query("a&b=c"), "a%26b%3Dc");
        assert_eq!(url_encode_component("C++ & Rust"), "C%2B%2B%20%26%20Rust");
    }

    #[test]
    fn html_entities_decode() {
        assert_eq!(
            html_decode("Tom &amp; Jerry &lt;3 &#39;x&#39; &#x41;"),
            "Tom & Jerry <3 'x' A"
        );
        assert_eq!(html_decode("a &unknown; b"), "a &unknown; b");
    }

    #[test]
    fn levenshtein_is_bounded() {
        assert_eq!(levenshtein_bounded("kitten", "sitting", 5), 3);
        assert_eq!(levenshtein_bounded("abc", "xyz", 2), 3);
        assert_eq!(levenshtein_bounded("define", "defin", 2), 1);
    }

    #[test]
    fn number_formatting_trims_and_rounds_to_12_sig_digits() {
        assert_eq!(format_number(956.0 * 23.94), "22886.64");
        assert_eq!(format_number(2020.0 / 15.0), "134.666666667");
        assert_eq!(format_number(144f64.sqrt()), "12");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(1e-12), "1e-12");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
    }

    #[test]
    fn number_parsing_handles_commas_and_exponents() {
        assert_eq!(parse_number("1,000"), Some(1000.0));
        assert_eq!(parse_number("1,000.5"), Some(1000.5));
        assert_eq!(parse_number("1,5"), Some(1.5));
        assert_eq!(parse_number("-3.5"), Some(-3.5));
        assert_eq!(parse_number("1.2e3"), Some(1200.0));
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number("1,23"), Some(1.23));
    }
}
