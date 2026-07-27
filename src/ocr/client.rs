use serde::Deserialize;
use thiserror::Error;

/// Dual-mode GLM-OCR deployment target from `[ocr].mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum OcrMode {
    #[serde(rename = "selfhosted")]
    SelfHosted,
    #[serde(rename = "maas")]
    Maas,
}

/// Effective OCR settings from `[ocr]` in `config.toml`.
///
/// Defaults are empty/unset so an unconfigured install does not hit a guessed URL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: Option<OcrMode>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OcrError {
    /// Required `[ocr]` fields are missing; message names the keys to set.
    #[error("{0}")]
    NotConfigured(String),
}

fn non_empty(value: Option<&String>) -> Option<&str> {
    value
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Validate that settings are sufficient to start an OCR request.
pub fn validate_configuration(settings: &OcrSettings) -> Result<(), OcrError> {
    let api_url = non_empty(settings.api_url.as_ref());
    let api_key = non_empty(settings.api_key.as_ref());

    match settings.mode {
        None => Err(OcrError::NotConfigured(
            "OCR is not configured. Set the [ocr] keys mode, api-url, and api-key \
             (api-key required for mode = \"maas\") in config.toml."
                .to_string(),
        )),
        Some(OcrMode::SelfHosted) if api_url.is_none() => Err(OcrError::NotConfigured(
            "OCR is not configured. Set the [ocr] key api-url in config.toml \
             (mode = \"selfhosted\")."
                .to_string(),
        )),
        Some(OcrMode::Maas) if api_url.is_none() || api_key.is_none() => Err(
            OcrError::NotConfigured(
                "OCR is not configured. Set the [ocr] keys api-url and api-key in config.toml \
                 (mode = \"maas\")."
                    .to_string(),
            ),
        ),
        Some(OcrMode::SelfHosted) | Some(OcrMode::Maas) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_settings_as_not_configured_naming_ocr_keys() {
        let err = validate_configuration(&OcrSettings::default()).unwrap_err();
        let message = match err {
            OcrError::NotConfigured(message) => message,
        };

        assert!(
            message.contains("[ocr]"),
            "message should mention the [ocr] section: {message}"
        );
        assert!(
            message.contains("mode"),
            "message should name mode: {message}"
        );
        assert!(
            message.contains("api-url"),
            "message should name api-url: {message}"
        );
        assert!(
            message.contains("api-key"),
            "message should name api-key: {message}"
        );
    }
}
