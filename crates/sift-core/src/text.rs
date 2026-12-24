//! Text normalization, tokenization and fuzzy matching helpers shared by the index, query
//! parser and ranker.
//!
//! Matching is case-insensitive and diacritic-insensitive: input is NFC-normalized, lowercased
//! and NFD-decomposed with combining marks dropped. `ß` folds to `ss`. CJK runs are emitted as
//! character bigrams/unigrams into FTS token streams so prefix/phrase queries work without a
//! language-specific segmenter.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Case-fold and strip diacritics. Also normalizes common typographic punctuation.
pub fn fold(input: &str) -> String {
    let mut lowered = String::with_capacity(input.len());
    for ch in input.nfc() {
        for lc in ch.to_lowercase() {
            lowered.push(lc);
        }
    }
    let mut out = String::with_capacity(lowered.len());
    for ch in lowered.nfd() {
        if is_combining_mark(ch) {
            continue;
        }
        match ch {
            'ß' => out.push_str("ss"),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201c}' | '\u{201d}' => out.push('"'),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            _ => out.push(ch),
        }
    }
    out
}

pub fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2EBEF
    )
}

fn flush_token(out: &mut Vec<String>, cur: &mut String) {
    if !cur.is_empty() {
        let token = std::mem::take(cur);
        out.push(token);
    }
}

/// Split an already folded string into alphanumeric word tokens. CJK runs are kept as one token
/// here; FTS token builders expand them into unigrams/bigrams.
pub fn word_tokens_folded(folded: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            cur.push(ch);
        } else {
            flush_token(&mut out, &mut cur);
        }
    }
    flush_token(&mut out, &mut cur);
    out
}

/// Expand a token containing CJK characters into the token itself, each character and each
/// character bigram (preserving order, deduplicated).
fn push_cjk_expansion(out: &mut Vec<String>, token: &str) {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 1 || !chars.iter().any(|c| is_cjk(*c)) {
        out.push(token.to_string());
        return;
    }
    out.push(token.to_string());
    for ch in &chars {
        if is_cjk(*ch) {
            out.push(ch.to_string());
        }
    }
    for pair in chars.windows(2) {
        if is_cjk(pair[0]) || is_cjk(pair[1]) {
            out.push(pair.iter().collect());
        }
    }
}

/// Tokens used to index a filename/title: separator splits + CamelCase/digit sub-tokens, folded,
/// with CJK expansion. Deduplicated in first-seen order.
pub fn filename_tokens(original: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |token: String| {
        if !token.is_empty() && !out.contains(&token) {
            out.push(token);
        }
    };

    let mut segment = String::new();
    let flush_segment = |segment: &mut String, push: &mut dyn FnMut(String)| {
        if segment.is_empty() {
            return;
        }
        let seg = std::mem::take(segment);
        let folded_seg = fold(&seg);
        let mut pieces = Vec::new();
        split_camel(&seg, &mut pieces);
        for piece in &pieces {
            let folded = fold(piece);
            let mut expanded = Vec::new();
            push_cjk_expansion(&mut expanded, &folded);
            for tok in expanded {
                push(tok);
            }
        }
        // Whole segment (e.g. "node_modules" style compound or digits) as one token too.
        let mut whole = Vec::new();
        push_cjk_expansion(&mut whole, &folded_seg);
        for tok in whole {
            push(tok);
        }
    };

    for ch in original.chars() {
        if ch.is_alphanumeric() {
            segment.push(ch);
        } else {
            flush_segment(&mut segment, &mut push);
        }
    }
    flush_segment(&mut segment, &mut push);
    out
}

/// Split a word into CamelCase and alpha/digit boundaries.
fn split_camel(word: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = word.chars().collect();
    if chars.is_empty() {
        return;
    }
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let cur = chars[i];
        let next = chars.get(i + 1).copied();
        let lower_to_upper = prev.is_lowercase() && cur.is_uppercase();
        let acronym_boundary = prev.is_uppercase()
            && cur.is_uppercase()
            && next.is_some_and(|n| n.is_lowercase());
        let digit_boundary =
            (prev.is_alphabetic() && cur.is_numeric()) || (prev.is_numeric() && cur.is_alphabetic());
        if lower_to_upper || acronym_boundary || digit_boundary {
            out.push(chars[start..i].iter().collect());
            start = i;
        }
    }
    out.push(chars[start..].iter().collect());
}

/// FTS document string for a filename/title: tokens plus CJK expansions, space separated.
pub fn fts_name_document(original: &str) -> String {
    filename_tokens(original).join(" ")
}

/// FTS document string for free text content: folded word tokens (CJK expanded), space joined.
/// Limits total bytes so huge files cannot blow up the FTS index.
pub fn fts_content_document(text: &str, max_bytes: usize) -> String {
    let folded = fold(text);
    let words = word_tokens_folded(&folded);
    let mut out = String::with_capacity(folded.len().min(max_bytes));
    let mut first = true;
    for word in words {
        let mut expanded = Vec::new();
        push_cjk_expansion(&mut expanded, &word);
        for tok in expanded {
            if out.len() + tok.len() + 1 > max_bytes {
                return out;
            }
            if !first {
                out.push(' ');
            }
            first = false;
            out.push_str(&tok);
        }
    }
    out
}

