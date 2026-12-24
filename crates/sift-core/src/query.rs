//! Query parsing for Sift-style input.
//!
//! Supported syntax (parity F-INP-04, F-INP-08..10):
//! - implicit AND between terms, explicit `AND`, `OR` / `|`, `NOT` and `-` exclusion, parentheses
//! - quoted phrases: `"annual report"` (kept together; `\"` escapes a quote)
//! - `kind:` / `type:` kind synonyms (`kind:pdf`, `kind:images`, `kind:document`, `kind:app`, …)
//!   with unknown values falling back to an extension filter
//! - `ext:` extension filter, `in:` folder scope (`in:downloads`, `in:"C:\Work"`)
//! - `name:`, `tag:`, `contains:` (content), metadata keywords (`author:`/`by:`, `title:`, `from:`,
//!   `to:`, `keyword:`, `album:`, `genre:`)
//! - `date:` / `modified:` / `created:` / `opened:` with `today`, `yesterday`, `this week`,
//!   `last week`, `this month`, `last month`, `this year`, `last year`, `YYYY-MM-DD`,
//!   `DD/MM/YYYY`, optional `>` `<` `>=` `<=` and `a..b` ranges
//! - `size:` with `<`, `>`, `<=`, `>=`, `=`, `a..b` and `B/KB/MB/GB/TB` units
//! - `*` wildcard in terms / `name:`
//!
//! The parser is pure; relative date expressions take the clock from `parse` (or `parse_with_now`
//! in tests).

use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone};

use crate::model::ResultCategory;
use crate::text::{fold, text_contains};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateField {
    Modified,
    Created,
    Opened,
}

/// Half-open date range `[start_ms, end_ms)` in Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DateRange {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

