//! Deterministic ranking for filesystem/content results (parity F-RES-01/02/08, F-FILE-02).
//!
//! Weights live in one table so golden tests can assert ordering constraints. Scores are clamped
//! to `[0, 1]`; ties break deterministically in the searcher (modified time desc, name asc, id).

use crate::text::{bounded_damerau_levenshtein, fold, fuzzy_threshold, text_contains};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchClass {
    None,
    Fuzzy,
    Substring,
    PrefixToken,
    PrefixTitle,
    ExactToken,
    ExactTitle,
}

impl MatchClass {
    /// Base relevance in `[0, 1]`; exact > token exact > title prefix > token prefix >
    /// word-boundary substring > substring > fuzzy (F-FILE-02 ordering).
    pub fn score(self) -> f32 {
        match self {
            MatchClass::None => 0.0,
            MatchClass::Fuzzy => 0.45,
            MatchClass::Substring => 0.62,
            MatchClass::PrefixToken => 0.80,
            MatchClass::PrefixTitle => 0.86,
            MatchClass::ExactToken => 0.92,
            MatchClass::ExactTitle => 1.0,
        }
    }

    pub fn is_strong(self) -> bool {
        matches!(
            self,
            MatchClass::ExactTitle | MatchClass::ExactToken | MatchClass::PrefixTitle
        )
    }
}

/// Content-only match base (below a filename match of the same query).
pub const CONTENT_MATCH_BASE: f32 = 0.50;
/// Base relevance for filter-only queries (`kind:pdf`, `tag:work`) where recency/usage decide.
pub const FILTER_ONLY_BASE: f32 = 0.55;

pub const W_MATCH: f32 = 0.72;
pub const W_KIND: f32 = 0.06;
pub const W_RECENCY: f32 = 0.10;
pub const W_USAGE: f32 = 0.10;
pub const W_CONTENT_BONUS: f32 = 0.02;

/// Top Hit eligibility threshold applied by the engine after merging providers.
pub const TOP_HIT_MIN_SCORE: f32 = 0.56;

pub fn kind_weight(kind: &str) -> f32 {
    match kind {
        "pdf" | "document" | "presentation" | "spreadsheet" => 0.85,
        "text" | "code" | "email" | "event" | "contact" => 0.75,
        "folder" => 0.65,
        "image" | "movie" | "music" => 0.60,
        "application" => 0.80,
        _ => 0.50,
    }
}

/// Exponential recency falloff (30-day half-life); unknown/future timestamps score 0.5/0.4.
pub fn recency_score(modified_ms: Option<i64>, now_ms: i64) -> f32 {
    let Some(modified) = modified_ms else {
        return 0.3;
    };
    let age_days = ((now_ms - modified).max(0) as f64) / 86_400_000.0;
    (0.5f64.powf(age_days / 30.0)) as f32
}

/// Frecency boost from the usage table, applying an extra 14-day decay since last use.
pub fn usage_score(decayed_score: f64, last_used_ms: Option<i64>, now_ms: i64) -> f32 {
    if decayed_score <= 0.0 {
        return 0.0;
    }
    let extra_decay = match last_used_ms {
        Some(last) if now_ms > last => {
            let days = (now_ms - last) as f64 / 86_400_000.0;
            0.5f64.powf(days / 14.0)
        }
        _ => 1.0,
    };
    let effective = decayed_score * extra_decay;
    (1.0 - (-effective / 2.0).exp()) as f32
}

/// Combine match/kind/recency/usage into the final deterministic score.
pub fn combine_score(
    match_base: f32,
    kind: &str,
    modified_ms: Option<i64>,
    usage_decayed: f64,
    usage_last_ms: Option<i64>,
    content_bonus: bool,
    now_ms: i64,
) -> f32 {
    let score = match_base * W_MATCH
        + kind_weight(kind) * W_KIND
        + recency_score(modified_ms, now_ms) * W_RECENCY
        + usage_score(usage_decayed, usage_last_ms, now_ms) * W_USAGE
        + if content_bonus { W_CONTENT_BONUS } else { 0.0 };
    score.clamp(0.0, 1.0)
}