/// Tokens to feed an FTS5 MATCH expression for a query term/phrase (folded, split on
/// non-alphanumerics, CJK bigram expansion).
pub fn query_fts_tokens(term: &str) -> Vec<String> {
    let folded = fold(term);
    let words = word_tokens_folded(&folded);
    let mut out = Vec::new();
    for word in words {
        let chars: Vec<char> = word.chars().collect();
        let cjk_count = chars.iter().filter(|c| is_cjk(**c)).count();
        if cjk_count > 0 {
            if chars.len() == 1 {
                out.push(word);
            } else {
                // The index stores CJK bigrams; longer runs become AND-ed bigrams so order does
                // not have to match a single token.
                for pair in chars.windows(2) {
                    out.push(pair.iter().collect());
                }
            }
        } else {
            out.push(word);
        }
    }
    out
}

fn quote_fts(token: &str) -> String {
    format!("\"{}\"", token.replace('"', "\"\""))
}

/// Build an FTS5 MATCH expression requiring all `tokens` (AND). Optionally prefixes the last
/// token for search-as-you-type.
pub fn fts_match_all(tokens: &[String], prefix_last: bool) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        let quoted = quote_fts(token);
        if prefix_last && i + 1 == tokens.len() {
            parts.push(format!("{quoted}*"));
        } else {
            parts.push(quoted);
        }
    }
    Some(parts.join(" AND "))
}

/// Build an FTS5 phrase match for content (words in order).
pub fn fts_match_phrase(term: &str, prefix_last: bool) -> Option<String> {
    let tokens = query_fts_tokens(term);
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() == 1 {
        let quoted = quote_fts(&tokens[0]);
        return Some(if prefix_last {
            format!("{quoted}*")
        } else {
            quoted
        });
    }
    let body = tokens.join(" ");
    Some(format!("\"{}\"", body.replace('"', "\"\"")))
}

/// Build a trigram-substring MATCH expression (`"sub"`) for the `names_trgm` table.
pub fn trigram_substring_expr(sub: &str) -> Option<String> {
    let folded = fold(sub);
    let count = folded.chars().count();
    if count < 3 {
        return None;
    }
    Some(format!("\"{}\"", folded.replace('"', "\"\"")))
}

/// Trigram OR expression for fuzzy candidate retrieval: matches any row containing at least one
/// trigram of `term`.
pub fn trigram_or_expr(term: &str) -> Option<String> {
    let folded = fold(term);
    let chars: Vec<char> = folded.chars().collect();
    if chars.len() < 4 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for window in chars.windows(3) {
        let tri: String = window.iter().collect();
        let quoted = format!("\"{}\"", tri.replace('"', "\"\""));
        if !parts.contains(&quoted) {
            parts.push(quoted);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" OR "))
    }
}

/// Maximum tolerated typo distance per F-INP-02: 0 below 4 chars, 1 for 4-7, 2 for 8+.
pub fn fuzzy_threshold(term: &str) -> usize {
    let n = term.chars().count();
    if n >= 8 {
        2
    } else if n >= 4 {
        1
    } else {
        0
    }
}

/// Optimal string alignment / Damerau-Levenshtein distance bounded by `max`. Returns `None` when
/// the distance exceeds `max` or the length difference alone exceeds it.
pub fn bounded_damerau_levenshtein(a: &str, b: &str, max: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max {
        return None;
    }
    if n == 0 {
        return (m <= max).then_some(m);
    }
    if m == 0 {
        return (n <= max).then_some(n);
    }
    let mut prev2 = vec![0usize; m + 1];
    let mut prev = vec![0usize; m + 1];
    let mut cur = vec![0usize; m + 1];
    for (j, slot) in prev.iter_mut().enumerate() {
        *slot = j;
    }
    for i in 1..=n {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev2[j - 2] + 1);
            }
            cur[j] = val;
            row_min = row_min.min(val);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    let dist = prev[m];
    (dist <= max).then_some(dist)
}

/// True when `term` is a wildcard pattern containing `*` and `haystack` matches it.
/// Patterns without a leading `*` can start matching anywhere (like plain substring search);
/// patterns starting with `*` anchor the trailing literal to the end (e.g. `*.pdf`).
fn wildcard_match(term: &str, haystack: &str) -> bool {
    let parts: Vec<&str> = term.split('*').collect();
    if parts.len() == 1 {
        return haystack.contains(term);
    }
    let starts_wild = term.starts_with('*');
    let ends_wild = term.ends_with('*');
    let mut rest = haystack;
    let first = parts[0];
    if !first.is_empty() {
        match rest.find(first) {
            Some(idx) => rest = &rest[idx + first.len()..],
            None => return false,
        }
    }
    let last_index = parts.len() - 1;
    for part in &parts[1..last_index] {
        if part.is_empty() {
            continue;
        }
        match rest.find(part) {
            Some(idx) => rest = &rest[idx + part.len()..],
            None => return false,
        }
    }
    let last = parts[last_index];
    if last.is_empty() || ends_wild {
        return true;
    }
    if starts_wild {
        rest.ends_with(last)
    } else {
        rest.contains(last)
    }
}

