use thiserror::Error;

use super::http::TransportError;

/// Typed failures from the OCR client seam.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OcrError {
    /// Required `[ocr]` settings are missing or empty.
    #[error(
        "OCR is not configured. Set the following keys under [ocr] in config.toml: {}",
        missing.join(", ")
    )]
    NotConfigured {
        /// Config keys the user must set (e.g. `mode`, `api-url`, `api-key`).
        missing: Vec<&'static str>,
    },

    /// Network / connection failure talking to the OCR endpoint.
    #[error("OCR network error: {0}")]
    Network(String),

    /// Non-success HTTP status from the OCR endpoint.
    #[error("OCR HTTP error ({status}): {message}")]
    Http { status: u16, message: String },

    /// API returned a structured error payload.
    #[error("OCR API error: {0}")]
    Api(String),

    /// Request exceeded the configured timeout.
    #[error("OCR request timed out")]
    Timeout,

    /// Caller cancelled the in-flight request (e.g. dialog closed).
    #[error("OCR request cancelled")]
    #[allow(dead_code)]
    Cancelled,

    /// Response body could not be parsed into layout text.
    #[error("OCR response was invalid: {0}")]
    InvalidResponse(String),

    /// Image could not be prepared for upload.
    #[error("OCR image encoding failed: {0}")]
    Encode(String),
}

impl OcrError {
    /// User-facing text suitable for the OCR dialog.
    pub fn dialog_message(&self) -> String {
        self.to_string()
    }
}

impl From<TransportError> for OcrError {
    fn from(err: TransportError) -> Self {
        match err {
            TransportError::Timeout => Self::Timeout,
            TransportError::Network(msg) => Self::Network(msg),
            TransportError::Http { status, body } => {
                if let Some(api_msg) = extract_api_error_message(&body) {
                    Self::Api(api_msg)
                } else {
                    let message = if body.trim().is_empty() {
                        format!("HTTP {status}")
                    } else {
                        truncate_for_dialog(&body)
                    };
                    Self::Http { status, message }
                }
            }
        }
    }
}

fn extract_api_error_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    // Zhipu-style: { "error": { "message": "..." } } or { "message": "..." }
    if let Some(msg) = value
        .pointer("/error/message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(msg.to_string());
    }
    value
        .get("message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn truncate_for_dialog(s: &str) -> String {
    const MAX: usize = 400;
    let trimmed = s.trim();
    if trimmed.chars().count() <= MAX {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(MAX).collect();
        out.push('…');
        out
    }
}
