//! PDF text + metadata extraction.
//!
//! Tradeoff (documented in `docs/extraction-matrix.md`): `pdf-extract` (MIT, pure Rust on top of
//! `lopdf`) needs no native PDFium binary, works headless/in-process, and tolerates many
//! malformed files. It is weaker on CID/CJK fonts and some encrypted docs; encrypted PDFs are
//! flagged and skipped, and page count is capped by trimming the document before extraction.

use std::path::Path;

use lopdf::{Document, Object};
use serde_json::Value;

use super::{read_capped, ExtractOptions, ExtractStatus, Extraction};
use crate::extract::limits::PDF_MAX_PAGES;

pub fn extract_pdf(path: &Path, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    if !bytes.starts_with(b"%PDF") && !bytes.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Extraction::with_status(ExtractStatus::Unsupported);
    }
    let mut doc: Document = match Document::load_mem(&bytes) {
        Ok(doc) => doc,
        Err(err) => {
            let msg = err.to_string().to_ascii_lowercase();
            if msg.contains("encrypt") || msg.contains("password") {
                return Extraction::with_status(ExtractStatus::Encrypted);
            }
            log::debug!("pdf load failed for {}: {err}", path.display());
            return Extraction::with_status(ExtractStatus::Error);
        }
    };
    if doc.is_encrypted() {
        return Extraction::with_status(ExtractStatus::Encrypted);
    }

    let mut extraction = Extraction::ok();
    read_info(&doc, &mut extraction);
    let pages = doc.get_pages();
    let page_count = pages.len();
    extraction.set_meta("pages", page_count as i64);

    let max_pages = options.pdf_max_pages.clamp(1, PDF_MAX_PAGES);
    let extraction_bytes: Vec<u8> = if page_count > max_pages {
        let remove: Vec<u32> = ((max_pages + 1) as u32..=page_count as u32).collect();
        doc.delete_pages(&remove);
        let mut trimmed = Vec::new();
        match doc.save_to(&mut trimmed) {
            Ok(()) => trimmed,
            Err(_) => bytes.clone(),
        }
    } else {
        bytes.clone()
    };

    let text = match std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&extraction_bytes)) {
        Ok(Ok(text)) => text,
        Ok(Err(err)) => {
            log::debug!("pdf text extraction failed for {}: {err}", path.display());
            String::new()
        }
        Err(_) => {
            log::warn!("pdf-extract panicked for {}", path.display());
            String::new()
        }
    };
    extraction.text = text;
    extraction
}

