//! Dictionary & thesaurus provider: offline WordNet 3.1 mini pack (embedded, built by
//! `scripts/dict/build_dict.py`), optional local full WordNet / Wiktionary packs under
//! `%APPDATA%\Sift\dict\`, and an optional background online fallback
//! (`api.dictionaryapi.dev`, cached 7 days). Includes morphology ("running" → "run") and cheap
//! "Did you mean" edit-distance suggestions.

use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::net::HttpClient;
use crate::util::{
    encode_payload, levenshtein_bounded, now_unix, offline_enabled, read_json_file,
    url_encode_component, write_json_file,
};

pub const PROVIDER_ID: &str = "dictionary";

static EMBEDDED_PACK: &[u8] = include_bytes!("../data/dict/wn-mini.tsv.gz");

const ONLINE_TTL_SECS: u64 = 7 * 24 * 3600;
const MAX_ONLINE_CACHE: usize = 500;
const SOURCE_WORDNET: &str = "WordNet 3.1";
const SOURCE_WIKTIONARY: &str = "Wiktionary";
const SOURCE_ONLINE: &str = "Free Dictionary API";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartOfSpeech {
    Noun,
    Verb,
    Adjective,
    Adverb,
    Other,
}

impl PartOfSpeech {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "n" | "noun" => PartOfSpeech::Noun,
            "v" | "verb" => PartOfSpeech::Verb,
            "adj" | "a" | "s" | "adjective" => PartOfSpeech::Adjective,
            "adv" | "r" | "adverb" => PartOfSpeech::Adverb,
            _ => PartOfSpeech::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PartOfSpeech::Noun => "noun",
            PartOfSpeech::Verb => "verb",
            PartOfSpeech::Adjective => "adjective",
            PartOfSpeech::Adverb => "adverb",
            PartOfSpeech::Other => "other",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sense {
    pub pos: PartOfSpeech,
    pub definition: String,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub antonyms: Vec<String>,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub word: String,
    pub pronunciation: Option<String>,
    pub senses: Vec<Sense>,
    pub etymology: Option<String>,
}

/// Split a WordNet gloss `definition; "example"; "example"` into definition and examples.
pub fn split_gloss(gloss: &str) -> (String, Vec<String>) {
    let gloss = gloss.trim();
    if let Some(idx) = gloss.find("; \"") {
        let definition = gloss[..idx].trim().to_string();
        let mut examples = Vec::new();
        let mut rest = &gloss[idx + 2..];
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('"') else {
                break;
            };
            let example = after[..end].trim();
            if !example.is_empty() {
                examples.push(example.to_string());
            }
            rest = &after[end + 1..];
        }
        return (definition, examples);
    }
    if let Some(idx) = gloss.find('"') {
        let definition = gloss[..idx].trim().trim_end_matches(';').trim().to_string();
        let mut examples = Vec::new();
        let mut rest = &gloss[idx..];
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('"') else {
                break;
            };
            let example = after[..end].trim();
            if !example.is_empty() {
                examples.push(example.to_string());
            }
            rest = &after[end + 1..];
        }
        return (definition, examples);
    }
    (gloss.to_string(), Vec::new())
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Parse the compact WordNet TSV (`word\tpos\tgloss\tsynonyms\tantonyms`).
pub fn parse_wordnet_tsv(text: &str, into: &mut HashMap<String, Vec<Sense>>) {
    for line in text.lines() {
        let mut cols = line.splitn(5, '\t');
        let (Some(word), Some(pos), Some(gloss)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let synonyms = cols.next().map(split_list).unwrap_or_default();
        let antonyms = cols.next().map(split_list).unwrap_or_default();
        let word = word.trim().to_lowercase();
        if word.is_empty() {
            continue;
        }
        let (definition, examples) = split_gloss(gloss);
        if definition.is_empty() {
            continue;
        }
        into.entry(word).or_default().push(Sense {
            pos: PartOfSpeech::parse(pos),
            definition,
            examples,
            synonyms,
            antonyms,
            source: SOURCE_WORDNET.into(),
        });
    }
}

/// Parse optional `wiktionary-en.tsv` (`word\tpos\tipa\tdefinitions | …\texamples\tsynonyms`).
pub fn parse_wiktionary_tsv(
    text: &str,
    senses: &mut HashMap<String, Vec<Sense>>,
    pronunciations: &mut HashMap<String, String>,
    etymologies: &mut HashMap<String, String>,
) {
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        let word = cols[0].trim().to_lowercase();
        if word.is_empty() {
            continue;
        }
        let pos = PartOfSpeech::parse(cols[1]);
        let ipa = cols[2].trim();
        if !ipa.is_empty() {
            pronunciations.insert(word.clone(), ipa.to_string());
        }
        let definitions: Vec<&str> = cols[3]
            .split(" | ")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let examples: Vec<String> = cols
            .get(4)
            .map(|col| {
                col.split(" | ")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let synonyms = cols.get(5).map(|c| split_list(c)).unwrap_or_default();
        if let Some(etym) = cols.get(6).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            etymologies.insert(word.clone(), etym.to_string());
        }
        for definition in definitions {
            senses.entry(word.clone()).or_default().push(Sense {
                pos,
                definition: definition.to_string(),
                examples: examples.clone(),
                synonyms: synonyms.clone(),
                antonyms: Vec::new(),
                source: SOURCE_WIKTIONARY.into(),
            });
        }
    }
}

#[derive(Default)]
struct DictData {
    wn: HashMap<String, Vec<Sense>>,
    wiktionary: HashMap<String, Vec<Sense>>,
    pronunciations: HashMap<String, String>,
    etymologies: HashMap<String, String>,
}

fn decompress_gz(bytes: &[u8]) -> Option<String> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut text = String::new();
    decoder.read_to_string(&mut text).ok()?;
    Some(text)
}

