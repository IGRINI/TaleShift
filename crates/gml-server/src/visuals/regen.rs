//! Drawing one picture of the running game again on request.
//!
//! Each handler reads what it needs under the chat lock, draws without holding
//! it (a picture takes seconds to minutes) and merges the result back under the
//! lock, so a turn is never blocked by a regeneration.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use gml_persistence::{DialogRuntime, DialogVisualAsset, LocationArtMeta};
use serde_json::{json, Value};

use super::super::{
    active_chat, body_str, character_visual_prompt, decorate_turn_scene_visuals,
    dialog_visual_asset, generate_image_value, json_response, ok_json, parse_body,
    scene_visual_key, state_value, with_chat, with_chat_saved, AppState, ImageServiceError,
    PLAYER_VISUAL_ID,
};
use super::director::{compose_scene_art, SceneArtInput};
use super::jobs;
use super::prompts::{
    location_prompt, place_prompt, CharacterLook, TimePhase, LOCATION_HEIGHT, LOCATION_WIDTH,
};
use super::scene::art_input;
use super::sprites::{generate_sprite, SpriteAnchor, SpriteSpec};

const PORTRAIT_WIDTH: u32 = 768;
const PORTRAIT_HEIGHT: u32 = 1152;

fn chat_missing<E>(_: E) -> ImageServiceError {
    ImageServiceError::new(StatusCode::NOT_FOUND, "chat not found")
}

fn not_found(message: &str) -> ImageServiceError {
    ImageServiceError::new(StatusCode::NOT_FOUND, message)
}

async fn read<T, F>(state: &AppState, chat_id: &str, f: F) -> Result<T, ImageServiceError>
where
    T: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> T + Send + 'static,
{
    with_chat(state, chat_id.to_string(), f)
        .await
        .map_err(chat_missing)
}

async fn save<T, F>(state: &AppState, chat_id: &str, f: F) -> Result<T, ImageServiceError>
where
    T: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> T + Send + 'static,
{
    with_chat_saved(state, chat_id.to_string(), f)
        .await
        .map_err(chat_missing)
}

async fn draw(
    state: &AppState,
    prompt: &str,
    width: u32,
    height: u32,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let request = json!({"prompt": prompt, "width": width, "height": height, "batch": 1});
    let generated = generate_image_value(
        state,
        request
            .as_object()
            .expect("regeneration request is an object"),
    )
    .await?;
    dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
}

