//! GLM-OCR client seam: image bytes + settings → plain text or typed error.
//!
//! This module has no GTK dependency. HTTP is injected so unit tests can use a
//! fake transport.

mod client;
mod config;
mod error;
mod http;
mod image_prep;
mod plain_text;

pub use client::{recognize_text, resolve_settings};
pub use config::{OcrMode, OcrSettings};
pub use error::OcrError;
pub use http::ReqwestTransport;
pub use image_prep::{PixelCrop, encode_ocr_png};
