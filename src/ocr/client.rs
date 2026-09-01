use std::future::Future;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};

use super::config::{
    DEFAULT_OCR_MODEL, DEFAULT_OCR_TIMEOUT, OcrMode, OcrSettings, ResolvedOcrSettings,
};
use super::error::OcrError;
use super::http::{HttpRequest, HttpResponse, HttpTransport, TransportError};
use super::plain_text::plain_text_from_layout_response;

/// Validate raw config settings into a resolved request config.
///
/// Returns [`OcrError::NotConfigured`] when required `[ocr]` keys are missing.
pub fn resolve_settings(settings: &OcrSettings) -> Result<ResolvedOcrSettings, OcrError> {
    let mut missing = Vec::new();

    let mode = match settings.mode {
        Some(m) => m,
        None => {
            missing.push("mode");
            OcrMode::Selfhosted // placeholder; unused if missing non-empty
        }
    };

    let api_url = settings
        .api_url
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if api_url.is_none() {
        missing.push("api-url");
    }

    let api_key_raw = settings
        .api_key
        .as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // MaaS requires an API key; selfhosted accepts any key (including empty).
    if mode == OcrMode::Maas && api_key_raw.is_none() {
        missing.push("api-key");
    }

    if !missing.is_empty() {
        return Err(OcrError::NotConfigured { missing });
    }

    Ok(ResolvedOcrSettings {
        mode,
        api_url: api_url.expect("api-url checked"),
        api_key: api_key_raw.unwrap_or_default(),
        timeout: settings.timeout.unwrap_or(DEFAULT_OCR_TIMEOUT),
        model: settings
            .model
            .as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_OCR_MODEL.to_string()),
    })
}

/// Run OCR: validate settings, POST layout-parsing request, map to plain text.
///
/// `cancel` resolves when the caller wants to abort (e.g. dialog closed). The
/// in-flight transport future is dropped and [`OcrError::Cancelled`] is returned.
pub async fn recognize_text<T, C>(
    image_png: &[u8],
    settings: &OcrSettings,
    transport: &T,
    cancel: C,
) -> Result<String, OcrError>
where
    T: HttpTransport,
    C: Future<Output = ()> + Send,
{
    let resolved = resolve_settings(settings)?;
    recognize_with_resolved(image_png, &resolved, transport, cancel).await
}

async fn recognize_with_resolved<T, C>(
    image_png: &[u8],
    settings: &ResolvedOcrSettings,
    transport: &T,
    cancel: C,
) -> Result<String, OcrError>
where
    T: HttpTransport,
    C: Future<Output = ()> + Send,
{
    if image_png.is_empty() {
        return Err(OcrError::Encode("image bytes are empty".into()));
    }

    let request = build_request(image_png, settings)?;
    tokio::select! {
        biased;
        _ = cancel => Err(OcrError::Cancelled),
        result = transport.send(request) => {
            let response = result.map_err(OcrError::from)?;
            plain_text_from_layout_response(&response.body)
        }
    }
}

/// Wire format selected from mode + URL path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireFormat {
    /// Zhipu MaaS / glmocr HTTP: `{model, file: data-url}`.
    LayoutParsing,
    /// Local Ollama: `POST /api/generate` with `{model, prompt, images, stream}`.
    OllamaGenerate,
    /// OpenAI-compatible: `POST /v1/chat/completions` with a vision message.
    OpenAiChat,
}

fn looks_like_openai_base(url: &str) -> bool {
    url.trim().trim_end_matches('/').ends_with("/v1")
}

fn wire_format(settings: &ResolvedOcrSettings) -> WireFormat {
    if settings.api_url.contains("/api/generate") {
        WireFormat::OllamaGenerate
    } else if settings.api_url.contains("/chat/completions")
        || looks_like_openai_base(&settings.api_url)
    {
        WireFormat::OpenAiChat
    } else {
        WireFormat::LayoutParsing
    }
}

fn request_url(settings: &ResolvedOcrSettings) -> String {
    let trimmed = settings.api_url.trim().trim_end_matches('/');
    if wire_format(settings) == WireFormat::OpenAiChat && looks_like_openai_base(trimmed) {
        format!("{trimmed}/chat/completions")
    } else {
        trimmed.to_string()
    }
}

