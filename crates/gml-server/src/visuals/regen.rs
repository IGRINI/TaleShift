//! Drawing one picture of the running game again on request.
//!
//! Each handler reads what it needs under the chat lock, draws without holding
//! it (a picture takes seconds to minutes) and merges the result back under the
//! lock, so a turn is never blocked by a regeneration.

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
use super::dialog::{
    self, character_candidate, merge_redraw, source_for, Candidate, Kind, PortraitTarget,
};
use super::director::{compose_scene_art, SceneArtInput};
use super::english::Shot;
use super::illustrations;
use super::prompt_model::PromptModel;
use super::prompts::{
    location_prompt, place_prompt, setting_context, TimePhase, LOCATION_HEIGHT, LOCATION_WIDTH,
};
use super::references::generate_picture;
use super::scene::art_input;

fn chat_missing<E>(_: E) -> ImageServiceError {
    ImageServiceError::new(StatusCode::NOT_FOUND, "chat not found")
}

fn not_found(message: &str) -> ImageServiceError {
    ImageServiceError::new(StatusCode::NOT_FOUND, message)
}

fn receipt(rt: &DialogRuntime) -> Option<(i64, String)> {
    rt.transcript
        .iter()
        .rev()
        .find_map(|r| Some((r["turn"].as_i64()?, r["request_id"].as_str()?.to_owned())))
}

fn still_present(rt: &DialogRuntime, origin: &Option<(i64, String)>) -> bool {
    origin.as_ref().is_none_or(|(turn, id)| {
        crate::committed_turn_for_request(&rt.transcript, id) == Some(*turn)
    })
}

