//! Metadata & content extraction dispatcher (parity §4.4).
//!
//! Pure-Rust, bounded, read-only extraction. Every extractor runs inside `catch_unwind` so a
//! malformed file can never take down the indexer. See `docs/extraction-matrix.md` for the format
//! matrix, crate tradeoffs and known limits.

pub mod email;
pub mod limits;
pub mod media;
pub mod ooxml;
pub mod pdf;
pub mod plain;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::IndexingConfig;
use crate::text::filename_tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtractStatus {
    Ok,
    Skipped,
    TooLarge,
    Encrypted,
    Unsupported,
    Timeout,
    Error,
}

impl ExtractStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            ExtractStatus::Ok => "ok",
            ExtractStatus::Skipped => "skipped",
            ExtractStatus::TooLarge => "too_large",
            ExtractStatus::Encrypted => "encrypted",
            ExtractStatus::Unsupported => "unsupported",
            ExtractStatus::Timeout => "timeout",
            ExtractStatus::Error => "error",
        }
    }
}

impl Default for ExtractStatus {
    fn default() -> Self {
        ExtractStatus::Skipped
    }
}

#[derive(Debug, Clone)]
pub struct ExtractOptions {
    /// Files larger than this are not read at all (mark `too_large`).
    pub max_file_bytes: u64,
    /// Maximum extracted text stored/indexed per file.
    pub max_text_bytes: usize,
    pub pdf_max_pages: usize,
    pub zip_max_uncompressed: u64,
    pub zip_max_entries: usize,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            max_file_bytes: limits::DEFAULT_MAX_CONTENT_FILE_MB as u64 * 1024 * 1024,
            max_text_bytes: limits::DEFAULT_MAX_TEXT_KB as usize * 1024,
            pdf_max_pages: limits::PDF_MAX_PAGES,
            zip_max_uncompressed: limits::ZIP_MAX_UNCOMPRESSED,
            zip_max_entries: limits::ZIP_MAX_ENTRIES,
        }
    }
}