fn load_dict_data() -> DictData {
    let mut data = DictData::default();
    if let Some(text) = decompress_gz(EMBEDDED_PACK) {
        parse_wordnet_tsv(&text, &mut data.wn);
    } else {
        log::warn!("embedded dictionary pack could not be decompressed");
    }
    // Optional full WordNet pack or Wiktionary extract under %APPDATA%\Sift\dict\.
    let dir = crate::util::data_dir().join("dict");
    if let Ok(bytes) = std::fs::read(dir.join("wn-en.tsv.gz")) {
        if let Some(text) = decompress_gz(&bytes) {
            parse_wordnet_tsv(&text, &mut data.wn);
        }
    } else if let Ok(text) = std::fs::read_to_string(dir.join("wn-en.tsv")) {
        parse_wordnet_tsv(&text, &mut data.wn);
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("wiktionary-en.tsv")) {
        parse_wiktionary_tsv(
            &text,
            &mut data.wiktionary,
            &mut data.pronunciations,
            &mut data.etymologies,
        );
    }
    data
}

fn dict_data() -> &'static DictData {
    static DATA: OnceLock<DictData> = OnceLock::new();
    DATA.get_or_init(load_dict_data)
}

fn irregular_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        [
            ("children", "child"),
            ("men", "man"),
            ("women", "woman"),
            ("feet", "foot"),
            ("teeth", "tooth"),
            ("mice", "mouse"),
            ("geese", "goose"),
            ("people", "person"),
            ("lives", "life"),
            ("wives", "wife"),
            ("knives", "knife"),
            ("leaves", "leaf"),
            ("halves", "half"),
            ("wolves", "wolf"),
            ("loaves", "loaf"),
            ("shelves", "shelf"),
            ("thieves", "thief"),
            ("ran", "run"),
            ("went", "go"),
            ("gone", "go"),
            ("was", "be"),
            ("were", "be"),
            ("been", "be"),
            ("am", "be"),
            ("is", "be"),
            ("are", "be"),
            ("better", "good"),
            ("best", "good"),
            ("worse", "bad"),
            ("worst", "bad"),
            ("did", "do"),
            ("done", "do"),
            ("does", "do"),
            ("had", "have"),
            ("has", "have"),
            ("said", "say"),
            ("made", "make"),
            ("took", "take"),
            ("taken", "take"),
            ("came", "come"),
            ("saw", "see"),
            ("seen", "see"),
            ("knew", "know"),
            ("known", "know"),
            ("thought", "think"),
            ("bought", "buy"),
            ("brought", "bring"),
            ("caught", "catch"),
            ("taught", "teach"),
            ("felt", "feel"),
            ("left", "leave"),
            ("lost", "lose"),
            ("met", "meet"),
            ("paid", "pay"),
            ("sent", "send"),
            ("spent", "spend"),
            ("built", "build"),
            ("heard", "hear"),
            ("held", "hold"),
            ("kept", "keep"),
            ("slept", "sleep"),
            ("stood", "stand"),
            ("understood", "understand"),
            ("won", "win"),
            ("wrote", "write"),
            ("written", "write"),
            ("spoke", "speak"),
            ("spoken", "speak"),
            ("gave", "give"),
            ("given", "give"),
            ("found", "find"),
            ("told", "tell"),
            ("sold", "sell"),
            ("drank", "drink"),
            ("drunk", "drink"),
            ("ate", "eat"),
            ("eaten", "eat"),
            ("began", "begin"),
            ("begun", "begin"),
            ("broke", "break"),
            ("broken", "break"),
            ("chose", "choose"),
            ("chosen", "choose"),
            ("drove", "drive"),
            ("driven", "drive"),
            ("fell", "fall"),
            ("fallen", "fall"),
            ("flew", "fly"),
            ("flown", "fly"),
            ("forgot", "forget"),
            ("forgotten", "forget"),
            ("grew", "grow"),
            ("grown", "grow"),
            ("hid", "hide"),
            ("hidden", "hide"),
            ("rode", "ride"),
            ("ridden", "ride"),
            ("rose", "rise"),
            ("risen", "rise"),
            ("sang", "sing"),
            ("sung", "sing"),
            ("sank", "sink"),
            ("sunk", "sink"),
            ("swam", "swim"),
            ("swum", "swim"),
            ("threw", "throw"),
            ("thrown", "throw"),
            ("wore", "wear"),
            ("worn", "wear"),
        ]
        .into_iter()
        .collect()
    })
}

