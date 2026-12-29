//! The application's own pictures, read back to serve as reference images.

use axum::http::StatusCode;
use base64::Engine as _;
use gml_orchestrator::HandoutKind;
use gml_world::bestiary::CreatureSize;
use serde_json::{json, Map, Value};

use super::english::{self, Shot};
use super::prompt_model::PromptModel;

use super::super::{
    character_asset_segments, fetch_generated_image_bytes, generate_image_once,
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
    limit: usize,
) -> Result<Vec<gml_llm::ImageReference>, ImageServiceError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let invalid = |message| ImageServiceError::new(StatusCode::BAD_REQUEST, message);
    let items = value
        .as_array()
        .ok_or_else(|| invalid("references must be an array"))?;
    if items.len() > limit {
        return Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            format!("this image model supports at most {limit} reference images"),
        ));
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

pub(crate) async fn reference_image(
    state: &AppState,
    url: &str,
) -> Option<gml_llm::ImageReference> {
    let bytes = if let Some(path) = sidecar_image_path(url) {
        fetch_generated_image_bytes(state, &path).await.ok()?
    } else if let Some(digest) = url.strip_prefix("/encounter-art/") {
        let scope = crate::chat_scope_id();
        let store = state.store.clone();
        let digest = digest.to_owned();
        let (media_type, bytes) =
            tokio::task::spawn_blocking(move || store.observed_encounter_image(&scope, &digest))
                .await
                .ok()?
                .ok()??;
        return Some(gml_llm::ImageReference { bytes, media_type });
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

#[derive(Clone, Copy)]
pub(super) enum Picture {
    BasePortrait,
    ScenePortrait,
    Location,
    Moment,
    Illustration,
    Handout(HandoutKind),
}

impl Picture {
    pub(super) fn request(self, has_references: bool) -> Value {
        let (width, height) = match self {
            Self::BasePortrait | Self::ScenePortrait => (1536, 1152),
            Self::Location | Self::Moment => (1024, 576),
            Self::Illustration => (768, 1152),
            Self::Handout(HandoutKind::Map) => (1536, 1024),
            Self::Handout(HandoutKind::Document) => (1024, 1536),
            Self::Handout(HandoutKind::Object) => (1024, 1024),
        };
        let mut request = json!({
            "require_references": has_references,
            "edit_picture": matches!(self, Self::ScenePortrait | Self::Moment | Self::Illustration),
            "width": width, "height": height, "batch": 1,
        });
        if matches!(
            self,
            Self::BasePortrait | Self::ScenePortrait | Self::Handout(_)
        ) {
            request["use_requested_size"] = json!(true);
            request["preserve_frame"] = json!(true);
        }
        request
    }
}

pub(super) async fn generate_picture(
    state: &AppState,
    writer: &PromptModel<'_>,
    shot: Shot,
    prompt: &str,
    setting: &str,
    reference_urls: &[String],
    backdrop_url: Option<&str>,
    picture: Picture,
) -> Result<Value, ImageServiceError> {
    let mut references = Vec::new();
    if !reference_urls.is_empty() {
        crate::image_debug::stage("references");
    }
    for url in reference_urls {
        references.push(reference_image(state, url).await.ok_or_else(|| {
            ImageServiceError::new(
                StatusCode::BAD_GATEWAY,
                "the saved character reference could not be read",
            )
        })?);
    }
    let mut urls: Vec<_> = reference_urls.iter().map(String::as_str).collect();
    let mut shot = shot;
    if let Some(url) = backdrop_url {
        if let Some(background) = reference_image(state, url).await {
            shot = Shot::Scene(super::prompts::portrait_instruction(references.len(), true));
            references.push(background);
            urls.push(url);
        }
    }
    let prepared =
        english::prepared_shot(state, writer, shot, picture, prompt, setting, &urls).await?;
    render_prepared(state, writer, prepared, &references, picture).await
}

pub(super) async fn render_prepared(
    state: &AppState,
    writer: &PromptModel<'_>,
    mut prepared: english::PicturePrompt,
    references: &[gml_llm::ImageReference],
    picture: Picture,
) -> Result<Value, ImageServiceError> {
    let local = state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL;
    let retries = if local {
        state.settings.image_self_checks(None).max(0) as usize
    } else {
        0
    };
    let mut best: Option<(f64, Value)> = None;
    let critic = (retries > 0).then(|| writer.vision_client().ok()).flatten();
    let request = picture.request(!references.is_empty());
    for attempt in 0..=retries {
        if attempt > 0 {
            crate::image_debug::step("redraw", Some(attempt + 1));
        }
        let directed = prepared.directed();
        let generated = match generate_image_once(
            state,
            request.as_object().expect("picture request is an object"),
            references,
            writer,
            &directed,
            None,
        )
        .await
        {
            Ok(generated) => generated,
            Err(error) => match best {
                Some((_, picked)) => return Ok(picked),
                None => return Err(error),
            },
        };
        let Some(critic) = &critic else {
            return Ok(generated);
        };
        crate::image_debug::step("image_check", Some(attempt + 1));
        let Some((bytes, media_type)) = generated_bytes(state, &generated).await else {
            return Ok(best.map_or(generated, |(_, picked)| picked));
        };
        let Some(rating) = super::critic::rate(
            critic.as_ref(),
            &bytes,
            media_type,
            &prepared.direction,
            directed.as_str(),
        )
        .await
        else {
            return Ok(best.map_or(generated, |(_, picked)| picked));
        };
        if state.settings.image_debug_enabled(None) {
            crate::image_debug::record_check(
                &state.store,
                rating.score,
                &rating.problems,
                directed.as_str(),
            )
            .await;
        }
        let score = rating.score;
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, generated));
        }
        if score >= super::critic::GOOD_ENOUGH || attempt == retries {
            break;
        }
        if !rating.prompt.is_empty() {
            let Ok(client) = writer.client() else { break };
            if prepared.revise(client, &rating.prompt).await.is_err() {
                break;
            }
        }
    }
    best.map(|(_, picked)| picked).ok_or_else(|| {
        ImageServiceError::new(axum::http::StatusCode::BAD_GATEWAY, "no picture was drawn")
    })
}

