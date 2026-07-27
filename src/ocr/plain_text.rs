use serde::Deserialize;
use serde_json::Value;

use super::settings::OcrError;

/// Zhipu-compatible layout_parsing response (fields we care about).
#[derive(Debug, Deserialize)]
struct LayoutParsingResponse {
    #[serde(default)]
    layout_details: Option<Vec<Vec<LayoutDetail>>>,
}

#[derive(Debug, Deserialize)]
struct LayoutDetail {
    #[serde(default)]
    index: Option<i64>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    content: Option<String>,
}

/// Build reading-order plain text from a layout_parsing JSON body.
///
/// Prefers concatenating textual `layout_details` region `content` values in
/// index order. Does not use `md_results` as the primary dialog content.
pub fn plain_text_from_layout_response(body: &Value) -> Result<String, OcrError> {
    let parsed: LayoutParsingResponse = serde_json::from_value(body.clone())
        .map_err(|e| OcrError::Response(format!("invalid layout_parsing response: {e}")))?;

    let Some(pages) = parsed.layout_details else {
        return Ok(String::new());
    };

    let mut parts = Vec::new();
    for page in pages {
        let mut regions: Vec<LayoutDetail> = page
            .into_iter()
            .filter(|r| is_textual_label(r.label.as_deref()))
            .collect();
        regions.sort_by_key(|r| r.index.unwrap_or(i64::MAX));
        for region in regions {
            if let Some(content) = region.content {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
        }
    }

    Ok(parts.join("\n"))
}

fn is_textual_label(label: Option<&str>) -> bool {
    matches!(label, Some("text") | Some("formula") | Some("table"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reading_order_plain_text_from_layout_details() {
        let body = json!({
            "id": "task_1",
            "created": 1,
            "model": "GLM-OCR",
            "md_results": "# ignored markdown",
            "layout_details": [[
                {"index": 2, "label": "text", "content": "second line"},
                {"index": 1, "label": "text", "content": "first line"},
                {"index": 3, "label": "image", "content": "https://example.invalid/x.png"},
                {"index": 4, "label": "formula", "content": "E=mc^2"}
            ]]
        });

        let text = plain_text_from_layout_response(&body).expect("parse");
        assert_eq!(text, "first line\nsecond line\nE=mc^2");
        assert!(!text.contains("ignored markdown"));
        assert!(!text.contains("https://example.invalid"));
    }
}
