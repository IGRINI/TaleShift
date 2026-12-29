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
use super::prompts::{location_prompt, place_prompt, setting_context, TimePhase};
use super::references::{generate_picture, Picture};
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
    F: FnOnce(&mut DialogRuntime) -> Result<T, ImageServiceError> + Send + 'static,
{
    with_chat_saved(state, chat_id.to_string(), f)
        .await
        .map_err(|response| ImageServiceError::new(response.status(), "could not save visual"))?
}

async fn draw(
    state: &AppState,
    writer: &PromptModel<'_>,
    purpose: &'static str,
    prompt: &str,
    setting: &str,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let generated = generate_picture(
        state,
        writer,
        Shot::Scene(purpose),
        prompt,
        setting,
        &[],
        None,
        Picture::Location,
    )
    .await?;
    dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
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
    let settings = state.settings.get();
    let model =
        super::image_model(&state.settings.image_provider(Some(&settings)), &settings).to_owned();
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
    )
    .await?;
    let (key, variant) = (plan.key, plan.variant);
    crate::image_debug::stage("save_visual");
    save(state, chat_id, move |runtime| {
        if !still_present(runtime, &plan.origin)
            || !super::scene::still_matches(&runtime.session.world, &key, &variant)
            || runtime.visual_assets.locations.get(&key).map(|a| &a.url) != plan.replaces.as_ref()
        {
            return Err(changed());
        }
        runtime
            .visual_assets
            .location_meta
            .insert(key.clone(), LocationArtMeta { variant, prompt });
        runtime.visual_assets.locations.insert(key, asset);
        let turn = runtime.turn_count;
        decorate_turn_scene_visuals(runtime, turn);
        Ok(())
    })
    .await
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
        save(state, chat_id, move |runtime| {
            let candidate = self.candidate;
            if !still_present(runtime, &self.origin)
                || !candidate.matches_character(&runtime.session.world)
            {
                return Err(changed());
            }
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
            Ok(())
        })
        .await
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

enum IllustrationSource {
    Romance(super::romance::SceneImage),
    Character(String, Option<Box<DialogVisualAsset>>),
    Handout(gml_orchestrator::HandoutKind),
}

async fn illustration(
    state: &AppState,
    chat_id: &str,
    id: &str,
) -> Result<Value, ImageServiceError> {
    let id = id.trim().to_string();
    let lookup = id.clone();
    let (prompt, mut source, binding, original, origin, setting) =
        read(state, chat_id, move |runtime| {
            let (index, data) = illustrations::find(runtime, &lookup)?;
            let prompt = data.get("prompt").and_then(Value::as_str)?.to_string();
            let source = if data["romance"] == true {
                let mut scene: super::romance::SceneImage = serde_json::from_str(&prompt).ok()?;
                scene.include_actions(
                    &runtime.transcript,
                    runtime.transcript[index]["turn"].as_i64()?,
                );
                IllustrationSource::Romance(scene)
            } else if let Some(kind) = data.get("handout_kind") {
                IllustrationSource::Handout(serde_json::from_value(kind.clone()).ok()?)
            } else {
                let id = data.get("character_id")?.as_str()?;
                IllustrationSource::Character(
                    id.to_owned(),
                    runtime
                        .visual_assets
                        .characters
                        .get(id)
                        .cloned()
                        .map(Box::new),
                )
            };
            Some((
                prompt,
                source,
                runtime.session.model_binding().clone(),
                data,
                receipt(runtime),
                setting_context(&runtime.session.world),
            ))
        })
        .await?
        .ok_or_else(|| not_found("no such picture"))?;
    if original["status"] == "pending" {
        return Err(changed());
    }
    let writer = PromptModel::new(state, &binding);
    let asset = match &mut source {
        IllustrationSource::Romance(scene) => super::romance::draw(state, scene).await?,
        IllustrationSource::Handout(kind) => {
            illustrations::draw_handout(state, &writer, *kind, &prompt).await?
        }
        IllustrationSource::Character(character, current) => {
            if !current
                .as_deref()
                .is_some_and(DialogVisualAsset::has_scene_portrait)
            {
                portrait(state, chat_id, character, Kind::Character).await?;
                let key = character.clone();
                *current = read(state, chat_id, move |runtime| {
                    runtime
                        .visual_assets
                        .characters
                        .get(&key)
                        .cloned()
                        .map(Box::new)
                })
                .await?;
            }
            illustrations::draw(
                state,
                &writer,
                &prompt,
                &setting,
                current.as_deref(),
                gml_orchestrator::session::PortraitReference::Current,
            )
            .await?
        }
    };
    crate::image_debug::stage("save_visual");
    save(state, chat_id, move |runtime| {
        if !still_present(runtime, &origin)
            || illustrations::find(runtime, &id).is_none_or(|(_, data)| data != original)
        {
            return Err(changed());
        }
        if let IllustrationSource::Character(character, current) = &source {
            if runtime
                .visual_assets
                .characters
                .get(character)
                .map(|p| &p.base)
                != current.as_ref().map(|p| &p.base)
            {
                return Err(changed());
            }
        }
        illustrations::replace_picture(runtime, &id, &asset).ok_or_else(changed)
    })
    .await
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