const OLLAMA_OCR_PROMPT: &str = "请识别图中全部文字，按阅读顺序输出纯文本，不要解释。";

fn build_request(
    image_png: &[u8],
    settings: &ResolvedOcrSettings,
) -> Result<HttpRequest, OcrError> {
    let b64 = BASE64.encode(image_png);
    let body = match wire_format(settings) {
        WireFormat::LayoutParsing => {
            let file = format!("data:image/png;base64,{b64}");
            serde_json::json!({
                "model": settings.model,
                "file": file,
            })
        }
        WireFormat::OllamaGenerate => serde_json::json!({
            "model": settings.model,
            "prompt": OLLAMA_OCR_PROMPT,
            "images": [b64],
            "stream": false,
        }),
        WireFormat::OpenAiChat => {
            let file = format!("data:image/png;base64,{b64}");
            serde_json::json!({
                "model": settings.model,
                "stream": false,
                "max_tokens": 2048,
                "chat_template_kwargs": {"enable_thinking": false},
                "messages": [{
                    "role": "user",
                    "content": [
                        {"type": "text", "text": OLLAMA_OCR_PROMPT},
                        {"type": "image_url", "image_url": {"url": file}},
                    ],
                }],
            })
        }
    };
    let body_bytes = serde_json::to_vec(&body)
        .map_err(|e| OcrError::Encode(format!("request JSON encode failed: {e}")))?;

    let mut headers = vec![("Content-Type".into(), "application/json".into())];
    if !settings.api_key.is_empty() {
        headers.push((
            "Authorization".into(),
            format!("Bearer {}", settings.api_key),
        ));
    }

    Ok(HttpRequest {
        url: request_url(settings),
        headers,
        body: body_bytes,
        timeout: settings.timeout,
    })
}

