//! GLM-OCR client seam: settings + image bytes → plain text (or typed error).
//!
//! GTK/UI wiring lives outside this module. HTTP is injectable for unit tests.

mod client;

pub use client::{
    OcrError, OcrMode, OcrSettings, UreqTransport, extract_plain_text, validate_settings,
};