/// Filename match classification for one folded query term.
///
/// `tokens` are folded filename tokens (CamelCase/separator split, CJK expanded).
#[allow(clippy::too_many_arguments)]
pub fn classify_name_match(
    term_folded: &str,
    name_folded: &str,
    stem_folded: &str,
    tokens: &[String],
    prefix_enabled: bool,
    substring_enabled: bool,
    fuzzy_enabled: bool,
) -> MatchClass {
    if term_folded.is_empty() {
        return MatchClass::None;
    }
    if term_folded.contains('*') {
        return if text_contains(name_folded, term_folded) || tokens.iter().any(|t| text_contains(t, term_folded))
        {
            MatchClass::Substring
        } else {
            MatchClass::None
        };
    }
    if name_folded == term_folded || stem_folded == term_folded {
        return MatchClass::ExactTitle;
    }
    if !term_folded.contains(' ') && tokens.iter().any(|t| t == term_folded) {
        return MatchClass::ExactToken;
    }
    if prefix_enabled && (name_folded.starts_with(term_folded) || stem_folded.starts_with(term_folded)) {
        return MatchClass::PrefixTitle;
    }
    if prefix_enabled && !term_folded.contains(' ') && tokens.iter().any(|t| t.starts_with(term_folded)) {
        return MatchClass::PrefixToken;
    }
    if substring_enabled
        && (name_folded.contains(term_folded)
            || (!term_folded.contains(' ') && tokens.iter().any(|t| t.contains(term_folded))))
    {
        return MatchClass::Substring;
    }
    // Terms containing punctuation ("report.pdf") tokenize into multiple query words; match
    // them against the token list so forgiving filename search still accepts them.
    let query_tokens: Vec<String> = term_folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    if query_tokens.len() > 1 {
        let mut all_exact = true;
        let mut all_matched = true;
        for qt in &query_tokens {
            if tokens.iter().any(|t| t == qt) {
                continue;
            }
            all_exact = false;
            if (prefix_enabled || substring_enabled) && tokens.iter().any(|t| t.starts_with(qt)) {
                continue;
            }
            if substring_enabled && tokens.iter().any(|t| t.contains(qt)) {
                continue;
            }
            all_matched = false;
            break;
        }
        if all_matched {
            return if all_exact {
                MatchClass::ExactToken
            } else if prefix_enabled {
                MatchClass::PrefixToken
            } else {
                MatchClass::Substring
            };
        }
    }
    if fuzzy_enabled && !term_folded.contains(' ') {
        let threshold = fuzzy_threshold(term_folded);
        if threshold > 0
            && tokens
                .iter()
                .any(|t| bounded_damerau_levenshtein(term_folded, t, threshold).is_some())
        {
            return MatchClass::Fuzzy;
        }
    }
    MatchClass::None
}

/// Strip the final extension from a folded filename (`report.pdf` -> `report`).
pub fn stem_folded(name: &str) -> String {
    let folded = fold(name);
    match folded.rsplit_once('.') {
        Some((stem, _ext)) if !stem.is_empty() => stem.to_string(),
        _ => folded,
    }
}

/// Build a short content snippet around the first occurrence of any positive term. Matching is
/// folded (case/diacritic-insensitive) and mapped back to original character boundaries.
pub fn make_snippet(text: &str, terms: &[String], max_chars: usize) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let mut folded = String::with_capacity(text.len());
    let mut map: Vec<(usize, usize)> = Vec::new();
    for (orig_idx, ch) in text.char_indices() {
        let f = fold(&ch.to_string());
        map.push((folded.len(), orig_idx));
        folded.push_str(&f);
    }
    let mut best: Option<(usize, usize)> = None;
    for term in terms {
        if term.is_empty() || term.contains('*') {
            continue;
        }
        let needle = fold(term);
        if needle.is_empty() {
            continue;
        }
        let Some(idx) = folded.find(&needle) else {
            continue;
        };
        let orig_start = map
            .iter()
            .rev()
            .find(|(f_start, _)| *f_start <= idx)
            .map(|(_, orig)| *orig)
            .unwrap_or(0);
        let mut orig_end = map
            .iter()
            .rev()
            .find(|(f_start, _)| *f_start < idx + needle.len())
            .map(|(_, orig)| *orig)
            .unwrap_or(text.len());
        if let Some(ch) = text[orig_start..].chars().next() {
            orig_end = orig_end.max(orig_start + ch.len_utf8());
        }
        orig_end = orig_end.min(text.len());
        if best.is_none_or(|(s, _)| orig_start < s) {
            best = Some((orig_start, orig_end));
        }
    }
    let (start_byte, end_byte) = best?;
    let chars: Vec<char> = text.chars().collect();
    let start_char = text[..start_byte].chars().count();
    let end_char = text[..end_byte].chars().count();
    let context = (max_chars / 2).max(16);
    let slice_start = start_char.saturating_sub(context);
    let slice_end = (end_char + context).min(chars.len());
    let mut snippet = String::new();
    if slice_start > 0 {
        snippet.push('…');
    }
    let slice: String = chars[slice_start..slice_end].iter().collect();
    let collapsed = slice.split_whitespace().collect::<Vec<_>>().join(" ");
    snippet.push_str(&collapsed);
    if slice_end < chars.len() {
        snippet.push('…');
    }
    Some(snippet)
}

