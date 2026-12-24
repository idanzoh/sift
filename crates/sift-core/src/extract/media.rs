//! Image (dimensions + EXIF), audio (lofty tags/properties) and MP4/MOV video metadata.

use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use exif::{In, Reader as ExifReader, Tag, Value as ExifValue};
use lofty::prelude::*;

use super::{read_capped, ExtractOptions, ExtractStatus, Extraction};

// ---------------------------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------------------------

pub fn extract_image(path: &Path, options: &ExtractOptions) -> Extraction {
    let bytes = match read_capped(path, options.max_file_bytes) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Extraction::with_status(ExtractStatus::TooLarge),
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    let mut extraction = Extraction::ok();
    let mut width = None;
    let mut height = None;
    if let Ok(size) = imagesize::blob_size(&bytes) {
        if size.width > 0 && size.height > 0 {
            extraction.set_meta("width", size.width as i64);
            extraction.set_meta("height", size.height as i64);
            width = Some(size.width as u32);
            height = Some(size.height as u32);
        }
    }
    if let Ok(exif) = ExifReader::new().read_from_container(&mut Cursor::new(&bytes)) {
        apply_exif(&exif, &mut extraction);
        if width.is_none() {
            if let Some(x) = exif
                .get_field(Tag::PixelXDimension, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
            {
                extraction.set_meta("width", x as i64);
                width = Some(x);
            }
        }
        if height.is_none() {
            if let Some(y) = exif
                .get_field(Tag::PixelYDimension, In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
            {
                extraction.set_meta("height", y as i64);
                height = Some(y);
            }
        }
    }
    let _ = (width, height);
    extraction
}

fn apply_exif(exif: &exif::Exif, extraction: &mut Extraction) {
    let display = |tag: Tag| -> Option<String> {
        exif.get_field(tag, In::PRIMARY).map(|field| {
            field
                .display_value()
                .with_unit(exif)
                .to_string()
                .trim_matches('"')
                .trim()
                .to_string()
        })
    };
    let mappings: &[(Tag, &str)] = &[
        (Tag::Make, "cameraMake"),
        (Tag::Model, "cameraModel"),
        (Tag::LensModel, "lensModel"),
        (Tag::DateTimeOriginal, "dateTaken"),
        (Tag::DateTime, "modifiedDate"),
        (Tag::ExposureTime, "exposureTime"),
        (Tag::FNumber, "fNumber"),
        (Tag::PhotographicSensitivity, "iso"),
        (Tag::FocalLength, "focalLength"),
        (Tag::Orientation, "orientation"),
    ];
    for (tag, key) in mappings {
        if let Some(value) = display(*tag) {
            if !value.is_empty() {
                extraction.set_meta(key, value);
            }
        }
    }
    if extraction.metadata.get("dateTaken").is_none() {
        if let Some(value) = display(Tag::DateTime) {
            if !value.is_empty() {
                extraction.set_meta("dateTaken", value);
            }
        }
    }
    if let (Some(lat), Some(lat_ref), Some(lon), Some(lon_ref)) = (
        rationals_to_degrees(exif, Tag::GPSLatitude),
        display(Tag::GPSLatitudeRef),
        rationals_to_degrees(exif, Tag::GPSLongitude),
        display(Tag::GPSLongitudeRef),
    ) {
        let lat = if lat_ref.to_ascii_uppercase().starts_with('S') { -lat } else { lat };
        let lon = if lon_ref.to_ascii_uppercase().starts_with('W') { -lon } else { lon };
        extraction.set_meta("gpsLat", (lat * 1_000_000.0).round() / 1_000_000.0);
        extraction.set_meta("gpsLon", (lon * 1_000_000.0).round() / 1_000_000.0);
    }
}

fn rationals_to_degrees(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    if let ExifValue::Rational(parts) = &field.value {
        if parts.len() == 3 {
            let d = parts[0].to_f64();
            let m = parts[1].to_f64();
            let s = parts[2].to_f64();
            return Some(d + m / 60.0 + s / 3600.0);
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Audio (lofty)
// ---------------------------------------------------------------------------------------------

pub fn extract_audio(path: &Path, options: &ExtractOptions) -> Extraction {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > options.max_file_bytes => {
            return Extraction::with_status(ExtractStatus::TooLarge);
        }
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
        _ => {}
    }
    let tagged = match lofty::read_from_path(path) {
        Ok(tagged) => tagged,
        Err(err) => {
            log::debug!("audio tag read failed for {}: {err}", path.display());
            return Extraction::with_status(ExtractStatus::Error);
        }
    };
    let mut extraction = Extraction::ok();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    if let Some(tag) = tag {
        if let Some(title) = tag.title() {
            let title = title.trim().to_string();
            if !title.is_empty() {
                extraction.title = Some(title.clone());
                extraction.set_meta("title", title);
            }
        }
        if let Some(artist) = tag.artist() {
            extraction.set_meta("author", artist.trim().to_string());
            extraction.set_meta("artist", artist.trim().to_string());
        }
        if let Some(album) = tag.album() {
            extraction.set_meta("album", album.trim().to_string());
        }
        if let Some(genre) = tag.genre() {
            extraction.set_meta("genre", genre.trim().to_string());
        }
        if let Some(comment) = tag.comment() {
            extraction.set_meta("comment", comment.trim().to_string());
        }
        if let Some(album_artist) = tag.get_string(ItemKey::AlbumArtist) {
            extraction.set_meta("albumArtist", album_artist.trim().to_string());
        }
        if let Some(composer) = tag.get_string(ItemKey::Composer) {
            extraction.set_meta("composer", composer.trim().to_string());
        }
        if let Some(year) = tag
            .get_string(ItemKey::Year)
            .or_else(|| tag.get_string(ItemKey::RecordingDate))
        {
            let year = year.trim();
            if !year.is_empty() {
                extraction.set_meta("year", year.to_string());
            }
        }
        if let Some(track) = tag.track() {
            extraction.set_meta("track", track as i64);
        }
        if let Some(disc) = tag.disk() {
            extraction.set_meta("disc", disc as i64);
        }
        if let Some(lyrics) = tag
            .get_string(ItemKey::Lyrics)
            .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
        {
            extraction.text = lyrics.to_string();
        }
        if !tag.pictures().is_empty() {
            extraction.set_meta("cover", true);
        }
    }
    let props = tagged.properties();
    let duration_ms = props.duration().as_millis() as i64;
    if duration_ms > 0 {
        extraction.set_meta("durationMs", duration_ms);
    }
    if let Some(bitrate) = props.audio_bitrate() {
        extraction.set_meta("bitrate", bitrate as i64);
    }
    if let Some(rate) = props.sample_rate() {
        extraction.set_meta("sampleRate", rate as i64);
    }
    if let Some(channels) = props.channels() {
        extraction.set_meta("channels", channels as i64);
    }
    extraction
}

// ---------------------------------------------------------------------------------------------
// Video (MP4/MOV box parser; metadata + dimensions only)
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Mp4State {
    duration_ms: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    year: Option<String>,
    comment: Option<String>,
    composer: Option<String>,
    cover: bool,
    boxes_seen: usize,
}

pub fn extract_mp4_video(path: &Path, options: &ExtractOptions) -> Extraction {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    let len = match file.metadata() {
        Ok(meta) => {
            if meta.len() > options.max_file_bytes {
                return Extraction::with_status(ExtractStatus::TooLarge);
            }
            meta.len()
        }
        Err(_) => return Extraction::with_status(ExtractStatus::Error),
    };
    let mut magic = [0u8; 12];
    if file.read_exact(&mut magic).is_err() {
        return Extraction::with_status(ExtractStatus::Unsupported);
    }
    if &magic[4..8] != b"ftyp" && &magic[4..8] != b"moov" && &magic[4..8] != b"mdat" && &magic[4..8] != b"wide" && &magic[4..8] != b"free" {
        return Extraction::with_status(ExtractStatus::Unsupported);
    }
    let mut state = Mp4State::default();
    if parse_boxes(&mut file, 0, len, 0, &mut state).is_err() {
        if state.boxes_seen == 0 {
            return Extraction::with_status(ExtractStatus::Unsupported);
        }
    }
    let mut extraction = Extraction::ok();
    if let Some(ms) = state.duration_ms {
        extraction.set_meta("durationMs", ms);
    }
    if let Some(w) = state.width {
        extraction.set_meta("width", w as i64);
    }
    if let Some(h) = state.height {
        extraction.set_meta("height", h as i64);
    }
    if let Some(title) = state.title {
        extraction.title = Some(title.clone());
        extraction.set_meta("title", title);
    }
    if let Some(artist) = state.artist {
        extraction.set_meta("author", artist.clone());
        extraction.set_meta("artist", artist);
    }
    if let Some(album) = state.album {
        extraction.set_meta("album", album);
    }
    if let Some(genre) = state.genre {
        extraction.set_meta("genre", genre);
    }
    if let Some(year) = state.year {
        extraction.set_meta("year", year);
    }
    if let Some(comment) = state.comment {
        extraction.set_meta("comment", comment.clone());
        extraction.text = comment;
    }
    if let Some(composer) = state.composer {
        extraction.set_meta("composer", composer);
    }
    if state.cover {
        extraction.set_meta("cover", true);
    }
    extraction
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
fn be_u64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

fn parse_boxes(
    file: &mut File,
    start: u64,
    end: u64,
    depth: usize,
    state: &mut Mp4State,
) -> std::io::Result<()> {
    if depth > 8 {
        return Ok(());
    }
    let mut pos = start;
    while pos + 8 <= end {
        if state.boxes_seen > 20_000 {
            break;
        }
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let mut size = be_u32(&header[0..4]) as u64;
        let box_type = [header[4], header[5], header[6], header[7]];
        let mut header_len = 8u64;
        if size == 1 {
            let mut ext = [0u8; 8];
            file.read_exact(&mut ext)?;
            size = be_u64(&ext);
            header_len = 16;
        } else if size == 0 {
            size = end.saturating_sub(pos);
        }
        if size < header_len {
            break;
        }
        let box_end = pos.saturating_add(size).min(end);
        let payload_start = pos + header_len;
        state.boxes_seen += 1;
        let t: &[u8; 4] = &box_type;
        if matches!(t, b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"ilst" | b"edts" | b"dinf") {
            parse_boxes(file, payload_start, box_end, depth + 1, state)?;
        } else if t == b"meta" {
            // Full box: 4 bytes version/flags then child boxes.
            parse_boxes(file, payload_start + 4, box_end, depth + 1, state)?;
        } else if t == b"mvhd" {
            let mut buf = [0u8; 32];
            let n = ((box_end - payload_start).min(32)) as usize;
            file.seek(SeekFrom::Start(payload_start))?;
            file.read_exact(&mut buf[..n])?;
            if n >= 20 {
                if buf[0] == 1 && n >= 32 {
                    let timescale = be_u32(&buf[20..24]) as u64;
                    let duration = be_u64(&buf[24..32]);
                    if timescale > 0 {
                        state.duration_ms = Some((duration * 1000 / timescale) as i64);
                    }
                } else if buf[0] == 0 {
                    let timescale = be_u32(&buf[12..16]) as u64;
                    let duration = be_u32(&buf[16..20]) as u64;
                    if timescale > 0 {
                        state.duration_ms = Some((duration * 1000 / timescale) as i64);
                    }
                }
            }
        } else if t == b"tkhd" {
            let mut buf = [0u8; 92];
            let n = ((box_end - payload_start).min(92)) as usize;
            file.seek(SeekFrom::Start(payload_start))?;
            file.read_exact(&mut buf[..n])?;
            let (w_off, h_off) = if n >= 1 && buf[0] == 1 { (84, 88) } else { (76, 80) };
            if n >= h_off + 4 {
                let width = be_u32(&buf[w_off..w_off + 4]) >> 16;
                let height = be_u32(&buf[h_off..h_off + 4]) >> 16;
                if width > 0 && height > 0 {
                    state.width = Some(state.width.unwrap_or(0).max(width));
                    state.height = Some(state.height.unwrap_or(0).max(height));
                }
            }
        } else if is_ilst_item(t) {
            parse_ilst_item(file, payload_start, box_end, t, state)?;
        }
        pos = box_end;
    }
    Ok(())
}

fn is_ilst_item(t: &[u8; 4]) -> bool {
    matches!(
        t,
        [0xA9, b'n', b'a', b'm']
            | [0xA9, b'A', b'R', b'T']
            | [0xA9, b'a', b'l', b'b']
            | [0xA9, b'g', b'e', b'n']
            | [0xA9, b'd', b'a', b'y']
            | [0xA9, b'c', b'm', b't']
            | [0xA9, b'w', b'r', b't']
            | b"desc"
            | b"covr"
    )
}

fn parse_ilst_item(
    file: &mut File,
    start: u64,
    end: u64,
    item_type: &[u8; 4],
    state: &mut Mp4State,
) -> std::io::Result<()> {
    let mut pos = start;
    while pos + 8 <= end {
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let size = be_u32(&header[0..4]) as u64;
        if size < 8 {
            break;
        }
        let box_end = pos.saturating_add(size).min(end);
        if &header[4..8] == b"data" {
            if item_type == b"covr" {
                state.cover = true;
            } else {
                let data_start = pos + 8 + 8; // 4 bytes type indicator + 4 bytes locale
                if data_start < box_end {
                    let len = (box_end - data_start).min(64 * 1024) as usize;
                    let mut bytes = vec![0u8; len];
                    file.seek(SeekFrom::Start(data_start))?;
                    file.read_exact(&mut bytes)?;
                    let text = String::from_utf8_lossy(&bytes)
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                    if !text.is_empty() {
                        match item_type {
                            [0xA9, b'n', b'a', b'm'] => state.title = Some(text),
                            [0xA9, b'A', b'R', b'T'] => state.artist = Some(text),
                            [0xA9, b'a', b'l', b'b'] => state.album = Some(text),
                            [0xA9, b'g', b'e', b'n'] => state.genre = Some(text),
                            [0xA9, b'd', b'a', b'y'] => state.year = Some(text),
                            [0xA9, b'c', b'm', b't'] => state.comment = Some(text),
                            [0xA9, b'w', b'r', b't'] => state.composer = Some(text),
                            b"desc" => state.comment = Some(text),
                            _ => {}
                        }
                    }
                }
            }
        }
        pos = box_end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_tiny_png(path: &Path, width: u32, height: u32) {
        // PNG signature + IHDR chunk (enough for header-only dimension probing).
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes.extend_from_slice(&[0, 0, 0, 0]); // CRC (not validated by imagesize)
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(b"IEND");
        bytes.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn image_dimensions_are_extracted_without_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("shot.png");
        write_tiny_png(&p, 1920, 1080);
        let out = super::super::extract_path(&p, "png", fs::metadata(&p).unwrap().len(), &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.metadata.get("width").and_then(|v| v.as_i64()), Some(1920));
        assert_eq!(out.metadata.get("height").and_then(|v| v.as_i64()), Some(1080));
    }

    #[test]
    fn exif_tiff_metadata_is_extracted() {
        // Minimal little-endian TIFF with Make/Model tags in IFD0.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("photo.tiff");
        let mut tiff: Vec<u8> = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        let make = b"Canon\0";
        let model = b"EOS R5\0";
        // IFD at offset 8: 2 entries.
        tiff.extend_from_slice(&2u16.to_le_bytes());
        // Make tag 0x010F type 2 (ASCII) count len offset after IFD
        let data_offset = 8 + 2 + 2 * 12 + 4; // 38
        tiff.extend_from_slice(&0x010Fu16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(make.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&(data_offset as u32).to_le_bytes());
        tiff.extend_from_slice(&0x0110u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(model.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&((data_offset + make.len()) as u32).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD
        tiff.extend_from_slice(make);
        tiff.extend_from_slice(model);
        fs::write(&p, &tiff).unwrap();
        let out = super::super::extract_path(&p, "tiff", tiff.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.metadata.get("cameraMake").and_then(|v| v.as_str()), Some("Canon"));
        assert_eq!(out.metadata.get("cameraModel").and_then(|v| v.as_str()), Some("EOS R5"));
    }

    #[test]
    fn mp4_metadata_and_dimensions_parse() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("clip.mp4");
        let mut bytes: Vec<u8> = Vec::new();
        // ftyp
        bytes.extend_from_slice(&20u32.to_be_bytes());
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(b"isom");
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(b"isom");
        // moov
        let mut moov: Vec<u8> = Vec::new();
        // mvhd v0: version/flags, creation, modified, timescale=1000, duration=5000
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&5000u32.to_be_bytes());
        push_box(&mut moov, b"mvhd", &mvhd);
        // tkhd v0 with width 1280 height 720 (16.16 fixed)
        let mut tkhd = vec![0u8; 84];
        tkhd[76..80].copy_from_slice(&(1280u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(720u32 << 16).to_be_bytes());
        push_box(&mut moov, b"tkhd", &tkhd);
        // udta/meta/ilst/©nam/data + ©ART
        let mut ilst = Vec::new();
        push_ilst_text(&mut ilst, [0xA9, b'n', b'a', b'm'], "Holiday Clip");
        push_ilst_text(&mut ilst, [0xA9, b'A', b'R', b'T'], "Ari");
        let mut meta = vec![0u8; 4];
        push_box(&mut meta, b"ilst", &ilst);
        let mut udta = Vec::new();
        push_box(&mut udta, b"meta", &meta);
        push_box(&mut moov, b"udta", &udta);
        push_box(&mut bytes, b"moov", &moov);
        fs::write(&p, &bytes).unwrap();
        let out = super::super::extract_path(&p, "mp4", bytes.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.metadata.get("durationMs").and_then(|v| v.as_i64()), Some(5000));
        assert_eq!(out.metadata.get("width").and_then(|v| v.as_i64()), Some(1280));
        assert_eq!(out.metadata.get("height").and_then(|v| v.as_i64()), Some(720));
        assert_eq!(out.title.as_deref(), Some("Holiday Clip"));
        assert_eq!(out.metadata.get("artist").and_then(|v| v.as_str()), Some("Ari"));
    }

    #[test]
    fn wav_header_and_pcm_is_extracted() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tone.wav");
        let data_len = 1600u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8000u32.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(&vec![0u8; data_len as usize]);
        fs::write(&p, &bytes).unwrap();
        let out = super::super::extract_path(&p, "wav", bytes.len() as u64, &ExtractOptions::default());
        assert_eq!(out.status, ExtractStatus::Ok);
        assert_eq!(out.metadata.get("durationMs").and_then(|v| v.as_i64()), Some(100));
        assert_eq!(out.metadata.get("sampleRate").and_then(|v| v.as_i64()), Some(8000));
        assert_eq!(out.metadata.get("channels").and_then(|v| v.as_i64()), Some(1));
    }

    fn push_box(out: &mut Vec<u8>, typ: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(typ);
        out.extend_from_slice(payload);
    }

    fn push_ilst_text(ilst: &mut Vec<u8>, typ: [u8; 4], text: &str) {
        let mut data = vec![0u8; 8];
        data.extend_from_slice(text.as_bytes());
        let mut item = Vec::new();
        push_box(&mut item, b"data", &data);
        push_box(ilst, &typ, &item);
    }
}
