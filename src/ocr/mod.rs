//! GLM-OCR client seam: image bytes + settings → plain text.
//!
//! GTK-free; HTTP is injectable for unit tests.

mod image_prep;

pub use image_prep::{PixelCrop, encode_ocr_png};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Effective OCR settings from `[ocr]` (empty/unset means not configured).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: Option<OcrMode>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    /// Request timeout in seconds. When unset, a default (~60s) is used for HTTP.
    pub timeout_secs: Option<u64>,
    /// Model name; defaults to `glm-ocr` when configured.
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Selfhosted,
    Maas,
}

impl OcrMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "selfhosted" => Some(Self::Selfhosted),
            "maas" => Some(Self::Maas),
            _ => None,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OcrError {
    #[error("{0}")]
    NotConfigured(String),
    #[error("OCR HTTP error: {0}")]
    Http(String),
    #[error("OCR API error: {0}")]
    Api(String),
    #[error("OCR image encoding failed: {0}")]
    Image(String),
}

impl OcrError {
    pub fn not_configured_message() -> String {
        "OCR is not configured. Set the following keys in the [ocr] section of \
         config.toml: mode, api-url, api-key (required for maas), timeout (optional)."
            .to_string()
    }
}

/// Outbound layout-parsing HTTP request built by the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrHttpRequest {
    pub url: String,
    pub api_key: Option<String>,
    pub timeout_secs: u64,
    pub body: Vec<u8>,
}

/// Minimal HTTP transport used by [`recognize`].
pub trait OcrHttpTransport {
    fn post_json(&self, request: &OcrHttpRequest) -> Result<String, OcrError>;
}

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_MODEL: &str = "glm-ocr";

/// Validate that OCR settings are sufficient to make a request.
pub fn validate_configured(settings: &OcrSettings) -> Result<(), OcrError> {
    let mode = settings
        .mode
        .ok_or_else(|| OcrError::NotConfigured(OcrError::not_configured_message()))?;
    let url = settings
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| OcrError::NotConfigured(OcrError::not_configured_message()))?;

    if matches!(mode, OcrMode::Maas) {
        let key = settings
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());
        if key.is_none() {
            return Err(OcrError::NotConfigured(
                "OCR is not configured. Set [ocr] api-key for mode = \"maas\" in config.toml."
                    .to_string(),
            ));
        }
    }

    let _ = url;
    Ok(())
}

/// Recognize text from PNG image bytes using GLM-OCR layout parsing.
pub fn recognize(
    settings: &OcrSettings,
    image_png: &[u8],
    transport: &impl OcrHttpTransport,
) -> Result<String, OcrError> {
    validate_configured(settings)?;

    let request = build_http_request(settings, image_png)?;
    let body = transport.post_json(&request)?;
    plain_text_from_layout_response(&body)
}

fn build_http_request(
    settings: &OcrSettings,
    image_png: &[u8],
) -> Result<OcrHttpRequest, OcrError> {
    let url = settings
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| OcrError::NotConfigured(OcrError::not_configured_message()))?
        .to_string();

    let model = settings
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(DEFAULT_MODEL);

    let file = format!("data:image/png;base64,{}", BASE64.encode(image_png));
    let payload = LayoutParsingRequest {
        model: model.to_string(),
        file,
    };
    let body = serde_json::to_vec(&payload)
        .map_err(|e| OcrError::Http(format!("failed to encode request: {e}")))?;

    let api_key = settings
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string);

    Ok(OcrHttpRequest {
        url,
        api_key,
        timeout_secs: settings.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS),
        body,
    })
}

/// Build reading-order plain text from a layout-parsing JSON response body.
pub fn plain_text_from_layout_response(body: &str) -> Result<String, OcrError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|e| OcrError::Api(format!("invalid JSON response: {e}")))?;

    if let Some(err) = value.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| err.as_str())
            .unwrap_or("unknown API error");
        return Err(OcrError::Api(message.to_string()));
    }

    let details = value
        .get("layout_details")
        .cloned()
        .unwrap_or(Value::Array(vec![]));

    let pages: Vec<Vec<LayoutDetail>> = serde_json::from_value(details)
        .map_err(|e| OcrError::Api(format!("invalid layout_details: {e}")))?;

    Ok(plain_text_from_layout_details(&pages))
}

