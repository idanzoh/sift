//! Office Open XML (docx/xlsx/pptx) and OpenDocument (odt/ods/odp) extraction using zip + XML
//! streaming. Enforces zip-bomb limits, never extracts to disk, and tolerates malformed entries.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use zip::ZipArchive;

use super::limits;
use super::{decode_xml_bytes, read_capped, ExtractOptions, ExtractStatus, Extraction};

type Archive = ZipArchive<Cursor<Vec<u8>>>;

fn open_zip(path: &Path, options: &ExtractOptions) -> Result<Archive, Extraction> {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(Extraction::with_status(ExtractStatus::TooLarge)),
        Err(_) => return Err(Extraction::with_status(ExtractStatus::Error)),
    };
    // Encrypted OOXML is wrapped in an OLE Compound File (D0 CF 11 E0 ...).
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return Err(Extraction::with_status(ExtractStatus::Encrypted));
    }
    let mut archive = match ZipArchive::new(Cursor::new(bytes)) {
        Ok(archive) => archive,
        Err(zip::result::ZipError::UnsupportedArchive(msg))
            if msg.to_ascii_lowercase().contains("password") || msg.to_ascii_lowercase().contains("encrypt") =>
        {
            return Err(Extraction::with_status(ExtractStatus::Encrypted));
        }
        Err(_) => return Err(Extraction::with_status(ExtractStatus::Unsupported)),
    };
    if archive.len() > options.zip_max_entries.max(limits::ZIP_MAX_ENTRIES) {
        return Err(Extraction::with_status(ExtractStatus::TooLarge));
    }
    let mut total_uncompressed = 0u64;
    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index(i) else {
            continue;
        };
        if entry.encrypted() {
            return Err(Extraction::with_status(ExtractStatus::Encrypted));
        }
        let size = entry.size();
        let compressed = entry.compressed_size();
        if size > 4 * 1024 * 1024 && compressed > 0 && size / compressed > limits::ZIP_MAX_RATIO {
            return Err(Extraction::with_status(ExtractStatus::TooLarge));
        }
        total_uncompressed = total_uncompressed.saturating_add(size);
        if total_uncompressed > options.zip_max_uncompressed.min(limits::ZIP_MAX_UNCOMPRESSED) {
            return Err(Extraction::with_status(ExtractStatus::TooLarge));
        }
    }
    Ok(archive)
}

fn file_names(archive: &mut Archive) -> Vec<String> {
    archive
        .file_names()
        .filter_map(|r| r.ok())
        .map(|c| c.into_owned())
        .collect()
}

