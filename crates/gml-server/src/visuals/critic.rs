//! The self-check of a locally drawn picture.

use std::time::Duration;

use base64::Engine as _;
use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use serde_json::{json, Value};

/// A picture rated at least this is good enough.
pub(crate) const GOOD_ENOUGH: f64 = 7.0;
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rating {
    pub score: f64,
    pub problems: Vec<String>,
    pub prompt: String,
}

fn has_cyrillic(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x0400..=0x052f))
}

/// The rating out of the checker's JSON answer, or `None` when it holds no score.
pub(crate) fn parse(reply: &serde_json::Map<String, Value>) -> Option<Rating> {
    let score = match reply.get("score")? {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().trim_end_matches("/10").trim().parse().ok()?,
        _ => return None,
    };
    let text = |key: &str| {
        reply
            .get(key)
            .and_then(Value::as_str)
            .map(|value| value.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|value| !has_cyrillic(value))
            .unwrap_or_default()
    };
    let problems = reply
        .get("problems")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some(Rating {
        score: score.clamp(0.0, 10.0),
        problems,
        prompt: text("prompt"),
    })
}

/// Ask the model to rate `image`. `None` when the model cannot be reached or does
/// not answer with a score (for instance because it cannot see pictures).
pub(crate) async fn rate(
    client: &dyn Backend,
    image: &[u8],
    media_type: &str,
    purpose: &str,
    prompt: &str,
) -> Option<Rating> {
    let threshold = format!("{GOOD_ENOUGH:.0}");
    let system = render_prompt(
        PromptId::VisualImageCriticSystem,
        json!({"threshold": threshold}),
    )
    .ok()?;
    let user = render_prompt(
        PromptId::VisualImageCriticUser,
        json!({"purpose": purpose, "prompt": prompt}),
    )
    .ok()?;
    let data_url = format!(
        "data:{media_type};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(image)
    );
    let messages = json!([
        {"role": "system", "content": system},
        {"role": "user", "content": [
            {"type": "text", "text": user},
            {"type": "image_url", "image_url": {"url": data_url}},
        ]},
    ]);
    let reply = tokio::time::timeout(
        TIMEOUT,
        client.chat_json(&messages, Some(false), Role::Compact.as_str()),
    )
    .await
    .map_err(|_| tracing::warn!("picture check timed out"))
    .ok()?
    .map_err(|error| tracing::warn!(%error, "picture check failed"))
    .ok()?;
    parse(&reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> serde_json::Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn a_score_is_read_from_a_number_or_a_text_and_kept_in_range() {
        let rating = parse(&object(json!({
            "score": 5.5,
            "problems": ["a hand floats beside the arm"],
            "prompt": "portrait, two hands",
        })))
        .unwrap();
        assert_eq!(rating.score, 5.5);
        assert_eq!(rating.problems, vec!["a hand floats beside the arm"]);
        assert_eq!(rating.prompt, "portrait, two hands");

        assert_eq!(
            parse(&object(json!({"score": "8.6/10"}))).unwrap().score,
            8.6
        );
        assert_eq!(parse(&object(json!({"score": 14}))).unwrap().score, 10.0);
        assert!(parse(&object(json!({"problems": []}))).is_none());
        assert!(parse(&object(json!({"score": "great"}))).is_none());
    }

    #[test]
    fn rewritten_prompts_in_another_language_are_dropped() {
        let rating = parse(&object(json!({
            "score": 3,
            "prompt": "портрет рыцаря",
        })))
        .unwrap();
        assert_eq!(rating.prompt, "");
    }
}