impl DateRange {
    pub fn contains(&self, value_ms: i64) -> bool {
        self.start_ms.is_none_or(|s| value_ms >= s) && self.end_ms.is_none_or(|e| value_ms < e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SizeRange {
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub min_exclusive: bool,
    pub max_exclusive: bool,
}

impl SizeRange {
    pub fn contains(&self, bytes: u64) -> bool {
        let min_ok = match self.min_bytes {
            None => true,
            Some(min) if self.min_exclusive => bytes > min,
            Some(min) => bytes >= min,
        };
        let max_ok = match self.max_bytes {
            None => true,
            Some(max) if self.max_exclusive => bytes < max,
            Some(max) => bytes <= max,
        };
        min_ok && max_ok
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryFilter {
    Category(ResultCategory),
    Extension(String),
    Scope(String),
    Kind(String),
    Tag(String),
    Name(String),
    Content(String),
    Date { field: DateField, range: DateRange },
    Size(SizeRange),
    Meta { field: String, value: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryAtom {
    Term(String),
    Phrase(String),
    Filter(QueryFilter),
}

/// Boolean query tree. `And(vec![])` represents an empty query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryExpr {
    Atom(QueryAtom),
    Not(Box<QueryExpr>),
    And(Vec<QueryExpr>),
    Or(Vec<QueryExpr>),
}

impl Default for QueryExpr {
    fn default() -> Self {
        QueryExpr::And(Vec::new())
    }
}

fn and_expr(mut parts: Vec<QueryExpr>) -> QueryExpr {
    parts.retain(|p| !matches!(p, QueryExpr::And(v) if v.is_empty()));
    if parts.len() == 1 {
        parts.pop().unwrap()
    } else {
        QueryExpr::And(parts)
    }
}

fn or_expr(mut parts: Vec<QueryExpr>) -> QueryExpr {
    if parts.len() == 1 {
        parts.pop().unwrap()
    } else {
        QueryExpr::Or(parts)
    }
}

impl QueryExpr {
    pub fn is_empty(&self) -> bool {
        match self {
            QueryExpr::Atom(_) => false,
            QueryExpr::Not(inner) => inner.is_empty(),
            QueryExpr::And(parts) | QueryExpr::Or(parts) => {
                parts.is_empty() || parts.iter().all(QueryExpr::is_empty)
            }
        }
    }

    /// Collect atoms in textual order with their negation parity.
    pub fn collect_atoms<'a>(&'a self, negated: bool, out: &mut Vec<(&'a QueryAtom, bool)>) {
        match self {
            QueryExpr::Atom(atom) => out.push((atom, negated)),
            QueryExpr::Not(inner) => inner.collect_atoms(!negated, out),
            QueryExpr::And(parts) | QueryExpr::Or(parts) => {
                for part in parts {
                    part.collect_atoms(negated, out);
                }
            }
        }
    }
}

/// Normalised, parsed form of a raw search string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedQuery {
    pub raw: String,
    /// Searchable text with filters stripped and whitespace collapsed (positive terms only).
    pub text: String,
    /// Lower-cased (folded) terms; a quoted phrase counts as one term containing spaces.
    pub terms: Vec<String>,
    /// Lower-cased (folded) quoted phrases (also present in `terms`).
    pub phrases: Vec<String>,
    /// Excluded simple terms collected from `-term` / `NOT term`.
    pub exclusions: Vec<String>,
    /// Positive filters in textual order. Complex boolean semantics live in [`Self::expr`].
    pub filters: Vec<QueryFilter>,
    /// Full boolean query tree.
    pub expr: QueryExpr,
    /// Non-fatal parse diagnostics (invalid dates/sizes, empty filter values).
    pub warnings: Vec<String>,
}

impl ParsedQuery {
    pub fn parse(raw: &str) -> Self {
        Self::parse_with_now(raw, Local::now())
    }

    pub fn parse_with_now(raw: &str, now: DateTime<Local>) -> Self {
        let tokens = lex(raw);
        let mut parser = Parser {
            tokens,
            pos: 0,
            now,
            warnings: Vec::new(),
        };
        let expr = parser.parse_or();
        let mut atoms = Vec::new();
        expr.collect_atoms(false, &mut atoms);

        let mut terms = Vec::new();
        let mut phrases = Vec::new();
        let mut exclusions = Vec::new();
        let mut filters = Vec::new();
        for (atom, negated) in atoms {
            match atom {
                QueryAtom::Term(term) => {
                    if negated {
                        if !exclusions.contains(term) {
                            exclusions.push(term.clone());
                        }
                    } else if !terms.contains(term) {
                        terms.push(term.clone());
                    }
                }
                QueryAtom::Phrase(phrase) => {
                    if negated {
                        if !exclusions.contains(phrase) {
                            exclusions.push(phrase.clone());
                        }
                    } else {
                        if !phrases.contains(phrase) {
                            phrases.push(phrase.clone());
                        }
                        if !terms.contains(phrase) {
                            terms.push(phrase.clone());
                        }
                    }
                }
                QueryAtom::Filter(filter) => {
                    if !negated && !filters.contains(filter) {
                        filters.push(filter.clone());
                    }
                }
            }
        }

        let text = terms.join(" ");
        Self {
            raw: raw.to_string(),
            text,
            terms,
            phrases,
            exclusions,
            filters,
            expr,
            warnings: parser.warnings,
        }
    }

    /// True when the query has nothing to match.
    pub fn is_empty(&self) -> bool {
        self.expr.is_empty() && self.terms.is_empty() && self.filters.is_empty()
    }

    /// Evaluate the boolean expression against a plain text haystack (used by providers that
    /// only have a title/subtitle/snippet). Filter atoms are ignored here — the engine applies
    /// filters to result items separately.
    pub fn matches_text(&self, haystack: &str) -> bool {
        let folded = fold(haystack);
        matches_text_expr(&self.expr, &folded)
    }

    /// Evaluate against filename/title and content text (filters ignored).
    pub fn matches_document(&self, title: &str, content: Option<&str>) -> bool {
        let title_folded = fold(title);
        let content_folded = content.map(fold);
        matches_document_expr(&self.expr, &title_folded, content_folded.as_deref())
    }
}

fn matches_text_expr(expr: &QueryExpr, haystack_folded: &str) -> bool {
    match expr {
        QueryExpr::Atom(QueryAtom::Term(term)) | QueryExpr::Atom(QueryAtom::Phrase(term)) => {
            text_contains(haystack_folded, term)
        }
        QueryExpr::Atom(QueryAtom::Filter(_)) => true,
        QueryExpr::Not(inner) => !matches_text_expr(inner, haystack_folded),
        QueryExpr::And(parts) => parts.iter().all(|p| matches_text_expr(p, haystack_folded)),
        QueryExpr::Or(parts) => {
            parts.is_empty() || parts.iter().any(|p| matches_text_expr(p, haystack_folded))
        }
    }
}

fn matches_document_expr(expr: &QueryExpr, title: &str, content: Option<&str>) -> bool {
    match expr {
        QueryExpr::Atom(QueryAtom::Term(term)) | QueryExpr::Atom(QueryAtom::Phrase(term)) => {
            text_contains(title, term) || content.is_some_and(|c| text_contains(c, term))
        }
        QueryExpr::Atom(QueryAtom::Filter(QueryFilter::Content(term))) => {
            content.is_some_and(|c| text_contains(c, term))
        }
        QueryExpr::Atom(QueryAtom::Filter(QueryFilter::Name(name))) => text_contains(title, name),
        QueryExpr::Atom(QueryAtom::Filter(_)) => true,
        QueryExpr::Not(inner) => !matches_document_expr(inner, title, content),
        QueryExpr::And(parts) => parts.iter().all(|p| matches_document_expr(p, title, content)),
        QueryExpr::Or(parts) => {
            parts.is_empty() || parts.iter().any(|p| matches_document_expr(p, title, content))
        }
    }
}

/// A fully parsed query plus the effective result budget, handed to providers by the engine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchQuery {
    pub raw: String,
    pub text: String,
    pub terms: Vec<String>,
    pub phrases: Vec<String>,
    pub exclusions: Vec<String>,
    pub filters: Vec<QueryFilter>,
    pub expr: QueryExpr,
    pub limit: usize,
}

impl SearchQuery {
    pub fn is_empty(&self) -> bool {
        self.expr.is_empty() && self.terms.is_empty() && self.filters.is_empty()
    }

    pub fn matches_text(&self, haystack: &str) -> bool {
        let folded = fold(haystack);
        matches_text_expr(&self.expr, &folded)
    }
}

// ---------------------------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum LexToken {
    Word { text: String, quoted: bool },
    LParen,
    RParen,
    OrPipe,
}

fn lex(raw: &str) -> Vec<LexToken> {
    let chars: Vec<char> = raw.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '(' {
            tokens.push(LexToken::LParen);
            i += 1;
            continue;
        }
        if ch == ')' {
            tokens.push(LexToken::RParen);
            i += 1;
            continue;
        }
        if ch == '|' {
            tokens.push(LexToken::OrPipe);
            i += 1;
            continue;
        }
        let mut text = String::new();
        let mut in_quotes = false;
        let started_quoted = ch == '"';
        let mut saw_content = false;
        loop {
            if i >= chars.len() {
                break;
            }
            let c = chars[i];
            if c == '\\'
                && in_quotes
                && i + 1 < chars.len()
                && (chars[i + 1] == '"' || chars[i + 1] == '\\')
            {
                text.push(chars[i + 1]);
                i += 2;
                saw_content = true;
                continue;
            }
            if c == '"' {
                if !in_quotes && saw_content {
                    // quote in the middle of a filter value, e.g. date:"last week": enter quote
                    // mode but the token is still a filter token, not a standalone phrase.
                    in_quotes = true;
                    i += 1;
                    continue;
                }
                if !in_quotes && !saw_content {
                    in_quotes = true;
                    i += 1;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            if !in_quotes && c.is_whitespace() {
                break;
            }
            if !in_quotes && (c == '(' || c == ')') {
                break;
            }
            text.push(c);
            saw_content = true;
            i += 1;
        }
        if !saw_content {
            continue;
        }
        // A token is a phrase when it started with a quote (unterminated quotes count too).
        let quoted = started_quoted;
        tokens.push(LexToken::Word { text, quoted });
    }
    tokens
}

// ---------------------------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------------------------

struct Parser {
    tokens: Vec<LexToken>,
    pos: usize,
    now: DateTime<Local>,
    warnings: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&LexToken> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<LexToken> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn peek_is_or_operator(&self) -> bool {
        match self.peek() {
            Some(LexToken::OrPipe) => true,
            Some(LexToken::Word { text, quoted: false }) => text == "OR",
            _ => false,
        }
    }

    fn parse_or(&mut self) -> QueryExpr {
        let mut parts = vec![self.parse_and()];
        while self.peek_is_or_operator() {
            self.next();
            // Tolerate empty right-hand side while typing: "foo OR".
            if self.peek().is_none() || matches!(self.peek(), Some(LexToken::RParen)) {
                break;
            }
            parts.push(self.parse_and());
        }
        if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            or_expr(parts)
        }
    }

    fn parse_and(&mut self) -> QueryExpr {
        let mut parts = Vec::new();
        loop {
            match self.peek() {
                None | Some(LexToken::RParen) => break,
                Some(LexToken::OrPipe) => break,
                Some(LexToken::Word { text, quoted: false }) if text == "OR" => break,
                Some(LexToken::Word { text, quoted: false }) if text == "AND" => {
                    self.next();
                    if matches!(self.peek(), None | Some(LexToken::RParen)) {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            let factor = self.parse_not();
            if !matches!(&factor, QueryExpr::And(v) if v.is_empty()) {
                parts.push(factor);
            }
        }
        and_expr(parts)
    }

    fn parse_not(&mut self) -> QueryExpr {
        match self.peek() {
            Some(LexToken::Word { text, quoted: false }) if text == "NOT" => {
                self.next();
                let inner = self.parse_not();
                if matches!(&inner, QueryExpr::And(v) if v.is_empty()) {
                    return inner;
                }
                return QueryExpr::Not(Box::new(inner));
            }
            Some(LexToken::Word { text, quoted: false })
                if text.starts_with('-') && text.len() > 1 =>
            {
                // `-term`, `-kind:pdf`, `-"phrase"` handled as negated atom.
                let rest = text[1..].to_string();
                self.next();
                if let Some(atom) = self.atom_from_text(&rest, false) {
                    return QueryExpr::Not(Box::new(QueryExpr::Atom(atom)));
                }
                return QueryExpr::And(Vec::new());
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> QueryExpr {
        match self.next() {
            Some(LexToken::LParen) => {
                let inner = self.parse_or();
                if matches!(self.peek(), Some(LexToken::RParen)) {
                    self.next();
                }
                inner
            }
            Some(LexToken::RParen) => QueryExpr::And(Vec::new()),
            Some(LexToken::OrPipe) => QueryExpr::And(Vec::new()),
            Some(LexToken::Word { text, quoted }) => {
                if !quoted && text == "AND" {
                    return QueryExpr::And(Vec::new());
                }
                let text = self.merge_relative_date_tokens(text, quoted);
                match self.atom_from_text(&text, quoted) {
                    Some(atom) => QueryExpr::Atom(atom),
                    None => QueryExpr::And(Vec::new()),
                }
            }
            None => QueryExpr::And(Vec::new()),
        }
    }

    /// Allow `date:last week` / `date:this month` without quotes by folding the following word
    /// into the filter token. Quoted `date:"last week"` is handled by the lexer directly.
    fn merge_relative_date_tokens(&mut self, text: String, quoted: bool) -> String {
        if quoted {
            return text;
        }
        let Some((key, value)) = split_keyword(&text) else {
            return text;
        };
        let key_lower = key.to_ascii_lowercase();
        if !matches!(key_lower.as_str(), "date" | "modified" | "created" | "opened") {
            return text;
        }
        let value_lower = value.trim().to_ascii_lowercase();
        if !matches!(value_lower.as_str(), "this" | "last" | "past") {
            return text;
        }
        if let Some(LexToken::Word { text: next, quoted: false }) = self.peek().cloned() {
            let next_lower = next.to_ascii_lowercase();
            if matches!(next_lower.as_str(), "week" | "month" | "year" | "7" | "30") {
                self.next();
                let mut combined = format!("{text} {next}");
                if next_lower == "7" || next_lower == "30" {
                    if let Some(LexToken::Word { text: unit, quoted: false }) = self.peek().cloned() {
                        if unit.eq_ignore_ascii_case("days") {
                            self.next();
                            combined.push(' ');
                            combined.push_str(&unit);
                        }
                    }
                }
                return combined;
            }
        }
        text
    }

    fn atom_from_text(&mut self, text: &str, quoted: bool) -> Option<QueryAtom> {
        if quoted {
            let folded = fold(text);
            let trimmed = folded.trim().to_string();
            if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_alphanumeric() || c == '*') {
                return None;
            }
            return Some(QueryAtom::Phrase(trimmed));
        }
        if let Some((key, value)) = split_keyword(text) {
            let key_lower = key.to_ascii_lowercase();
            let value_trimmed = value.trim();
            if value_trimmed.is_empty() {
                return None;
            }
            if let Some(filter) = self.parse_keyword_filter(&key_lower, value_trimmed) {
                return Some(QueryAtom::Filter(filter));
            }
            if is_known_keyword(&key_lower) {
                // Known keyword with an invalid value (e.g. date:notadate): diagnose and drop.
                return None;
            }
            // Unknown `foo:bar` is treated as plain text.
        }
        let folded = fold(text);
        let trimmed = folded.trim().to_string();
        if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_alphanumeric() || c == '*') {
            None
        } else {
            Some(QueryAtom::Term(trimmed))
        }
    }

    fn parse_keyword_filter(&mut self, key: &str, value: &str) -> Option<QueryFilter> {
        match key {
            "kind" | "type" => Some(parse_kind_filter(value)),
            "ext" | "extension" => Some(QueryFilter::Extension(
                value.trim_start_matches('.').to_ascii_lowercase(),
            )),
            "in" | "folder" | "path" => Some(parse_scope_filter(value)),
            "tag" | "tags" => Some(QueryFilter::Tag(fold(value))),
            "name" | "filename" => Some(QueryFilter::Name(fold(value))),
            "contains" => Some(QueryFilter::Content(fold(value))),
            "title" => Some(QueryFilter::Meta { field: "title".into(), value: fold(value) }),
            "author" | "by" | "artist" => {
                Some(QueryFilter::Meta { field: "author".into(), value: fold(value) })
            }
            "from" => Some(QueryFilter::Meta { field: "from".into(), value: fold(value) }),
            "to" => Some(QueryFilter::Meta { field: "to".into(), value: fold(value) }),
            "keyword" | "keywords" => {
                Some(QueryFilter::Meta { field: "keywords".into(), value: fold(value) })
            }
            "album" => Some(QueryFilter::Meta { field: "album".into(), value: fold(value) }),
            "genre" => Some(QueryFilter::Meta { field: "genre".into(), value: fold(value) }),
            "date" | "modified" | "created" | "opened" => {
                let field = match key {
                    "created" => DateField::Created,
                    "opened" => DateField::Opened,
                    _ => DateField::Modified,
                };
                match parse_date_range(value, &self.now) {
                    Ok(range) => Some(QueryFilter::Date { field, range }),
                    Err(err) => {
                        self.warnings.push(format!("date: {err}"));
                        None
                    }
                }
            }
            "size" => match parse_size_range(value) {
                Ok(range) => Some(QueryFilter::Size(range)),
                Err(err) => {
                    self.warnings.push(format!("size: {err}"));
                    None
                }
            },
            _ => None,
        }
    }
}

/// True for Sift's built-in query filter keywords (`kind:`, `date:`, `size:`, …).
pub fn is_known_keyword(key: &str) -> bool {
    matches!(
        key,
        "kind"
            | "type"
            | "ext"
            | "extension"
            | "in"
            | "folder"
            | "path"
            | "tag"
            | "tags"
            | "name"
            | "filename"
            | "contains"
            | "title"
            | "author"
            | "by"
            | "artist"
            | "from"
            | "to"
            | "keyword"
            | "keywords"
            | "album"
            | "genre"
            | "date"
            | "modified"
            | "created"
            | "opened"
            | "size"
    )
}

/// Split a `key:value` token; returns None when there is no ASCII colon or the key has spaces.
fn split_keyword(token: &str) -> Option<(&str, &str)> {
    let idx = token.find(':')?;
    if idx == 0 {
        return None;
    }
    let key = &token[..idx];
    if !key.chars().all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-') {
        return None;
    }
    Some((key, &token[idx + 1..]))
}

fn parse_kind_filter(value: &str) -> QueryFilter {
    let lower = value.trim().to_ascii_lowercase();
    // Provider categories keep their historical mapping (foundation tests + providers).
    let category = match lower.as_str() {
        "app" | "apps" | "application" | "applications" => Some(ResultCategory::Application),
        "folder" | "folders" => Some(ResultCategory::Folder),
        "setting" | "settings" | "pref" | "prefs" | "preference" | "preferences"
        | "system setting" | "system settings" => Some(ResultCategory::SystemSetting),
        "contact" | "contacts" => Some(ResultCategory::Contact),
        "event" | "events" | "calendar" => Some(ResultCategory::CalendarEvent),
        "note" | "notes" => Some(ResultCategory::Note),
        "clip" | "clipboard" => Some(ResultCategory::Clipboard),
        "quickkey" | "quickkeys" => Some(ResultCategory::QuickKey),
        "command" | "commands" => Some(ResultCategory::Command),
        "snippet" | "snippets" => Some(ResultCategory::Snippet),
        "window" | "windows" => Some(ResultCategory::Window),
        "tab" | "tabs" | "browsertab" => Some(ResultCategory::BrowserTab),
        "reminder" | "reminders" => Some(ResultCategory::Reminder),
        "email" | "emails" | "mail" | "mails" => Some(ResultCategory::Email),
        "message" | "messages" => Some(ResultCategory::Message),
        "web" | "websearch" | "web search" => Some(ResultCategory::WebSearch),
        "stock" | "stocks" => Some(ResultCategory::Stock),
        _ => None,
    };
    if let Some(category) = category {
        return QueryFilter::Category(category);
    }
    // Known concrete file extensions map to extension filters (compatible with `kind:pdf`).
    if crate::kind::kind_for_ext(&lower).is_some() && !is_kind_group_word(&lower) {
        return QueryFilter::Extension(lower);
    }
    if let Some(group) = crate::kind::resolve_kind_group(&lower) {
        if group.len() == 1 {
            return QueryFilter::Kind(group[0].to_string());
        }
        return QueryFilter::Kind(lower);
    }
    QueryFilter::Extension(lower)
}

fn is_kind_group_word(value: &str) -> bool {
    matches!(
        value,
        "image"
            | "images"
            | "picture"
            | "pictures"
            | "photo"
            | "photos"
            | "screenshot"
            | "screenshots"
            | "movie"
            | "movies"
            | "video"
            | "videos"
            | "film"
            | "films"
            | "music"
            | "audio"
            | "song"
            | "songs"
            | "presentation"
            | "presentations"
            | "slides"
            | "slide"
            | "spreadsheet"
            | "spreadsheets"
            | "document"
            | "documents"
            | "doc"
            | "docs"
            | "text"
            | "plaintext"
            | "plain text"
            | "code"
            | "source"
            | "sources"
            | "archive"
            | "archives"
            | "compressed"
            | "font"
            | "fonts"
            | "bookmark"
            | "bookmarks"
    )
}

fn parse_scope_filter(value: &str) -> QueryFilter {
    let trimmed = value.trim().trim_matches('"');
    // Drive/absolute path scope stays as typed (normalized to lowercase, forward slashes unified).
    if trimmed.contains('\\') || trimmed.contains('/') || trimmed.contains(':') {
        let normalized = trimmed.replace('/', "\\").to_ascii_lowercase();
        QueryFilter::Scope(normalized)
    } else {
        QueryFilter::Scope(trimmed.to_ascii_lowercase())
    }
}

// ---------------------------------------------------------------------------------------------
// Date parsing
// ---------------------------------------------------------------------------------------------

fn local_midnight_ms(date: NaiveDate) -> i64 {
    let naive = date.and_hms_opt(0, 0, 0).unwrap();
    let dt = match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt,
        chrono::LocalResult::Ambiguous(a, _) => a,
        chrono::LocalResult::None => {
            // Midnight skipped by DST: use the first valid instant of the day.
            let shifted = date.and_hms_opt(1, 0, 0).unwrap();
            Local.from_local_datetime(&shifted).earliest().unwrap_or_else(|| {
                Local.from_utc_datetime(&naive)
            })
        }
    };
    dt.timestamp_millis()
}

fn next_day(date: NaiveDate) -> NaiveDate {
    date.checked_add_days(Days::new(1)).unwrap_or(date)
}

fn parse_date_range(value: &str, now: &DateTime<Local>) -> Result<DateRange, String> {
    let expr = value.trim();
    if expr.is_empty() {
        return Err("empty date".into());
    }

    if let Some((lhs, rhs)) = expr.split_once("..") {
        let start = if lhs.trim().is_empty() {
            None
        } else {
            Some(parse_date_anchor(lhs.trim(), now)?.0)
        };
        let end = if rhs.trim().is_empty() {
            None
        } else {
            Some(parse_date_anchor(rhs.trim(), now)?.1)
        };
        return Ok(DateRange { start_ms: start, end_ms: end });
    }

    for (prefix, mode) in [(">=", 2), ("<=", 3), (">", 0), ("<", 1), ("=", 2)] {
        if let Some(rest) = expr.strip_prefix(prefix) {
            let rest = rest.trim();
            if rest.is_empty() {
                return Err("missing date after comparison".into());
            }
            let (day_start, day_end) = parse_date_anchor(rest, now)?;
            return Ok(match mode {
                0 => DateRange { start_ms: Some(day_end), end_ms: None }, // >
                1 => DateRange { start_ms: None, end_ms: Some(day_start) }, // <
                _ => DateRange { start_ms: Some(day_start), end_ms: Some(day_end) },
            });
        }
    }

    let (start, end) = parse_date_anchor(expr, now)?;
    Ok(DateRange { start_ms: Some(start), end_ms: Some(end) })
}

/// Resolve a date expression to `[start_ms, end_ms)`.
fn parse_date_anchor(expr: &str, now: &DateTime<Local>) -> Result<(i64, i64), String> {
    let lower = expr.trim().to_ascii_lowercase();
    let today = now.date_naive();
    let weekday_from_monday = today.weekday().num_days_from_monday() as u64;
    let week_start = today.checked_sub_days(Days::new(weekday_from_monday)).unwrap_or(today);
    match lower.as_str() {
        "today" => Ok((local_midnight_ms(today), local_midnight_ms(next_day(today)))),
        "yesterday" => {
            let d = today.checked_sub_days(Days::new(1)).unwrap_or(today);
            Ok((local_midnight_ms(d), local_midnight_ms(today)))
        }
        "tomorrow" => {
            let d = next_day(today);
            Ok((local_midnight_ms(d), local_midnight_ms(next_day(d))))
        }
        "this week" | "thisweek" | "this-week" => {
            let end = week_start.checked_add_days(Days::new(7)).unwrap_or(week_start);
            Ok((local_midnight_ms(week_start), local_midnight_ms(end)))
        }
        "last week" | "lastweek" | "last-week" => {
            let start = week_start.checked_sub_days(Days::new(7)).unwrap_or(week_start);
            Ok((local_midnight_ms(start), local_midnight_ms(week_start)))
        }
        "last 7 days" | "last7days" | "last-7-days" | "past week" | "pastweek" | "past-week" => {
            let start = today.checked_sub_days(Days::new(6)).unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(next_day(today))))
        }
        "last 30 days" | "last30days" | "last-30-days" | "past month" | "pastmonth" => {
            let start = today.checked_sub_days(Days::new(29)).unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(next_day(today))))
        }
        "this month" | "thismonth" | "this-month" => {
            let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
            let end = if today.month() == 12 {
                NaiveDate::from_ymd_opt(today.year() + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(today.year(), today.month() + 1, 1)
            }
            .unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(end)))
        }
        "last month" | "lastmonth" | "last-month" => {
            let (year, month) = if today.month() == 1 {
                (today.year() - 1, 12)
            } else {
                (today.year(), today.month() - 1)
            };
            let start = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today);
            let end = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(end)))
        }
        "this year" | "thisyear" | "this-year" => {
            let start = NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today);
            let end = NaiveDate::from_ymd_opt(today.year() + 1, 1, 1).unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(end)))
        }
        "last year" | "lastyear" | "last-year" => {
            let start = NaiveDate::from_ymd_opt(today.year() - 1, 1, 1).unwrap_or(today);
            let end = NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today);
            Ok((local_midnight_ms(start), local_midnight_ms(end)))
        }
        _ => {
            let date = parse_specific_date(&lower)?;
            Ok((local_midnight_ms(date), local_midnight_ms(next_day(date))))
        }
    }
}