fn read_entry(archive: &mut Archive, name: &str, max_bytes: usize) -> Option<String> {
    let entry = archive.by_name(name).ok()?;
    if entry.encrypted() {
        return None;
    }
    let mut bytes = Vec::new();
    entry.take(max_bytes as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > max_bytes {
        return None;
    }
    Some(decode_xml_bytes(&bytes))
}

fn entry_cap(options: &ExtractOptions) -> usize {
    (options.max_text_bytes.saturating_mul(8)).clamp(8 * 1024 * 1024, 64 * 1024 * 1024)
}

fn local_name(e: &BytesStart<'_>) -> String {
    e.local_name().to_string()
}

fn end_name(e: &quick_xml::events::BytesEnd<'_>) -> String {
    e.local_name().to_string()
}

fn attr_value(e: &BytesStart<'_>, key: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = attr.key.local_name().to_string();
        if k.eq_ignore_ascii_case(key) {
            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn text_value(e: &quick_xml::events::BytesText<'_>) -> String {
    let raw = e.xml10_content();
    quick_xml::escape::unescape(&raw)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| raw.into_owned())
}

fn ref_value(e: &quick_xml::events::BytesRef<'_>) -> String {
    let name = e.xml10_content();
    if let Some(value) = quick_xml::escape::resolve_predefined_entity(&name) {
        return value.to_string();
    }
    if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        if let Ok(code) = u32::from_str_radix(hex, 16) {
            if let Some(ch) = char::from_u32(code) {
                return ch.to_string();
            }
        }
    } else if let Some(dec) = name.strip_prefix('#') {
        if let Ok(code) = dec.parse::<u32>() {
            if let Some(ch) = char::from_u32(code) {
                return ch.to_string();
            }
        }
    }
    format!("&{name};")
}

/// Parse a properties XML (docProps/core.xml, app.xml, ODF meta.xml) into a flat map of leaf
/// element local-name -> text. Repeated keys keep the first non-empty value.
fn parse_props(xml: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => stack.push(local_name(&e)),
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Empty(_)) => {}
            Ok(Event::Text(e)) => {
                if let Some(name) = stack.last() {
                    out.entry(name.clone()).or_default().push_str(&text_value(&e));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(name) = stack.last() {
                    out.entry(name.clone()).or_default().push_str(&ref_value(&e));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn apply_props(props: &BTreeMap<String, String>, extraction: &mut Extraction) {
    let map: &[(&str, &str)] = &[
        ("title", "title"),
        ("creator", "author"),
        ("lastModifiedBy", "lastModifiedBy"),
        ("created", "created"),
        ("modified", "modified"),
        ("subject", "subject"),
        ("keywords", "keywords"),
        ("description", "description"),
        ("category", "category"),
        ("Application", "application"),
        ("Company", "company"),
        ("Pages", "pages"),
        ("Words", "words"),
        ("Characters", "characters"),
        ("Slides", "slides"),
        ("TotalTime", "totalTimeMinutes"),
    ];
    for (src, dst) in map {
        if let Some(raw_value) = props.get(*src) {
            let value = &raw_value.trim().to_string();
            if *dst == "title" {
                extraction.title = Some(value.clone());
            }
            if matches!(*dst, "pages" | "words" | "characters" | "slides" | "totalTimeMinutes") {
                if let Ok(n) = value.trim().parse::<i64>() {
                    extraction.set_meta(dst, n);
                    continue;
                }
            }
            extraction.set_meta(dst, value.clone());
        }
    }
}

fn load_props(archive: &mut Archive, cap: usize, extraction: &mut Extraction) {
    let mut merged = BTreeMap::new();
    for name in ["docProps/core.xml", "docProps/app.xml"] {
        if let Some(xml) = read_entry(archive, name, cap) {
            for (k, v) in parse_props(&xml) {
                merged.entry(k).or_insert(v);
            }
        }
    }
    apply_props(&merged, extraction);
}

// ---------------------------------------------------------------------------------------------
// DOCX
// ---------------------------------------------------------------------------------------------

pub fn extract_docx(path: &Path, options: &ExtractOptions) -> Extraction {
    let mut archive = match open_zip(path, options) {
        Ok(a) => a,
        Err(extraction) => return extraction,
    };
    let cap = entry_cap(options);
    let mut extraction = Extraction::ok();
    load_props(&mut archive, cap, &mut extraction);

    let names = file_names(&mut archive);
    let mut xml_parts: Vec<String> = Vec::new();
    if names.iter().any(|n| n == "word/document.xml") {
        if let Some(xml) = read_entry(&mut archive, "word/document.xml", cap) {
            xml_parts.push(xml);
        }
    }
    for prefix in ["word/header", "word/footer", "word/footnotes", "word/endnotes", "word/comments"] {
        let mut matching: Vec<String> = names
            .iter()
            .filter(|n| n.starts_with(prefix) && n.ends_with(".xml"))
            .cloned()
            .collect();
        matching.sort();
        for name in matching {
            if let Some(xml) = read_entry(&mut archive, &name, cap) {
                xml_parts.push(xml);
            }
        }
    }
    let mut text = String::new();
    for xml in &xml_parts {
        extract_word_text(xml, &mut text);
        text.push('\n');
    }
    extraction.text = text;
    extraction
}

fn extract_word_text(xml: &str, out: &mut String) {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut in_text = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name(&e).as_str() {
                "t" => in_text = true,
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                "tc" => out.push('\t'),
                _ => {}
            },
            Ok(Event::Empty(e)) => match local_name(&e).as_str() {
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(e)) => match end_name(&e).as_str() {
                "t" => in_text = false,
                "p" => out.push('\n'),
                "tc" => out.push('\t'),
                "tr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Text(e)) => {
                if in_text {
                    out.push_str(&text_value(&e));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_text {
                    out.push_str(&ref_value(&e));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// XLSX
// ---------------------------------------------------------------------------------------------

pub fn extract_xlsx(path: &Path, options: &ExtractOptions) -> Extraction {
    let mut archive = match open_zip(path, options) {
        Ok(a) => a,
        Err(extraction) => return extraction,
    };
    let cap = entry_cap(options);
    let mut extraction = Extraction::ok();
    load_props(&mut archive, cap, &mut extraction);

    let shared: Vec<String> = read_entry(&mut archive, "xl/sharedStrings.xml", cap)
        .map(|xml| parse_shared_strings(&xml))
        .unwrap_or_default();

    let sheet_names: Vec<String> = read_entry(&mut archive, "xl/workbook.xml", cap)
        .map(|xml| parse_sheet_names(&xml))
        .unwrap_or_default();

    let names = file_names(&mut archive);
    let mut sheets: Vec<(usize, String)> = names
        .iter()
        .filter_map(|n| {
            let rest = n.strip_prefix("xl/worksheets/sheet")?.strip_suffix(".xml")?;
            rest.parse::<usize>().ok().map(|idx| (idx, n.clone()))
        })
        .collect();
    sheets.sort_by_key(|(idx, _)| *idx);

    let mut text = String::new();
    let mut total_cells = 0usize;
    for (idx, name) in sheets.iter().take(limits::XL_MAX_SHEETS) {
        if total_cells >= limits::XL_MAX_CELLS {
            break;
        }
        let Some(xml) = read_entry(&mut archive, name, cap) else {
            continue;
        };
        let sheet_label = sheet_names
            .get(idx.saturating_sub(1))
            .cloned()
            .unwrap_or_else(|| format!("Sheet{}", idx));
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&sheet_label);
        text.push('\n');
        total_cells += extract_sheet_text(&xml, &shared, &mut text, limits::XL_MAX_CELLS.saturating_sub(total_cells));
        if text.len() > options.max_text_bytes.saturating_mul(2) {
            break;
        }
    }
    extraction.text = text;
    extraction
}

fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut current = String::new();
    let mut in_t = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name(&e).as_str() {
                "si" => current.clear(),
                "t" => in_t = true,
                _ => {}
            },
            Ok(Event::End(e)) => match end_name(&e).as_str() {
                "t" => in_t = false,
                "si" => {
                    out.push(std::mem::take(&mut current));
                    if out.len() >= limits::XL_MAX_CELLS {
                        break;
                    }
                }
                _ => {}
            },
            Ok(Event::Text(e)) => {
                if in_t {
                    current.push_str(&text_value(&e));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_t {
                    current.push_str(&ref_value(&e));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_sheet_names(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local_name(&e) == "sheet" {
                    if let Some(name) = attr_value(&e, "name") {
                        out.push(name);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn extract_sheet_text(xml: &str, shared: &[String], out: &mut String, max_cells: usize) -> usize {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cells = 0usize;
    let mut cells_in_row = 0usize;
    let mut cell_type = String::new();
    let mut in_v = false;
    let mut in_t = false;
    let mut in_inline = false;
    let mut value = String::new();
    let mut inline = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name(&e).as_str() {
                "c" => {
                    cell_type = attr_value(&e, "t").unwrap_or_default();
                    value.clear();
                    inline.clear();
                }
                "v" => in_v = true,
                "is" => in_inline = true,
                "t" => in_t = true,
                _ => {}
            },
            Ok(Event::Empty(e)) => {
                if local_name(&e) == "c" {
                    // Empty cell: skip.
                }
            }
            Ok(Event::End(e)) => match end_name(&e).as_str() {
                "v" => in_v = false,
                "t" => in_t = false,
                "is" => in_inline = false,
                "c" => {
                    let resolved = if cell_type == "s" {
                        value
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| shared.get(i))
                            .cloned()
                            .unwrap_or_default()
                    } else if cell_type == "inlineStr" {
                        inline.clone()
                    } else {
                        value.clone()
                    };
                    if !resolved.trim().is_empty() {
                        if cells_in_row > 0 {
                            out.push('\t');
                        }
                        out.push_str(resolved.trim());
                        cells_in_row += 1;
                    }
                    cells += 1;
                }
                "row" => {
                    if cells_in_row > 0 {
                        out.push('\n');
                    }
                    cells_in_row = 0;
                }
                _ => {}
            },
            Ok(Event::Text(e)) => {
                if in_v {
                    value.push_str(&text_value(&e));
                } else if in_inline && in_t {
                    inline.push_str(&text_value(&e));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_v {
                    value.push_str(&ref_value(&e));
                } else if in_inline && in_t {
                    inline.push_str(&ref_value(&e));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
        if cells >= max_cells {
            break;
        }
    }
    cells
}

// ---------------------------------------------------------------------------------------------
// PPTX
// ---------------------------------------------------------------------------------------------

pub fn extract_pptx(path: &Path, options: &ExtractOptions) -> Extraction {
    let mut archive = match open_zip(path, options) {
        Ok(a) => a,
        Err(extraction) => return extraction,
    };
    let cap = entry_cap(options);
    let mut extraction = Extraction::ok();
    load_props(&mut archive, cap, &mut extraction);
    let names = file_names(&mut archive);

    let mut slides: Vec<(usize, String)> = names
        .iter()
        .filter_map(|n| {
            let rest = n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
            rest.parse::<usize>().ok().map(|idx| (idx, n.clone()))
        })
        .collect();
    slides.sort_by_key(|(idx, _)| *idx);
    let mut notes: Vec<(usize, String)> = names
        .iter()
        .filter_map(|n| {
            let rest = n.strip_prefix("ppt/notesSlides/notesSlide")?.strip_suffix(".xml")?;
            rest.parse::<usize>().ok().map(|idx| (idx, n.clone()))
        })
        .collect();
    notes.sort_by_key(|(idx, _)| *idx);

    let mut text = String::new();
    for (idx, name) in slides.iter().take(limits::PPT_MAX_SLIDES) {
        let Some(xml) = read_entry(&mut archive, name, cap) else {
            continue;
        };
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("Slide {idx}\n"));
        extract_drawing_text(&xml, &mut text);
        if text.len() > options.max_text_bytes.saturating_mul(2) {
            break;
        }
    }
    for (_idx, name) in notes.iter().take(limits::PPT_MAX_SLIDES) {
        let Some(xml) = read_entry(&mut archive, name, cap) else {
            continue;
        };
        let mut note = String::new();
        extract_drawing_text(&xml, &mut note);
        let note = note.trim();
        if !note.is_empty() {
            text.push_str("\nNotes\n");
            text.push_str(note);
            text.push('\n');
        }
    }
    extraction.text = text;
    extraction
}

fn extract_drawing_text(xml: &str, out: &mut String) {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut in_t = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name(&e).as_str() {
                "t" => in_t = true,
                "br" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(e)) => match end_name(&e).as_str() {
                "t" => in_t = false,
                "p" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Text(e)) => {
                if in_t {
                    out.push_str(&text_value(&e));
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if in_t {
                    out.push_str(&ref_value(&e));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// OpenDocument (basic text extraction from content.xml + meta.xml)
// ---------------------------------------------------------------------------------------------

pub fn extract_odf(path: &Path, ext: &str, options: &ExtractOptions) -> Extraction {
    let mut archive = match open_zip(path, options) {
        Ok(a) => a,
        Err(extraction) => return extraction,
    };
    let cap = entry_cap(options);
    let mut extraction = Extraction::ok();
    if let Some(xml) = read_entry(&mut archive, "meta.xml", cap) {
        let props = parse_props(&xml);
        if let Some(title) = props.get("title") {
            extraction.title = Some(title.clone());
            extraction.set_meta("title", title.clone());
        }
        if let Some(creator) = props.get("initial-creator").or_else(|| props.get("creator")) {
            extraction.set_meta("author", creator.clone());
        }
        if let Some(keywords) = props.get("keyword") {
            extraction.set_meta("keywords", keywords.clone());
        }
    }
    let Some(xml) = read_entry(&mut archive, "content.xml", cap) else {
        return Extraction::with_status(ExtractStatus::Unsupported);
    };
    let mut text = String::new();
    let mut reader = Reader::from_str(&xml);
    let mut buf = Vec::new();
    let mut paragraph_depth = 0usize;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = local_name(&e);
                if matches!(name.as_str(), "p" | "h" | "table-cell" | "table-row") {
                    paragraph_depth += 1;
                }
                if name == "s" {
                    text.push(' ');
                }
            }
            Ok(Event::Empty(e)) => {
                if local_name(&e) == "s" {
                    text.push(' ');
                }
            }
            Ok(Event::End(e)) => {
                let name = end_name(&e);
                match name.as_str() {
                    "p" | "h" => {
                        text.push('\n');
                        paragraph_depth = paragraph_depth.saturating_sub(1);
                    }
                    "table-cell" => {
                        text.push('\t');
                        paragraph_depth = paragraph_depth.saturating_sub(1);
                    }
                    "table-row" => {
                        text.push('\n');
                        paragraph_depth = paragraph_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let _ = paragraph_depth;
                text.push_str(&text_value(&e));
            }
            Ok(Event::GeneralRef(e)) => {
                text.push_str(&ref_value(&e));
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
        if text.len() > options.max_text_bytes.saturating_mul(2) {
            break;
        }
    }
    let _ = ext;
    extraction.text = text;
    extraction
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn write_zip(path: &Path, entries: &[(&str, &str)]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn docx_extracts_body_headers_and_props() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("report.docx");
        write_zip(
            &p,
            &[
                (
                    "word/document.xml",
                    r#"<w:document xmlns:w="x"><w:body>
                        <w:p><w:r><w:t>Quarterly Report</w:t></w:r><w:r><w:t xml:space="preserve"> summary</w:t></w:r></w:p>
                        <w:p><w:r><w:t>Budget &amp; outlook</w:t></w:r></w:p>
                        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                    </w:body></w:document>"#,
                ),
                (
                    "word/header1.xml",
                    r#"<w:hdr xmlns:w="x"><w:p><w:r><w:t>ACME Corp</w:t></w:r></w:p></w:hdr>"#,
                ),
                (
                    "docProps/core.xml",
                    r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d"><dc:title>Quarterly Report</dc:title><dc:creator>Jane Doe</dc:creator><cp:keywords>q4, finance</cp:keywords></cp:coreProperties>"#,
                ),
                (
                    "docProps/app.xml",
                    r#"<Properties xmlns="x"><Pages>3</Pages><Words>120</Words><Application>Word</Application></Properties>"#,
                ),
            ],
        );
        let out = super::super::extract_path(&p, "docx", fs::metadata(&p).unwrap().len(), &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok, "{out:?}");
        assert!(out.text.contains("Quarterly Report summary"));
        assert!(out.text.contains("Budget & outlook"), "text={:?}", out.text);
        assert!(out.text.contains("A1"));
        assert!(out.text.contains("ACME Corp"));
        assert_eq!(out.title.as_deref(), Some("Quarterly Report"));
        assert_eq!(out.metadata.get("author").and_then(|v| v.as_str()), Some("Jane Doe"));
        assert_eq!(out.metadata.get("pages").and_then(|v| v.as_i64()), Some(3));
        assert!(out.alias_tokens().contains("jane"));
    }

    #[test]
    fn xlsx_extracts_shared_and_inline_strings_and_numbers() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("book.xlsx");
        write_zip(
            &p,
            &[
                (
                    "xl/sharedStrings.xml",
                    r#"<sst xmlns="x"><si><t>Item</t></si><si><r><t>Invo</t></r><r><t>ice</t></r></si></sst>"#,
                ),
                (
                    "xl/workbook.xml",
                    r#"<workbook xmlns="x"><sheets><sheet name="Finances" sheetId="1"/></sheets></workbook>"#,
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet xmlns="x"><sheetData>
                        <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>Total</t></is></c></row>
                        <row r="2"><c r="A2"><v>42</v></c><c r="B2"><v>3.14</v></c></row>
                    </sheetData></worksheet>"#,
                ),
            ],
        );
        let out = super::super::extract_path(&p, "xlsx", fs::metadata(&p).unwrap().len(), &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("Finances"));
        assert!(out.text.contains("Item"));
        assert!(out.text.contains("Invoice"));
        assert!(out.text.contains("Total"));
        assert!(out.text.contains("42"));
        assert!(out.text.contains("3.14"));
    }

    #[test]
    fn pptx_extracts_slides_and_notes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("deck.pptx");
        write_zip(
            &p,
            &[
                (
                    "ppt/slides/slide1.xml",
                    r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><a:p><a:r><a:t>Welcome</a:t></a:r></a:p><a:p><a:r><a:t>Agenda</a:t></a:r></a:p></p:cSld></p:sld>"#,
                ),
                (
                    "ppt/notesSlides/notesSlide1.xml",
                    r#"<p:notes xmlns:p="p" xmlns:a="a"><a:p><a:r><a:t>Remember to smile</a:t></a:r></a:p></p:notes>"#,
                ),
                (
                    "docProps/app.xml",
                    r#"<Properties xmlns="x"><Slides>1</Slides></Properties>"#,
                ),
            ],
        );
        let out = super::super::extract_path(&p, "pptx", fs::metadata(&p).unwrap().len(), &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("Welcome"));
        assert!(out.text.contains("Agenda"));
        assert!(out.text.contains("Remember to smile"));
        assert_eq!(out.metadata.get("slides").and_then(|v| v.as_i64()), Some(1));
    }

    #[test]
    fn odt_extracts_text_and_meta() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.odt");
        write_zip(
            &p,
            &[
                (
                    "content.xml",
                    r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text><text:p>Hello ODF</text:p><text:p>Second line</text:p></office:text></office:body></office:document-content>"#,
                ),
                (
                    "meta.xml",
                    r#"<office:document-meta xmlns:office="o" xmlns:dc="d" xmlns:meta="m"><office:meta><dc:title>Open Doc</dc:title><meta:initial-creator>Ari</meta:initial-creator></office:meta></office:document-meta>"#,
                ),
            ],
        );
        let out = super::super::extract_path(&p, "odt", fs::metadata(&p).unwrap().len(), &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("Hello ODF"));
        assert!(out.text.contains("Second line"));
        assert_eq!(out.title.as_deref(), Some("Open Doc"));
    }

    #[test]
    fn encrypted_or_corrupt_office_is_flagged_not_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("encrypted.docx");
        fs::write(&p, [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0, 0, 0]).unwrap();
        let out = super::super::extract_path(&p, "docx", 12, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Encrypted);

        let p2 = dir.path().join("corrupt.docx");
        fs::write(&p2, b"not a zip file").unwrap();
        let out = super::super::extract_path(&p2, "docx", 14, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Unsupported);
    }

    #[test]
    fn zip_bomb_total_size_limit_is_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bomb.docx");
        let big = "A".repeat(200_000);
        write_zip(&p, &[("word/document.xml", &big)]);
        let mut opts = ExtractOptions::default();
        opts.zip_max_uncompressed = 100_000;
        let out = super::super::extract_path(&p, "docx", fs::metadata(&p).unwrap().len(), &opts);
        assert_eq!(out.status, ExtractStatus::TooLarge);
    }
}