fn take_bestiary_id(
    data: &mut Map<String, Value>,
    key: &str,
) -> Result<Option<String>, ImageServiceError> {
    match data.remove(key) {
        None => Ok(None),
        Some(Value::String(id)) if !id.trim().is_empty() => Ok(Some(id)),
        _ => Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            format!("invalid {key}"),
        )),
    }
}

async fn bestiary_image_settings(
    state: &AppState,
    data: &mut Map<String, Value>,
) -> Result<Option<(String, String, CreatureSize)>, ImageServiceError> {
    let book = take_bestiary_id(data, "bestiary_id")?;
    let world = take_bestiary_id(data, "bestiary_world_id")?;
    let Some(creature) = take_bestiary_id(data, "bestiary_creature_id")? else {
        return if book.is_none() && world.is_none() {
            Ok(None)
        } else {
            Err(ImageServiceError::new(
                StatusCode::BAD_REQUEST,
                "a bestiary redraw requires bestiary_creature_id",
            ))
        };
    };
    if let Some(id) = &world {
        if book.is_some() || !crate::validate_world_id_segment(id) {
            return Err(ImageServiceError::new(
                StatusCode::BAD_REQUEST,
                "invalid bestiary world scope",
            ));
        }
        if !state.world_store.world_exists(id) {
            return Err(ImageServiceError::new(
                StatusCode::NOT_FOUND,
                "world not found",
            ));
        }
    }
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        store.bestiary_image_context(book.as_deref(), world.as_deref(), &creature)
    })
    .await
    .map_err(|error| ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map(Some)
    .map_err(|error| {
        let status = match error {
            gml_persistence::bestiary::BestiaryError::Missing(_) => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ImageServiceError::new(status, error.to_string())
    })
}

pub(crate) async fn from_request(
    state: &AppState,
    mut data: Map<String, Value>,
    references: &[gml_llm::ImageReference],
) -> Result<Value, ImageServiceError> {
    if !crate::image_generation_enabled(state) {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "image generation disabled",
        ));
    }
    let bestiary_settings = bestiary_image_settings(state, &mut data).await?;
    data.remove("taleshift_scene");
    let binding = crate::requested_binding(state, &data, &state.store.new_history_binding())
        .map_err(|why| ImageServiceError::new(StatusCode::BAD_REQUEST, why))?;
    data.remove("model_id");
    data.remove("connector_id");
    render_request(state, data, references, &binding, bestiary_settings).await
}