fn read_info(doc: &Document, extraction: &mut Extraction) {
    let Ok(info_obj) = doc.trailer.get(b"Info") else {
        return;
    };
    let dict = match info_obj {
        Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_dict().ok()),
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    };
    let Some(dict) = dict else {
        return;
    };
    let get = |key: &[u8]| -> Option<String> {
        let obj = dict.get(key).ok()?;
        let resolved = match obj {
            Object::Reference(id) => doc.get_object(*id).ok()?,
            other => other,
        };
        match resolved {
            Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
            Object::Name(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    };
    if let Some(title) = get(b"Title") {
        extraction.title = Some(title.clone());
        extraction.set_meta("title", title);
    }
    if let Some(author) = get(b"Author") {
        extraction.set_meta("author", author);
    }
    if let Some(subject) = get(b"Subject") {
        extraction.set_meta("subject", subject);
    }
    if let Some(keywords) = get(b"Keywords") {
        extraction.set_meta("keywords", keywords);
    }
    if let Some(creator) = get(b"Creator") {
        extraction.set_meta("creator", creator);
    }
    if let Some(producer) = get(b"Producer") {
        extraction.set_meta("producer", producer);
    }
    if let Some(created) = get(b"CreationDate") {
        extraction.set_meta("created", created);
    }
    if let Some(modified) = get(b"ModDate") {
        extraction.set_meta("modified", modified);
    }
    let _: Option<Value> = None;
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn build_pdf(text: &str, pages: usize) -> Vec<u8> {
        let mut objects: Vec<String> = Vec::new();
        let page_ids: Vec<usize> = (0..pages).map(|i| 3 + i * 2).collect();
        // 1 catalog, 2 pages, then page/content pairs, last font, info.
        let font_id = 3 + pages * 2;
        let info_id = font_id + 1;
        let mut kids = String::new();
        for id in &page_ids {
            kids.push_str(&format!("{id} 0 R "));
        }
        objects.push(format!("<< /Type /Catalog /Pages 2 0 R >>"));
        objects.push(format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"));
        for (i, page_id) in page_ids.iter().enumerate() {
            let content_id = page_id + 1;
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_id} 0 R /Resources << /Font << /F1 {font_id} 0 R >> >> >>"
            ));
            let stream = format!("BT /F1 24 Tf 72 720 Td ({text} page {}) Tj ET", i + 1);
            objects.push(format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()));
            // Note: objects pushed in order page_id (3,5,..) then content_id (4,6,..) — indices
            // below map object number -> offset accordingly.
        }
        // Rebuild in object-number order: 1,2 then pairs (page_id, content_id), font, info.
        let mut ordered: Vec<(usize, String)> = Vec::new();
        ordered.push((1, "<< /Type /Catalog /Pages 2 0 R >>".to_string()));
        ordered.push((2, format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>")));
        let _ = objects;
        for (i, page_id) in page_ids.iter().enumerate() {
            let content_id = page_id + 1;
            ordered.push((
                *page_id,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents \
                 PLACEHOLDER 0 R /Resources << /Font << /F1 FONTID 0 R >> >> >>"
                    .to_string(),
            ));
            let stream = format!("BT /F1 24 Tf 72 720 Td ({text} page {}) Tj ET", i + 1);
            ordered.push((
                content_id,
                format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            ));
        }
        ordered.push((
            font_id,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ));
        ordered.push((
            info_id,
            "<< /Title (Test Document) /Author (Jane Doe) /Subject (Testing) >>".to_string(),
        ));
        ordered.sort_by_key(|(id, _)| *id);
        // Fix placeholders now that numbering is known.
        for (id, body) in ordered.iter_mut() {
            let page_index = page_ids.iter().position(|p| p == id);
            if let Some(idx) = page_index {
                let content_id = page_ids[idx] + 1;
                *body = body
                    .replace("PLACEHOLDER", &content_id.to_string())
                    .replace("FONTID", &font_id.to_string());
            }
        }
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets: Vec<usize> = Vec::new();
        for (id, body) in &ordered {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{id} 0 obj\n{body}\nendobj\n"));
        }
        let xref_pos = pdf.len();
        let max_id = info_id;
        pdf.push_str(&format!("xref\n0 {}\n", max_id + 1));
        pdf.push_str("0000000000 65535 f \n");
        for offset in &offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            max_id + 1
        ));
        pdf.into_bytes()
    }

    #[test]
    fn extracts_text_pages_and_info() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.pdf");
        let bytes = build_pdf("Hello Sift", 2);
        fs::write(&p, &bytes).unwrap();
        let out = super::super::extract_path(&p, "pdf", bytes.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok, "{}", out.text);
        assert!(out.text.contains("Hello Sift"), "text was {:?}", out.text);
        assert_eq!(out.metadata.get("pages").and_then(|v| v.as_i64()), Some(2));
        assert_eq!(out.title.as_deref(), Some("Test Document"));
        assert_eq!(out.metadata.get("author").and_then(|v| v.as_str()), Some("Jane Doe"));
    }

    #[test]
    fn page_cap_trims_pages() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("many.pdf");
        let bytes = build_pdf("PageText", 5);
        fs::write(&p, &bytes).unwrap();
        let mut opts = ExtractOptions::default();
        opts.pdf_max_pages = 2;
        let out = super::super::extract_path(&p, "pdf", bytes.len() as u64, &opts);
        assert_eq!(out.status, ExtractStatus::Ok);
        assert!(out.text.contains("page 1"));
        assert!(out.text.contains("page 2"));
        assert!(!out.text.contains("page 3"));
    }

    #[test]
    fn non_pdf_and_corrupt_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fake.pdf");
        fs::write(&p, b"not a pdf").unwrap();
        let out = super::super::extract_path(&p, "pdf", 9, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Unsupported);

        let p2 = dir.path().join("broken.pdf");
        fs::write(&p2, b"%PDF-1.4\nnot really").unwrap();
        let out = super::super::extract_path(&p2, "pdf", 20, &ExtractOptions::default());
        assert!(matches!(out.status, ExtractStatus::Error | ExtractStatus::Ok));
    }
}
