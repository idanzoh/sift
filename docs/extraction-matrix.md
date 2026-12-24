# File extraction matrix (SPOT-5)

The indexer stores metadata for every crawled file and extracts text/metadata for supported
formats on a bounded background pool (2–4 workers). Extraction is **read-only**, runs inside
`catch_unwind`, and never hydrates cloud-only placeholders (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`
/ `OFFLINE` files are marked `skipped`). Files above `indexing.maxContentFileMb` (default 64 MB)
are never opened and are marked `too_large`; extracted text is capped at
`indexing.maxTextKb` (default 4096 KiB) per file.

## Status values (`entries.extract_status`)

| Status | Meaning |
| --- | --- |
| `pending` | Queued for extraction (transient; replaced by a terminal status). |
| `ok` | Extracted; `extracted_text` / `metadata` / `tags` populated. |
| `skipped` | Content indexing disabled, cloud-only placeholder, or purposefully not read. |
| `too_large` | Larger than `maxContentFileMb`; metadata only. |
| `encrypted` | Password-protected OOXML/ODF/PDF container; not decrypted. |
| `unsupported` | Known extension with no extractor yet, or unrecognized format (metadata only). |
| `timeout` | Reserved for bounded extractors; current extractors are size/page bounded instead. |
| `error` | Malformed/unreadable file; extraction failed without affecting other files. |

## Format matrix

| Group | Extensions | Text extracted | Metadata / tags | Crate(s) | Notes |
| --- | --- | --- | --- | --- | --- |
| Plain text / code / config | `txt text md markdown log rst nfo csv tsv json jsonc xml xsd xsl yaml yml toml ini cfg conf properties env tex rs py pyw js jsx mjs cjs ts tsx c h cc cpp cxx hpp hh cs java kt kts go rb php swift m mm sh bash zsh fish pl lua r dart scala groovy gradle cmake sql html htm xhtml css scss sass less vue svelte proto graphql gql asm s vb fs fsx clj ex exs erl hrl hs ml mli zig nim json5` | Yes (UTF-8/UTF-16 detection + `chardetng` fallback; HTML entities stripped) | Markdown frontmatter title/tags, first `#` heading, `#hashtags`; CSV/TSV rows searchable | std + `encoding_rs`, `chardetng` | HTML tags stripped to text; `.svg` handled as XML/text. |
| Rich text | `rtf` | Yes (RTF control-word parser, `\uN` escapes, cp1252 fallback) | — | std | Simple RTF; embedded objects ignored. |
| Word | `docx`, `docm` | Yes (`word/document.xml`, headers/footers/footnotes, tables) | Core properties: title, subject, creator, keywords, description, lastModifiedBy, dates | `zip`, `quick-xml` | Zip-bomb guards (entries/total size/ratio); OLE/encrypted containers → `encrypted`. |
| Excel | `xlsx`, `xlsm` | Yes (sheet names + shared/inline strings + numeric cells, capped 50 sheets / 200k cells) | Core properties | `zip`, `quick-xml` | Formulas stored as cached values only. |
| PowerPoint | `pptx`, `ppsm` | Yes (slide text, notes, tables; capped 400 slides) | Core properties | `zip`, `quick-xml` | — |
| OpenDocument | `odt`, `ods`, `odp` | Yes (`content.xml` text; sheets/rows for ODS) | `meta.xml` title/subject/creator/keywords/description | `zip`, `quick-xml` | Encrypted ODF markers → `encrypted`. |
| PDF | `pdf` | Yes (text layer only; first 200 pages) | Title, author, subject, keywords, creator, producer, page count, dates | `lopdf`, `pdf-extract` | Page cap enforced by trimming pages before extraction. Encrypted PDFs → `encrypted`; scanned/image-only PDFs have no OCR → empty text (`ok`). |
| Images | `jpg jpeg jfif png gif bmp webp tiff tif heic heif avif ico psd cr2 nef arw dng orf rw2` | `svg` text only; raster images: none | Width/height/format (`imagesize`), EXIF camera/date/GPS/description (`kamadak-exif` as `exif`) | `imagesize`, `exif` | No OCR, no face/object tagging. HEIC dimensions via `imagesize`; EXIF where present. |
| Audio | `mp3 flac m4a m4b aac ogg oga opus wma aiff aif wav ape wv` | Lyrics/comment fields if tagged | Title, artist, album, album artist, genre, year, track, duration, bitrate, sample rate, channels, composer, lyrics | `lofty` | MP4-family containers also parsed for tags/duration. |
| Video | `mp4 m4v mov` | None | Duration, width/height, codec hint, title/artist/album/comment/date tags (ISO BMFF box parser) | std | `mkv avi wmv webm flv mpg mpeg 3gp ts` are recognized but marked `unsupported` (metadata may still be indexed from filename only). No thumbnails/subtitles. |
| Email | `eml`, `mht`, `mhtml` | Subject, From/To/Cc, date, text/plain + text/html body (multipart, capped depth 10 / 200 parts) | Subject, from, to, cc, date, Message-ID, attachment names + inline text attachments | `mailparse` | No attachment binary extraction; `.msg` (Outlook OLE) unsupported. |
| Contacts / calendar | `vcf`, `vcard`, `ics`, `ical` | Raw text indexed | — | std (text) | — |

## Explicitly unsupported (metadata-only; `unsupported`)

- Legacy binary Office: `.doc`, `.xls`, `.ppt` (OLE compound files).
- Apple iWork (`.pages`, `.numbers`, `.key`), `.epub`, `.mobi`.
- Video containers: `.mkv`, `.avi`, `.wmv`, `.webm`, `.flv`, `.mpg`, `.mpeg`, `.3gp`, `.ts`
  (metadata only through filename; no embedded tag parsing yet).
- Outlook `.msg`.
- Password-protected/encrypted archives and documents (flagged `encrypted` where detectable).
- No OCR for images/scanned PDFs; no audio transcription; no thumbnail/Quick Look rendering
  (Wave 3 preview backend owns that).
- Files with only a cloud placeholder attribute are deliberately not downloaded (`skipped`).

## Crate choices & licensing

| Crate | Version | License | Use |
| --- | --- | --- | --- |
| `rusqlite` (bundled) | 0.44 | MIT | SQLite FTS5 store |
| `zip` (deflate-flate2) | 9 | MIT | OOXML/ODF containers |
| `quick-xml` | 0.43 | MIT/Apache-2.0 | OOXML/ODF XML |
| `lopdf` | 0.42 | MIT | PDF structure/page cap/encryption check |
| `pdf-extract` | 0.12 | MIT | PDF text layer |
| `lofty` | 0.26 | MIT/Apache-2.0 | Audio tags/properties |
| `kamadak-exif` (package `exif`) | 0.6 | BSD-2-Clause | EXIF metadata |
| `imagesize` | 0.15 | MIT | Image dimensions |
| `mailparse` | 0.19 | 0BSD | EML parsing |
| `encoding_rs`, `chardetng` | 0.8 / 1 | MIT/Apache-2.0 (BSD for chardetng) | Legacy text decoding |
| `unicode-normalization` | 0.1 | MIT/Apache-2.0 | Search folding (NFC/diacritics) |

Tantivy was evaluated and deferred: SQLite FTS5 covers name + content search with a much smaller
binary/dependency footprint and simpler single-file storage; the provider/store traits keep the
engine swappable if ranking recall outgrows FTS5.

## Safety limits (`extract/limits.rs`)

- `PDF_MAX_PAGES` 200; `ZIP_MAX_UNCOMPRESSED` 256 MiB; `ZIP_MAX_ENTRIES` 5,000; `ZIP_MAX_RATIO` 100.
- `EML_MAX_DEPTH` 10; `EML_MAX_PARTS` 200; `XL_MAX_SHEETS` 50; `XL_MAX_CELLS` 200,000;
  `PPT_MAX_SLIDES` 400.
- Per-file read caps (`maxContentFileMb`, `maxTextKb`) come from `config.indexing`.
- Every extractor runs under `catch_unwind`; panics become `error`, never crash the indexer.
