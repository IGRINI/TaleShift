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
    active_chat, body_str, decorate_turn_scene_visuals, dialog_visual_asset, json_response,
    ok_json, parse_body, scene_visual_key, state_value, with_chat, with_chat_saved, AppState,
    ImageServiceError,
};
use super::dialog::look_of;
use super::director::{compose_scene_art, SceneArtInput};
use super::illustrations;
use super::prompts::{
    location_prompt, place_prompt, TimePhase, LOCATION_HEIGHT, LOCATION_WIDTH, PORTRAIT_HEIGHT,
    PORTRAIT_WIDTH,
};
use super::references::{chat_client, generate_picture};
use super::scene::art_input;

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
    client: &dyn gml_llm::Backend,
    purpose: &str,
    prompt: &str,
    width: u32,
    height: u32,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let generated = generate_picture(state, client, purpose, prompt, None, width, height).await?;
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
    artist: Arc<dyn gml_llm::Backend>,
}

/// The current location is painted anew from everything the world knows; any
/// other location is painted again from the prompt it was made with, unless the
/// art style has changed since: the old prompt may name the old style, so the
/// place is described afresh from its name and description.
async fn location(state: &AppState, chat_id: &str, wanted: &str) -> Result<(), ImageServiceError> {
    let model = image_model(state);
    let style = state.settings.image_style(None);
    let wanted = wanted.trim().to_string();
    let plan = read(state, chat_id, move |runtime| {
        let artist = chat_client(runtime);
        let world = &runtime.session.world;
        let current = scene_visual_key(&world.scene);
        let key = if wanted.is_empty() {
            current.clone()?
        } else {
            wanted
        };
        if current.as_deref() == Some(key.as_str()) {
            let phase = TimePhase::of(world);
            Some(LocationPlan {
                variant: phase.as_str().to_string(),
                prompt: location_prompt(world, phase),
                input: Some(art_input(world, phase, &model, &style)),
                artist,
                key,
            })
        } else {
            let phase = TimePhase::of(world);
            let drawn_in_style = runtime
                .visual_assets
                .locations
                .get(&key)
                .is_some_and(|asset| asset.drawn_in(&style));
            match runtime
                .visual_assets
                .location_meta
                .get(&key)
                .filter(|meta| !meta.prompt.is_empty() && drawn_in_style)
            {
                Some(meta) => Some(LocationPlan {
                    variant: meta.variant.clone(),
                    prompt: meta.prompt.clone(),
                    input: None,
                    artist: artist.clone(),
                    key,
                }),
                None => world.world_canon.place(&key).map(|place| LocationPlan {
                    variant: phase.as_str().to_string(),
                    prompt: place_prompt(&place.name, &place.default_description, phase),
                    input: None,
                    artist: artist.clone(),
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
    if let Some(input) = &plan.input {
        if let Some(art) = compose_scene_art(plan.artist.as_ref(), input).await {
            prompt = art.prompt;
        }
    }
    let asset = draw(
        state,
        plan.artist.as_ref(),
        "an empty location background without people",
        &prompt,
        LOCATION_WIDTH,
        LOCATION_HEIGHT,
    )
    .await?;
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

/// A portrait is drawn fresh: this is the way to change how a character looks.
async fn portrait(state: &AppState, chat_id: &str, key: &str) -> Result<(), ImageServiceError> {
    let key = key.trim().to_string();
    let lookup = key.clone();
    let (prompt, signature, client) = read(state, chat_id, move |runtime| {
        let world = &runtime.session.world;
        let look = look_of(world, &lookup)?;
        Some((
            look.portrait_prompt(&world.story_title),
            look.signature(),
            chat_client(runtime),
        ))
    })
    .await?
    .ok_or_else(|| not_found("no such character"))?;
    let asset = draw(
        state,
        client.as_ref(),
        "a portrait of a game character",
        &prompt,
        PORTRAIT_WIDTH,
        PORTRAIT_HEIGHT,
    )
    .await?;
    save(state, chat_id, move |runtime| {
        let mut asset = asset;
        asset.look = signature;
        asset.turn = runtime.turn_count;
        let asset = asset.replacing(runtime.visual_assets.characters.get(&key), true);
        runtime.visual_assets.characters.insert(key, asset);
    })
    .await
}

/// A picture the player asked to see is drawn again from the prompt it was made
/// with, so the same moment is shown again; the portrait is its likeness
/// reference. Answers with the updated event data.
async fn illustration(
    state: &AppState,
    chat_id: &str,
    id: &str,
) -> Result<Value, ImageServiceError> {
    let id = id.trim().to_string();
    let lookup = id.clone();
    let (prompt, portrait, client) = read(state, chat_id, move |runtime| {
        let (_, data) = illustrations::find(runtime, &lookup)?;
        let prompt = data.get("prompt").and_then(Value::as_str)?.to_string();
        let character = data
            .get("character_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Some((
            prompt,
            runtime.visual_assets.characters.get(character).cloned(),
            chat_client(runtime),
        ))
    })
    .await?
    .ok_or_else(|| not_found("no such picture"))?;
    let asset = illustrations::draw(state, client.as_ref(), &prompt, portrait.as_ref()).await?;
    save(state, chat_id, move |runtime| {
        illustrations::replace_picture(runtime, &id, &asset)
    })
    .await?
    .ok_or_else(|| not_found("no such picture"))
}

/// `POST /visuals/regenerate` — `{kind, key?}` for the active chat; answers with
/// the fresh game state, and for `illustration` the updated picture too.
pub(crate) async fn post_regenerate(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let (kind, key) = (body_str(&data, "kind"), body_str(&data, "key"));
    let chat_id = match active_chat(&state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let done = match kind.as_str() {
        "location" => location(&state, &chat_id, &key).await.map(|()| None),
        "portrait" => portrait(&state, &chat_id, &key).await.map(|()| None),
        "illustration" => illustration(&state, &chat_id, &key).await.map(Some),
        _ => Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "kind must be location, portrait or illustration",
        )),
    };
    match done {
        Ok(picture) => match state_value(&state).await {
            Ok(value) => {
                let mut answer = json!({"ok": true, "state": value});
                if let Some(picture) = picture {
                    answer["illustration"] = picture;
                }
                ok_json(&answer)
            }
            Err(response) => response,
        },
        Err(error) => json_response(error.status, &json!({"ok": false, "error": error.message})),
    }
}
