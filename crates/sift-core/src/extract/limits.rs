//! Extraction safety limits shared by all extractors (parity §4.4).

pub const PDF_MAX_PAGES: usize = 200;
pub const ZIP_MAX_UNCOMPRESSED: u64 = 256 * 1024 * 1024;
pub const ZIP_MAX_ENTRIES: usize = 5_000;
pub const ZIP_MAX_RATIO: u64 = 100;
pub const EML_MAX_DEPTH: usize = 10;
pub const EML_MAX_PARTS: usize = 200;
pub const XL_MAX_SHEETS: usize = 50;
pub const XL_MAX_CELLS: usize = 200_000;
pub const PPT_MAX_SLIDES: usize = 400;
pub const DEFAULT_MAX_CONTENT_FILE_MB: u32 = 64;
pub const DEFAULT_MAX_TEXT_KB: u32 = 4096;
