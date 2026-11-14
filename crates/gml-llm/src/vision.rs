//! Pictures inside chat messages.
//!
//! A user message may carry its content as a list of parts: text parts and
//! `image_url` parts (`{"type":"image_url","image_url":{"url":"data:..."}}`).
//! Connectors that speak the Responses protocol turn the images into
//! `input_image` parts; the others pass the message through as it is.

use serde_json::{json, Value};

/// The image URLs (usually `data:` URIs) of a message content, in order.
pub fn image_urls(content: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(parts)) = content else {
        return Vec::new();
    };
    parts
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("image_url"))
        .filter_map(|part| {
            let image = part.get("image_url")?;
            image
                .as_str()
                .or_else(|| image.get("url").and_then(Value::as_str))
        })
        .map(str::to_string)
        .collect()
}

/// A Responses `message` item for a user turn made of text and pictures.
pub fn user_item_with_images(text: &str, images: &[String]) -> Value {
    let mut parts = Vec::new();
    if !text.trim().is_empty() {
        parts.push(json!({"type": "input_text", "text": text}));
    }
    for url in images {
        parts.push(json!({"type": "input_image", "image_url": url}));
    }
    json!({"type": "message", "role": "user", "content": parts})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found_in_either_part_shape_and_become_input_images() {
        let content = json!([
            {"type": "text", "text": "rate it"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
            {"type": "image_url", "image_url": "data:image/png;base64,BBBB"},
        ]);
        let urls = image_urls(Some(&content));
        assert_eq!(
            urls,
            vec!["data:image/png;base64,AAAA", "data:image/png;base64,BBBB"]
        );
        assert!(image_urls(Some(&json!("plain text"))).is_empty());

        let item = user_item_with_images("rate it", &urls);
        assert_eq!(item["content"][0]["type"], "input_text");
        assert_eq!(item["content"][1]["type"], "input_image");
        assert_eq!(
            item["content"][2]["image_url"],
            "data:image/png;base64,BBBB"
        );
    }
}