impl ExtractOptions {
    pub fn from_indexing(config: &IndexingConfig) -> Self {
        Self {
            max_file_bytes: config.max_content_file_mb as u64 * 1024 * 1024,
            max_text_bytes: config.max_text_kb as usize * 1024,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Extraction {
    pub status: ExtractStatus,
    pub text: String,
    pub metadata: BTreeMap<String, Value>,
    pub tags: Vec<String>,
    pub title: Option<String>,
}

impl Default for Extraction {
    fn default() -> Self {
        Self {
            status: ExtractStatus::Skipped,
            text: String::new(),
            metadata: BTreeMap::new(),
            tags: Vec::new(),
            title: None,
        }
    }
}

impl Extraction {
    pub fn ok() -> Self {
        Self {
            status: ExtractStatus::Ok,
            ..Self::default()
        }
    }

    pub fn with_status(status: ExtractStatus) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    pub fn set_meta(&mut self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        let is_empty = match &value {
            Value::Null => true,
            Value::String(s) => s.trim().is_empty(),
            Value::Array(a) => a.is_empty(),
            _ => false,
        };
        if !is_empty {
            self.metadata.insert(key.to_string(), value);
        }
    }

    pub fn metadata_json(&self) -> String {
        serde_json::to_string(&self.metadata).unwrap_or_else(|_| "{}".into())
    }

    /// Folded, deduplicated tags as a JSON array (`["work","finance"]`).
    pub fn tags_json(&self) -> String {
        let mut tags: Vec<String> = Vec::new();
        for tag in &self.tags {
            let folded = crate::text::fold(tag).trim().to_string();
            if !folded.is_empty() && !tags.contains(&folded) {
                tags.push(folded);
            }
        }
        serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into())
    }

    /// Folded tokens from metadata title/author/tags/keywords used in the names FTS alias column.
    pub fn alias_tokens(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(title) = &self.title {
            parts.push(title.clone());
        }
        for key in ["title", "author", "creator", "artist", "album", "albumArtist", "genre", "from", "to", "subject"] {
            if let Some(Value::String(s)) = self.metadata.get(key) {
                parts.push(s.clone());
            }
        }
        for key in ["keywords", "tags"] {
            if let Some(Value::Array(items)) = self.metadata.get(key) {
                for item in items {
                    if let Some(s) = item.as_str() {
                        parts.push(s.to_string());
                    }
                }
            } else if let Some(Value::String(s)) = self.metadata.get(key) {
                parts.push(s.clone());
            }
        }
        parts.extend(self.tags.iter().cloned());
        let combined = parts.join(" ");
        filename_tokens(&combined).join(" ")
    }

    /// Cap text at a UTF-8 char boundary and clean control characters (keep \n and \t).
    pub fn finalize(mut self, max_text_bytes: usize) -> Self {
        let mut cleaned = String::with_capacity(self.text.len().min(max_text_bytes));
        let mut bytes = 0usize;
        for ch in self.text.chars() {
            let mapped = match ch {
                '\r' => '\n',
                '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' => continue,
                '\u{FFFD}' => ' ',
                other => other,
            };
            let len = mapped.len_utf8();
            if bytes + len > max_text_bytes {
                break;
            }
            // Collapse runs of 3+ newlines to 2.
            if mapped == '\n' {
                let trailing_newlines = cleaned.chars().rev().take_while(|c| *c == '\n').count();
                if trailing_newlines >= 2 {
                    continue;
                }
            }
            cleaned.push(mapped);
            bytes += len;
        }
        self.text = cleaned.trim().to_string();
        if let Some(title) = &self.title {
            let trimmed = title.trim().to_string();
            if !trimmed.is_empty() {
                self.metadata
                    .entry("title".to_string())
                    .or_insert(Value::String(trimmed));
            } else {
                self.title = None;
            }
        }
        self
    }
}

/// Whether the dispatcher has an extractor for this extension. Used by the indexer to decide
/// between enqueueing extraction and marking `unsupported`/`skipped`.
pub fn can_extract_ext(ext: &str) -> bool {
    matches!(
        ext,
        // text / code / config
        "txt" | "text" | "md" | "markdown" | "log" | "rst" | "nfo" | "csv" | "tsv" | "json"
            | "jsonc" | "xml" | "xsd" | "xsl" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf"
            | "properties" | "env" | "tex" | "rs" | "py" | "pyw" | "js" | "jsx" | "mjs" | "cjs"
            | "ts" | "tsx" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "cs" | "java"
            | "kt" | "kts" | "go" | "rb" | "php" | "swift" | "m" | "mm" | "sh" | "bash" | "zsh"
            | "fish" | "pl" | "lua" | "r" | "dart" | "scala" | "groovy" | "gradle" | "cmake"
            | "sql" | "html" | "htm" | "xhtml" | "css" | "scss" | "sass" | "less" | "vue"
            | "svelte" | "proto" | "graphql" | "gql" | "asm" | "s" | "vb" | "fs" | "fsx" | "clj"
            | "ex" | "exs" | "erl" | "hrl" | "hs" | "ml" | "mli" | "zig" | "nim" | "json5"
            // rich text
            | "rtf"
            // office
            | "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "ppsm" | "odt" | "ods" | "odp"
            // pdf
            | "pdf"
            // images (EXIF/dimensions)
            | "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "webp" | "tiff" | "tif"
            | "heic" | "heif" | "avif" | "ico" | "svg" | "psd" | "cr2" | "nef" | "arw" | "dng"
            | "orf" | "rw2"
            // audio
            | "mp3" | "flac" | "m4a" | "m4b" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aiff"
            | "aif" | "wav" | "ape" | "wv"
            // video
            | "mp4" | "m4v" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "flv" | "mpg" | "mpeg"
            | "3gp"
            // email / contacts / calendar
            | "eml" | "mht" | "mhtml" | "vcf" | "vcard" | "ics" | "ical"
    )
}

/// Extract metadata/text from `path`. Never writes to the file; all reads are capped.
pub fn extract_path(path: &Path, ext: &str, size: u64, options: &ExtractOptions) -> Extraction {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    if !can_extract_ext(&ext) {
        return Extraction::with_status(ExtractStatus::Unsupported);
    }
    if size > options.max_file_bytes {
        return Extraction::with_status(ExtractStatus::TooLarge);
    }
    let result = catch_unwind(AssertUnwindSafe(|| dispatch(path, &ext, options)));
    let extraction = match result {
        Ok(extraction) => extraction,
        Err(_) => {
            log::warn!("extractor panicked for {}", path.display());
            Extraction::with_status(ExtractStatus::Error)
        }
    };
    extraction.finalize(options.max_text_bytes)
}

fn dispatch(path: &Path, ext: &str, options: &ExtractOptions) -> Extraction {
    match ext {
        // images
        "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "webp" | "tiff" | "tif" | "heic"
        | "heif" | "avif" | "ico" | "psd" | "cr2" | "nef" | "arw" | "dng" | "orf" | "rw2" => {
            media::extract_image(path, options)
        }
        "svg" => plain::extract_plain(path, "svg", options),
        // audio
        "mp3" | "flac" | "m4a" | "m4b" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aiff"
        | "aif" | "wav" | "ape" | "wv" => media::extract_audio(path, options),
        // video
        "mp4" | "m4v" | "mov" => media::extract_mp4_video(path, options),
        "mkv" | "avi" | "wmv" | "webm" | "flv" | "mpg" | "mpeg" | "3gp" | "ts" => {
            Extraction::with_status(ExtractStatus::Unsupported)
        }
        // office
        "docx" | "docm" => ooxml::extract_docx(path, options),
        "xlsx" | "xlsm" => ooxml::extract_xlsx(path, options),
        "pptx" | "ppsm" => ooxml::extract_pptx(path, options),
        "odt" | "ods" | "odp" => ooxml::extract_odf(path, ext, options),
        // pdf
        "pdf" => pdf::extract_pdf(path, options),
        // rtf
        "rtf" => plain::extract_rtf(path, options),
        // html
        "html" | "htm" | "xhtml" => plain::extract_html_file(path, options),
        // email / vcf / ics
        "eml" | "mht" | "mhtml" => email::extract_eml(path, options),
        "vcf" | "vcard" | "ics" | "ical" => plain::extract_plain(path, "txt", options),
        // everything else in the text/code set
        _ => plain::extract_plain(path, ext, options),
    }
}

/// Read at most `max_bytes` from a file. Returns `Ok(None)` when the file exceeds the cap.
pub(crate) fn read_capped(path: &Path, max_bytes: u64) -> std::io::Result<Option<Vec<u8>>> {
    let file = File::open(path)?;
    let mut limited = file.take(max_bytes.saturating_add(1));
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        Ok(None)
    } else {
        Ok(Some(bytes))
    }
}

/// Decode text bytes honoring a UTF-8/UTF-16 BOM, rejecting obvious binary content (NUL bytes
/// in the first 8 KiB without a UTF-16 BOM), and falling back to charset detection.
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let encoding = encoding_rs::UTF_16LE;
        let (cow, _, _) = encoding.decode(&bytes[2..]);
        return Some(cow.into_owned());
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let encoding = encoding_rs::UTF_16BE;
        let (cow, _, _) = encoding.decode(&bytes[2..]);
        return Some(cow.into_owned());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) {
        return None;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_string());
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, chardetng::Utf8Detection::Allow);
    let (cow, _, _) = encoding.decode(bytes);
    Some(cow.into_owned())
}

