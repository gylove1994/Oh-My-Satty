use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::Deserialize;
use serde_json::json;
use thiserror::Error;

/// Default model name used when `[ocr].model` is unset.
pub const DEFAULT_OCR_MODEL: &str = "glm-ocr";

/// Default request timeout (seconds) when `[ocr].timeout` is unset.
pub const DEFAULT_OCR_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Selfhosted,
    Maas,
}

/// Effective OCR settings from `[ocr]` (may still be incomplete / unconfigured).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: Option<OcrMode>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub timeout_secs: Option<u64>,
    pub model: Option<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OcrError {
    #[error(
        "OCR is not configured. Set [ocr] mode and api-url in config.toml \
         (and api-key when using mode = \"maas\")."
    )]
    NotConfigured,

    #[error("OCR HTTP error: {0}")]
    Http(String),

    #[error("OCR API error (HTTP {status}): {message}")]
    Api { status: u16, message: String },

    #[error("OCR response could not be parsed: {0}")]
    Parse(String),

    #[error("OCR image encoding failed: {0}")]
    Encode(String),
}

/// Outgoing HTTP request built by the OCR client (observable for fakes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub url: String,
    pub authorization: Option<String>,
    pub body: Vec<u8>,
    pub timeout: Duration,
}

/// Minimal HTTP response needed by the OCR client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Injectable HTTP transport used by the OCR client seam.
pub trait HttpTransport {
    fn post(&self, request: HttpRequest) -> Result<HttpResponse, OcrError>;
}

#[derive(Debug, Clone)]
struct ValidatedOcrSettings {
    api_url: String,
    api_key: Option<String>,
    timeout: Duration,
    model: String,
}

/// Validate that OCR settings are complete enough to make a request.
pub fn validate_settings(settings: &OcrSettings) -> Result<(), OcrError> {
    validated(settings).map(|_| ())
}

fn validated(settings: &OcrSettings) -> Result<ValidatedOcrSettings, OcrError> {
    let mode = settings.mode.ok_or(OcrError::NotConfigured)?;
    let api_url = settings
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(OcrError::NotConfigured)?
        .to_string();

    let api_key = settings
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if mode == OcrMode::Maas && api_key.is_none() {
        return Err(OcrError::NotConfigured);
    }

    let timeout_secs = settings.timeout_secs.unwrap_or(DEFAULT_OCR_TIMEOUT_SECS);
    let model = settings
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_OCR_MODEL)
        .to_string();

    Ok(ValidatedOcrSettings {
        api_url,
        api_key,
        timeout: Duration::from_secs(timeout_secs),
        model,
    })
}

/// Run OCR: validate settings, POST layout-parsing request, map to reading-order plain text.
pub fn extract_plain_text(
    settings: &OcrSettings,
    image_png: &[u8],
    transport: &impl HttpTransport,
) -> Result<String, OcrError> {
    let validated = validated(settings)?;
    if image_png.is_empty() {
        return Err(OcrError::Encode("image bytes are empty".into()));
    }

    let file = format!("data:image/png;base64,{}", BASE64.encode(image_png));
    let body = serde_json::to_vec(&json!({
        "model": validated.model,
        "file": file,
    }))
    .map_err(|e| OcrError::Encode(e.to_string()))?;

    let authorization = validated
        .api_key
        .as_ref()
        .map(|key| format!("Bearer {key}"));

    let response = transport.post(HttpRequest {
        url: validated.api_url,
        authorization,
        body,
        timeout: validated.timeout,
    })?;

    if !(200..300).contains(&response.status) {
        let message = String::from_utf8_lossy(&response.body).trim().to_string();
        let message = if message.is_empty() {
            format!("unexpected status {}", response.status)
        } else {
            message
        };
        return Err(OcrError::Api {
            status: response.status,
            message,
        });
    }

    plain_text_from_layout_response(&response.body)
}

fn plain_text_from_layout_response(body: &[u8]) -> Result<String, OcrError> {
    let parsed: LayoutParsingResponse =
        serde_json::from_slice(body).map_err(|e| OcrError::Parse(e.to_string()))?;

    let mut lines = Vec::new();
    for page in parsed.layout_details.unwrap_or_default() {
        let mut regions = page;
        regions.sort_by_key(|r| r.index.unwrap_or(u32::MAX));
        for region in regions {
            if !is_textual_label(region.label.as_deref()) {
                continue;
            }
            if let Some(content) = region.content {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    lines.push(trimmed.to_string());
                }
            }
        }
    }

    Ok(lines.join("\n"))
}

fn is_textual_label(label: Option<&str>) -> bool {
    matches!(label, Some("text" | "formula" | "table"))
}

#[derive(Debug, Deserialize)]
struct LayoutParsingResponse {
    #[serde(default)]
    layout_details: Option<Vec<Vec<LayoutDetail>>>,
}

#[derive(Debug, Deserialize)]
struct LayoutDetail {
    index: Option<u32>,
    label: Option<String>,
    content: Option<String>,
}

/// Live ureq-backed transport used by the UI.
pub struct UreqTransport;

