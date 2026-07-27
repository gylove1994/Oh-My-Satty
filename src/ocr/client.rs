use std::future::Future;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use serde::Deserialize;
use serde_json::{Value, json};
use thiserror::Error;

const DEFAULT_MODEL: &str = "glm-ocr";
const DEFAULT_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    SelfHosted,
    Maas,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: OcrMode,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub timeout: Option<Duration>,
    pub model: Option<String>,
}

impl Default for OcrSettings {
    fn default() -> Self {
        Self {
            mode: OcrMode::SelfHosted,
            api_url: None,
            api_key: None,
            timeout: None,
            model: None,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OcrError {
    #[error(
        "OCR is not configured. Set the following keys under [ocr] in config.toml: {}",
        missing.join(", ")
    )]
    NotConfigured { missing: Vec<&'static str> },

    #[error("OCR request was cancelled")]
    Cancelled,

    #[error("OCR request timed out")]
    Timeout,

    #[error("OCR network error: {0}")]
    Network(String),

    #[error("OCR HTTP {status}: {message}")]
    Http { status: u16, message: String },

    #[error("OCR API error: {0}")]
    Api(String),

    #[error("OCR response parse error: {0}")]
    Parse(String),

    #[error("OCR image encoding error: {0}")]
    Encode(String),
}

#[derive(Debug, Clone)]
pub struct OcrHttpRequest {
    pub url: String,
    pub bearer_token: Option<String>,
    pub body: Value,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct OcrHttpResponse {
    pub status: u16,
    pub body: String,
}

/// Injectable HTTP seam used by unit tests and the real reqwest transport.
pub trait OcrHttpTransport {
    fn post_json(
        &self,
        request: OcrHttpRequest,
    ) -> impl Future<Output = Result<OcrHttpResponse, OcrError>> + Send;
}

#[derive(Debug, Default, Clone)]
pub struct ReqwestOcrTransport;

impl OcrHttpTransport for ReqwestOcrTransport {
    async fn post_json(&self, request: OcrHttpRequest) -> Result<OcrHttpResponse, OcrError> {
        let client = reqwest::Client::builder()
            .timeout(request.timeout)
            .build()
            .map_err(|e| OcrError::Network(e.to_string()))?;

        let mut builder = client
            .post(&request.url)
            .header("Content-Type", "application/json")
            .json(&request.body);

        if let Some(token) = request.bearer_token.as_deref() {
            builder = builder.bearer_auth(token);
        }

        let response = builder.send().await.map_err(map_reqwest_error)?;

        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(|e| OcrError::Network(e.to_string()))?;

        Ok(OcrHttpResponse { status, body })
    }
}

fn map_reqwest_error(err: reqwest::Error) -> OcrError {
    if err.is_timeout() {
        OcrError::Timeout
    } else {
        OcrError::Network(err.to_string())
    }
}

/// Validate settings and run a cancellable OCR recognition request.
pub async fn recognize_image<T, C>(
    image_png: &[u8],
    settings: &OcrSettings,
    transport: &T,
    cancel: C,
) -> Result<String, OcrError>
where
    T: OcrHttpTransport,
    C: Future<Output = ()>,
{
    let prepared = prepare_request(image_png, settings)?;

    tokio::select! {
        biased;
        _ = cancel => Err(OcrError::Cancelled),
        result = transport.post_json(prepared) => {
            let response = result?;
            map_http_response(response)
        }
    }
}

fn prepare_request(image_png: &[u8], settings: &OcrSettings) -> Result<OcrHttpRequest, OcrError> {
    validate_settings(settings)?;

    let api_url = settings
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .expect("validated api-url")
        .to_string();

    let bearer_token = match settings.mode {
        OcrMode::Maas => settings
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        OcrMode::SelfHosted => settings
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };

    if image_png.is_empty() {
        return Err(OcrError::Encode(
            "image payload is empty; nothing to recognize".into(),
        ));
    }

    let encoded = BASE64.encode(image_png);
    let file = format!("data:image/png;base64,{encoded}");
    let model = settings
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MODEL)
        .to_string();
    let timeout = settings
        .timeout
        .unwrap_or_else(|| Duration::from_secs(DEFAULT_TIMEOUT_SECS));

    Ok(OcrHttpRequest {
        url: api_url,
        bearer_token,
        body: json!({
            "model": model,
            "file": file,
        }),
        timeout,
    })
}

pub fn validate_settings(settings: &OcrSettings) -> Result<(), OcrError> {
    let mut missing = Vec::new();

    let api_url_missing = settings
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none();
    if api_url_missing {
        missing.push("api-url");
    }

    if settings.mode == OcrMode::Maas {
        let key_missing = settings
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none();
        if key_missing {
            missing.push("api-key");
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(OcrError::NotConfigured { missing })
    }
}

fn map_http_response(response: OcrHttpResponse) -> Result<String, OcrError> {
    if !(200..300).contains(&response.status) {
        let message = extract_error_message(&response.body)
            .unwrap_or_else(|| response.body.clone())
            .trim()
            .to_string();
        let message = if message.is_empty() {
            "empty error body".into()
        } else {
            message
        };
        return Err(OcrError::Http {
            status: response.status,
            message,
        });
    }

    let parsed: LayoutParsingResponse =
        serde_json::from_str(&response.body).map_err(|e| OcrError::Parse(e.to_string()))?;

    if let Some(err) = parsed.error {
        let message = err.message.unwrap_or_else(|| "unknown API error".into());
        return Err(OcrError::Api(message));
    }

    Ok(plain_text_from_layout(parsed.layout_details))
}

fn extract_error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            value
                .get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
        })
}

