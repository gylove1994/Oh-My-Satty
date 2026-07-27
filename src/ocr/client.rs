use std::future::Future;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};

use super::plain_text::plain_text_from_layout_response;
use super::settings::{OcrError, ValidatedOcrSettings};

/// Outgoing layout_parsing HTTP request built by the OCR client.
#[derive(Debug, Clone)]
pub struct OcrHttpRequest {
    pub url: String,
    pub api_key: Option<String>,
    pub timeout: Duration,
    pub body: Value,
}

/// Minimal HTTP response needed by the OCR client.
#[derive(Debug, Clone)]
pub struct OcrHttpResponse {
    pub status: u16,
    pub body: Value,
}

/// Injectable HTTP transport for the OCR client seam.
pub trait OcrHttpClient: Send + Sync {
    fn send(
        &self,
        request: OcrHttpRequest,
    ) -> impl Future<Output = Result<OcrHttpResponse, OcrError>> + Send;
}

/// Production HTTP client using reqwest.
#[derive(Debug, Default, Clone)]
pub struct ReqwestHttpClient {
    client: reqwest::Client,
}

impl ReqwestHttpClient {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

impl OcrHttpClient for ReqwestHttpClient {
    async fn send(&self, request: OcrHttpRequest) -> Result<OcrHttpResponse, OcrError> {
        let mut builder = self
            .client
            .post(&request.url)
            .timeout(request.timeout)
            .header("Content-Type", "application/json")
            .json(&request.body);

        if let Some(key) = request.api_key.as_deref() {
            builder = builder.header("Authorization", format!("Bearer {key}"));
        }

        let response = builder.send().await.map_err(|e| {
            if e.is_timeout() {
                OcrError::Timeout
            } else {
                OcrError::Network(e.to_string())
            }
        })?;

        let status = response.status().as_u16();
        let body: Value = response
            .json()
            .await
            .map_err(|e| OcrError::Response(format!("failed to decode JSON response: {e}")))?;

        Ok(OcrHttpResponse { status, body })
    }
}

/// Run OCR: encode PNG bytes, POST layout_parsing, return reading-order plain text.
///
/// `cancel` completes when the caller wants the in-flight request abandoned.
pub async fn recognize<C>(
    image_bytes: &[u8],
    settings: &ValidatedOcrSettings,
    http: &C,
    cancel: impl Future<Output = ()> + Send,
) -> Result<String, OcrError>
where
    C: OcrHttpClient,
{
    let request = build_request(image_bytes, settings)?;

    let send_fut = http.send(request);
    tokio::pin!(cancel);

    let response = tokio::select! {
        _ = &mut cancel => return Err(OcrError::Cancelled),
        result = send_fut => result?,
    };

    if !(200..300).contains(&response.status) {
        let detail = response
            .body
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| response.body.to_string());
        return Err(OcrError::Api(format!(
            "HTTP {}: {}",
            response.status,
            truncate(&detail, 300)
        )));
    }

    if response.body.get("error").is_some() {
        let detail = response
            .body
            .get("error")
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown API error".into());
        return Err(OcrError::Api(detail));
    }

    plain_text_from_layout_response(&response.body)
}

fn build_request(
    image_bytes: &[u8],
    settings: &ValidatedOcrSettings,
) -> Result<OcrHttpRequest, OcrError> {
    if image_bytes.is_empty() {
        return Err(OcrError::Response(
            "cannot run OCR on empty image bytes".into(),
        ));
    }

    let b64 = BASE64.encode(image_bytes);
    let file = format!("data:image/png;base64,{b64}");

    Ok(OcrHttpRequest {
        url: settings.api_url.clone(),
        api_key: settings.api_key.clone(),
        timeout: settings.timeout,
        body: json!({
            "model": settings.model,
            "file": file,
        }),
    })
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max).collect();
        format!("{truncated}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::settings::{OcrMode, OcrSettings, validate_ocr_settings};
    use serde_json::json;
    use std::sync::Mutex;

    struct FakeHttp {
        last_request: Mutex<Option<OcrHttpRequest>>,
        response: OcrHttpResponse,
    }

    impl OcrHttpClient for FakeHttp {
        async fn send(&self, request: OcrHttpRequest) -> Result<OcrHttpResponse, OcrError> {
            *self.last_request.lock().unwrap() = Some(request);
            Ok(self.response.clone())
        }
    }

    fn ready_selfhosted() -> ValidatedOcrSettings {
        validate_ocr_settings(&OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://ocr.test/layout_parsing".into()),
            api_key: None,
            timeout_secs: Some(12),
        })
        .unwrap()
    }

    fn ready_maas() -> ValidatedOcrSettings {
        validate_ocr_settings(&OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://maas.test/api/paas/v4/layout_parsing".into()),
            api_key: Some("secret-key".into()),
            timeout_secs: None,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn successful_layout_response_becomes_reading_order_plain_text() {
        let http = FakeHttp {
            last_request: Mutex::new(None),
            response: OcrHttpResponse {
                status: 200,
                body: json!({
                    "id": "t1",
                    "created": 1,
                    "model": "GLM-OCR",
                    "md_results": "# Title from markdown",
                    "layout_details": [[
                        {"index": 1, "label": "text", "content": "Hello"},
                        {"index": 2, "label": "text", "content": "World"}
                    ]]
                }),
            },
        };

        let png = b"\x89PNG\r\n\x1a\nfake";
        let text = recognize(png, &ready_selfhosted(), &http, std::future::pending())
            .await
            .expect("OCR success");

        assert_eq!(text, "Hello\nWorld");

        let req = http
            .last_request
            .lock()
            .unwrap()
            .clone()
            .expect("request recorded");
        assert_eq!(req.url, "http://ocr.test/layout_parsing");
        assert_eq!(req.api_key, None);
        assert_eq!(req.body["model"], "glm-ocr");
        let file = req.body["file"].as_str().unwrap();
        assert!(file.starts_with("data:image/png;base64,"));
        assert!(!file.contains("localhost"), "must not guess localhost URL");
    }

    #[tokio::test]
    async fn maas_settings_send_bearer_key_to_configured_url() {
        let http = FakeHttp {
            last_request: Mutex::new(None),
            response: OcrHttpResponse {
                status: 200,
                body: json!({
                    "layout_details": [[{"index": 1, "label": "text", "content": "ok"}]]
                }),
            },
        };

        let text = recognize(b"png-bytes", &ready_maas(), &http, std::future::pending())
            .await
            .expect("OCR success");
        assert_eq!(text, "ok");

        let req = http.last_request.lock().unwrap().clone().unwrap();
        assert_eq!(req.url, "https://maas.test/api/paas/v4/layout_parsing");
        assert_eq!(req.api_key.as_deref(), Some("secret-key"));
    }

    #[tokio::test]
    async fn cancel_future_aborts_before_result() {
        struct HangingHttp;
        impl OcrHttpClient for HangingHttp {
            async fn send(&self, _request: OcrHttpRequest) -> Result<OcrHttpResponse, OcrError> {
                std::future::pending::<()>().await;
                unreachable!()
            }
        }

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let cancel = async move {
            let _ = rx.await;
        };

        let join = tokio::spawn(async move {
            recognize(b"png", &ready_selfhosted(), &HangingHttp, cancel).await
        });

        tx.send(()).unwrap();
        let err = join.await.unwrap().unwrap_err();
        assert_eq!(err, OcrError::Cancelled);
    }
}