impl HttpTransport for UreqTransport {
    fn post(&self, request: HttpRequest) -> Result<HttpResponse, OcrError> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(request.timeout))
            .build()
            .into();

        let mut builder = agent
            .post(&request.url)
            .header("Content-Type", "application/json");

        if let Some(auth) = &request.authorization {
            builder = builder.header("Authorization", auth);
        }

        let mut response = builder
            .send(&request.body)
            .map_err(|e| OcrError::Http(e.to_string()))?;

        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_vec()
            .map_err(|e| OcrError::Http(e.to_string()))?;

        Ok(HttpResponse { status, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Arc;

    struct FakeTransport {
        response: Result<HttpResponse, OcrError>,
        last_request: RefCell<Option<HttpRequest>>,
    }

    impl FakeTransport {
        fn ok_json(body: &str) -> Self {
            Self {
                response: Ok(HttpResponse {
                    status: 200,
                    body: body.as_bytes().to_vec(),
                }),
                last_request: RefCell::new(None),
            }
        }
    }

    impl HttpTransport for FakeTransport {
        fn post(&self, request: HttpRequest) -> Result<HttpResponse, OcrError> {
            *self.last_request.borrow_mut() = Some(request);
            match &self.response {
                Ok(r) => Ok(r.clone()),
                Err(e) => Err(match e {
                    OcrError::NotConfigured => OcrError::NotConfigured,
                    OcrError::Http(s) => OcrError::Http(s.clone()),
                    OcrError::Api { status, message } => OcrError::Api {
                        status: *status,
                        message: message.clone(),
                    },
                    OcrError::Parse(s) => OcrError::Parse(s.clone()),
                    OcrError::Encode(s) => OcrError::Encode(s.clone()),
                }),
            }
        }
    }

    #[test]
    fn validate_settings_rejects_empty_configuration() {
        let err = validate_settings(&OcrSettings::default()).unwrap_err();
        assert_eq!(err, OcrError::NotConfigured);
        let msg = err.to_string();
        assert!(msg.contains("[ocr]"), "{msg}");
        assert!(msg.contains("mode"), "{msg}");
        assert!(msg.contains("api-url"), "{msg}");
        assert!(msg.contains("api-key"), "{msg}");
    }

    #[test]
    fn validate_settings_rejects_maas_without_api_key() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://open.bigmodel.cn/api/paas/v4/layout_parsing".into()),
            api_key: None,
            timeout_secs: None,
            model: None,
        };
        assert_eq!(
            validate_settings(&settings).unwrap_err(),
            OcrError::NotConfigured
        );
    }

    #[test]
    fn extract_plain_text_maps_layout_details_in_reading_order() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:8080/layout_parsing".into()),
            api_key: None,
            timeout_secs: Some(30),
            model: None,
        };

        let response_body = r#"{
            "id": "task_1",
            "created": 1,
            "model": "glm-ocr",
            "layout_details": [[
                {"index": 2, "label": "text", "content": "second line"},
                {"index": 1, "label": "text", "content": "first line"},
                {"index": 3, "label": "image", "content": "https://example.com/x.png"},
                {"index": 4, "label": "formula", "content": "E=mc^2"}
            ]]
        }"#;

        let transport = FakeTransport::ok_json(response_body);
        let text = extract_plain_text(&settings, b"fake-png-bytes", &transport).unwrap();
        assert_eq!(text, "first line\nsecond line\nE=mc^2");

        let request = transport.last_request.borrow().clone().unwrap();
        assert_eq!(request.url, "http://127.0.0.1:8080/layout_parsing");
        assert!(request.authorization.is_none());
        assert_eq!(request.timeout, Duration::from_secs(30));

        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], "glm-ocr");
        let file = body["file"].as_str().unwrap();
        assert!(file.starts_with("data:image/png;base64,"));
    }

    #[test]
    fn extract_plain_text_sends_bearer_token_for_maas() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://open.bigmodel.cn/api/paas/v4/layout_parsing".into()),
            api_key: Some("secret-key".into()),
            timeout_secs: None,
            model: Some("glm-ocr".into()),
        };

        let transport = FakeTransport::ok_json(
            r#"{"id":"1","created":1,"model":"glm-ocr","layout_details":[[]]}"#,
        );
        let text = extract_plain_text(&settings, b"png", &transport).unwrap();
        assert_eq!(text, "");

        let request = transport.last_request.borrow().clone().unwrap();
        assert_eq!(request.authorization.as_deref(), Some("Bearer secret-key"));
        assert_eq!(
            request.timeout,
            Duration::from_secs(DEFAULT_OCR_TIMEOUT_SECS)
        );
    }

    #[test]
    fn extract_plain_text_does_not_call_transport_when_not_configured() {
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        struct Spy(Arc<std::sync::atomic::AtomicBool>);
        impl HttpTransport for Spy {
            fn post(&self, _request: HttpRequest) -> Result<HttpResponse, OcrError> {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(HttpResponse {
                    status: 200,
                    body: b"{}".to_vec(),
                })
            }
        }

        let err =
            extract_plain_text(&OcrSettings::default(), b"png", &Spy(called.clone())).unwrap_err();
        assert_eq!(err, OcrError::NotConfigured);
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    }
}