fn parse_specific_date(value: &str) -> Result<NaiveDate, String> {
    let cleaned = value.trim();
    if let Ok(date) = NaiveDate::parse_from_str(cleaned, "%Y-%m-%d") {
        return Ok(date);
    }
    for sep in ['/', '.'] {
        let parts: Vec<&str> = cleaned.split(sep).collect();
        if parts.len() == 3 {
            if let (Ok(day), Ok(month), Ok(year)) = (
                parts[0].trim().parse::<u32>(),
                parts[1].trim().parse::<u32>(),
                parts[2].trim().parse::<i32>(),
            ) {
                let year = if year < 100 { 2000 + year } else { year };
                if let Some(date) = NaiveDate::from_ymd_opt(year, month, day) {
                    return Ok(date);
                }
            }
        }
    }
    Err(format!("unrecognized date '{value}'"))
}

// ---------------------------------------------------------------------------------------------
// Size parsing
// ---------------------------------------------------------------------------------------------

fn parse_size_range(value: &str) -> Result<SizeRange, String> {
    let expr = value.trim();
    if expr.is_empty() {
        return Err("empty size".into());
    }
    if let Some((lhs, rhs)) = expr.split_once("..") {
        let mut range = SizeRange::default();
        if !lhs.trim().is_empty() {
            range.min_bytes = Some(parse_size_bytes(lhs.trim())?);
        }
        if !rhs.trim().is_empty() {
            range.max_bytes = Some(parse_size_bytes(rhs.trim())?);
        }
        return Ok(range);
    }
    for (prefix, kind) in [
        (">=", 0),
        ("<=", 1),
        (">", 2),
        ("<", 3),
        ("=", 4),
    ] {
        if let Some(rest) = expr.strip_prefix(prefix) {
            let bytes = parse_size_bytes(rest.trim())?;
            return Ok(match kind {
                0 => SizeRange { min_bytes: Some(bytes), min_exclusive: false, ..Default::default() },
                1 => SizeRange { max_bytes: Some(bytes), max_exclusive: false, ..Default::default() },
                2 => SizeRange { min_bytes: Some(bytes), min_exclusive: true, ..Default::default() },
                3 => SizeRange { max_bytes: Some(bytes), max_exclusive: true, ..Default::default() },
                _ => SizeRange {
                    min_bytes: Some(bytes),
                    max_bytes: Some(bytes),
                    min_exclusive: false,
                    max_exclusive: false,
                },
            });
        }
    }
    let bytes = parse_size_bytes(expr)?;
    Ok(SizeRange {
        min_bytes: Some(bytes),
        max_bytes: Some(bytes),
        min_exclusive: false,
        max_exclusive: false,
    })
}