/// Substring/prefix/wildcard match of a folded term against folded text.
pub fn text_contains(haystack_folded: &str, term_folded: &str) -> bool {
    if term_folded.is_empty() {
        return true;
    }
    if term_folded.contains('*') {
        wildcard_match(term_folded, haystack_folded)
    } else {
        haystack_folded.contains(term_folded)
    }
}

/// Fuzzy match of a term against filename tokens: true if any token is within the F-INP-02
/// edit-distance threshold.
pub fn fuzzy_matches_tokens(term_folded: &str, tokens: &[String]) -> bool {
    let threshold = fuzzy_threshold(term_folded);
    if threshold == 0 {
        return false;
    }
    tokens.iter().any(|token| {
        bounded_damerau_levenshtein(term_folded, token, threshold).is_some()
            || bounded_damerau_levenshtein(term_folded, &token.replace(' ', ""), threshold).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_lowercases_and_strips_diacritics() {
        assert_eq!(fold("Café"), "cafe");
        assert_eq!(fold("ÜBER"), "uber");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("Quarterly\u{2019}s Report"), "quarterly's report");
        assert_eq!(fold("Naïve"), "naive");
    }

    #[test]
    fn filename_tokens_split_separators_and_camel_case() {
        let tokens = filename_tokens("QuarterlyReport_2024-Final.pdf");
        assert!(tokens.contains(&"quarterly".to_string()));
        assert!(tokens.contains(&"report".to_string()));
        assert!(tokens.contains(&"2024".to_string()));
        assert!(tokens.contains(&"final".to_string()));
        // punctuation is a separator, not part of the token
        assert!(!tokens.iter().any(|t| t.contains('.')));
        let http = filename_tokens("HTTPServerConfig");
        assert!(http.contains(&"http".to_string()));
        assert!(http.contains(&"server".to_string()));
        assert!(http.contains(&"config".to_string()));
    }

    #[test]
    fn cjk_tokens_include_unigrams_and_bigrams() {
        let tokens = filename_tokens("中文测试.txt");
        assert!(tokens.contains(&"中文".to_string()));
        assert!(tokens.contains(&"文测".to_string()));
        assert!(tokens.contains(&"中".to_string()));
        let doc = fts_name_document("中文测试");
        assert!(doc.split_whitespace().any(|t| t == "中文"));
        let q = query_fts_tokens("中文测试");
        assert_eq!(q, vec!["中文", "文测", "测试"]);
    }

    #[test]
    fn fts_match_all_quotes_and_prefixes_last() {
        let tokens = vec!["quarter".to_string(), "report".to_string()];
        assert_eq!(
            fts_match_all(&tokens, true).unwrap(),
            "\"quarter\" AND \"report\"*"
        );
        assert_eq!(fts_match_all(&tokens, false).unwrap(), "\"quarter\" AND \"report\"");
        let with_quote = vec!["a\"b".to_string()];
        assert_eq!(fts_match_all(&with_quote, false).unwrap(), "\"a\"\"b\"");
    }

    #[test]
    fn trigram_expressions_need_three_chars() {
        assert!(trigram_substring_expr("ab").is_none());
        assert_eq!(trigram_substring_expr("Repo").unwrap(), "\"repo\"");
        assert_eq!(trigram_or_expr("abcd").unwrap(), "\"abc\" OR \"bcd\"");
    }

    #[test]
    fn damerau_levenshtein_handles_transposition_and_bounds() {
        assert_eq!(bounded_damerau_levenshtein("chorme", "chrome", 1), Some(1));
        assert_eq!(bounded_damerau_levenshtein("chrome", "chrome", 1), Some(0));
        assert_eq!(bounded_damerau_levenshtein("chrome", "chromium", 1), None);
        assert_eq!(bounded_damerau_levenshtein("report", "reprot", 1), Some(1));
        assert_eq!(bounded_damerau_levenshtein("abc", "xyz", 2), None);
    }

    #[test]
    fn fuzzy_thresholds_follow_parity_rules() {
        assert_eq!(fuzzy_threshold("abc"), 0);
        assert_eq!(fuzzy_threshold("abcd"), 1);
        assert_eq!(fuzzy_threshold("abcdefg"), 1);
        assert_eq!(fuzzy_threshold("abcdefgh"), 2);
    }

    #[test]
    fn wildcard_and_substring_match() {
        assert!(text_contains("invoice 2026", "invo"));
        assert!(text_contains("invoice 2026", "inv*2026"));
        assert!(!text_contains("invoice 2026", "inv*2025"));
        assert!(text_contains("report.pdf", "*.pdf"));
        assert!(text_contains("anything", ""));
    }

    #[test]
    fn fuzzy_matches_tokens_uses_threshold() {
        let tokens = filename_tokens("Chrome.exe");
        assert!(fuzzy_matches_tokens("chorme", &tokens));
        assert!(!fuzzy_matches_tokens("xyz", &tokens));
    }
}