/// Candidate base forms for an inflected word ("running" → "run", "studies" → "study", …).
pub fn lemmatize_candidates(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let w = word.to_lowercase();
    if let Some(base) = irregular_map().get(w.as_str()) {
        out.push((*base).to_string());
    }
    if let Some(stripped) = w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")) {
        if !stripped.is_empty() {
            out.push(stripped.to_string());
        }
    }
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    if w.ends_with("ies") && w.len() > 3 {
        push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.ends_with("ves") && w.len() > 3 {
        push(format!("{}f", &w[..w.len() - 3]));
        push(format!("{}fe", &w[..w.len() - 3]));
    }
    if w.ends_with("es") && w.len() > 2 {
        push(w[..w.len() - 2].to_string());
        push(w[..w.len() - 1].to_string());
    }
    if w.ends_with('s') && !w.ends_with("ss") && w.len() > 2 {
        push(w[..w.len() - 1].to_string());
    }
    if w.ends_with("ied") && w.len() > 3 {
        push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.ends_with("ed") && w.len() > 2 {
        let stem = &w[..w.len() - 2];
        push(stem.to_string());
        push(format!("{stem}e"));
        if stem.len() >= 2 {
            let chars: Vec<char> = stem.chars().collect();
            let n = chars.len();
            if chars[n - 1] == chars[n - 2] {
                push(chars[..n - 1].iter().collect());
            }
        }
    }
    if w.ends_with("ing") && w.len() > 3 {
        let stem = &w[..w.len() - 3];
        push(stem.to_string());
        push(format!("{stem}e"));
        if stem.len() >= 2 {
            let chars: Vec<char> = stem.chars().collect();
            let n = chars.len();
            if chars[n - 1] == chars[n - 2] {
                push(chars[..n - 1].iter().collect());
            }
        }
    }
    for suffix in ["est", "er"] {
        if w.ends_with(suffix) && w.len() > suffix.len() + 1 {
            let stem = &w[..w.len() - suffix.len()];
            push(stem.to_string());
            push(format!("{stem}e"));
            if suffix == "er" && w.ends_with("ier") && w.len() > 3 {
                // handled by `ied/ies` style? `happier` → happy
                push(format!("{}y", &w[..w.len() - 3]));
            }
        }
    }
    if w.ends_with("ily") && w.len() > 3 {
        push(format!("{}y", &w[..w.len() - 3]));
    }
    if w.ends_with("ly") && w.len() > 2 {
        push(w[..w.len() - 2].to_string());
    }
    out
}

fn lookup_local(word: &str) -> Option<(Entry, Option<String>)> {
    let data = dict_data();
    let lower = word.to_lowercase();
    // Wiktionary senses first (richer), then WordNet.
    let mut senses: Vec<Sense> = Vec::new();
    let mut pronunciation = data.pronunciations.get(&lower).cloned();
    let mut etymology = data.etymologies.get(&lower).cloned();
    let mut resolved_word = lower.clone();
    let mut lemma: Option<String> = None;
    let lemma_candidates = lemmatize_candidates(&lower);
    let exact_exists = data.wiktionary.contains_key(&lower) || data.wn.contains_key(&lower);
    let exact_has_verb = data
        .wiktionary
        .get(&lower)
        .into_iter()
        .chain(data.wn.get(&lower))
        .flatten()
        .any(|s| s.pos == PartOfSpeech::Verb);
    let candidate_has_verb = |candidate: &str| -> bool {
        data.wiktionary
            .get(candidate)
            .into_iter()
            .chain(data.wn.get(candidate))
            .flatten()
            .any(|s| s.pos == PartOfSpeech::Verb)
    };
    // Words like "running"/"making" are WordNet noun/adjective headwords but users usually mean
    // the verb; prefer a base form that carries a verb sense when the exact headword has none.
    let regular_verb_inflection = lower.ends_with("ing") || lower.ends_with("ed");
    let preferred_lemma = if exact_exists && !exact_has_verb && regular_verb_inflection {
        lemma_candidates
            .iter()
            .find(|candidate| candidate_has_verb(candidate))
            .cloned()
    } else {
        None
    };
    let mut candidates: Vec<String> = Vec::new();
    if let Some(pref) = preferred_lemma {
        candidates.push(pref);
    }
    candidates.push(lower.clone());
    for candidate in lemma_candidates {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    for candidate in candidates.iter() {
        let wik = data.wiktionary.get(candidate);
        let wn = data.wn.get(candidate);
        if wik.is_some() || wn.is_some() {
            if candidate != &lower {
                lemma = Some(candidate.clone());
            }
            resolved_word = candidate.clone();
            if let Some(w) = wik {
                senses.extend(w.iter().cloned());
            }
            if let Some(w) = wn {
                senses.extend(w.iter().cloned());
            }
            if pronunciation.is_none() {
                pronunciation = data.pronunciations.get(candidate).cloned();
            }
            if etymology.is_none() {
                etymology = data.etymologies.get(candidate).cloned();
            }
            break;
        }
    }
    if senses.is_empty() {
        return None;
    }
    // Deduplicate identical definitions, keep WordNet relations surfaced.
    let mut seen = std::collections::HashSet::new();
    senses.retain(|s| seen.insert(s.definition.to_lowercase()));
    Some((
        Entry {
            word: resolved_word,
            pronunciation,
            senses,
            etymology,
        },
        lemma,
    ))
}

/// Find the closest known headword within a small edit distance.
fn nearest_headword(word: &str) -> Option<String> {
    let lower = word.to_lowercase();
    let len = lower.chars().count();
    if len < 3 {
        return None;
    }
    let max_dist = if len <= 4 { 1 } else { 2 };
    let data = dict_data();
    let mut best: Option<(usize, usize, String)> = None; // (score, negated sense count, word)
    let mut scan = |candidate: &str| {
        let c_len = candidate.chars().count();
        if c_len.abs_diff(len) > max_dist || c_len < 3 {
            return;
        }
        let dist = levenshtein_bounded(&lower, candidate, max_dist);
        if dist > max_dist {
            return;
        }
        let same_first = candidate.chars().next() == lower.chars().next();
        let score = dist * 2 + usize::from(!same_first);
        let senses = data.wn.get(candidate).map(Vec::len).unwrap_or(0)
            + data.wiktionary.get(candidate).map(Vec::len).unwrap_or(0);
        let neg_senses = usize::MAX - senses;
        let better = match &best {
            Some((best_score, best_senses, best_word)) => {
                (score, neg_senses, candidate) < (*best_score, *best_senses, best_word.as_str())
            }
            None => true,
        };
        if better {
            best = Some((score, neg_senses, candidate.to_string()));
        }
    };
    for word in data.wn.keys() {
        scan(word);
    }
    for word in data.wiktionary.keys() {
        scan(word);
    }
    best.map(|(_, _, word)| word)
}

fn parse_online_entries(value: &serde_json::Value, fallback_word: &str) -> Option<Entry> {
    let arr = value.as_array()?;
    let mut word = fallback_word.to_string();
    let mut pronunciation: Option<String> = None;
    let mut senses: Vec<Sense> = Vec::new();
    for item in arr {
        if let Some(w) = item.get("word").and_then(|v| v.as_str()) {
            if !w.trim().is_empty() {
                word = w.trim().to_string();
            }
        }
        if pronunciation.is_none() {
            pronunciation = item
                .get("phonetic")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .or_else(|| {
                    item.get("phonetics")
                        .and_then(|v| v.as_array())
                        .and_then(|list| {
                            list.iter().find_map(|p| {
                                p.get("text")
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.trim().is_empty())
                            })
                        })
                        .map(|s| s.to_string())
                });
        }
        if let Some(meanings) = item.get("meanings").and_then(|v| v.as_array()) {
            for meaning in meanings {
                let pos = meaning
                    .get("partOfSpeech")
                    .and_then(|v| v.as_str())
                    .map(PartOfSpeech::parse)
                    .unwrap_or(PartOfSpeech::Other);
                let synonyms: Vec<String> = meaning
                    .get("synonyms")
                    .and_then(|v| v.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|s| s.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let antonyms: Vec<String> = meaning
                    .get("antonyms")
                    .and_then(|v| v.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|s| s.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(definitions) = meaning.get("definitions").and_then(|v| v.as_array()) {
                    for def in definitions {
                        let Some(definition) = def
                            .get("definition")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let example = def
                            .get("example")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let def_syn: Vec<String> = def
                            .get("synonyms")
                            .and_then(|v| v.as_array())
                            .map(|list| {
                                list.iter()
                                    .filter_map(|s| s.as_str().map(|s| s.to_string()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        senses.push(Sense {
                            pos,
                            definition,
                            examples: example.into_iter().collect(),
                            synonyms: if def_syn.is_empty() {
                                synonyms.clone()
                            } else {
                                def_syn
                            },
                            antonyms: antonyms.clone(),
                            source: SOURCE_ONLINE.into(),
                        });
                    }
                }
            }
        }
    }
    if senses.is_empty() {
        return None;
    }
    senses.truncate(12);
    senses.dedup_by(|a, b| a.definition.eq_ignore_ascii_case(&b.definition));
    Some(Entry {
        word,
        pronunciation,
        senses,
        etymology: None,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OnlineCacheEntry {
    pub fetched_at: u64,
    pub entry: Entry,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct OnlineCacheFile {
    #[serde(default)]
    entries: HashMap<String, OnlineCacheEntry>,
}

fn online_cache_path() -> std::path::PathBuf {
    crate::util::cache_dir("dict-online.json")
}

fn load_online_cache() -> HashMap<String, OnlineCacheEntry> {
    read_json_file::<OnlineCacheFile>(&online_cache_path())
        .map(|file| file.entries)
        .unwrap_or_default()
}

fn save_online_cache(cache: &HashMap<String, OnlineCacheEntry>) {
    let file = OnlineCacheFile {
        entries: cache.clone(),
    };
    write_json_file(&online_cache_path(), &file);
}

fn fetch_online_word(client: &HttpClient, word: &str) -> Option<Entry> {
    let url = format!(
        "https://api.dictionaryapi.dev/api/v2/entries/en/{}",
        url_encode_component(&word.replace(' ', "_"))
    );
    let json = client.get_json(&url).ok()?;
    parse_online_entries(&json, word)
}

// ── Rendering ────────────────────────────────────────────────────────────────────────────────

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn sources_label(entry: &Entry) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for sense in &entry.senses {
        let label = match sense.source.as_str() {
            SOURCE_WORDNET => "WordNet 3.1",
            SOURCE_WIKTIONARY => "Wiktionary (CC BY-SA 4.0)",
            SOURCE_ONLINE => "Free Dictionary API",
            other => other,
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    if labels.is_empty() {
        "Dictionary".into()
    } else {
        labels.join(" + ")
    }
}

fn render_preview_body(entry: &Entry) -> String {
    let mut out = String::new();
    let word_display = if entry.word.chars().all(|c| c.is_lowercase()) {
        let mut chars = entry.word.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => entry.word.clone(),
        }
    } else {
        entry.word.clone()
    };
    out.push_str(&word_display);
    if let Some(pron) = &entry.pronunciation {
        out.push_str("  ");
        out.push_str(pron);
    }
    out.push('\n');
    if let Some(etym) = &entry.etymology {
        out.push_str(&format!("\nEtymology: {etym}\n"));
    }
    let mut current_pos: Option<&'static str> = None;
    let mut number = 0usize;
    for sense in &entry.senses {
        let pos = sense.pos.label();
        if current_pos != Some(pos) {
            out.push_str(&format!("\n{pos}:\n"));
            current_pos = Some(pos);
            number = 0;
        }
        number += 1;
        out.push_str(&format!("  {number}. {}\n", sense.definition));
        for example in &sense.examples {
            out.push_str(&format!("     “{example}”\n"));
        }
        if !sense.synonyms.is_empty() {
            out.push_str(&format!("     Synonyms: {}\n", sense.synonyms.join(", ")));
        }
        if !sense.antonyms.is_empty() {
            out.push_str(&format!("     Antonyms: {}\n", sense.antonyms.join(", ")));
        }
    }
    out.push_str(&format!("\nSource: {}", sources_label(entry)));
    out
}

fn definition_copy_text(entry: &Entry) -> String {
    let mut out = format!("{}\n", entry.word);
    if let Some(pron) = &entry.pronunciation {
        out.push_str(&format!("{pron}\n"));
    }
    for sense in &entry.senses {
        out.push_str(&format!("{}: {}\n", sense.pos.label(), sense.definition));
    }
    out.push_str(&format!("Source: {}", sources_label(entry)));
    out
}

/// The complete plain-text definition for a word (used by Copy Definition).
pub fn definition_for_word(word: &str) -> Option<String> {
    lookup_local(word)
        .or_else(|| lookup_online_cache(word))
        .map(|(entry, _)| definition_copy_text(&entry))
}

fn lookup_online_cache(word: &str) -> Option<(Entry, Option<String>)> {
    let cache = load_online_cache();
    cache
        .get(&word.to_lowercase())
        .filter(|entry| now_unix().saturating_sub(entry.fetched_at) <= ONLINE_TTL_SECS)
        .map(|entry| (entry.entry.clone(), None))
}

/// Extract the word/phrase to look up from a raw query. Returns `(word, explicit)`.
pub fn extract_word(raw: &str) -> Option<(String, bool)> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '?' | '!' | '"' | '“' | '”'));
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let mut candidate = trimmed.to_string();
    let mut explicit = false;
    for prefix in [
        "define:",
        "define ",
        "definition of ",
        "definition:",
        "definition ",
        "meaning of ",
        "meaning:",
        "look up ",
        "lookup ",
        "dictionary ",
    ] {
        if lower.starts_with(prefix) && trimmed.len() > prefix.len() {
            candidate = trimmed[prefix.len()..].trim().to_string();
            explicit = true;
            break;
        }
    }
    if !explicit {
        let low = candidate.to_lowercase();
        if let Some(rest) = low.strip_prefix("what does ") {
            if let Some(inner) = rest.strip_suffix(" mean") {
                let start = trimmed.len() - low.len() + "what does ".len();
                let end = start + inner.len();
                if end <= trimmed.len() {
                    candidate = trimmed[start..end].trim().to_string();
                    explicit = true;
                }
            }
        }
    }
    let candidate = candidate
        .trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '?' | '!' | '"' | '“' | '”'))
        .trim()
        .to_string();
    if candidate.is_empty() || candidate.chars().count() > 48 {
        return None;
    }
    let words: Vec<&str> = candidate.split_whitespace().collect();
    let max_words = if explicit { 4 } else { 3 };
    if words.is_empty() || words.len() > max_words {
        return None;
    }
    let valid = candidate
        .chars()
        .all(|c| c.is_alphabetic() || c == ' ' || c == '-' || c == '\'' || c == '’' || c == '&');
    if !valid {
        return None;
    }
    if candidate.chars().filter(|c| c.is_alphabetic()).count() < 2 {
        return None;
    }
    Some((candidate.to_lowercase(), explicit))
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

fn wiki_action(word: &str) -> ResultAction {
    let mut chars = word.chars();
    let capitalized = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    let url = format!(
        "https://en.wikipedia.org/wiki/{}",
        url_encode_component(&capitalized.replace(' ', "_"))
    );
    let action_id = format!("sp.open-url:{}", encode_payload(&url));
    ResultAction {
        id: action_id.clone(),
        title: "Look Up on Wikipedia".into(),
        kind: ActionKind::OpenUrl { url },
        shortcut: None,
        is_primary: false,
    }
}

fn dictionary_item(query_word: &str, entry: &Entry, did_you_mean: bool, score: f32) -> ResultItem {
    let copy_text = definition_copy_text(entry);
    let sources = sources_label(entry);
    let first = entry.senses.first();
    let pos_label = first.map(|s| s.pos.label()).unwrap_or("definition");
    let first_def = first.map(|s| s.definition.clone()).unwrap_or_default();
    let mut subtitle = if did_you_mean {
        format!(
            "Did you mean “{}”? · {} · {}",
            entry.word,
            pos_label,
            truncate_chars(&first_def, 85)
        )
    } else {
        format!("{} · {}", pos_label, truncate_chars(&first_def, 95))
    };
    if !did_you_mean {
        if let Some(lemma) = entry.word.ne(query_word).then_some(entry.word.clone()) {
            if lemma.replace(' ', "") != query_word.replace(' ', "") {
                subtitle = format!("{query_word} → {} · {}", lemma, subtitle);
            }
        }
    }
    let id = format!("dict:{}", encode_payload(&entry.word));
    let icon = IconRef::Symbol {
        name: "book".into(),
    };
    let mut item = ResultItem::new(
        id,
        entry.word.clone(),
        ResultCategory::Dictionary,
        icon,
        score,
        PROVIDER_ID,
    )
    .with_subtitle(subtitle)
    .with_action(copy_action(&copy_text, "Copy Definition", true))
    .with_action(wiki_action(&entry.word))
    .with_metadata("kind", "definition")
    .with_metadata("word", entry.word.clone())
    .with_metadata("partOfSpeech", pos_label.to_string())
    .with_metadata("definition", first_def.clone())
    .with_metadata("firstDefinition", first_def)
    .with_metadata("copy", copy_text)
    .with_metadata("source", sources.clone());
    if let Some(pron) = &entry.pronunciation {
        item.metadata.insert("pronunciation".into(), pron.clone());
    }
    if let Some(sense) = first {
        if !sense.synonyms.is_empty() {
            item.metadata
                .insert("synonyms".into(), sense.synonyms.join(", "));
        }
        if !sense.antonyms.is_empty() {
            item.metadata
                .insert("antonyms".into(), sense.antonyms.join(", "));
        }
        if let Some(example) = sense.examples.first() {
            item.metadata.insert("example".into(), example.clone());
        }
    }
    if let Ok(json) = serde_json::to_string(&entry.senses) {
        item.metadata.insert("senses".into(), json);
    }
    if did_you_mean {
        item.metadata
            .insert("didYouMean".into(), query_word.to_string());
    }
    let badge = if sources.contains("WordNet") && sources.contains("Wiktionary") {
        "Dictionary"
    } else if sources.contains("WordNet") {
        "WordNet"
    } else if sources.contains("Wiktionary") {
        "Wiktionary"
    } else {
        "Dictionary"
    };
    item.badge = Some(badge.to_string());
    item.preview = PreviewData::Text {
        title: format!("{} — Dictionary", entry.word),
        body: render_preview_body(entry),
        language: None,
    };
    item
}

pub struct DictionaryProvider {
    online: bool,
    online_cache: Arc<RwLock<HashMap<String, OnlineCacheEntry>>>,
    tx: Option<Sender<String>>,
    preloaded: bool,
}

impl Default for DictionaryProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DictionaryProvider {
    /// Production constructor: preloads the embedded pack on a background thread and starts an
    /// online fallback worker when online.
    pub fn new() -> Self {
        let online = !offline_enabled();
        let cache = load_online_cache();
        Self::build(online, cache, true)
    }

    /// Offline constructor: no network worker, uses embedded/local packs + cached online entries.
    pub fn offline() -> Self {
        Self::build(false, HashMap::new(), false)
    }

    /// Test constructor with a pre-seeded online cache.
    pub fn for_tests(cache: HashMap<String, OnlineCacheEntry>) -> Self {
        Self::build(false, cache, false)
    }

    /// Seed online cache from a Free Dictionary API JSON fixture (tests / tools).
    pub fn seed_online_from_json(&self, word: &str, json: &serde_json::Value) -> bool {
        let Some(entry) = parse_online_entries(json, word) else {
            return false;
        };
        if let Ok(mut guard) = self.online_cache.write() {
            guard.insert(
                word.to_lowercase(),
                OnlineCacheEntry {
                    fetched_at: now_unix(),
                    entry,
                },
            );
            return true;
        }
        false
    }

    fn build(online: bool, cache: HashMap<String, OnlineCacheEntry>, preload: bool) -> Self {
        let online_cache = Arc::new(RwLock::new(cache));
        let mut tx = None;
        if preload {
            // Warm the lazy dictionary pack off the UI/search thread.
            let _ = std::thread::Builder::new()
                .name("sift-dict-preload".into())
                .spawn(|| {
                    let _ = dict_data();
                });
        }
        if online {
            let (sender, rx) = mpsc::channel::<String>();
            let shared = Arc::clone(&online_cache);
            let _ = std::thread::Builder::new()
                .name("sift-dict-online".into())
                .spawn(move || {
                    let client = HttpClient::new(Duration::from_secs(4));
                    while let Ok(mut word) = rx.recv() {
                        std::thread::sleep(Duration::from_millis(200));
                        while let Ok(newer) = rx.try_recv() {
                            word = newer;
                        }
                        let normalized = word.to_lowercase();
                        {
                            let guard = shared.read().unwrap_or_else(|p| p.into_inner());
                            if let Some(existing) = guard.get(&normalized) {
                                if now_unix().saturating_sub(existing.fetched_at) <= ONLINE_TTL_SECS
                                {
                                    continue;
                                }
                            }
                        }
                        if let Some(entry) = fetch_online_word(&client, &normalized) {
                            let mut guard = shared.write().unwrap_or_else(|p| p.into_inner());
                            guard.insert(
                                normalized,
                                OnlineCacheEntry {
                                    fetched_at: now_unix(),
                                    entry,
                                },
                            );
                            if guard.len() > MAX_ONLINE_CACHE {
                                let mut ages: Vec<(String, u64)> = guard
                                    .iter()
                                    .map(|(k, v)| (k.clone(), v.fetched_at))
                                    .collect();
                                ages.sort_by_key(|(_, at)| *at);
                                for (key, _) in
                                    ages.into_iter().take(guard.len() - MAX_ONLINE_CACHE)
                                {
                                    guard.remove(&key);
                                }
                            }
                            let snapshot = guard.clone();
                            drop(guard);
                            save_online_cache(&snapshot);
                        }
                    }
                });
            tx = Some(sender);
        }
        Self {
            online,
            online_cache,
            tx,
            preloaded: preload,
        }
    }

    fn cached_online(&self, word: &str) -> Option<Entry> {
        let guard = self.online_cache.read().unwrap_or_else(|p| p.into_inner());
        guard
            .get(&word.to_lowercase())
            .filter(|entry| now_unix().saturating_sub(entry.fetched_at) <= ONLINE_TTL_SECS)
            .map(|entry| entry.entry.clone())
    }
}

impl ResultProvider for DictionaryProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Dictionary"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::Dictionary]
    }

    fn warm_up(&self) -> sift_core::CoreResult<()> {
        let _ = dict_data();
        Ok(())
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() {
            return Vec::new();
        }
        let Some((word, explicit)) = extract_word(raw) else {
            return Vec::new();
        };
        let _ = explicit;
        let _ = &self.preloaded;
        // Local offline dictionaries.
        if let Some((entry, _lemma)) = lookup_local(&word) {
            return vec![dictionary_item(&word, &entry, false, 0.84)];
        }
        // Cached online fallback.
        if let Some(entry) = self.cached_online(&word) {
            return vec![dictionary_item(&word, &entry, false, 0.80)];
        }
        // Schedule background online lookup when available.
        if self.online {
            if let Some(tx) = &self.tx {
                let _ = tx.send(word.clone());
            }
        }
        // Cheap "Did you mean" suggestion.
        if let Some(candidate) = nearest_headword(&word) {
            if let Some((entry, _lemma)) = lookup_local(&candidate) {
                return vec![dictionary_item(&word, &entry, true, 0.58)];
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn search(provider: &DictionaryProvider, text: &str) -> Vec<ResultItem> {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let lower = text.to_lowercase();
        let terms: Vec<String> = lower
            .split_whitespace()
            .map(|t| t.trim_matches('"').to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let query = SearchQuery {
            raw: text.to_string(),
            text: terms.join(" "),
            terms,
            phrases: Vec::new(),
            filters: Vec::new(),
            limit: 12,
            ..Default::default()
        };
        provider.query(&ctx, &query)
    }

    #[test]
    fn embedded_pack_has_common_words_and_relations() {
        let (entry, _) = lookup_local("run").expect("run defined");
        assert!(!entry.senses.is_empty());
        assert!(entry.senses.iter().any(|s| s.pos == PartOfSpeech::Verb));
        assert!(entry.senses.iter().any(|s| s.pos == PartOfSpeech::Noun));
        let (entry, _) = lookup_local("computer").expect("computer defined");
        assert!(entry.senses[0]
            .definition
            .to_lowercase()
            .contains("machine"));
        let (entry, _) = lookup_local("light").expect("light defined");
        assert!(!entry.senses[0].synonyms.is_empty());
        let (entry, _) = lookup_local("hello").expect("hello defined");
        assert!(entry.senses[0].pos == PartOfSpeech::Noun);
        assert!(lookup_local("definitelynotaword").is_none());
    }

    #[test]
    fn gloss_splitting_extracts_examples() {
        let (def, examples) = split_gloss(
            "a score in baseball made by a runner touching all four bases safely; \"the Yankees scored 3 runs\"; \"their first tally\"",
        );
        assert_eq!(
            def,
            "a score in baseball made by a runner touching all four bases safely"
        );
        assert_eq!(examples.len(), 2);
        assert_eq!(examples[0], "the Yankees scored 3 runs");
        let (def, examples) =
            split_gloss("good luck in making unexpected and fortunate discoveries");
        assert_eq!(
            def,
            "good luck in making unexpected and fortunate discoveries"
        );
        assert!(examples.is_empty());
    }

    #[test]
    fn morphology_handles_plurals_past_ing_and_irregulars() {
        for (inflected, base) in [
            ("running", "run"),
            ("runs", "run"),
            ("studies", "study"),
            ("studied", "study"),
            ("boxes", "box"),
            ("walked", "walk"),
            ("making", "make"),
            ("children", "child"),
            ("went", "go"),
            ("mice", "mouse"),
            ("happier", "happy"),
        ] {
            let (entry, lemma) =
                lookup_local(inflected).unwrap_or_else(|| panic!("expected {inflected} → {base}"));
            assert_eq!(entry.word, base, "lemma for {inflected}");
            assert!(lemma.is_some());
        }
        assert!(lemmatize_candidates("running").contains(&"run".to_string()));
        let (entry, _) = lookup_local("run").unwrap();
        assert_eq!(entry.word, "run");
    }

    #[test]
    fn query_guard_accepts_words_phrases_and_define_prefix() {
        assert_eq!(extract_word("run"), Some(("run".into(), false)));
        assert_eq!(
            extract_word("Define: Serendipity"),
            Some(("serendipity".into(), true))
        );
        assert_eq!(
            extract_word("definition of light"),
            Some(("light".into(), true))
        );
        assert_eq!(
            extract_word("what does computer mean?"),
            Some(("computer".into(), true))
        );
        assert_eq!(extract_word("2+2"), None);
        assert_eq!(extract_word("kind:pdf report"), None);
        assert_eq!(extract_word("C:\\Users\\file.txt"), None);
        assert_eq!(
            extract_word("this is a very long sentence with too many words"),
            None
        );
        assert_eq!(extract_word("2024"), None);
        assert_eq!(extract_word(""), None);
    }

    #[test]
    fn item_carries_rich_preview_actions_and_metadata() {
        let provider = DictionaryProvider::offline();
        let items = search(&provider, "run");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.category, ResultCategory::Dictionary);
        assert_eq!(item.title, "run");
        assert_eq!(item.provider, "dictionary");
        assert_eq!(item.actions.len(), 2);
        assert_eq!(item.actions[0].title, "Copy Definition");
        assert!(item.actions[0].is_primary);
        assert_eq!(item.actions[0].shortcut.as_deref(), Some("Enter"));
        assert_eq!(item.actions[1].title, "Look Up on Wikipedia");
        assert!(item.subtitle.as_ref().unwrap().starts_with("noun ·"));
        match &item.preview {
            PreviewData::Text { body, .. } => {
                assert!(body.contains("run"));
                assert!(body.contains("noun:"));
                assert!(body.contains("verb:"));
                assert!(body.contains("Synonyms:"));
                assert!(body.contains("Source: WordNet 3.1"));
            }
            other => panic!("unexpected preview {other:?}"),
        }
        assert_eq!(item.metadata.get("word").map(String::as_str), Some("run"));
        assert_eq!(
            item.metadata.get("source").map(String::as_str),
            Some("WordNet 3.1")
        );
        assert!(item.metadata.contains_key("senses"));
        assert!(item.metadata.contains_key("definition"));
        match &item.actions[0].kind {
            ActionKind::CopyText { text } => assert!(text.contains("noun: ")),
            other => panic!("unexpected {other:?}"),
        }
        match &item.actions[1].kind {
            ActionKind::OpenUrl { url } => assert_eq!(url, "https://en.wikipedia.org/wiki/Run"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn did_you_mean_offers_close_headword() {
        let provider = DictionaryProvider::offline();
        let items = search(&provider, "computr");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.title, "computer");
        assert!(item
            .subtitle
            .as_ref()
            .unwrap()
            .starts_with("Did you mean “computer”?"));
        assert_eq!(
            item.metadata.get("didYouMean").map(String::as_str),
            Some("computr")
        );
        assert!(item.score < 0.7);
        // Random gibberish yields nothing and never panics.
        assert!(search(&provider, "zzzzqqqqxxxx").is_empty());
    }

    #[test]
    fn online_fixture_parses_and_seeds_provider() {
        let json: serde_json::Value = serde_json::from_str(
            r#"[{
                "word": "serendipity",
                "phonetic": "/ˌsɛɹənˈdɪpɪti/",
                "meanings": [{
                    "partOfSpeech": "noun",
                    "definitions": [{
                        "definition": "An unsought, unintended, and/or unexpected, but fortunate, discovery and/or learning experience that happens by accident.",
                        "example": "Serendipity brought them together."
                    }],
                    "synonyms": ["chance", "fortuity"],
                    "antonyms": []
                }]
            }]"#,
        )
        .unwrap();
        let entry = parse_online_entries(&json, "serendipity").expect("parsed");
        assert_eq!(entry.word, "serendipity");
        assert_eq!(entry.pronunciation.as_deref(), Some("/ˌsɛɹənˈdɪpɪti/"));
        assert_eq!(entry.senses[0].pos, PartOfSpeech::Noun);
        assert!(entry.senses[0].definition.contains("unsought"));
        assert_eq!(entry.senses[0].examples.len(), 1);
        assert_eq!(entry.senses[0].source, SOURCE_ONLINE);

        let provider = DictionaryProvider::for_tests(HashMap::new());
        assert!(provider.seed_online_from_json("serendipity", &json));
        let items = search(&provider, "serendipity");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert!(item
            .metadata
            .get("source")
            .unwrap()
            .contains("Free Dictionary API"));
        assert!(item.metadata.get("pronunciation").map(String::as_str) == Some("/ˌsɛɹənˈdɪpɪti/"));
        match &item.preview {
            PreviewData::Text { body, .. } => assert!(body.contains("/ˌsɛɹənˈdɪpɪti/")),
            other => panic!("unexpected preview {other:?}"),
        }
    }

    #[test]
    fn wiktionary_tsv_and_external_pack_parsing() {
        let mut senses = HashMap::new();
        let mut pronunciations = HashMap::new();
        let mut etymologies = HashMap::new();
        parse_wiktionary_tsv(
            "serendipity\tnoun\t/ˌsɛɹənˈdɪpɪti/\tA fortunate accident | The faculty of making lucky discoveries\t\"A happy accident\"\tchance; luck\tCoined by Horace Walpole\n",
            &mut senses,
            &mut pronunciations,
            &mut etymologies,
        );
        assert_eq!(senses["serendipity"].len(), 2);
        assert_eq!(senses["serendipity"][0].pos, PartOfSpeech::Noun);
        assert_eq!(senses["serendipity"][0].source, SOURCE_WIKTIONARY);
        assert_eq!(pronunciations["serendipity"], "/ˌsɛɹənˈdɪpɪti/");
        assert!(etymologies["serendipity"].contains("Walpole"));

        let mut wn = HashMap::new();
        parse_wordnet_tsv("testword\tn\ta trial or check\tcheck; trial\t\n", &mut wn);
        assert_eq!(wn["testword"][0].synonyms, vec!["check", "trial"]);
    }

    #[test]
    fn malformed_inputs_never_panic() {
        let provider = DictionaryProvider::offline();
        for raw in [
            "",
            " ",
            "!!!",
            "define:",
            "define ",
            "a'b",
            "co-op",
            "café",
            "don't",
            "running ",
            "  light  ",
            "x".repeat(200).as_str(),
            "中文",
            "hello-world-test",
        ] {
            let _ = search(&provider, raw);
        }
        let parsed = parse_online_entries(&serde_json::json!({}), "x");
        assert!(parsed.is_none());
    }
}
