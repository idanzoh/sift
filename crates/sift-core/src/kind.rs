//! Canonical file-kind registry (parity F-FILE-05 / F-INP-08).
//!
//! Maps extensions to canonical kinds, result categories and content-extraction support, and
//! resolves `kind:` synonyms (groups such as `document`, `audio`, `image`) to canonical kinds.

use crate::model::ResultCategory;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentSupport {
    /// Full text / structured metadata extraction is implemented.
    Supported,
    /// Metadata only (dimensions/tags); no body text.
    MetadataOnly,
    /// Never read file content.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub category: ResultCategory,
    pub content: ContentSupport,
}

pub const KINDS: &[KindInfo] = &[
    KindInfo { id: "application", label: "Application", category: ResultCategory::Application, content: ContentSupport::None },
    KindInfo { id: "bookmark", label: "Bookmark", category: ResultCategory::File, content: ContentSupport::None },
    KindInfo { id: "archive", label: "Archive", category: ResultCategory::File, content: ContentSupport::None },
    KindInfo { id: "code", label: "Code", category: ResultCategory::Document, content: ContentSupport::Supported },
    KindInfo { id: "contact", label: "Contact", category: ResultCategory::Contact, content: ContentSupport::Supported },
    KindInfo { id: "document", label: "Document", category: ResultCategory::Document, content: ContentSupport::Supported },
    KindInfo { id: "email", label: "Email", category: ResultCategory::Email, content: ContentSupport::Supported },
    KindInfo { id: "event", label: "Event", category: ResultCategory::CalendarEvent, content: ContentSupport::Supported },
    KindInfo { id: "font", label: "Font", category: ResultCategory::File, content: ContentSupport::None },
    KindInfo { id: "folder", label: "Folder", category: ResultCategory::Folder, content: ContentSupport::None },
    KindInfo { id: "image", label: "Image", category: ResultCategory::File, content: ContentSupport::MetadataOnly },
    KindInfo { id: "movie", label: "Movie", category: ResultCategory::File, content: ContentSupport::MetadataOnly },
    KindInfo { id: "music", label: "Music", category: ResultCategory::Music, content: ContentSupport::MetadataOnly },
    KindInfo { id: "other", label: "Other", category: ResultCategory::File, content: ContentSupport::None },
    KindInfo { id: "pdf", label: "PDF", category: ResultCategory::Document, content: ContentSupport::Supported },
    KindInfo { id: "presentation", label: "Presentation", category: ResultCategory::Document, content: ContentSupport::Supported },
    KindInfo { id: "spreadsheet", label: "Spreadsheet", category: ResultCategory::Document, content: ContentSupport::Supported },
    KindInfo { id: "text", label: "Text", category: ResultCategory::Document, content: ContentSupport::Supported },
];

pub fn info_for_kind(kind: &str) -> Option<&'static KindInfo> {
    KINDS.iter().find(|k| k.id.eq_ignore_ascii_case(kind))
}

pub fn kind_label(kind: &str) -> &'static str {
    info_for_kind(kind).map(|k| k.label).unwrap_or("File")
}

/// Result category for a filesystem canonical kind.
pub fn category_for_kind(kind: &str) -> ResultCategory {
    info_for_kind(kind).map(|k| k.category).unwrap_or(ResultCategory::File)
}

/// Canonical kind for a lowercase extension (without dot), if the extension is known.
pub fn kind_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        // images
        "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "webp" | "tiff" | "tif" | "heic"
        | "heif" | "avif" | "svg" | "ico" | "psd" | "cr2" | "nef" | "arw" | "dng" | "orf"
        | "rw2" => Some("image"),
        // video
        "mp4" | "m4v" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "flv" | "mpg" | "mpeg"
        | "3gp" => Some("movie"),
        // audio
        "mp3" | "flac" | "m4a" | "m4b" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aiff"
        | "aif" | "wav" | "ape" | "wv" => Some("music"),
        "pdf" => Some("pdf"),
        "ppt" | "pptx" | "pps" | "ppsx" | "odp" | "key" => Some("presentation"),
        "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" | "numbers" => Some("spreadsheet"),
        "doc" | "docx" | "docm" | "odt" | "rtf" | "pages" | "epub" | "tex" => Some("document"),
        "txt" | "text" | "md" | "markdown" | "log" | "rst" | "nfo" => Some("text"),
        "eml" | "msg" | "mht" | "mhtml" => Some("email"),
        "vcf" | "vcard" => Some("contact"),
        "ics" | "ical" => Some("event"),
        "exe" | "lnk" | "appref-ms" | "msi" | "com" | "bat" | "cmd" | "ps1" | "url" => Some("application"),
        "ttf" | "otf" | "ttc" | "woff" | "woff2" | "fon" => Some("font"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "cab" | "iso" | "zst" => Some("archive"),
        // code / config
        "rs" | "py" | "pyw" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "c" | "h" | "cc"
        | "cpp" | "cxx" | "hpp" | "hh" | "cs" | "java" | "kt" | "kts" | "go" | "rb" | "php"
        | "swift" | "m" | "mm" | "sh" | "bash" | "zsh" | "fish" | "pl" | "lua" | "r" | "dart"
        | "scala" | "groovy" | "gradle" | "cmake" | "sql" | "html" | "htm" | "xhtml" | "css"
        | "scss" | "sass" | "less" | "vue" | "svelte" | "json" | "jsonc" | "xml" | "xsd" | "xsl"
        | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "properties" | "env" | "dockerfile"
        | "makefile" | "mk" | "make" | "proto" | "graphql" | "gql" | "asm" | "s" | "vb" | "fs"
        | "fsx" | "clj" | "ex" | "exs" | "erl" | "hrl" | "hs" | "ml" | "mli" | "zig" | "nim"
        | "v" => Some("code"),
        _ => None,
    }
}