fn parse_size_bytes(input: &str) -> Result<u64, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("missing size value".into());
    }
    let split_at = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    let (number, unit) = trimmed.split_at(split_at);
    let number: f64 = number
        .parse()
        .map_err(|_| format!("invalid size number '{input}'"))?;
    if !number.is_finite() || number < 0.0 {
        return Err(format!("invalid size number '{input}'"));
    }
    let multiplier: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" | "byte" | "bytes" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        other => return Err(format!("unknown size unit '{other}'")),
    };
    let bytes = number * multiplier;
    if bytes > u64::MAX as f64 {
        return Err("size overflow".into());
    }
    Ok(bytes.round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_terms_are_lowercased_and_split_on_whitespace() {
        let q = ParsedQuery::parse("  Safari\tWindow   Settings ");
        assert_eq!(q.terms, vec!["safari", "window", "settings"]);
        assert_eq!(q.text, "safari window settings");
        assert!(q.phrases.is_empty());
        assert!(q.filters.is_empty());
        assert!(!q.is_empty());
    }

    #[test]
    fn empty_and_whitespace_queries_are_empty() {
        assert!(ParsedQuery::parse("").is_empty());
        assert!(ParsedQuery::parse("   \t ").is_empty());
        assert!(ParsedQuery::parse("\"\"").is_empty());
    }

    #[test]
    fn quoted_phrases_stay_together() {
        let q = ParsedQuery::parse(r#"annual "Quarter 4 Report" pdf"#);
        assert_eq!(q.terms, vec!["annual", "quarter 4 report", "pdf"]);
        assert_eq!(q.phrases, vec!["quarter 4 report"]);
        assert_eq!(q.text, "annual quarter 4 report pdf");
    }

    #[test]
    fn unterminated_quote_is_tolerated() {
        let q = ParsedQuery::parse(r#"foo "bar baz"#);
        assert_eq!(q.terms, vec!["foo", "bar baz"]);
        assert_eq!(q.phrases, vec!["bar baz"]);
    }

    #[test]
    fn kind_filters_map_to_categories_and_extensions() {
        let q = ParsedQuery::parse("kind:App chrome");
        assert_eq!(q.terms, vec!["chrome"]);
        assert_eq!(q.filters, vec![QueryFilter::Category(ResultCategory::Application)]);

        let q = ParsedQuery::parse("budget KIND:pdf");
        assert_eq!(q.filters, vec![QueryFilter::Extension("pdf".into())]);

        let q = ParsedQuery::parse("type:settings hotkey");
        assert_eq!(q.filters, vec![QueryFilter::Category(ResultCategory::SystemSetting)]);

        let q = ParsedQuery::parse("kind:images");
        assert_eq!(q.filters, vec![QueryFilter::Kind("image".into())]);
        assert!(q.terms.is_empty());
        assert!(!q.is_empty(), "a filter-only query still searches");

        let q = ParsedQuery::parse("kind:document");
        assert_eq!(q.filters, vec![QueryFilter::Kind("document".into())]);
    }

    #[test]
    fn in_scope_filter_is_parsed() {
        let q = ParsedQuery::parse("in:Downloads report");
        assert_eq!(q.terms, vec!["report"]);
        assert_eq!(q.filters, vec![QueryFilter::Scope("downloads".into())]);

        let q = ParsedQuery::parse(r#"in:"C:\Work\Projects" plan"#);
        assert_eq!(
            q.filters,
            vec![QueryFilter::Scope("c:\\work\\projects".into())]
        );
    }

    #[test]
    fn quoted_filter_like_text_is_not_a_filter() {
        let q = ParsedQuery::parse(r#""kind:pdf""#);
        assert_eq!(q.terms, vec!["kind:pdf"]);
        assert!(q.filters.is_empty());
    }

    #[test]
    fn matches_text_requires_every_term() {
        let q = ParsedQuery::parse(r#"proj "final draft""#);
        assert!(q.matches_text("Project Final Draft v2.docx"));
        assert!(!q.matches_text("Project notes.docx"));
        let empty = ParsedQuery::parse("");
        assert!(empty.matches_text("anything"));
    }

    #[test]
    fn boolean_or_not_and_parentheses() {
        let q = ParsedQuery::parse("invoice OR receipt");
        assert_eq!(q.terms, vec!["invoice", "receipt"]);
        assert!(q.matches_text("Receipt from shop"));
        assert!(q.matches_text("Invoice 2026"));
        assert!(!q.matches_text("unrelated"));

        // Standard precedence: NOT > AND > OR, so `a b OR c` == `(a AND b) OR c`.
        let q = ParsedQuery::parse("a b OR c");
        assert!(q.matches_text("a b"));
        assert!(q.matches_text("c"));
        assert!(q.matches_text("b c"));
        assert!(!q.matches_text("a"));
        assert!(!q.matches_text("b"));

        let q = ParsedQuery::parse("(invoice OR receipt) paid");
        assert!(q.matches_text("receipt paid"));
        assert!(!q.matches_text("receipt draft"));

        let q = ParsedQuery::parse("report -draft");
        assert_eq!(q.exclusions, vec!["draft"]);
        assert!(q.matches_text("final report"));
        assert!(!q.matches_text("draft report"));

        let q = ParsedQuery::parse("report NOT draft");
        assert!(!q.matches_text("draft report"));
        assert!(q.matches_text("final report"));

        let q = ParsedQuery::parse("report | memo");
        assert!(q.matches_text("memo"));
    }

    #[test]
    fn quoted_escaped_quotes_and_pipes() {
        let q = ParsedQuery::parse(r#""say \"hi\"""#);
        assert_eq!(q.phrases, vec!["say \"hi\""]);
    }

    #[test]
    fn ext_tag_name_and_content_filters() {
        let q = ParsedQuery::parse("ext:pdf tag:Work name:invoice contains:total");
        assert!(q.filters.contains(&QueryFilter::Extension("pdf".into())));
        assert!(q.filters.contains(&QueryFilter::Tag("work".into())));
        assert!(q.filters.contains(&QueryFilter::Name("invoice".into())));
        assert!(q.filters.contains(&QueryFilter::Content("total".into())));
        assert!(q.terms.is_empty());
    }

    #[test]
    fn metadata_keywords_are_parsed() {
        let q = ParsedQuery::parse("author:John title:Report keyword:q4 from:alice");
        assert!(q.filters.contains(&QueryFilter::Meta { field: "author".into(), value: "john".into() }));
        assert!(q.filters.contains(&QueryFilter::Meta { field: "title".into(), value: "report".into() }));
        assert!(q.filters.contains(&QueryFilter::Meta { field: "keywords".into(), value: "q4".into() }));
        assert!(q.filters.contains(&QueryFilter::Meta { field: "from".into(), value: "alice".into() }));
    }

    #[test]
    fn negated_filters_are_not_in_positive_filters() {
        let q = ParsedQuery::parse("report -kind:pdf");
        assert!(q.filters.is_empty());
        assert!(q.terms.contains(&"report".to_string()));
        // The expression still knows about the negated filter.
        let mut atoms = Vec::new();
        q.expr.collect_atoms(false, &mut atoms);
        assert!(atoms
            .iter()
            .any(|(a, neg)| *neg && matches!(a, QueryAtom::Filter(QueryFilter::Extension(e)) if e == "pdf")));
    }

    #[test]
    fn date_filters_relative_and_specific() {
        let now = Local
            .with_ymd_and_hms(2026, 3, 18, 14, 30, 0)
            .single()
            .expect("test local time");
        let q = ParsedQuery::parse_with_now("date:today report", now);
        let filter = q
            .filters
            .iter()
            .find_map(|f| match f {
                QueryFilter::Date { field: DateField::Modified, range } => Some(range.clone()),
                _ => None,
            })
            .expect("date filter");
        let today = NaiveDate::from_ymd_opt(2026, 3, 18).unwrap();
        assert_eq!(filter.start_ms, Some(local_midnight_ms(today)));
        assert_eq!(filter.end_ms, Some(local_midnight_ms(NaiveDate::from_ymd_opt(2026, 3, 19).unwrap())));
        assert!(filter.contains(local_midnight_ms(today) + 1000));

        let q = ParsedQuery::parse_with_now("date:yesterday", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { range, .. } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.end_ms, Some(local_midnight_ms(today)));

        let q = ParsedQuery::parse_with_now("date:last week", now);
        assert!(!q.filters.is_empty() || !q.warnings.is_empty());

        let q = ParsedQuery::parse_with_now("date:2026-03-10", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { range, .. } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        let d = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        assert_eq!(range.start_ms, Some(local_midnight_ms(d)));
        assert_eq!(range.end_ms, Some(local_midnight_ms(next_day(d))));

        let q = ParsedQuery::parse_with_now("created:>2026-03-10", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { field: DateField::Created, range } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.start_ms, Some(local_midnight_ms(next_day(d))));
        assert_eq!(range.end_ms, None);

        let q = ParsedQuery::parse_with_now("date:2026-03-01..2026-03-10", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { range, .. } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            range.start_ms,
            Some(local_midnight_ms(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()))
        );
        assert_eq!(range.end_ms, Some(local_midnight_ms(next_day(d))));

        let q = ParsedQuery::parse_with_now(r#"date:"last week" invoice"#, now);
        assert!(matches!(q.filters.first(), Some(QueryFilter::Date { .. })));
        assert_eq!(q.terms, vec!["invoice"]);
    }

    #[test]
    fn date_range_boundaries_cover_calendar_weeks() {
        let now = Local.with_ymd_and_hms(2026, 3, 18, 9, 0, 0).single().unwrap(); // Wednesday
        let q = ParsedQuery::parse_with_now("date:this week", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { range, .. } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        let monday = NaiveDate::from_ymd_opt(2026, 3, 16).unwrap();
        let next_monday = NaiveDate::from_ymd_opt(2026, 3, 23).unwrap();
        assert_eq!(range.start_ms, Some(local_midnight_ms(monday)));
        assert_eq!(range.end_ms, Some(local_midnight_ms(next_monday)));

        let q = ParsedQuery::parse_with_now("date:last week", now);
        let range = match &q.filters[0] {
            QueryFilter::Date { range, .. } => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.start_ms, Some(local_midnight_ms(NaiveDate::from_ymd_opt(2026, 3, 9).unwrap())));
        assert_eq!(range.end_ms, Some(local_midnight_ms(monday)));
    }

    #[test]
    fn invalid_date_is_reported_not_treated_as_text() {
        let q = ParsedQuery::parse("date:someday report");
        assert!(q.filters.is_empty());
        assert_eq!(q.terms, vec!["report"]);
        assert!(!q.warnings.is_empty());
    }

    #[test]
    fn size_filters_parse_comparators_ranges_and_units() {
        let q = ParsedQuery::parse("size:>1MB invoice");
        let range = match &q.filters[0] {
            QueryFilter::Size(range) => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.min_bytes, Some(1024 * 1024));
        assert!(range.min_exclusive);
        assert!(range.contains(2 * 1024 * 1024));
        assert!(!range.contains(1024 * 1024));

        let q = ParsedQuery::parse("size:<500KB");
        let range = match &q.filters[0] {
            QueryFilter::Size(range) => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.max_bytes, Some(500 * 1024));
        assert!(range.max_exclusive);
        assert!(range.contains(100));
        assert!(!range.contains(500 * 1024));

        let q = ParsedQuery::parse("size:1MB..5MB");
        let range = match &q.filters[0] {
            QueryFilter::Size(range) => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert!(range.contains(1024 * 1024));
        assert!(range.contains(5 * 1024 * 1024));
        assert!(!range.contains(5 * 1024 * 1024 + 1));

        let q = ParsedQuery::parse("size:>=1.5KB");
        let range = match &q.filters[0] {
            QueryFilter::Size(range) => range.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(range.min_bytes, Some(1536));
        assert!(!range.min_exclusive);

        let q = ParsedQuery::parse("size:banana");
        assert!(q.filters.is_empty());
        assert!(!q.warnings.is_empty());
    }

    #[test]
    fn malformed_non_ascii_input_never_panics() {
        for raw in [
            "中文",
            "🎉+1",
            "🎉",
            "-中文",
            "-🎉",
            "kind:🎉",
            "date:🎉",
            "size:💾",
            "\"unterminated 🎉",
            "a OR 🎉",
            "name:中文",
            "in:下载",
            "tag:工作",
            "C:\\Users\\中文\\report.pdf",
            "🎉:value",
            "kind:",
            "date:",
            "size:",
            "()",
            "NOT",
            "OR OR",
            "((a OR b) AND",
            "\u{0}\u{1}🎉",
        ] {
            let q = ParsedQuery::parse(raw);
            let _ = q.matches_text("中文 report.pdf 🎉");
            let _ = q.is_empty();
        }
        let q = ParsedQuery::parse("中文 报告");
        assert!(!q.terms.is_empty());
        let q = ParsedQuery::parse("🎉+1");
        assert!(!q.is_empty());
    }

    #[test]
    fn wildcard_terms_are_kept() {
        let q = ParsedQuery::parse("inv*2026");
        assert_eq!(q.terms, vec!["inv*2026"]);
        assert!(q.matches_text("invoice-2026.pdf"));
        assert!(!q.matches_text("invoice-2025.pdf"));
    }
}