/// Format a byte size for subtitles (e.g. `1.2 MB`).
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::filename_tokens;

    #[test]
    fn match_classes_rank_exact_over_prefix_over_substring_over_fuzzy() {
        let tokens = filename_tokens("QuarterlyReport.pdf");
        let name = "quarterlyreport.pdf";
        let stem = "quarterlyreport";
        assert_eq!(
            classify_name_match("quarterlyreport.pdf", name, stem, &tokens, true, true, true),
            MatchClass::ExactTitle
        );
        assert_eq!(
            classify_name_match("quarterlyreport", name, stem, &tokens, true, true, true),
            MatchClass::ExactTitle
        );
        assert_eq!(
            classify_name_match("quarter", name, stem, &tokens, true, true, true),
            MatchClass::PrefixTitle
        );
        assert_eq!(
            classify_name_match("report", name, stem, &tokens, true, true, true),
            MatchClass::ExactToken
        );
        assert_eq!(
            classify_name_match("repo", name, stem, &tokens, true, true, true),
            MatchClass::PrefixToken
        );
        assert_eq!(
            classify_name_match("port", name, stem, &tokens, true, true, true),
            MatchClass::Substring
        );
        assert_eq!(
            classify_name_match("quartrly", name, stem, &tokens, true, true, true),
            MatchClass::Fuzzy
        );
        assert_eq!(
            classify_name_match("zzz", name, stem, &tokens, true, true, true),
            MatchClass::None
        );
        assert!(MatchClass::ExactTitle.score() > MatchClass::PrefixTitle.score());
        assert!(MatchClass::PrefixTitle.score() > MatchClass::PrefixToken.score());
        assert!(MatchClass::PrefixToken.score() > MatchClass::Substring.score());
        assert!(MatchClass::Substring.score() > MatchClass::Fuzzy.score());
    }

    #[test]
    fn disabled_matching_flags_drop_that_class() {
        let tokens = filename_tokens("QuarterlyReport.pdf");
        assert_eq!(
            classify_name_match("repo", "quarterlyreport.pdf", "quarterlyreport", &tokens, false, true, true),
            MatchClass::Substring
        );
        assert_eq!(
            classify_name_match("quartrly", "quarterlyreport.pdf", "quarterlyreport", &tokens, false, false, false),
            MatchClass::None
        );
    }

    #[test]
    fn wildcard_matching_is_substring_class() {
        let tokens = filename_tokens("invoice-2026.pdf");
        let class = classify_name_match("inv*2026", "invoice-2026.pdf", "invoice-2026", &tokens, true, true, true);
        assert_eq!(class, MatchClass::Substring);
    }

    #[test]
    fn recency_and_usage_boost_scores() {
        let now = 1_000 * 86_400_000i64;
        let recent = recency_score(Some(now - 86_400_000), now);
        let old = recency_score(Some(now - 365 * 86_400_000), now);
        assert!(recent > old);
        assert!((recency_score(Some(now), now) - 1.0).abs() < 1e-6);

        let hot = usage_score(2.0, Some(now), now);
        let cold = usage_score(0.05, Some(now), now);
        assert!(hot > cold);
        assert_eq!(usage_score(0.0, None, now), 0.0);

        let exact_with_boost = combine_score(
            MatchClass::ExactTitle.score(),
            "pdf",
            Some(now),
            2.0,
            Some(now),
            false,
            now,
        );
        let fuzzy_old = combine_score(MatchClass::Fuzzy.score(), "other", Some(now - 1000 * 86_400_000), 0.0, None, false, now);
        assert!(exact_with_boost > fuzzy_old);
        assert!(exact_with_boost <= 1.0);
    }

    #[test]
    fn snippet_contains_match_and_ellipses() {
        let text = "The quarterly report covers revenue and budget for the year. ".repeat(5);
        let snippet = make_snippet(&text, &["budget".into()], 80).unwrap();
        assert!(snippet.to_lowercase().contains("budget"));
        assert!(snippet.starts_with('…') || snippet.contains("quarterly"));
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_size(150 * 1024 * 1024), "150 MB");
    }
}