pub fn kind_or_other(ext: Option<&str>) -> &'static str {
    ext.and_then(kind_for_ext).unwrap_or("other")
}

pub fn content_support_for_kind(kind: &str) -> ContentSupport {
    info_for_kind(kind).map(|k| k.content).unwrap_or(ContentSupport::None)
}

/// Whether an extension is handled by the content/metadata extractors (used to skip
/// unsupported files quickly and to mark `extract_status`).
pub fn is_extractable_ext(ext: &str) -> bool {
    kind_for_ext(ext).is_some_and(|kind| content_support_for_kind(kind) != ContentSupport::None)
}

/// Resolve a `kind:` value. Returns either a group of canonical kinds (OR-ed) or `None` when the
/// value is not a kind synonym (caller falls back to an extension filter).
pub fn resolve_kind_group(value: &str) -> Option<Vec<&'static str>> {
    let lower = value.trim().to_ascii_lowercase();
    let single = match lower.as_str() {
        "app" | "apps" | "application" | "applications" => return Some(vec!["application"]),
        "contact" | "contacts" => return Some(vec!["contact"]),
        "folder" | "folders" | "directory" | "directories" => return Some(vec!["folder"]),
        "email" | "emails" | "mail" | "mails" | "message" | "messages" => return Some(vec!["email"]),
        "event" | "events" | "calendar" | "calendars" => return Some(vec!["event"]),
        "reminder" | "reminders" => return Some(vec!["event"]),
        "image" | "images" | "picture" | "pictures" | "photo" | "photos" | "screenshot" | "screenshots" => {
            return Some(vec!["image"])
        }
        "movie" | "movies" | "video" | "videos" | "film" | "films" => return Some(vec!["movie"]),
        "music" | "audio" | "song" | "songs" => return Some(vec!["music"]),
        "pdf" | "pdfs" => "pdf",
        "presentation" | "presentations" | "slides" | "slide" => "presentation",
        "spreadsheet" | "spreadsheets" => "spreadsheet",
        "document" | "documents" | "doc" | "docs" => {
            // Parity F-FILE-05: document covers office docs, text and code-like text files.
            return Some(vec!["document", "text", "code"]);
        }
        "text" | "plaintext" | "plain text" => "text",
        "code" | "source" | "sources" => "code",
        "archive" | "archives" | "compressed" => "archive",
        "font" | "fonts" => "font",
        "bookmark" | "bookmarks" => "bookmark",
        "system setting" | "system settings" | "setting" | "settings" | "pref" | "prefs"
        | "preference" | "preferences" => return None,
        _ => return None,
    };
    Some(vec![single])
}

/// True when `kind_filter` matches a concrete canonical `entry_kind`. Accepts either a group
/// value (`document`, `images`, …) or a canonical kind id.
pub fn kind_matches(kind_filter: &str, entry_kind: &str) -> bool {
    if let Some(group) = resolve_kind_group(kind_filter) {
        return group.iter().any(|k| k.eq_ignore_ascii_case(entry_kind));
    }
    kind_filter.eq_ignore_ascii_case(entry_kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_map_to_canonical_kinds() {
        assert_eq!(kind_for_ext("pdf"), Some("pdf"));
        assert_eq!(kind_for_ext("docx"), Some("document"));
        assert_eq!(kind_for_ext("png"), Some("image"));
        assert_eq!(kind_for_ext("mp4"), Some("movie"));
        assert_eq!(kind_for_ext("mp3"), Some("music"));
        assert_eq!(kind_for_ext("xlsx"), Some("spreadsheet"));
        assert_eq!(kind_for_ext("pptx"), Some("presentation"));
        assert_eq!(kind_for_ext("rs"), Some("code"));
        assert_eq!(kind_for_ext("md"), Some("text"));
        assert_eq!(kind_for_ext("unknown-ext"), None);
        assert_eq!(kind_or_other(Some("pdf")), "pdf");
        assert_eq!(kind_or_other(None), "other");
    }

    #[test]
    fn kind_groups_and_synonyms_match() {
        assert!(kind_matches("document", "document"));
        assert!(kind_matches("document", "text"));
        assert!(kind_matches("document", "code"));
        assert!(kind_matches("images", "image"));
        assert!(kind_matches("movie", "movie"));
        assert!(kind_matches("video", "movie"));
        assert!(kind_matches("audio", "music"));
        assert!(kind_matches("pdf", "pdf"));
        assert!(kind_matches("code", "code"));
        assert!(!kind_matches("image", "document"));
    }

    #[test]
    fn category_and_content_support_are_consistent() {
        assert_eq!(category_for_kind("folder"), ResultCategory::Folder);
        assert_eq!(category_for_kind("pdf"), ResultCategory::Document);
        assert_eq!(category_for_kind("email"), ResultCategory::Email);
        assert_eq!(category_for_kind("music"), ResultCategory::Music);
        assert_eq!(category_for_kind("image"), ResultCategory::File);
        assert_eq!(content_support_for_kind("pdf"), ContentSupport::Supported);
        assert_eq!(content_support_for_kind("image"), ContentSupport::MetadataOnly);
        assert_eq!(content_support_for_kind("archive"), ContentSupport::None);
        assert!(is_extractable_ext("docx"));
        assert!(!is_extractable_ext("zip"));
    }
}