fn changed() -> ImageServiceError {
    ImageServiceError::new(StatusCode::CONFLICT, "the visual changed during generation")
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
    writer: &PromptModel<'_>,
    purpose: &'static str,
    prompt: &str,
    setting: &str,
    width: u32,
    height: u32,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let generated = generate_picture(
        state,
        writer,
        Shot::Scene(purpose),
        prompt,
        setting,
        &[],
        false,
        width,
        height,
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
    setting: String,
    origin: Option<(i64, String)>,
    replaces: Option<String>,
    key: String,
    variant: String,
    prompt: String,
    input: Option<SceneArtInput>,
    binding: gml_llm::ModelBinding,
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
        let binding = runtime.session.model_binding().clone();
        let world = &runtime.session.world;
        let current = scene_visual_key(&world.scene);
        let key = if wanted.is_empty() {
            current.clone()?
        } else {
            wanted
        };
        let origin = receipt(runtime);
        let replaces = runtime
            .visual_assets
            .locations
            .get(&key)
            .map(|p| p.url.clone());
        if current.as_deref() == Some(key.as_str()) {
            let phase = TimePhase::of(world);
            Some(LocationPlan {
                setting: setting_context(world),
                origin,
                replaces,
                variant: super::scene::variant(world, &key, phase),
                prompt: location_prompt(world, phase),
                input: Some(art_input(world, phase, &model, &style)),
                binding,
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
                    setting: setting_context(world),
                    origin,
                    replaces,
                    variant: meta.variant.clone(),
                    prompt: meta.prompt.clone(),
                    input: None,
                    binding: binding.clone(),
                    key,
                }),
                None => world.world_canon.place(&key).map(|place| LocationPlan {
                    setting: setting_context(world),
                    origin,
                    replaces,
                    variant: super::scene::variant(world, &key, phase),
                    prompt: place_prompt(
                        &place.name,
                        &super::scene::description(world, &key, &place.default_description),
                        phase,
                    ),
                    input: None,
                    binding,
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
    let writer = PromptModel::new(state, &plan.binding);
    if let Some(input) = &plan.input {
        if let Some(art) = compose_scene_art(writer.client()?, input, &plan.setting).await {
            prompt = art.prompt;
        }
    }
    let asset = draw(
        state,
        &writer,
        "an empty location background without people",
        &prompt,
        &plan.setting,
        LOCATION_WIDTH,
        LOCATION_HEIGHT,
    )
    .await?;
    let (key, variant) = (plan.key, plan.variant);
    crate::image_debug::stage("save_visual");
    let saved = save(state, chat_id, move |runtime| {
        if !still_present(runtime, &plan.origin)
            || !super::scene::still_matches(&runtime.session.world, &key, &variant)
            || runtime.visual_assets.locations.get(&key).map(|a| &a.url) != plan.replaces.as_ref()
        {
            return false;
        }
        runtime
            .visual_assets
            .location_meta
            .insert(key.clone(), LocationArtMeta { variant, prompt });
        runtime.visual_assets.locations.insert(key, asset);
        let turn = runtime.turn_count;
        decorate_turn_scene_visuals(runtime, turn);
        true
    })
    .await?;
    saved.then_some(()).ok_or_else(changed)
}

pub(super) struct PortraitPlan {
    candidate: Candidate,
    origin: Option<(i64, String)>,
    new_base: bool,
}

impl PortraitPlan {
    pub(super) fn new(runtime: &DialogRuntime, key: &str, target: PortraitTarget) -> Option<Self> {
        Some(Self {
            candidate: character_candidate(
                &runtime.session.world,
                &runtime.visual_assets,
                key,
                target,
            )?,
            origin: receipt(runtime),
            new_base: matches!(target, PortraitTarget::NewBase),
        })
    }

    pub(super) async fn publish(
        self,
        state: &AppState,
        chat_id: &str,
        image: DialogVisualAsset,
    ) -> Result<(), ImageServiceError> {
        let store = state.store.clone();
        with_chat(state, chat_id.to_owned(), move |runtime| {
            let candidate = self.candidate;
            let look_matches =
                dialog::look_of(&runtime.session.world, &candidate.key).is_some_and(|look| {
                    look.signature() == candidate.look
                        && (candidate.kind != Kind::CharacterBase
                            || look.card_fields().to_string() == candidate.prompt)
                });
            if !still_present(runtime, &self.origin) || !look_matches {
                return Err(changed());
            }
            let previous = runtime.visual_assets.clone();
            if !merge_redraw(
                &mut runtime.visual_assets,
                &candidate,
                image,
                runtime.turn_count,
            ) {
                return Err(changed());
            }
            if self.new_base {
                super::deferred::base_replaced(runtime, &candidate.key);
            }
            if let Err(error) = store.save(runtime) {
                runtime.visual_assets = previous;
                return Err(ImageServiceError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    error.to_string(),
                ));
            }
            Ok(())
        })
        .await
        .map_err(|response| ImageServiceError::new(response.status(), "could not access chat"))?
    }
}

async fn portrait(
    state: &AppState,
    chat_id: &str,
    key: &str,
    requested: Kind,
) -> Result<(), ImageServiceError> {
    let key = key.trim();
    loop {
        let id = key.to_string();
        let (plan, binding, setting) = read(state, chat_id, move |runtime| {
            let target = if requested == Kind::CharacterBase {
                PortraitTarget::NewBase
            } else {
                PortraitTarget::Scene(source_for(&runtime.session, &id))
            };
            Some((
                PortraitPlan::new(runtime, &id, target)?,
                runtime.session.model_binding().clone(),
                setting_context(&runtime.session.world),
            ))
        })
        .await?
        .ok_or_else(|| not_found("no such character"))?;
        let finished = plan.candidate.kind == requested;
        let writer = PromptModel::new(state, &binding);
        let (_, result) = dialog::draw(state, &writer, plan.candidate.clone(), &setting).await;
        let asset = result?;
        crate::image_debug::stage("save_portrait");
        plan.publish(state, chat_id, asset).await?;
        if finished {
            return Ok(());
        }
    }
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
    let (prompt, character, mut current, binding, original, origin, setting) =
        read(state, chat_id, move |runtime| {
            let (_, data) = illustrations::find(runtime, &lookup)?;
            let prompt = data.get("prompt").and_then(Value::as_str)?.to_string();
            let character = data
                .get("character_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((
                prompt,
                character.to_string(),
                runtime.visual_assets.characters.get(character).cloned(),
                runtime.session.model_binding().clone(),
                data,
                receipt(runtime),
                setting_context(&runtime.session.world),
            ))
        })
        .await?
        .ok_or_else(|| not_found("no such picture"))?;
    if !current
        .as_ref()
        .is_some_and(DialogVisualAsset::has_scene_portrait)
    {
        portrait(state, chat_id, &character, Kind::Character).await?;
        let key = character.clone();
        current = read(state, chat_id, move |runtime| {
            runtime.visual_assets.characters.get(&key).cloned()
        })
        .await?;
    }
    let asset = illustrations::draw(
        state,
        &PromptModel::new(state, &binding),
        &prompt,
        &setting,
        current.as_ref(),
        gml_orchestrator::session::PortraitReference::Current,
    )
    .await?;
    crate::image_debug::stage("save_visual");
    save(state, chat_id, move |runtime| {
        if !still_present(runtime, &origin)
            || runtime
                .visual_assets
                .characters
                .get(&character)
                .map(|p| &p.base)
                != current.as_ref().map(|p| &p.base)
            || illustrations::find(runtime, &id).is_none_or(|(_, data)| data != original)
        {
            return None;
        }
        illustrations::replace_picture(runtime, &id, &asset)
    })
    .await?
    .ok_or_else(changed)
}

/// `POST /visuals/regenerate` — `{kind, key?}` for the active chat; answers with
/// the fresh game state, and for `illustration` the updated picture too.
pub(crate) async fn post_regenerate(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let (kind, key) = (body_str(&data, "kind"), body_str(&data, "key"));
    crate::image_debug::track_http(&state, &kind, &key, regenerate_visual(&state, &kind, &key))
        .await
}

async fn regenerate_visual(state: &AppState, kind: &str, key: &str) -> Response {
    let chat_id = match active_chat(state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let done = match kind {
        "location" => location(state, &chat_id, key).await.map(|()| None),
        "portrait" => portrait(state, &chat_id, key, Kind::Character)
            .await
            .map(|()| None),
        "portrait_base" => portrait(state, &chat_id, key, Kind::CharacterBase)
            .await
            .map(|()| None),
        "illustration" => illustration(state, &chat_id, key).await.map(Some),
        _ => Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "kind must be location, portrait, portrait_base or illustration",
        )),
    };
    match done {
        Ok(picture) => match state_value(state).await {
            Ok(value) => {
                let mut answer = json!({"ok": true, "state": value});
                if let Some(picture) = picture {
                    answer["illustration"] = picture;
                }
                ok_json(&answer)
            }
            Err(response) => response,
        },
        Err(error) => {
            crate::image_debug::fields(|f| {
                f.insert("error".into(), json!(&error.message));
            });
            json_response(error.status, &json!({"ok": false, "error": error.message}))
        }
    }
}