fn plain_text_from_layout_details(pages: &[Vec<LayoutDetail>]) -> String {
    let mut regions: Vec<&LayoutDetail> = pages
        .iter()
        .flatten()
        .filter(|d| is_textual_label(&d.label))
        .filter(|d| d.content.as_deref().is_some_and(|c| !c.trim().is_empty()))
        .collect();

    regions.sort_by_key(|d| d.index);

    regions
        .into_iter()
        .filter_map(|d| d.content.as_ref())
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_textual_label(label: &str) -> bool {
    matches!(label, "text" | "formula" | "table")
}

#[derive(Debug, Serialize)]
struct LayoutParsingRequest {
    model: String,
    file: String,
}

#[derive(Debug, Deserialize)]
struct LayoutDetail {
    index: i64,
    label: String,
    #[serde(default)]
    content: Option<String>,
}

/// Blocking reqwest transport for production use.
pub struct ReqwestTransport;

impl OcrHttpTransport for ReqwestTransport {
    fn post_json(&self, request: &OcrHttpRequest) -> Result<String, OcrError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(request.timeout_secs))
            .build()
            .map_err(|e| OcrError::Http(e.to_string()))?;

        let mut builder = client
            .post(&request.url)
            .header("Content-Type", "application/json")
            .body(request.body.clone());

        if let Some(key) = &request.api_key {
            builder = builder.bearer_auth(key);
        }

        let response = builder.send().map_err(|e| OcrError::Http(e.to_string()))?;

        let status = response.status();
        let text = response.text().map_err(|e| OcrError::Http(e.to_string()))?;

        if !status.is_success() {
            return Err(OcrError::Http(format!(
                "HTTP {status}: {}",
                truncate_for_error(&text)
            )));
        }

        Ok(text)
    }
}

fn truncate_for_error(text: &str) -> String {
    const MAX: usize = 300;
    if text.len() <= MAX {
        text.to_string()
    } else {
        format!("{}…", &text[..MAX])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeTransport {
        response: Result<String, OcrError>,
        last_request: RefCell<Option<OcrHttpRequest>>,
    }

    impl FakeTransport {
        fn ok(body: &str) -> Self {
            Self {
                response: Ok(body.to_string()),
                last_request: RefCell::new(None),
            }
        }

        fn err(err: OcrError) -> Self {
            Self {
                response: Err(err),
                last_request: RefCell::new(None),
            }
        }
    }

    impl OcrHttpTransport for FakeTransport {
        fn post_json(&self, request: &OcrHttpRequest) -> Result<String, OcrError> {
            *self.last_request.borrow_mut() = Some(request.clone());
            match &self.response {
                Ok(body) => Ok(body.clone()),
                Err(e) => Err(match e {
                    OcrError::NotConfigured(m) => OcrError::NotConfigured(m.clone()),
                    OcrError::Http(m) => OcrError::Http(m.clone()),
                    OcrError::Api(m) => OcrError::Api(m.clone()),
                    OcrError::Image(m) => OcrError::Image(m.clone()),
                }),
            }
        }
    }

    fn configured_settings() -> OcrSettings {
        OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:5002/glmocr/parse".to_string()),
            api_key: None,
            timeout_secs: Some(30),
            model: None,
        }
    }

    #[test]
    fn validate_configured_rejects_empty_defaults() {
        let err = validate_configured(&OcrSettings::default()).unwrap_err();
        match err {
            OcrError::NotConfigured(msg) => {
                assert!(msg.contains("[ocr]"), "{msg}");
                assert!(msg.contains("mode"), "{msg}");
                assert!(msg.contains("api-url"), "{msg}");
                assert!(msg.contains("api-key"), "{msg}");
                assert!(msg.contains("timeout"), "{msg}");
            }
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn recognize_returns_not_configured_without_settings() {
        let transport = FakeTransport::ok("{}");
        let err = recognize(&OcrSettings::default(), b"png", &transport).unwrap_err();
        assert!(matches!(err, OcrError::NotConfigured(_)));
        assert!(transport.last_request.borrow().is_none());
    }

    #[test]
    fn recognize_maps_layout_response_to_reading_order_plain_text() {
        let transport = FakeTransport::ok(
            r#"{
              "id": "task_1",
              "created": 1,
              "model": "GLM-OCR",
              "layout_details": [[
                {"index": 2, "label": "text", "content": "second line"},
                {"index": 1, "label": "text", "content": "first line"},
                {"index": 3, "label": "image", "content": "https://example.com/x.png"},
                {"index": 4, "label": "table", "content": "<table><tr><td>cell</td></tr></table>"}
              ]]
            }"#,
        );

        let text = recognize(&configured_settings(), b"fake-png-bytes", &transport).unwrap();
        assert_eq!(
            text,
            "first line\nsecond line\n<table><tr><td>cell</td></tr></table>"
        );

        let req = transport
            .last_request
            .borrow()
            .clone()
            .expect("request sent");
        assert_eq!(req.url, "http://127.0.0.1:5002/glmocr/parse");
        assert_eq!(req.timeout_secs, 30);
        let body: Value = serde_json::from_slice(&req.body).unwrap();
        assert_eq!(body["model"], "glm-ocr");
        let file = body["file"].as_str().unwrap();
        assert!(file.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn maas_requires_api_key() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://open.bigmodel.cn/api/paas/v4/layout_parsing".to_string()),
            api_key: None,
            timeout_secs: None,
            model: None,
        };
        let err = validate_configured(&settings).unwrap_err();
        match err {
            OcrError::NotConfigured(msg) => {
                assert!(msg.contains("api-key"), "{msg}");
                assert!(msg.contains("maas"), "{msg}");
            }
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn recognize_surfaces_transport_http_errors() {
        let transport = FakeTransport::err(OcrError::Http("connection refused".into()));
        let err = recognize(&configured_settings(), b"png", &transport).unwrap_err();
        assert_eq!(err, OcrError::Http("connection refused".into()));
    }
}