fn image_model(state: &AppState) -> String {
    state
        .settings
        .get()
        .get("image_model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

struct LocationPlan {
    key: String,
    variant: String,
    prompt: String,
    input: Option<SceneArtInput>,
    artist: Option<Arc<dyn gml_llm::Backend>>,
}

/// The current location is painted anew from everything the world knows; any
/// other location is painted again from the prompt it was made with.
async fn location(state: &AppState, chat_id: &str, wanted: &str) -> Result<(), ImageServiceError> {
    let model = image_model(state);
    let wanted = wanted.trim().to_string();
    let plan = read(state, chat_id, move |runtime| {
        let world = &runtime.session.world;
        let current = scene_visual_key(&world.scene);
        let key = if wanted.is_empty() {
            current.clone()?
        } else {
            wanted
        };
        if current.as_deref() == Some(key.as_str()) {
            let phase = TimePhase::of(world);
            let artist = (runtime.session.npc_client_factory)();
            artist.set_model(runtime.session.model_binding().model_id());
            Some(LocationPlan {
                variant: phase.as_str().to_string(),
                prompt: location_prompt(world, phase),
                input: Some(art_input(world, phase, &model)),
                artist: Some(artist),
                key,
            })
        } else {
            let phase = TimePhase::of(world);
            match runtime
                .visual_assets
                .location_meta
                .get(&key)
                .filter(|meta| !meta.prompt.is_empty())
            {
                Some(meta) => Some(LocationPlan {
                    variant: meta.variant.clone(),
                    prompt: meta.prompt.clone(),
                    input: None,
                    artist: None,
                    key,
                }),
                None => world.world_canon.place(&key).map(|place| LocationPlan {
                    variant: phase.as_str().to_string(),
                    prompt: place_prompt(&place.name, &place.default_description, phase),
                    input: None,
                    artist: None,
                    key,
                }),
            }
        }
    })
    .await?
    .ok_or_else(|| {
        ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "this location has no picture to regenerate from",
        )
    })?;

    let mut prompt = plan.prompt;
    if let (Some(input), Some(artist)) = (&plan.input, &plan.artist) {
        if let Some(art) = compose_scene_art(artist.as_ref(), input).await {
            prompt = art.prompt;
        }
    }
    let asset = draw(state, &prompt, LOCATION_WIDTH, LOCATION_HEIGHT).await?;
    let (key, variant) = (plan.key, plan.variant);
    save(state, chat_id, move |runtime| {
        runtime
            .visual_assets
            .location_meta
            .insert(key.clone(), LocationArtMeta { variant, prompt });
        runtime.visual_assets.locations.insert(key, asset);
        let turn = runtime.turn_count;
        decorate_turn_scene_visuals(runtime, turn);
    })
    .await
}

fn look_of(runtime: &DialogRuntime, key: &str) -> Option<CharacterLook> {
    let world = &runtime.session.world;
    if key == PLAYER_VISUAL_ID {
        Some(CharacterLook::from_player(key, &world.player_character))
    } else {
        world.npcs.get(key).map(CharacterLook::from_npc)
    }
}

/// A portrait is drawn fresh: this is the way to change how a character looks.
async fn portrait(state: &AppState, chat_id: &str, key: &str) -> Result<(), ImageServiceError> {
    let key = key.trim().to_string();
    let lookup = key.clone();
    let prompt = read(state, chat_id, move |runtime| {
        let look = look_of(runtime, &lookup)?;
        Some(character_visual_prompt(
            &look.name,
            &look.role,
            &look.age,
            &look.physical_type,
            &look.distinctive_features,
            &look.current_appearance,
            &look.condition,
            &runtime.session.world.story_title,
        ))
    })
    .await?
    .ok_or_else(|| not_found("no such character"))?;
    let asset = draw(state, &prompt, PORTRAIT_WIDTH, PORTRAIT_HEIGHT).await?;
    save(state, chat_id, move |runtime| {
        runtime.visual_assets.characters.insert(key, asset);
    })
    .await
}

/// The base sprite is redrawn from the portrait so the face stays the one the
/// player knows; an outfit is redrawn from the base sprite's picture.
async fn sprite(
    state: &AppState,
    chat_id: &str,
    key: &str,
    sprite_id: &str,
) -> Result<(), ImageServiceError> {
    let key = key.trim().to_string();
    let sprite_id = if sprite_id.trim().is_empty() {
        "base".to_string()
    } else {
        sprite_id.trim().to_string()
    };
    let lookup = (key.clone(), sprite_id);
    let spec = read(state, chat_id, move |runtime| {
        let (key, sprite_id) = lookup;
        let look = look_of(runtime, &key)?;
        let assets = &runtime.visual_assets;
        let existing = assets.sprite(&key, &sprite_id);
        if existing.is_none() && sprite_id != "base" {
            return None;
        }
        let anchor = if sprite_id == "base" {
            assets
                .characters
                .get(&key)
                .map(|portrait| SpriteAnchor::Portrait(portrait.url.clone()))
        } else {
            assets
                .sprite(&key, "base")
                .filter(|base| !base.source_url.is_empty())
                .map(|base| SpriteAnchor::BaseSprite(base.source_url.clone()))
        };
        let outfit = existing
            .map(|sprite| sprite.description.clone())
            .filter(|description| !description.is_empty())
            .unwrap_or_else(|| look.current_appearance.clone());
        Some(SpriteSpec {
            label: existing
                .map(|sprite| sprite.label.clone())
                .unwrap_or_default(),
            instruction: String::new(),
            context: runtime.session.world.story_title.clone(),
            anchor: anchor.unwrap_or(SpriteAnchor::Fresh),
            sprite_id,
            outfit,
            look,
        })
    })
    .await?
    .ok_or_else(|| not_found("no such sprite"))?;
    if !jobs::enabled(state) {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sprites are disabled or cannot be cut out on this installation",
        ));
    }
    let drawn = generate_sprite(state, &spec).await?;
    save(state, chat_id, move |runtime| {
        runtime.visual_assets.upsert_sprite(&key, drawn);
    })
    .await
}

/// `POST /visuals/regenerate` — `{kind, key?, sprite_id?}` for the active chat;
/// answers with the fresh game state.
pub(crate) async fn post_regenerate(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let (kind, key, sprite_id) = (
        body_str(&data, "kind"),
        body_str(&data, "key"),
        body_str(&data, "sprite_id"),
    );
    let chat_id = match active_chat(&state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let done = match kind.as_str() {
        "location" => location(&state, &chat_id, &key).await,
        "portrait" => portrait(&state, &chat_id, &key).await,
        "sprite" => sprite(&state, &chat_id, &key, &sprite_id).await,
        "stage" => jobs::restage(&state, &chat_id).await,
        _ => Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "kind must be location, portrait, sprite or stage",
        )),
    };
    match done {
        Ok(()) => match state_value(&state).await {
            Ok(value) => ok_json(&json!({"ok": true, "state": value})),
            Err(response) => response,
        },
        Err(error) => json_response(error.status, &json!({"ok": false, "error": error.message})),
    }
}
