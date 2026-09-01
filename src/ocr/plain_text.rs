use serde_json::Value;

use super::error::OcrError;

/// Build reading-order plain text from a GLM-OCR HTTP response body.
///
/// Supports:
/// - Zhipu / self-hosted layout parsing (`layout_details` / `md_results`)
/// - Ollama `/api/generate` (`response`)
/// - OpenAI-compatible chat completions (`choices[0].message.content`)
pub fn plain_text_from_layout_response(body: &[u8]) -> Result<String, OcrError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| OcrError::InvalidResponse(format!("JSON decode failed: {e}")))?;

    if let Some(msg) = api_error_from_value(&value) {
        return Err(OcrError::Api(msg));
    }

    if let Some(text) = plain_text_from_layout_details(&value) {
        return Ok(text);
    }

    if let Some(md) = value.get("md_results").and_then(|v| v.as_str()) {
        return Ok(md.to_string());
    }

    // Ollama generate / chat-style completion payload.
    if let Some(text) = value.get("response").and_then(|v| v.as_str()) {
        return Ok(text.to_string());
    }

    if let Some(text) = plain_text_from_openai_chat(&value) {
        return Ok(text);
    }

    Err(OcrError::InvalidResponse(
        "response contained neither layout_details, md_results, response, nor choices".into(),
    ))
}

fn api_error_from_value(value: &Value) -> Option<String> {
    value
        .pointer("/error/message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            // Ollama often returns `{"error":"…"}` as a string.
            value
                .get("error")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            // Some error payloads use top-level message without success fields.
            let has_success_fields = value.get("layout_details").is_some()
                || value.get("md_results").is_some()
                || value.get("response").is_some()
                || value.get("choices").is_some();
            if has_success_fields {
                None
            } else {
                value
                    .get("message")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }
        })
}

fn plain_text_from_layout_details(value: &Value) -> Option<String> {
    let layout = value.get("layout_details")?;
    let pages = layout.as_array()?;
    let mut lines: Vec<String> = Vec::new();

    for page in pages {
        let regions = page.as_array()?;
        // Sort by index when present to preserve reading order.
        let mut indexed: Vec<(i64, &str)> = Vec::new();
        for (fallback_i, region) in regions.iter().enumerate() {
            let content = region
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if content.is_empty() {
                continue;
            }
            // Skip non-textual side channels if labeled as figure-only without text.
            let label = region
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("text");
            if label == "figure" || label == "layout_visualization" {
                continue;
            }
            let index = region
                .get("index")
                .and_then(|v| v.as_i64())
                .unwrap_or(fallback_i as i64);
            indexed.push((index, content));
        }
        indexed.sort_by_key(|(i, _)| *i);
        for (_, content) in indexed {
            lines.push(content.to_string());
        }
    }

    Some(lines.join("\n"))
}

fn plain_text_from_openai_chat(value: &Value) -> Option<String> {
    let content = value.pointer("/choices/0/message/content")?;
    let raw = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                if part.get("type").and_then(|v| v.as_str()) == Some("text") {
                    part.get("text").and_then(|v| v.as_str())
                } else {
                    part.get("text").and_then(|v| v.as_str())
                }
            })
            .collect::<Vec<_>>()
            .join(""),
        _ => return None,
    };
    let text = strip_think_tags(&raw).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn strip_think_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        rest = &rest[start + "<think>".len()..];
        if let Some(end) = rest.find("</think>") {
            rest = &rest[end + "</think>".len()..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_string_content() {
        let body = br#"{"choices":[{"message":{"content":"  line one\nline two  "}}]}"#;
        assert_eq!(
            plain_text_from_layout_response(body).unwrap(),
            "line one\nline two"
        );
    }

    #[test]
    fn openai_strips_think_tags() {
        let body = br#"{"choices":[{"message":{"content":"<think>ignore</think>\nHello"}}]}"#;
        assert_eq!(plain_text_from_layout_response(body).unwrap(), "Hello");
    }

    #[test]
    fn openai_array_content() {
        let body = br#"{"choices":[{"message":{"content":[{"type":"text","text":"abc"}]}}]}"#;
        assert_eq!(plain_text_from_layout_response(body).unwrap(), "abc");
    }
}
