use std::time::Duration;

/// Dual-mode GLM-OCR deployment target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    /// Local / self-hosted GLM-OCR HTTP endpoint.
    Selfhosted,
    /// Zhipu MaaS cloud endpoint.
    Maas,
}

impl OcrMode {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selfhosted => "selfhosted",
            Self::Maas => "maas",
        }
    }
}

/// Raw OCR settings as loaded from config (may be incomplete).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrSettings {
    pub mode: Option<OcrMode>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    /// Request timeout. `None` means use the client default (~60s).
    pub timeout: Option<Duration>,
    /// Model name for the wire format. Defaults to `glm-ocr` when unset.
    pub model: Option<String>,
}

impl OcrSettings {
    #[allow(dead_code)]
    pub fn is_effectively_empty(&self) -> bool {
        self.mode.is_none()
            && self
                .api_url
                .as_ref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
            && self
                .api_key
                .as_ref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
    }
}

/// Settings validated and ready for an HTTP OCR request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOcrSettings {
    pub mode: OcrMode,
    pub api_url: String,
    pub api_key: String,
    pub timeout: Duration,
    pub model: String,
}

pub const DEFAULT_OCR_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_OCR_MODEL: &str = "glm-ocr";
