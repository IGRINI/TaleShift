//! The application's own pictures, read back to serve as reference images.

use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine as _;
use gml_persistence::DialogRuntime;
use serde_json::{json, Value};

use super::english::in_english;

use super::super::{
    character_asset_segments, fetch_generated_image_bytes, generate_image_with_references,
    image_extension_from_bytes, sidecar_image_path, AppState, ImageServiceError,
    IMAGE_PROVIDER_LOCAL,
};

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    Some(match image_extension_from_bytes(bytes)? {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    })
}

pub(crate) fn read_uploads(
    value: Option<Value>,
) -> Result<Vec<gml_llm::ImageReference>, ImageServiceError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let invalid = |message| ImageServiceError::new(StatusCode::BAD_REQUEST, message);
    let items = value
        .as_array()
        .ok_or_else(|| invalid("references must be an array"))?;
    if items.len() > 6 {
        return Err(invalid("at most six reference images are supported"));
    }
    items
        .iter()
        .map(|item| {
            let encoded = item
                .as_str()
                .ok_or_else(|| invalid("expected a base64 reference image"))?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| invalid("invalid base64 reference image"))?;
            let media_type = media_type(&bytes)
                .ok_or_else(|| invalid("expected a PNG, JPEG or WebP reference image"))?;
            Ok(gml_llm::ImageReference {
                bytes,
                media_type: media_type.to_string(),
            })
        })
        .collect()
}

/// The bytes of a stored picture, or `None` when it cannot be read, so the
/// caller draws from the description alone.
pub(crate) async fn reference_image(
    state: &AppState,
    url: &str,
) -> Option<gml_llm::ImageReference> {
    let bytes = if let Some(path) = sidecar_image_path(url) {
        fetch_generated_image_bytes(state, &path).await.ok()?
    } else if let Some((character_id, filename)) = character_asset_segments(url) {
        let store = state.character_store.clone();
        let (character_id, filename) = (character_id.to_string(), filename.to_string());
        tokio::task::spawn_blocking(move || {
            store
                .lock()
                .expect("character store lock poisoned")
                .read_asset(&character_id, &filename)
        })
        .await
        .ok()?
        .ok()??
    } else {
        return None;
    };
    let media_type = media_type(&bytes)?.to_string();
    Some(gml_llm::ImageReference { bytes, media_type })
}

/// The chat's own model, for the steps of a picture that need one.
pub(crate) fn chat_client(runtime: &DialogRuntime) -> Arc<dyn gml_llm::Backend> {
    let client = (runtime.session.npc_client_factory)();
    client.set_model(runtime.session.model_binding().model_id());
    client
}

/// The saved picture of a generation result: its bytes and media type.
async fn generated_bytes(state: &AppState, generated: &Value) -> Option<(Vec<u8>, &'static str)> {
    let url = generated
        .get("images")?
        .as_array()?
        .first()?
        .get("url")?
        .as_str()?;
    let path = sidecar_image_path(url)?;
    let bytes = fetch_generated_image_bytes(state, &path).await.ok()?;
    let media_type = media_type(&bytes)?;
    Some((bytes, media_type))
}

/// Draw one picture. With a reference (the URL of an earlier picture of the same
/// character and the edit prompt that goes with it) the picture is an edit of it;
/// without one, or when it cannot be read, `prompt` draws it from the description.
///
/// A local picture is checked as soon as it exists (see [`super::critic`]): when
/// the rating is low and the settings allow it, the prompt is corrected and the
/// picture is drawn again, and the best one of the tries is returned.
pub(crate) async fn generate_picture(
    state: &AppState,
    client: &dyn gml_llm::Backend,
    purpose: &str,
    prompt: &str,
    reference: Option<(&str, &str)>,
    width: u32,
    height: u32,
) -> Result<Value, ImageServiceError> {
    let mut prompt = prompt.to_string();
    let mut references = Vec::new();
    if let Some((url, edit_prompt)) = reference {
        if let Some(image) = reference_image(state, url).await {
            references.push(image);
            prompt = edit_prompt.to_string();
        }
    }
    let mut prompt = in_english(client, &prompt).await.ok_or_else(|| {
        ImageServiceError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "the picture prompt could not be put into English",
        )
    })?;
    let local = state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL;
    let retries = if local {
        state.settings.image_self_checks(None).max(0) as usize
    } else {
        0
    };
    let mut best: Option<(f64, Value)> = None;
    for attempt in 0..=retries {
        let request = json!({
            "prompt": prompt,
            "width": width,
            "height": height,
            "batch": 1,
        });
        let generated = match generate_image_with_references(
            state,
            request.as_object().expect("picture request is an object"),
            &references,
        )
        .await
        {
            Ok(generated) => generated,
            Err(error) => match best {
                Some((_, picked)) => return Ok(picked),
                None => return Err(error),
            },
        };
        if retries == 0 {
            return Ok(generated);
        }
        let Some((bytes, media_type)) = generated_bytes(state, &generated).await else {
            return Ok(best.map_or(generated, |(_, picked)| picked));
        };
        let Some(rating) = super::critic::rate(client, &bytes, media_type, purpose, &prompt).await
        else {
            return Ok(best.map_or(generated, |(_, picked)| picked));
        };
        if state.settings.image_debug_enabled(None) {
            crate::image_debug::record_check(rating.score, &rating.problems, &prompt);
        }
        let score = rating.score;
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, generated));
        }
        if score >= super::critic::GOOD_ENOUGH || attempt == retries {
            break;
        }
        if !rating.prompt.is_empty() {
            prompt = rating.prompt;
        }
    }
    best.map(|(_, picked)| picked).ok_or_else(|| {
        ImageServiceError::new(axum::http::StatusCode::BAD_GATEWAY, "no picture was drawn")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploaded_pictures_keep_their_order_and_report_invalid_input() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xff, 0xd8, 0xff]);
        let pictures = read_uploads(Some(json!([jpeg, png]))).unwrap();
        assert_eq!(pictures[0].media_type, "image/jpeg");
        assert_eq!(pictures[1].media_type, "image/png");
        assert!(read_uploads(Some(json!(vec![png; 7]))).is_err());
        assert!(read_uploads(Some(json!(["broken"]))).is_err());
        assert!(read_uploads(None).unwrap().is_empty());
    }
}
