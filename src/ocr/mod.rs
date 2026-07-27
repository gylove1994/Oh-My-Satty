//! OCR client seam: configuration validation and (later) HTTP recognition.
//!
//! UI wiring lives outside this module. Tests target this public boundary only.

mod client;

pub use client::{OcrError, OcrMode, OcrSettings, validate_configuration};