#[derive(Debug, Deserialize)]
struct LayoutParsingResponse {
    #[serde(default)]
    layout_details: Option<LayoutDetails>,
    #[serde(default)]
    error: Option<ApiErrorBody>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum LayoutDetails {
    Pages(Vec<Vec<LayoutDetail>>),
    Flat(Vec<LayoutDetail>),
}

#[derive(Debug, Deserialize)]
struct LayoutDetail {
    #[serde(default)]
    label: Option<String>,
    #[serde(default, rename = "type")]
    type_name: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

impl LayoutDetail {
    fn kind(&self) -> Option<&str> {
        self.label.as_deref().or(self.type_name.as_deref())
    }

    fn textual_content(&self) -> Option<&str> {
        self.content
            .as_deref()
            .or(self.text.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

fn plain_text_from_layout(details: Option<LayoutDetails>) -> String {
    let items: Vec<LayoutDetail> = match details {
        Some(LayoutDetails::Pages(pages)) => pages.into_iter().flatten().collect(),
        Some(LayoutDetails::Flat(items)) => items,
        None => Vec::new(),
    };

    items
        .into_iter()
        .filter(|item| match item.kind() {
            Some("image") => false,
            Some("text") | Some("formula") | Some("table") => true,
            Some(_) => false,
            // Some deployments omit label; keep textual content in reading order.
            None => true,
        })
        .filter_map(|item| item.textual_content().map(str::to_string))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::sync::{Notify, oneshot};

    #[derive(Clone, Default)]
    struct FakeTransport {
        response: Arc<Mutex<Option<Result<OcrHttpResponse, OcrError>>>>,
        last_request: Arc<Mutex<Option<OcrHttpRequest>>>,
        release: Arc<Notify>,
        wait_for_release: bool,
    }

    impl FakeTransport {
        fn with_response(response: OcrHttpResponse) -> Self {
            Self {
                response: Arc::new(Mutex::new(Some(Ok(response)))),
                last_request: Arc::new(Mutex::new(None)),
                release: Arc::new(Notify::new()),
                wait_for_release: false,
            }
        }

        fn hanging() -> Self {
            Self {
                response: Arc::new(Mutex::new(Some(Ok(OcrHttpResponse {
                    status: 200,
                    body: r#"{"layout_details":[[{"label":"text","content":"late"}]]}"#.into(),
                })))),
                last_request: Arc::new(Mutex::new(None)),
                release: Arc::new(Notify::new()),
                wait_for_release: true,
            }
        }
    }

    impl OcrHttpTransport for FakeTransport {
        async fn post_json(&self, request: OcrHttpRequest) -> Result<OcrHttpResponse, OcrError> {
            *self.last_request.lock().expect("lock") = Some(request);
            if self.wait_for_release {
                self.release.notified().await;
            }
            self.response
                .lock()
                .expect("lock")
                .take()
                .unwrap_or(Err(OcrError::Network("no fake response".into())))
        }
    }

    fn configured_settings() -> OcrSettings {
        OcrSettings {
            mode: OcrMode::SelfHosted,
            api_url: Some("http://ocr.test/layout_parsing".into()),
            api_key: None,
            timeout: Some(Duration::from_secs(5)),
            model: Some("glm-ocr".into()),
        }
    }

    #[tokio::test]
    async fn not_configured_rejects_missing_api_url() {
        let settings = OcrSettings::default();
        let transport = FakeTransport::with_response(OcrHttpResponse {
            status: 200,
            body: "{}".into(),
        });

        let err = recognize_image(b"png", &settings, &transport, std::future::pending::<()>())
            .await
            .expect_err("should fail when unconfigured");

        assert_eq!(
            err,
            OcrError::NotConfigured {
                missing: vec!["api-url"]
            }
        );
        assert!(
            err.to_string().contains("api-url"),
            "guidance should name api-url: {err}"
        );
    }

    #[tokio::test]
    async fn maas_not_configured_requires_api_key() {
        let settings = OcrSettings {
            mode: OcrMode::Maas,
            api_url: Some("https://open.bigmodel.cn/api/paas/v4/layout_parsing".into()),
            api_key: None,
            timeout: None,
            model: None,
        };
        let transport = FakeTransport::with_response(OcrHttpResponse {
            status: 200,
            body: "{}".into(),
        });

        let err = recognize_image(b"png", &settings, &transport, std::future::pending::<()>())
            .await
            .expect_err("maas needs api-key");

        assert_eq!(
            err,
            OcrError::NotConfigured {
                missing: vec!["api-key"]
            }
        );
    }

    #[tokio::test]
    async fn success_layout_response_yields_reading_order_plain_text() {
        let transport = FakeTransport::with_response(OcrHttpResponse {
            status: 200,
            body: r#"{
                "layout_details": [[
                    {"index": 1, "label": "text", "content": "Hello"},
                    {"index": 2, "label": "image", "content": "http://img"},
                    {"index": 3, "label": "text", "content": "World"}
                ]]
            }"#
            .into(),
        });

        let text = recognize_image(
            b"fake-png-bytes",
            &configured_settings(),
            &transport,
            std::future::pending::<()>(),
        )
        .await
        .expect("success");

        assert_eq!(text, "Hello\nWorld");

        let request = transport
            .last_request
            .lock()
            .expect("lock")
            .clone()
            .expect("request captured");
        assert_eq!(request.url, "http://ocr.test/layout_parsing");
        assert_eq!(request.body["model"], "glm-ocr");
        let file = request.body["file"].as_str().expect("file string");
        assert!(file.starts_with("data:image/png;base64,"));
    }

    #[tokio::test]
    async fn cancelled_in_flight_request_returns_cancelled() {
        let transport = FakeTransport::hanging();
        let settings = configured_settings();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let recognize = recognize_image(b"fake-png-bytes", &settings, &transport, async move {
            let _ = cancel_rx.await;
        });

        // Cancel before the hanging transport is released.
        cancel_tx.send(()).expect("cancel");
        let err = recognize.await.expect_err("cancelled");
        assert_eq!(err, OcrError::Cancelled);

        // Late transport completion must not change the already-cancelled outcome.
        transport.release.notify_one();
    }

    #[tokio::test]
    async fn intentional_cancel_is_distinct_from_http_errors() {
        let transport = FakeTransport::hanging();
        let settings = configured_settings();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let join = tokio::spawn(async move {
            recognize_image(b"fake-png-bytes", &settings, &transport, async move {
                let _ = cancel_rx.await;
            })
            .await
        });

        cancel_tx.send(()).expect("cancel");
        let err = join.await.expect("join").expect_err("cancelled");
        assert!(matches!(err, OcrError::Cancelled));
        assert!(
            !matches!(err, OcrError::Http { .. } | OcrError::Network(_)),
            "cancel must not look like a transport failure"
        );
    }
}
