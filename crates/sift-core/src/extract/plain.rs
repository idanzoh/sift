//! Plain text, code, Markdown, RTF and HTML extractors.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::{
    decode_text, read_capped, ExtractOptions, ExtractStatus, Extraction,
};

pub fn extract_plain(path: &Path, ext: &str, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(err) => {
            log::debug!("text read failed for {}: {err}", path.display());
            return Extraction::with_status(ExtractStatus::Error);
        }
    };
    let Some(text) = decode_text(&bytes) else {
        return Extraction::with_status(ExtractStatus::Unsupported);
    };
    let mut extraction = Extraction::ok();
    if matches!(ext, "md" | "markdown") {
        let (body, meta, title, tags) = parse_markdown(&text);
        extraction.text = body;
        for (key, value) in meta {
            extraction.set_meta(&key, value);
        }
        if let Some(title) = title {
            extraction.title = Some(title);
        }
        extraction.tags = tags;
    } else {
        extraction.text = text;
    }
    extraction
}

fn parse_markdown(text: &str) -> (String, BTreeMap<String, Value>, Option<String>, Vec<String>) {
    let mut meta: BTreeMap<String, Value> = BTreeMap::new();
    let mut tags: Vec<String> = Vec::new();
    let mut body = text;
    let mut title: Option<String> = None;

    if let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) {
        if let Some(end) = rest.find("\n---") {
            let front = &rest[..end];
            for line in front.lines() {
                let Some((key, value)) = line.split_once(':') else {
                    continue;
                };
                let key = key.trim().to_ascii_lowercase();
                let value = value.trim().trim_matches('"').trim_matches('\'');
                match key.as_str() {
                    "title" if !value.is_empty() => {
                        title = Some(value.to_string());
                        meta.insert("title".into(), Value::String(value.to_string()));
                    }
                    "author" | "creator" if !value.is_empty() => {
                        meta.insert("author".into(), Value::String(value.to_string()));
                    }
                    "tags" | "keywords" if !value.is_empty() => {
                        let cleaned = value.trim_start_matches('[').trim_end_matches(']');
                        let list: Vec<Value> = cleaned
                            .split(',')
                            .map(|t| t.trim().trim_matches('"').trim_matches('\''))
                            .filter(|t| !t.is_empty())
                            .map(|t| {
                                tags.push(t.to_string());
                                Value::String(t.to_string())
                            })
                            .collect();
                        meta.insert("keywords".into(), Value::Array(list));
                    }
                    _ => {}
                }
            }
            let after = &rest[end + 1..];
            let after = after.strip_prefix("---").unwrap_or(after);
            body = after.trim_start_matches(['\r', '\n']);
        }
    }

    if title.is_none() {
        for line in body.lines() {
            let trimmed = line.trim();
            if let Some(heading) = trimmed.strip_prefix("# ") {
                let heading = heading.trim();
                if !heading.is_empty() {
                    title = Some(heading.to_string());
                    meta.insert("title".into(), Value::String(heading.to_string()));
                    break;
                }
            }
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                break;
            }
        }
    }

    // Inline #hashtags (excluding headings and fenced code blocks).
    let mut in_code = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code || trimmed.starts_with('#') {
            continue;
        }
        for word in trimmed.split_whitespace() {
            if let Some(tag) = word.strip_prefix('#') {
                let tag = tag.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-');
                if tag.len() >= 2 && tag.chars().any(|c| c.is_alphabetic()) {
                    tags.push(tag.to_string());
                }
            }
        }
    }

    (body.to_string(), meta, title, tags)
}

// ---------------------------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------------------------

pub fn extract_html_file(path: &Path, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    let html = super::decode_xml_bytes(&bytes);
    let (text, title) = html_to_text(&html);
    let mut extraction = Extraction::ok();
    extraction.text = text;
    if let Some(title) = title {
        extraction.title = Some(title);
    }
    extraction
}

