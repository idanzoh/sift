//! EML (RFC 822 / MIME) metadata and body extraction.

use std::path::Path;

use mailparse::{DispositionType, MailHeaderMap, ParsedMail};
use serde_json::Value;

use super::limits;
use super::plain::html_to_text;
use super::{read_capped, ExtractOptions, ExtractStatus, Extraction};

pub fn extract_eml(path: &Path, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    let mail = match mailparse::parse_mail(&bytes) {
        Ok(mail) => mail,
        Err(err) => {
            log::debug!("eml parse failed for {}: {err}", path.display());
            return Extraction::with_status(ExtractStatus::Unsupported);
        }
    };
    let mut extraction = Extraction::ok();
    if let Some(from) = mail.headers.get_first_value("From") {
        extraction.set_meta("from", from.trim().to_string());
    }
    if let Some(to) = mail.headers.get_first_value("To") {
        extraction.set_meta("to", to.trim().to_string());
    }
    if let Some(cc) = mail.headers.get_first_value("Cc") {
        extraction.set_meta("cc", cc.trim().to_string());
    }
    if let Some(subject) = mail.headers.get_first_value("Subject") {
        let subject = subject.trim().to_string();
        if !subject.is_empty() {
            extraction.title = Some(subject.clone());
            extraction.set_meta("title", subject);
        }
    }
    if let Some(date) = mail.headers.get_first_value("Date") {
        extraction.set_meta("date", date.trim().to_string());
    }
    if let Some(message_id) = mail.headers.get_first_value("Message-ID") {
        extraction.set_meta("messageId", message_id.trim().to_string());
    }

    let max_chars = options.max_text_bytes.saturating_mul(2);
    let mut plain_text = String::new();
    let mut html_text = String::new();
    let mut attachments: Vec<Value> = Vec::new();
    let mut counter = PartCounter::default();
    collect_parts(
        &mail,
        0,
        &mut counter,
        &mut plain_text,
        &mut html_text,
        &mut attachments,
        max_chars,
    );
    if !attachments.is_empty() {
        extraction.set_meta("attachmentCount", attachments.len() as i64);
        extraction.set_meta("attachmentNames", Value::Array(attachments));
    }
    extraction.text = if plain_text.trim().is_empty() {
        html_text
    } else if html_text.trim().is_empty() {
        plain_text
    } else {
        format!("{plain_text}\n{html_text}")
    };
    extraction
}

#[derive(Default)]
struct PartCounter {
    parts: usize,
}

fn collect_parts(
    part: &ParsedMail<'_>,
    depth: usize,
    counter: &mut PartCounter,
    plain_text: &mut String,
    html_text: &mut String,
    attachments: &mut Vec<Value>,
    max_chars: usize,
) {
    if depth > limits::EML_MAX_DEPTH || counter.parts >= limits::EML_MAX_PARTS {
        return;
    }
    counter.parts += 1;
    let mime = part.ctype.mimetype.to_ascii_lowercase();
    let disposition = part.get_content_disposition();
    let filename = disposition
        .params
        .get("filename")
        .or_else(|| part.ctype.params.get("name"))
        .cloned();
    let is_attachment =
        disposition.disposition == DispositionType::Attachment || filename.is_some();

    if is_attachment {
        if let Some(name) = filename.clone() {
            attachments.push(Value::String(name.clone()));
            // Index small plain-text attachments inline; binary/office/pdf attachments are
            // listed by name only (see docs/extraction-matrix.md).
            let lower = name.to_ascii_lowercase();
            let is_text = mime == "text/plain"
                || mime == "text/csv"
                || mime == "text/markdown"
                || ["txt", "csv", "tsv", "md", "markdown", "json", "log"]
                    .iter()
                    .any(|ext| lower.ends_with(&format!(".{ext}")));
            if is_text && plain_text.len() + html_text.len() < max_chars {
                if let Ok(body) = part.get_body() {
                    if body.len() <= 256 * 1024 {
                        plain_text.push('\n');
                        plain_text.push_str(&body);
                    }
                }
            }
        }
        return;
    }

    if mime == "multipart/*" || mime.starts_with("multipart/") || !part.subparts.is_empty() {
        for sub in &part.subparts {
            collect_parts(sub, depth + 1, counter, plain_text, html_text, attachments, max_chars);
        }
        return;
    }

    match mime.as_str() {
        "text/plain" => {
            if plain_text.len() < max_chars {
                if let Ok(body) = part.get_body() {
                    plain_text.push('\n');
                    plain_text.push_str(&body);
                }
            }
        }
        "text/html" | "application/xhtml+xml" => {
            if html_text.len() < max_chars {
                if let Ok(body) = part.get_body() {
                    let (text, _) = html_to_text(&body);
                    html_text.push('\n');
                    html_text.push_str(&text);
                }
            }
        }
        "message/rfc822" => {
            for sub in &part.subparts {
                collect_parts(sub, depth + 1, counter, plain_text, html_text, attachments, max_chars);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn eml_headers_body_and_attachment_names() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("mail.eml");
        let eml = concat!(
            "From: Alice <alice@example.com>\r\n",
            "To: Bob <bob@example.com>\r\n",
            "Subject: Invoice 42\r\n",
            "Date: Tue, 10 Mar 2026 10:00:00 +0200\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"b1\"\r\n",
            "\r\n",
            "--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nPlease pay the invoice total.\r\n",
            "--b1\r\nContent-Type: text/html\r\n\r\n<html><body><p>Please pay <b>now</b></p></body></html>\r\n",
            "--b1\r\nContent-Type: application/pdf; name=\"invoice.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"invoice.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0=\r\n",
            "--b1\r\nContent-Type: text/csv; name=\"lines.csv\"\r\n",
            "Content-Disposition: attachment; filename=\"lines.csv\"\r\n\r\nitem,price\r\nWidget,10\r\n",
            "--b1--\r\n"
        );
        fs::write(&p, eml).unwrap();
        let out = super::super::extract_path(&p, "eml", eml.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.title.as_deref(), Some("Invoice 42"));
        assert_eq!(out.metadata.get("from").and_then(|v| v.as_str()), Some("Alice <alice@example.com>"));
        assert_eq!(out.metadata.get("to").and_then(|v| v.as_str()), Some("Bob <bob@example.com>"));
        assert!(out.text.contains("Please pay the invoice total."));
        assert!(out.text.contains("Please pay now"));
        assert!(out.text.contains("Widget,10"));
        let names = out
            .metadata
            .get("attachmentNames")
            .and_then(|v| v.as_array())
            .expect("attachment names");
        assert_eq!(names.len(), 2);
        assert_eq!(out.metadata.get("attachmentCount").and_then(|v| v.as_i64()), Some(2));
    }

    #[test]
    fn simple_eml_with_encoded_subject() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("subject.eml");
        let eml = "From: x@example.com\nSubject: =?UTF-8?B?Q2Fmw6kgcmVwb3J0?=\n\nBody here\n";
        fs::write(&p, eml).unwrap();
        let out = super::super::extract_path(&p, "eml", eml.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.title.as_deref(), Some("Café report"));
        assert!(out.text.contains("Body here"));
    }
}
