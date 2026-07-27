//! GLM-OCR client seam: `(image_bytes, settings) -> Result<plain_text, OcrError>`.
//!
//! HTTP is injectable so unit tests can fake transport. No GTK here.

mod client;
mod plain_text;
mod settings;

#[allow(unused_imports)] // public OCR seam API
pub use client::{OcrHttpClient, OcrHttpRequest, OcrHttpResponse, ReqwestHttpClient, recognize};
#[allow(unused_imports)] // public OCR seam API
pub use settings::{OcrError, OcrMode, OcrSettings, ValidatedOcrSettings, validate_ocr_settings};
