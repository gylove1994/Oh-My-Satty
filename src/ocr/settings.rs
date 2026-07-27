use std::time::Duration;

use thiserror::Error;

/// Raw OCR settings as loaded from `[ocr]` in config.toml.
/// Empty / unset values mean the feature is not configured.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: Option<OcrMode>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    /// Request timeout in seconds. When unset, a default is applied after validation.
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Selfhosted,
    Maas,
}

/// Settings that have passed validation and are ready for an OCR request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedOcrSettings {
    pub mode: OcrMode,
    pub api_url: String,
    pub api_key: Option<String>,
    pub timeout: Duration,
    pub model: String,
}

pub const DEFAULT_OCR_MODEL: &str = "glm-ocr";
pub const DEFAULT_OCR_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OcrError {
    #[error("{0}")]
    NotConfigured(String),
    #[error("OCR request was cancelled")]
    Cancelled,
    #[error("OCR request timed out")]
    Timeout,
    #[error("OCR network error: {0}")]
    Network(String),
    #[error("OCR API error: {0}")]
    Api(String),
    #[error("OCR response parse error: {0}")]
    Response(String),
}

/// Validate raw config into request-ready settings.
///
/// Returns [`OcrError::NotConfigured`] when required `[ocr]` fields are missing,
/// with a message that names the keys to set.
pub fn validate_ocr_settings(settings: &OcrSettings) -> Result<ValidatedOcrSettings, OcrError> {
    let api_url = settings
        .api_url
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let api_key = settings
        .api_key
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mode = settings.mode;

    // Completely unset → guided not-configured error (no guessed localhost URL).
    if mode.is_none() && api_url.is_none() && api_key.is_none() {
        return Err(OcrError::NotConfigured(not_configured_message(&[
            "mode", "api-url", "api-key",
        ])));
    }

    let Some(api_url) = api_url else {
        return Err(OcrError::NotConfigured(not_configured_message(&[
            "api-url",
        ])));
    };

    // When any OCR field is present, default mode to selfhosted.
    let mode = mode.unwrap_or(OcrMode::Selfhosted);

    let api_key = match mode {
        OcrMode::Selfhosted => api_key,
        OcrMode::Maas => {
            let Some(key) = api_key else {
                return Err(OcrError::NotConfigured(not_configured_message(&[
                    "api-key",
                ])));
            };
            Some(key)
        }
    };

    let timeout_secs = settings.timeout_secs.unwrap_or(DEFAULT_OCR_TIMEOUT_SECS);

    Ok(ValidatedOcrSettings {
        mode,
        api_url,
        api_key,
        timeout: Duration::from_secs(timeout_secs),
        model: DEFAULT_OCR_MODEL.to_string(),
    })
}

fn not_configured_message(keys: &[&str]) -> String {
    let listed = keys
        .iter()
        .map(|k| format!("`{k}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("OCR is not configured. Set the following `[ocr]` fields in config.toml: {listed}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_settings_are_not_configured_and_name_ocr_keys() {
        let err = validate_ocr_settings(&OcrSettings::default()).unwrap_err();
        match err {
            OcrError::NotConfigured(message) => {
                assert!(
                    message.contains("[ocr]"),
                    "message should mention the [ocr] section: {message}"
                );
                assert!(
                    message.contains("`mode`"),
                    "message should name mode: {message}"
                );
                assert!(
                    message.contains("`api-url`"),
                    "message should name api-url: {message}"
                );
                assert!(
                    message.contains("`api-key`"),
                    "message should name api-key: {message}"
                );
            }
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn maas_without_api_key_is_not_configured() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://example.invalid/layout_parsing".into()),
            api_key: None,
            timeout_secs: None,
        };
        let err = validate_ocr_settings(&settings).unwrap_err();
        match err {
            OcrError::NotConfigured(message) => {
                assert!(message.contains("`api-key`"), "{message}");
            }
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn selfhosted_with_api_url_validates() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://ocr.example/v1/layout_parsing".into()),
            api_key: None,
            timeout_secs: Some(30),
        };
        let ready = validate_ocr_settings(&settings).expect("should validate");
        assert_eq!(ready.mode, OcrMode::Selfhosted);
        assert_eq!(ready.api_url, "http://ocr.example/v1/layout_parsing");
        assert_eq!(ready.api_key, None);
        assert_eq!(ready.timeout, Duration::from_secs(30));
        assert_eq!(ready.model, "glm-ocr");
    }
}