/// Decode XML/HTML bytes (UTF-8 with optional BOM, UTF-16 with BOM, or lossy UTF-8).
pub(crate) fn decode_xml_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        if let Some(text) = decode_text(bytes) {
            return text;
        }
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn decode_text_handles_utf8_utf16_and_binary() {
        assert_eq!(decode_text(b"hello").unwrap(), "hello");
        assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF, b'h', b'i']).unwrap(), "hi");
        let utf16: Vec<u8> = [0xFF, 0xFE, b'h', 0, b'i', 0].to_vec();
        assert_eq!(decode_text(&utf16).unwrap(), "hi");
        assert!(decode_text(&[0, 1, 2, 3, 0, 0]).is_none());
        assert_eq!(decode_text(b"").unwrap(), "");
    }

    #[test]
    fn finalize_caps_bytes_on_char_boundary() {
        let mut ex = Extraction::ok();
        ex.text = "héllo wörld".repeat(20);
        let out = ex.finalize(11);
        assert!(out.text.len() <= 11);
        assert!(std::str::from_utf8(out.text.as_bytes()).is_ok());
    }

    #[test]
    fn too_large_and_unsupported_statuses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.txt");
        fs::write(&path, b"hello").unwrap();
        let mut opts = ExtractOptions::default();
        opts.max_file_bytes = 2;
        let out = extract_path(&path, "txt", 5, &opts);
        assert_eq!(out.status, ExtractStatus::TooLarge);
        let out = extract_path(&path, "zip", 5, &opts);
        assert_eq!(out.status, ExtractStatus::Unsupported);
    }

    #[test]
    fn tags_and_aliases_are_folded() {
        let mut ex = Extraction::ok();
        ex.tags = vec!["Work".into(), "work".into(), "Fínance".into()];
        ex.set_meta("title", "Quarterly Report");
        ex.set_meta("author", "Jane Doe");
        ex.set_meta("keywords", serde_json::json!(["q4", "budget"]));
        assert_eq!(ex.tags_json(), r#"["work","finance"]"#);
        let aliases = ex.alias_tokens();
        assert!(aliases.contains("quarterly"));
        assert!(aliases.contains("jane"));
        assert!(aliases.contains("q4"));
        assert!(aliases.contains("work"));
    }
}
