//! Drawing one character sprite: generate on a plain background, then cut out.
//!
//! The picture a sprite is anchored to keeps the character recognisable: a new
//! outfit is an edit of the base sprite's uncut picture, a first sprite is drawn
//! from the portrait. Providers or models that cannot take a reference simply
//! draw from the description (see `generate_image_with_references`).

use axum::http::StatusCode;
use gml_persistence::DialogSprite;
use serde_json::json;

use super::super::{
    character_asset_segments, dialog_visual_asset, fetch_generated_image_bytes,
    generate_image_with_references, image_extension_from_bytes, sidecar_image_path, AppState,
    ImageServiceError,
};
use super::cutout;
use super::prompts::{
    base_sprite_prompt, outfit_variant_prompt, sprite_from_reference_prompt, CharacterLook,
    SPRITE_HEIGHT, SPRITE_WIDTH,
};

/// What a new sprite keeps the likeness of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpriteAnchor {
    Fresh,
    /// URL of the character's portrait.
    Portrait(String),
    /// URL of the base sprite's uncut picture.
    BaseSprite(String),
}

#[derive(Clone, Debug)]
pub(crate) struct SpriteSpec {
    pub look: CharacterLook,
    pub sprite_id: String,
    pub label: String,
    pub outfit: String,
    /// The edit the stage director wrote for a new outfit, if any.
    pub instruction: String,
    pub context: String,
    pub anchor: SpriteAnchor,
}

fn media_type(bytes: &[u8]) -> Option<&'static str> {
    Some(match image_extension_from_bytes(bytes)? {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// The bytes of one of the application's own pictures, for use as a reference.
pub(crate) async fn reference_image(
    state: &AppState,
    url: &str,
) -> Option<gml_llm::ImageReference> {
    let bytes = if let Some(path) = sidecar_image_path(url) {
        if let Some(sidecar) = state
            .sidecar
            .as_ref()
            .filter(|sidecar| sidecar.cutout_available())
        {
            sidecar.set_env(gml_audio::sidecar::CUTOUT_ENABLED_ENV, "1");
            let _ = sidecar.ensure_started(true).await;
        }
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

/// The prompt and references for a sprite, falling back to a fresh drawing when
/// the picture to anchor on cannot be read.
async fn plan(state: &AppState, spec: &SpriteSpec) -> (String, Vec<gml_llm::ImageReference>) {
    let fresh = || {
        (
            base_sprite_prompt(&spec.look, &spec.outfit, &spec.context),
            Vec::new(),
        )
    };
    match &spec.anchor {
        SpriteAnchor::Fresh => fresh(),
        SpriteAnchor::Portrait(url) => match reference_image(state, url).await {
            Some(reference) => (
                sprite_from_reference_prompt(&spec.look, &spec.outfit),
                vec![reference],
            ),
            None => fresh(),
        },
        SpriteAnchor::BaseSprite(url) => match reference_image(state, url).await {
            Some(reference) => (
                outfit_variant_prompt(&spec.outfit, &spec.instruction),
                vec![reference],
            ),
            None => fresh(),
        },
    }
}

pub(crate) async fn generate_sprite(
    state: &AppState,
    spec: &SpriteSpec,
) -> Result<DialogSprite, ImageServiceError> {
    let (prompt, references) = plan(state, spec).await;
    let request = json!({
        "prompt": prompt,
        "width": SPRITE_WIDTH,
        "height": SPRITE_HEIGHT,
        "batch": 1,
    });
    let generated = generate_image_with_references(
        state,
        request.as_object().expect("sprite request is an object"),
        &references,
    )
    .await?;
    let source = dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))?;
    let path = sidecar_image_path(&source.url).ok_or_else(|| {
        ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            "sprite source image is not servable",
        )
    })?;
    let bytes = fetch_generated_image_bytes(state, &path)
        .await
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))?;
    let cut = cutout::cutout_image(state, bytes).await?;
    Ok(DialogSprite {
        id: spec.sprite_id.clone(),
        label: spec.label.clone(),
        description: spec.outfit.clone(),
        url: cut.url,
        source_url: source.url,
        width: cut.width,
        height: cut.height,
        provider: source.provider,
        model: source.model,
        cutout: cut.method,
        prompt,
    })
}
