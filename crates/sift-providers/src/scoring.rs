//! Name / alias / keyword match scoring shared by providers.
//!
//! Quality values are in `0.0..=1.0`:
//! exact 1.0, prefix 0.90, word-boundary prefix 0.80, substring 0.66, all tokens 0.60,
//! initials 0.55, fuzzy subsequence 0.25..=0.55. Providers scale this by their base score.

use crate::util::normalize;

fn is_word_boundary(hay: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = hay[idx - 1];
    let cur = hay[idx];
    !prev.is_alphanumeric() || (prev.is_lowercase() && cur.is_uppercase())
}

/// Match quality of `query` against a single `candidate` string (0.0 when no match).
pub fn name_match_score(query: &str, candidate: &str, fuzzy: bool) -> f32 {
    let q = normalize(query);
    let c = normalize(candidate);
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }
    if c == q {
        return 1.0;
    }
    if c.starts_with(&q) {
        return 0.90;
    }
    // Word-boundary prefix on the original casing.
    let hay: Vec<char> = candidate.chars().collect();
    let lower_hay = candidate.to_lowercase();
    if let Some(pos) = lower_hay.find(&q) {
        let char_pos = lower_hay[..pos].chars().count();
        if is_word_boundary(&hay, char_pos) {
            return 0.80;
        }
    }
    if c.contains(&q) {
        return 0.66;
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    if tokens.len() > 1 && tokens.iter().all(|t| c.contains(t)) {
        return 0.60;
    }
    // Query words appearing in order ("vs code" → "Visual Studio Code").
    if tokens.len() > 1 {
        let mut rest = c.as_str();
        let mut ordered = true;
        for token in &tokens {
            if let Some(pos) = rest.find(token) {
                rest = &rest[pos + token.len()..];
            } else {
                ordered = false;
                break;
            }
        }
        if ordered {
            return 0.57;
        }
    }
    // Initials ("vsc" → "Visual Studio Code").
    if tokens.len() == 1 && q.chars().count() >= 2 {
        let initials: String = candidate
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .filter_map(|w| w.chars().next())
            .collect::<String>()
            .to_lowercase();
        if !initials.is_empty() && initials.starts_with(&q) {
            return 0.55;
        }
    }
    if fuzzy {
        if let Some(score) = fuzzy_subsequence_score(&q, &c) {
            return score;
        }
    }
    0.0
}

/// Best quality across the primary title and any aliases.
pub fn best_name_score(query: &str, title: &str, aliases: &[&str], fuzzy: bool) -> f32 {
    let mut best = name_match_score(query, title, fuzzy);
    for alias in aliases {
        if alias.trim().is_empty() {
            continue;
        }
        let score = name_match_score(query, alias, fuzzy);
        let adjusted = if score >= 1.0 { 0.97 } else { score };
        if adjusted > best {
            best = adjusted;
        }
    }
    best
}

/// Match quality against a keyword list (exact keyword 0.92, prefix 0.82, contains 0.68,
/// token match 0.62).
pub fn keyword_match_score(query: &str, keywords: &[&str], fuzzy: bool) -> f32 {
    let q = normalize(query);
    if q.is_empty() {
        return 0.0;
    }
    let compact = |value: &str| -> String {
        value
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let compact_q = compact(&q);
    let mut best = 0.0f32;
    for keyword in keywords {
        let k = normalize(keyword);
        if k.is_empty() {
            continue;
        }
        let score = if k == q {
            0.92
        } else if !compact_q.is_empty() && compact(&k) == compact_q {
            0.90
        } else if k.starts_with(&q) {
            0.82
        } else if k.split_whitespace().any(|w| w == q) {
            0.86
        } else if k.contains(&q) {
            0.68
        } else if q.split_whitespace().any(|w| k == w) {
            0.74
        } else {
            0.0
        };
        if score > best {
            best = score;
        }
    }
    if best == 0.0 && fuzzy {
        for keyword in keywords {
            if let Some(score) = fuzzy_subsequence_score(&q, &normalize(keyword)) {
                if score > best {
                    best = score.min(0.5);
                }
            }
        }
    }
    best
}

/// Subsequence ("typed with gaps") fuzzy match, biased toward compact matches.
pub fn fuzzy_subsequence_score(query: &str, haystack: &str) -> Option<f32> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.len() < 2 || q.len() > haystack.chars().count() {
        return None;
    }
    let h: Vec<char> = haystack.chars().collect();
    let mut qi = 0usize;
    let mut first = 0usize;
    let mut last = 0usize;
    let mut last_pos: Option<usize> = None;
    let mut gaps = 0usize;
    for (i, ch) in h.iter().enumerate() {
        if qi < q.len() && *ch == q[qi] {
            if qi == 0 {
                first = i;
            }
            if let Some(prev) = last_pos {
                if i != prev + 1 {
                    gaps += 1;
                }
            }
            last_pos = Some(i);
            last = i;
            qi += 1;
            if qi == q.len() {
                break;
            }
        }
    }
    if qi < q.len() {
        return None;
    }
    let span = (last - first + 1) as f32;
    let compactness = q.len() as f32 / span;
    let score = 0.36 + 0.12 * compactness - 0.02 * gaps as f32;
    Some(score.clamp(0.22, 0.54))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_qualities() {
        assert_eq!(name_match_score("Settings", "Settings", true), 1.0);
        assert!(
            name_match_score("set", "Settings", true) > name_match_score("ting", "Settings", true)
        );
        assert!(name_match_score("ting", "Settings", true) > 0.0);
        assert!(name_match_score("xyz", "Settings", true) == 0.0);
    }

    #[test]
    fn word_boundary_and_initials() {
        let s = name_match_score("code", "Visual Studio Code", true);
        assert!((s - 0.80).abs() < 1e-6, "word boundary prefix: {s}");
        let initials = name_match_score("vsc", "Visual Studio Code", true);
        assert!(initials >= 0.5, "initials: {initials}");
        let tokens = name_match_score("studio code", "Visual Studio Code", true);
        assert!(tokens >= 0.6, "tokens: {tokens}");
    }

    #[test]
    fn fuzzy_tolerates_typos_and_aliases_match() {
        let typo = name_match_score("setings", "Settings", true);
        assert!(typo > 0.25 && typo < 0.6, "typo score {typo}");
        assert_eq!(name_match_score("setings", "Settings", false), 0.0);
        let alias = best_name_score("visual studio code", "Code", &["Visual Studio Code"], true);
        assert!(alias > 0.9, "alias exact: {alias}");
        let alias_prefix = best_name_score("visual studio", "Code", &["Visual Studio Code"], true);
        assert!(alias_prefix > 0.8, "alias prefix: {alias_prefix}");
    }

    #[test]
    fn keyword_matching() {
        assert!(keyword_match_score("night light", &["night light", "night shift"], true) > 0.9);
        assert!(keyword_match_score("wifi", &["wi-fi", "wireless"], false) > 0.0);
        assert_eq!(keyword_match_score("zzz", &["display"], false), 0.0);
    }
}