pub(crate) async fn render_atlas(
    state: &AppState,
    writer: &PromptModel<'_>,
    prompt: &english::English,
    reference: &gml_llm::ImageReference,
    (width, height): (u32, u32),
) -> Result<Value, ImageServiceError> {
    let request = json!({
        "width":width, "height":height, "use_requested_size":true, "batch":1,
        "require_references":true, "edit_picture":true, "auto_prompt":false, "apply_style":false,
    });
    generate_image_once(
        state,
        request.as_object().expect("atlas image request is an object"),
        std::slice::from_ref(reference),
        writer,
        prompt,
        None,
    )
    .await
}

pub(crate) async fn render_request(
    state: &AppState,
    mut data: Map<String, Value>,
    references: &[gml_llm::ImageReference],
    binding: &gml_llm::ModelBinding,
    bestiary_settings: Option<(String, String, CreatureSize)>,
) -> Result<Value, ImageServiceError> {
    let writer = PromptModel::new(state, binding);
    let submitted_prompt = crate::body_str(&data, "prompt");
    let prompt = bestiary_settings
        .as_ref()
        .map(|(_, text, _)| text.as_str())
        .filter(|text| !text.is_empty())
        .unwrap_or(&submitted_prompt);
    crate::image_content::check_rating(prompt, state.settings.image_content_rating(None))?;
    if prompt.is_empty() {
        return Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "prompt is required",
        ));
    }
    let kind = data.remove("world_visual");
    let setting = data.remove("setting_context");
    let style = bestiary_settings.as_ref().map(|(style, _, _)| {
        if style.is_empty() {
            state.settings.image_style(None)
        } else {
            style.clone()
        }
    });
    let prompt = if let (Some(style), Some((_, _, size))) = (&style, &bestiary_settings) {
        crate::image_content::check_rating(style, state.settings.image_content_rating(None))?;
        english::PreparedText::Description { style }
            .prepare(state, prompt, || writer.client())
            .await?
            .with_creature_scale(*size)
    } else {
        match kind.as_ref().and_then(Value::as_str) {
            Some(kind @ ("map" | "cover")) => {
                let shot = if kind == "map" {
                    "A readable world map"
                } else {
                    "An overview illustration of the world"
                };
                english::compose(
                    writer.client()?,
                    Shot::Scene(shot),
                    prompt,
                    setting.as_ref().and_then(Value::as_str).unwrap_or_default(),
                )
                .await?
                .directed()
            }
            _ => english::ensure(writer.client()?, prompt).await?,
        }
    };
    generate_image_once(state, &data, references, &writer, &prompt, style.as_deref())
        .await
        .map_err(|mut error| {
            if style.is_some() && error.code == Some("image_prompt_rejected") {
                error.status = StatusCode::UNPROCESSABLE_ENTITY;
            }
            error
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploaded_pictures_keep_their_order_and_report_invalid_input() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
        let jpeg = base64::engine::general_purpose::STANDARD.encode([0xff, 0xd8, 0xff]);
        let pictures = read_uploads(Some(json!([jpeg, png])), 8).unwrap();
        assert_eq!(pictures[0].media_type, "image/jpeg");
        assert_eq!(pictures[1].media_type, "image/png");
        assert_eq!(
            read_uploads(Some(json!(vec![&png; 8])), 8).unwrap().len(),
            8
        );
        assert!(read_uploads(Some(json!(vec![&png; 9])), 8).is_err());
        assert!(read_uploads(Some(json!(vec![&png; 7])), 6).is_err());
        assert!(read_uploads(Some(json!(["broken"])), 6).is_err());
        assert!(read_uploads(None, 6).unwrap().is_empty());
    }
}
