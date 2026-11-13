use axum::http::StatusCode;
use gml_config::ContentRating;
use serde_json::{Map, Value};

use crate::ImageServiceError;

const SAFE_IMAGE_GUIDANCE: &str =
    "Keep the illustration suitable for a general audience. Depict any people in appropriate clothing and keep the scene non-sexual and non-graphic.";
const SAFE_NEGATIVE_PROMPT: &str = "nudity, explicit sexual content, graphic gore";

pub(super) fn prepare_request(
    request: &Map<String, Value>,
    rating: ContentRating,
) -> Result<Map<String, Value>, ImageServiceError> {
    let mut prepared = request.clone();
    let Some(prompt) = request.get("prompt").and_then(Value::as_str).map(str::trim) else {
        return Ok(prepared);
    };
    if rating == ContentRating::Adult || prompt.is_empty() {
        return Ok(prepared);
    }
    if contains_adult_tags(prompt) {
        return Err(ImageServiceError {
            status: StatusCode::BAD_REQUEST,
            message: "The image prompt contains tags restricted to Adult mode.".to_string(),
            code: Some("image_prompt_requires_adult"),
        });
    }
    let negative = request
        .get("negative_prompt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let negative = if negative.is_empty() {
        SAFE_NEGATIVE_PROMPT.to_string()
    } else {
        format!("{negative}, {SAFE_NEGATIVE_PROMPT}")
    };
    prepared.insert(
        "prompt".to_string(),
        Value::String(format!("{SAFE_IMAGE_GUIDANCE}\n\n{prompt}")),
    );
    prepared.insert("negative_prompt".to_string(), Value::String(negative));
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn safe_rejects_positive_adult_tags_and_adult_preserves_them() {
        let request = json!({"prompt": "portrait, (NuDe:1.2), sex", "seed": 42});
        let request = request.as_object().unwrap();
        let error = prepare_request(request, ContentRating::Safe).unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert_eq!(error.code, Some("image_prompt_requires_adult"));
        assert_eq!(
            prepare_request(request, ContentRating::Adult).unwrap(),
            *request
        );
    }

    #[test]
    fn safe_adds_guidance_and_keeps_the_existing_negative_prompt() {
        let request = json!({"prompt": "a castle in Sussex", "negative_prompt": "text, nudity"});
        let prepared = prepare_request(request.as_object().unwrap(), ContentRating::Safe).unwrap();
        let prompt = prepared["prompt"].as_str().unwrap();
        assert!(prompt.starts_with(SAFE_IMAGE_GUIDANCE));
        assert!(prompt.ends_with("a castle in Sussex"));
        let negative = prepared["negative_prompt"].as_str().unwrap();
        assert!(negative.starts_with("text, nudity,"));
    }
}

fn contains_adult_tags(prompt: &str) -> bool {
    prompt
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "nsfw"
                    | "nude"
                    | "nudes"
                    | "nudity"
                    | "naked"
                    | "topless"
                    | "sex"
                    | "porn"
                    | "pornographic"
                    | "pornography"
                    | "hentai"
                    | "ню"
                    | "секс"
                    | "секса"
                    | "порно"
                    | "обнажённый"
                    | "обнажённая"
                    | "обнаженные"
                    | "обнажённые"
                    | "нагота"
            )
        })
}