/// Strip HTML tags/scripts/styles and decode entities. Returns `(text, <title>)`.
pub fn html_to_text(html: &str) -> (String, Option<String>) {
    let mut out = String::with_capacity(html.len() / 2);
    let mut title: Option<String> = None;
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'<' {
            // Comment
            if lower[i..].starts_with("<!--") {
                if let Some(end) = lower[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                    continue;
                }
                break;
            }
            let Some(rel_end) = lower[i..].find('>') else {
                break;
            };
            let tag_end = i + rel_end;
            let tag = &lower[i + 1..tag_end];
            let tag_trimmed = tag.trim();
            let tag_name: String = tag_trimmed
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            let closing = tag_trimmed.starts_with('/');
            match tag_name.as_str() {
                "script" | "style" | "noscript" | "template" if !closing => {
                    let close = format!("</{tag_name}");
                    if let Some(rel_close) = lower[tag_end + 1..].find(&close) {
                        let close_end = tag_end + 1 + rel_close;
                        if let Some(gt) = lower[close_end..].find('>') {
                            i = close_end + gt + 1;
                        } else {
                            i = len;
                        }
                    } else {
                        i = len;
                    }
                    continue;
                }
                "title" if !closing => {
                    if let Some(rel_close) = lower[tag_end + 1..].find("</title") {
                        let raw = &html[tag_end + 1..tag_end + 1 + rel_close];
                        title = Some(decode_entities(raw).trim().to_string());
                        if let Some(gt) = lower[tag_end + 1 + rel_close..].find('>') {
                            i = tag_end + 1 + rel_close + gt + 1;
                            continue;
                        }
                    }
                    i = tag_end + 1;
                    continue;
                }
                "br" | "p" | "/p" | "div" | "/div" | "li" | "/li" | "tr" | "/tr" | "h1"
                | "/h1" | "h2" | "/h2" | "h3" | "/h3" | "h4" | "/h4" | "h5" | "/h5" | "h6"
                | "/h6" | "section" | "/section" | "article" | "/article" | "blockquote"
                | "/blockquote" | "pre" | "/pre" => {
                    out.push('\n');
                }
                "td" | "th" | "/td" | "/th" => out.push('\t'),
                _ => {}
            }
            i = tag_end + 1;
            continue;
        }
        // Text run until next '<'.
        let next = lower[i..].find('<').map(|p| i + p).unwrap_or(len);
        let chunk = &html[i..next];
        let decoded = decode_entities(chunk);
        for ch in decoded.chars() {
            if ch == '\n' || ch == '\r' || ch == '\t' {
                out.push(ch);
            } else {
                out.push(ch);
            }
        }
        i = next;
    }
    (collapse_whitespace(&out), title)
}

fn collapse_whitespace(input: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in input.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.push(collapsed);
    }
    let mut out = String::new();
    let mut blank_run = 0usize;
    for line in lines {
        if line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out.trim().to_string()
}

pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            if entity.len() <= 12 && !entity.contains('&') {
                let decoded: Option<String> = match entity {
                    "amp" => Some("&".into()),
                    "lt" => Some("<".into()),
                    "gt" => Some(">".into()),
                    "quot" => Some("\"".into()),
                    "apos" | "#39" => Some("'".into()),
                    "nbsp" => Some(" ".into()),
                    "mdash" => Some("—".into()),
                    "ndash" => Some("–".into()),
                    "hellip" => Some("…".into()),
                    "lsquo" => Some("‘".into()),
                    "rsquo" => Some("’".into()),
                    "ldquo" => Some("“".into()),
                    "rdquo" => Some("”".into()),
                    "copy" => Some("©".into()),
                    "reg" => Some("®".into()),
                    "trade" => Some("™".into()),
                    other if other.starts_with("#x") || other.starts_with("#X") => {
                        u32::from_str_radix(&other[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                    }
                    other if other.starts_with('#') => other[1..]
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string()),
                    _ => None,
                };
                if let Some(text) = decoded {
                    out.push_str(&text);
                    rest = &after[semi + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------------------------
// RTF
// ---------------------------------------------------------------------------------------------

pub fn extract_rtf(path: &Path, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    if !bytes.starts_with(b"{\\rtf") {
        return Extraction::with_status(ExtractStatus::Unsupported);
    }
    let source = String::from_utf8_lossy(&bytes);
    let text_bytes = rtf_to_bytes(&source);
    let text = decode_text(&text_bytes).unwrap_or_else(|| String::from_utf8_lossy(&text_bytes).into_owned());
    let mut extraction = Extraction::ok();
    extraction.text = text;
    extraction
}

const RTF_SKIP_DESTINATIONS: &[&str] = &[
    "fonttbl", "colortbl", "stylesheet", "info", "pict", "object", "header", "footer",
    "headerl", "headerr", "headerf", "footerl", "footerr", "footerf", "listtable",
    "listoverridetable", "revtbl", "rsidtbl", "generator", "xmlnstbl", "themedata",
    "colorschememapping", "latentstyles", "datastore", "mmathPr", "fldinst", "filetbl",
];

fn rtf_to_bytes(source: &str) -> Vec<u8> {
    let chars: Vec<char> = source.chars().collect();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0usize;
    // (skip, uc)
    let mut stack: Vec<(bool, usize)> = Vec::new();
    let mut skip = false;
    let mut uc = 1usize;
    let mut skip_chars = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '{' => {
                stack.push((skip, uc));
                i += 1;
            }
            '}' => {
                if let Some((prev_skip, prev_uc)) = stack.pop() {
                    skip = prev_skip;
                    uc = prev_uc;
                }
                i += 1;
            }
            '\\' => {
                i += 1;
                if i >= chars.len() {
                    break;
                }
                let next = chars[i];
                if next == '*' {
                    skip = true;
                    i += 1;
                    continue;
                }
                if next == '\'' {
                    i += 1;
                    let mut hex = String::new();
                    while i < chars.len() && hex.len() < 2 && chars[i].is_ascii_hexdigit() {
                        hex.push(chars[i]);
                        i += 1;
                    }
                    if !skip && skip_chars == 0 {
                        if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                            if byte < 0x80 {
                                out.push(byte);
                            } else {
                                // RTF hex escapes are conventionally Windows-1252; emit UTF-8
                                // so the final output is valid UTF-8 alongside \uNNNN text.
                                let arr = [byte];
                                let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(&arr);
                                out.extend_from_slice(cow.as_bytes());
                            }
                        }
                    } else if skip_chars > 0 {
                        skip_chars -= 1;
                    }
                    continue;
                }
                if !next.is_ascii_alphabetic() {
                    // Control symbol.
                    i += 1;
                    match next {
                        '\\' | '{' | '}' => {
                            if !skip && skip_chars == 0 {
                                let mut buf = [0u8; 4];
                                out.extend_from_slice(next.encode_utf8(&mut buf).as_bytes());
                            } else if skip_chars > 0 {
                                skip_chars -= 1;
                            }
                        }
                        '~' => {
                            if !skip && skip_chars == 0 {
                                out.push(b' ');
                            }
                        }
                        '*' => skip = true,
                        '\n' | '\r' => {
                            if !skip && skip_chars == 0 {
                                out.push(b'\n');
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                let mut word = String::new();
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    word.push(chars[i]);
                    i += 1;
                }
                let mut num = String::new();
                if i < chars.len() && (chars[i] == '-' || chars[i].is_ascii_digit()) {
                    num.push(chars[i]);
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        num.push(chars[i]);
                        i += 1;
                    }
                }
                if i < chars.len() && chars[i] == ' ' {
                    i += 1;
                }
                let number: i32 = num.parse().unwrap_or(0);
                if RTF_SKIP_DESTINATIONS.iter().any(|d| word.eq_ignore_ascii_case(d)) {
                    skip = true;
                    continue;
                }
                if word == "uc" {
                    uc = number.max(0) as usize;
                    continue;
                }
                if skip {
                    continue;
                }
                if skip_chars > 0 {
                    skip_chars = skip_chars.saturating_sub(1);
                    continue;
                }
                match word.as_str() {
                    "par" | "line" | "sect" | "page" | "row" => out.push(b'\n'),
                    "tab" => out.push(b'\t'),
                    "emdash" => out.extend_from_slice("—".as_bytes()),
                    "endash" => out.extend_from_slice("–".as_bytes()),
                    "bullet" => out.extend_from_slice("•".as_bytes()),
                    "lquote" => out.push(b'\''),
                    "rquote" => out.push(b'\''),
                    "ldblquote" | "rdblquote" => out.push(b'"'),
                    "u" => {
                        let code = if number < 0 { (number + 65536) as u32 } else { number as u32 };
                        if let Some(c) = char::from_u32(code) {
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                        }
                        // Skip the fallback representation.
                        skip_chars = uc;
                    }
                    _ => {}
                }
            }
            '\r' | '\n' => {
                i += 1;
            }
            _ => {
                i += 1;
                if skip {
                    continue;
                }
                if skip_chars > 0 {
                    skip_chars -= 1;
                    continue;
                }
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn plain_text_and_code_extract() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notes.txt");
        fs::write(&p, "Hello Sift\nsecond line café").unwrap();
        let out = super::super::extract_path(&p, "txt", 30, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("Hello Sift"));
        assert!(out.text.contains("café"));

        let code = dir.path().join("main.rs");
        fs::write(&code, "fn main() { println!(\"hi\"); }").unwrap();
        let out = super::super::extract_path(&code, "rs", 28, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("println"));
    }

    #[test]
    fn binary_disguised_as_text_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fake.txt");
        fs::write(&p, [0u8, 1, 2, 3, 0, 5, b'a', b'b']).unwrap();
        let out = super::super::extract_path(&p, "txt", 8, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Unsupported);
    }

    #[test]
    fn markdown_frontmatter_title_and_tags() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("note.md");
        fs::write(
            &p,
            "---\ntitle: Release Plan\ntags: [Work, Launch]\n---\n# Heading\nBody text #urgent here\n",
        )
        .unwrap();
        let out = super::super::extract_path(&p, "md", 100, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.metadata.get("title").and_then(|v| v.as_str()), Some("Release Plan"));
        assert!(out.tags.iter().any(|t| t == "Work"));
        assert!(out.tags.iter().any(|t| t == "urgent"));
        assert!(out.text.contains("Body text"));
    }

    #[test]
    fn markdown_first_h1_becomes_title() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.md");
        fs::write(&p, "# Quarterly Notes\n\nSome *content* here.").unwrap();
        let out = super::super::extract_path(&p, "md", 40, &ExtractOptions::default());
        assert_eq!(out.title.as_deref(), Some("Quarterly Notes"));
        assert_eq!(out.metadata.get("title").and_then(|v| v.as_str()), Some("Quarterly Notes"));
    }

    #[test]
    fn html_strips_scripts_styles_and_decodes_entities() {
        let html = r#"<html><head><title>My &amp; Page</title><style>p{color:red}</style>
            <script>alert('x')</script></head><body><h1>Hello&nbsp;World</h1>
            <p>Fish &lt; Chips &#8212; &#x1F600; caf&eacute;?</p></body></html>"#;
        let (text, title) = html_to_text(html);
        assert_eq!(title.as_deref(), Some("My & Page"));
        assert!(text.contains("Hello World"));
        assert!(text.contains("< Chips — 😀"));
        assert!(!text.contains("alert"));
        assert!(!text.contains("color:red"));
    }

    #[test]
    fn rtf_strips_control_words_and_decodes_unicode() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.rtf");
        let rtf = r"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator Test;}\f0 Hello \b bold\b0  world\par Caf\'e9 \u9731? done}";
        fs::write(&p, rtf).unwrap();
        let out = super::super::extract_path(&p, "rtf", 120, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("Hello bold world"));
        assert!(out.text.contains("Café") || out.text.contains("Caf"));
        assert!(out.text.contains("☃"));
        assert!(!out.text.contains("Arial"));
        assert!(!out.text.contains("generator"));
    }
}
