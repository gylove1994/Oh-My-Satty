//! GLM-OCR client seam: image bytes + settings → plain text, with injectable HTTP
//! and request cancellation.

mod client;

pub use client::{
    OcrError, OcrMode, OcrSettings, ReqwestOcrTransport, recognize_image, validate_settings,
};
