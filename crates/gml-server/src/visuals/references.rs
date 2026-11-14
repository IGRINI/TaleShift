//! The application's own pictures, read back to serve as reference images.

use std::sync::Arc;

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

const NEGATIVE: &str = "text, caption, watermark, frame, collage, extra people";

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
/// the rating is low and the settings allow it, the prompts are corrected and the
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
    let mut negative = NEGATIVE.to_string();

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
            "negative_prompt": negative,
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
        let Some(rating) =
            super::critic::rate(client, &bytes, media_type, purpose, &prompt, &negative).await
        else {
            return Ok(best.map_or(generated, |(_, picked)| picked));
        };
        if state.settings.image_debug_enabled(None) {
            crate::image_debug::record_check(rating.score, &rating.problems, &prompt, &negative);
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
        if !rating.negative_prompt.is_empty() {
            negative = rating.negative_prompt;
        }
    }
    best.map(|(_, picked)| picked).ok_or_else(|| {
        ImageServiceError::new(axum::http::StatusCode::BAD_GATEWAY, "no picture was drawn")
    })
}