/// Helper for tests / callers that already hold a custom async send fn.
#[allow(dead_code)]
pub async fn recognize_with_sender<F, Fut>(
    image_png: &[u8],
    settings: &OcrSettings,
    send: F,
) -> Result<String, OcrError>
where
    F: FnOnce(HttpRequest) -> Fut + Send,
    Fut: Future<Output = Result<HttpResponse, TransportError>> + Send,
{
    let resolved = resolve_settings(settings)?;
    if image_png.is_empty() {
        return Err(OcrError::Encode("image bytes are empty".into()));
    }
    let request = build_request(image_png, &resolved)?;
    let response = send(request).await.map_err(OcrError::from)?;
    plain_text_from_layout_response(&response.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::http::{HttpResponse, TransportError};
    use std::future;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::{Notify, oneshot};

    type FakeHandler = Box<dyn FnMut(HttpRequest) -> Result<HttpResponse, TransportError> + Send>;

    struct FakeTransport {
        handler: Arc<Mutex<FakeHandler>>,
    }

    impl FakeTransport {
        fn new<F>(f: F) -> Self
        where
            F: FnMut(HttpRequest) -> Result<HttpResponse, TransportError> + Send + 'static,
        {
            Self {
                handler: Arc::new(Mutex::new(Box::new(f))),
            }
        }
    }

    impl HttpTransport for FakeTransport {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            let mut guard = self.handler.lock().expect("fake transport lock");
            (guard)(request)
        }
    }

    /// Transport that waits until [`Notify::notify_one`] before completing.
    struct HangingTransport {
        release: Arc<Notify>,
    }

    impl HangingTransport {
        fn new() -> Self {
            Self {
                release: Arc::new(Notify::new()),
            }
        }
    }

    impl HttpTransport for HangingTransport {
        async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.release.notified().await;
            Ok(HttpResponse {
                status: 200,
                body: br#"{"layout_details":[[]]}"#.to_vec(),
            })
        }
    }

    fn never_cancel() -> impl Future<Output = ()> + Send {
        future::pending()
    }

    fn tiny_png() -> Vec<u8> {
        // Minimal valid 1x1 PNG
        vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x05, 0xFE,
            0xD4, 0xEF, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn not_configured_when_settings_empty() {
        let err = resolve_settings(&OcrSettings::default()).unwrap_err();
        match err {
            OcrError::NotConfigured { missing } => {
                assert!(missing.contains(&"mode"));
                assert!(missing.contains(&"api-url"));
            }
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn not_configured_message_names_keys() {
        let err = resolve_settings(&OcrSettings::default()).unwrap_err();
        let msg = err.dialog_message();
        assert!(msg.contains("mode"), "{msg}");
        assert!(msg.contains("api-url"), "{msg}");
        assert!(msg.contains("[ocr]"), "{msg}");
    }

    #[test]
    fn maas_requires_api_key() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://open.bigmodel.cn/api/paas/v4/layout_parsing".into()),
            api_key: None,
            timeout: None,
            model: None,
        };
        let err = resolve_settings(&settings).unwrap_err();
        match err {
            OcrError::NotConfigured { missing } => assert_eq!(missing, vec!["api-key"]),
            other => panic!("expected NotConfigured, got {other:?}"),
        }
    }

    #[test]
    fn selfhosted_allows_empty_api_key() {
        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:5002/glmocr/parse".into()),
            api_key: None,
            timeout: Some(Duration::from_secs(30)),
            model: None,
        };
        let resolved = resolve_settings(&settings).expect("selfhosted without key");
        assert_eq!(resolved.api_key, "");
        assert_eq!(resolved.timeout, Duration::from_secs(30));
        assert_eq!(resolved.model, "glm-ocr");
    }

    #[tokio::test]
    async fn success_layout_details_to_plain_text() {
        let transport = FakeTransport::new(|req| {
            assert!(req.url.contains("layout_parsing") || req.url.contains("glmocr"));
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k == "Authorization" && v.starts_with("Bearer "))
            );
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["model"], "glm-ocr");
            let file = body["file"].as_str().unwrap();
            assert!(file.starts_with("data:image/png;base64,"));

            let response = serde_json::json!({
                "md_results": "# Title\n\nignored when layout_details present",
                "layout_details": [[
                    {"index": 1, "label": "text", "content": "Second line"},
                    {"index": 0, "label": "title", "content": "First line"},
                    {"index": 2, "label": "figure", "content": ""},
                ]]
            });
            Ok(HttpResponse {
                status: 200,
                body: serde_json::to_vec(&response).unwrap(),
            })
        });

        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://example.test/api/paas/v4/layout_parsing".into()),
            api_key: Some("test-key".into()),
            timeout: Some(Duration::from_secs(5)),
            model: None,
        };

        let text = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .expect("success");
        assert_eq!(text, "First line\nSecond line");
    }

    #[tokio::test]
    async fn success_ollama_generate_to_plain_text() {
        let transport = FakeTransport::new(|req| {
            assert!(req.url.contains("/api/generate"));
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["model"], "glm-ocr:latest");
            assert_eq!(body["stream"], false);
            assert!(body["prompt"].as_str().unwrap().contains("文字"));
            let images = body["images"].as_array().unwrap();
            assert_eq!(images.len(), 1);
            assert!(!images[0].as_str().unwrap().is_empty());
            assert!(body.get("file").is_none());

            Ok(HttpResponse {
                status: 200,
                body: br#"{"model":"glm-ocr:latest","response":"hello from ollama","done":true}"#
                    .to_vec(),
            })
        });

        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:11434/api/generate".into()),
            api_key: None,
            timeout: Some(Duration::from_secs(5)),
            model: Some("glm-ocr:latest".into()),
        };

        let text = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .expect("success");
        assert_eq!(text, "hello from ollama");
    }

    #[tokio::test]
    async fn success_openai_chat_completions_to_plain_text() {
        let transport = FakeTransport::new(|req| {
            assert_eq!(req.url, "http://127.0.0.1:8000/v1/chat/completions");
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k == "Authorization" && v == "Bearer test-key")
            );
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["model"], "Qwen3.8");
            assert_eq!(body["stream"], false);
            assert_eq!(body["max_tokens"], 2048);
            assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
            let content = body["messages"][0]["content"].as_array().unwrap();
            assert_eq!(content[0]["type"], "text");
            assert!(content[0]["text"].as_str().unwrap().contains("文字"));
            assert_eq!(content[1]["type"], "image_url");
            let url = content[1]["image_url"]["url"].as_str().unwrap();
            assert!(url.starts_with("data:image/png;base64,"));

            Ok(HttpResponse {
                status: 200,
                body: br#"{"choices":[{"message":{"role":"assistant","content":"\n\nHello from Qwen"}}]}"#
                    .to_vec(),
            })
        });

        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:8000/v1".into()),
            api_key: Some("test-key".into()),
            timeout: Some(Duration::from_secs(5)),
            model: Some("Qwen3.8".into()),
        };

        let text = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .expect("success");
        assert_eq!(text, "Hello from Qwen");
    }

    #[tokio::test]
    async fn maps_http_error_status() {
        let transport = FakeTransport::new(|_req| {
            Err(TransportError::Http {
                status: 503,
                body: "service unavailable".into(),
            })
        });

        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:9/glmocr/parse".into()),
            api_key: Some("x".into()),
            timeout: None,
            model: None,
        };

        let err = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .unwrap_err();
        match err {
            OcrError::Http { status, message } => {
                assert_eq!(status, 503);
                assert!(message.contains("service unavailable"));
            }
            other => panic!("expected Http, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn maps_api_error_json_body() {
        let transport = FakeTransport::new(|_req| {
            Err(TransportError::Http {
                status: 401,
                body: r#"{"error":{"message":"Invalid API key","code":"401"}}"#.into(),
            })
        });

        let settings = OcrSettings {
            mode: Some(OcrMode::Maas),
            api_url: Some("https://example.test/layout_parsing".into()),
            api_key: Some("bad".into()),
            timeout: None,
            model: None,
        };

        let err = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .unwrap_err();
        assert_eq!(err, OcrError::Api("Invalid API key".into()));
    }

    #[tokio::test]
    async fn maps_network_failure() {
        let transport =
            FakeTransport::new(|_req| Err(TransportError::Network("connection refused".into())));

        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:9/glmocr/parse".into()),
            api_key: None,
            timeout: None,
            model: None,
        };

        let err = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .unwrap_err();
        match err {
            OcrError::Network(msg) => assert!(msg.contains("connection refused")),
            other => panic!("expected Network, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn maps_timeout() {
        let transport = FakeTransport::new(|_req| Err(TransportError::Timeout));

        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:9/glmocr/parse".into()),
            api_key: None,
            timeout: Some(Duration::from_millis(1)),
            model: None,
        };

        let err = recognize_text(&tiny_png(), &settings, &transport, never_cancel())
            .await
            .unwrap_err();
        assert_eq!(err, OcrError::Timeout);
        assert!(err.dialog_message().to_lowercase().contains("timed out"));
    }

    #[tokio::test]
    async fn cancelled_in_flight_request_returns_cancelled() {
        let transport = HangingTransport::new();
        let release = transport.release.clone();
        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:9/glmocr/parse".into()),
            api_key: None,
            timeout: None,
            model: None,
        };
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let png = tiny_png();

        let recognize = recognize_text(&png, &settings, &transport, async move {
            let _ = cancel_rx.await;
        });

        cancel_tx.send(()).expect("cancel");
        let err = recognize.await.expect_err("cancelled");
        assert_eq!(err, OcrError::Cancelled);

        // Late transport completion must not change the already-cancelled outcome.
        release.notify_one();
    }

    #[tokio::test]
    async fn intentional_cancel_is_distinct_from_http_errors() {
        let transport = HangingTransport::new();
        let settings = OcrSettings {
            mode: Some(OcrMode::Selfhosted),
            api_url: Some("http://127.0.0.1:9/glmocr/parse".into()),
            api_key: None,
            timeout: None,
            model: None,
        };
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let png = tiny_png();

        let join = tokio::spawn(async move {
            recognize_text(&png, &settings, &transport, async move {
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
