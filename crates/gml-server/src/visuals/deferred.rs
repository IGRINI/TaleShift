use std::collections::BTreeSet;

use gml_orchestrator::session::PortraitReference;
use gml_orchestrator::{HandoutKind, PictureRequest, PictureSubject};
use gml_persistence::{DialogRuntime, DialogVisualAsset, LocationArtMeta};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::dialog::{self, Candidate, Kind, PortraitTarget};
use super::illustrations;
use super::prompt_model::PromptModel;
use crate::{scene_visual_key, AppState, ImageServiceError};

#[derive(Clone, Deserialize, Serialize)]
enum Task {
    Asset(Candidate),
    Romance {
        id: String,
        scene: super::romance::SceneImage,
    },
    Picture {
        id: String,
        character: String,
        prompt: String,
        source: PortraitReference,
        portrait: Option<DialogVisualAsset>,
        look: String,
        #[serde(default)]
        location: Option<String>,
    },
    Handout {
        id: String,
        kind: HandoutKind,
        prompt: String,
    },
}

#[derive(Clone, Deserialize, Serialize)]
struct Work {
    request: String,
    turn: i64,
    task: Task,
}

fn asset_key(candidate: &Candidate) -> String {
    let kind = if candidate.kind == Kind::Location {
        "place"
    } else {
        "character"
    };
    format!("{kind}/{}", candidate.key)
}

fn enqueue_asset(rt: &mut DialogRuntime, candidate: Candidate, request: &str, turn: i64) {
    let key = asset_key(&candidate);
    if !super::redraw::can_retry(&rt.chat_id, &key) {
        return;
    }
    if let Some(old) = rt
        .visual_assets
        .pending
        .get(&key)
        .and_then(|v| serde_json::from_value::<Work>(v.clone()).ok())
    {
        if let Task::Asset(previous) = old.task {
            if previous.kind == candidate.kind
                && previous.variant == candidate.variant
                && previous.look == candidate.look
                && previous.replaces == candidate.replaces
                && previous.references == candidate.references
                && previous.portrait_location == candidate.portrait_location
                && (candidate.kind != Kind::CharacterBase || previous.prompt == candidate.prompt)
            {
                return;
            }
        }
    }
    rt.visual_assets.pending.insert(
        key,
        json!(Work {
            request: request.to_string(),
            turn,
            task: Task::Asset(candidate),
        }),
    );
}

pub(super) fn base_replaced(rt: &mut DialogRuntime, character: &str) {
    let portrait_key = format!("character/{character}");
    super::redraw::clear_failure(&rt.chat_id, &portrait_key);
    let mut origin = None;
    for (key, saved) in &mut rt.visual_assets.pending {
        let Ok(mut work) = serde_json::from_value::<Work>(saved.clone()) else {
            continue;
        };
        if let Task::Romance { scene, .. } = &mut work.task {
            scene.include_actions(&rt.transcript, work.turn);
        }
        match &mut work.task {
            Task::Asset(_) if key == &portrait_key => {}
            Task::Picture {
                character: subject,
                portrait,
                source,
                ..
            } if subject == character => {
                *portrait = rt.visual_assets.characters.get(character).cloned();
                *source = PortraitReference::Base;
                *saved = json!(work);
            }
            _ => continue,
        }
        origin.get_or_insert((work.request, work.turn));
    }
    if let Some((request, turn)) = origin {
        if let Some(candidate) = dialog::character_candidate(
            &rt.session.world,
            &rt.visual_assets,
            character,
            PortraitTarget::Scene(PortraitReference::Base),
        ) {
            enqueue_asset(rt, candidate, &request, turn);
        }
    }
}

fn prepare_picture(
    rt: &DialogRuntime,
    picture: &PictureRequest,
    subjects: &mut BTreeSet<String>,
) -> Option<(Task, Value)> {
    let world = &rt.session.world;
    let id = picture.id.clone();
    match &picture.subject {
        PictureSubject::Handout(kind) => {
            let prompt = json!({
                "subject": picture.name,
                "visible_details": picture.details,
                "genre": world.world_canon.world_lore.genre,
            })
            .to_string();
            let data = illustrations::pending_data(picture, &prompt);
            Some((
                Task::Handout {
                    id,
                    kind: *kind,
                    prompt,
                },
                data,
            ))
        }
        PictureSubject::Character { character_id, view } => {
            let look = dialog::look_of(world, character_id)?;
            subjects.insert(character_id.clone());
            let portrait = rt
                .visual_assets
                .characters
                .get(character_id)
                .filter(|asset| asset.has_scene_portrait())
                .cloned();
            let location = dialog::portrait_location(world, character_id);
            let source = match &portrait {
                Some(p) if location.is_some() && p.portrait_location != location => {
                    PortraitReference::Base
                }
                Some(p) if p.look == look.signature() => PortraitReference::Current,
                _ => dialog::source_for(&rt.session, character_id),
            };
            let prompt =
                look.illustration_prompt(view, &picture.details, &look.scene_context(world));
            let data = illustrations::pending_data(picture, &prompt);
            let task = Task::Picture {
                id,
                character: character_id.clone(),
                prompt,
                source,
                portrait,
                look: look.signature(),
                location,
            };
            Some((task, data))
        }
    }
}

pub(crate) fn stage(state: &AppState, rt: &mut DialogRuntime, request: &str) -> bool {
    if let Some(frame) = rt.session.romance_frame.take() {
        rt.session.take_pending_pictures();
        let scene = super::romance::capture(rt, frame);
        if crate::image_generation_enabled(state) && state.settings.romance_enabled(None) {
            let turn = rt.turn_count;
            let id = format!("scene-{turn}-{}", uuid::Uuid::new_v4().simple());
            let data = json!({"id":id,"romance":true,"status":"pending","image_url":"",
                    "name":"", "prompt":json!(scene).to_string()});
            let event = gml_types::Event::new(
                illustrations::ILLUSTRATION_EVENT,
                Some("GM".into()),
                data,
                None,
            );
            rt.transcript.push(json!({"turn":turn,"event":event}));
            rt.visual_assets.pending.insert(
                format!("picture/{id}"),
                json!(Work {
                    request: request.into(),
                    turn,
                    task: Task::Romance { id, scene }
                }),
            );
        }
        return !rt.visual_assets.pending.is_empty();
    }
    if rt.session.romance_scene.is_some() {
        return !rt.visual_assets.pending.is_empty();
    }
    if !dialog::capable(state) {
        return false;
    }
    let world = &rt.session.world;
    rt.visual_assets.pending.retain(|_, saved| {
        match serde_json::from_value::<Work>(saved.clone()).map(|work| work.task) {
            Ok(Task::Asset(candidate)) if candidate.kind == Kind::Character => {
                candidate.portrait_location == dialog::portrait_location(world, &candidate.key)
            }
            _ => true,
        }
    });
    let turn = rt.turn_count;
    let mut subjects = BTreeSet::new();
    for picture in rt.session.take_pending_pictures() {
        let Some((task, data)) = prepare_picture(rt, &picture, &mut subjects) else {
            continue;
        };
        let event = gml_types::Event::new(
            illustrations::ILLUSTRATION_EVENT,
            Some("GM".into()),
            data,
            None,
        );
        rt.transcript.push(json!({"turn":turn,"event":event}));
        let key = format!("picture/{}", picture.id);
        rt.visual_assets.pending.insert(
            key,
            json!(Work {
                request: request.to_owned(),
                turn,
                task,
            }),
        );
    }
    let missing = dialog::missing(state, rt, subjects);
    let redraws = dialog::redraw_candidates(rt, state.settings.image_redraw_min_turns(None));
    for candidate in missing.into_iter().chain(redraws) {
        enqueue_asset(rt, candidate, request, turn);
    }
    if let Some(place) = scene_visual_key(&rt.session.world.scene) {
        rt.visual_assets.last_location = place;
    }
    !rt.visual_assets.pending.is_empty()
}

fn ready(rt: &DialogRuntime) -> Vec<(String, Value, Work)> {
    let mut batch = Vec::new();
    for (key, saved) in &rt.visual_assets.pending {
        let Ok(mut work) = serde_json::from_value::<Work>(saved.clone()) else {
            continue;
        };
        if let Task::Asset(candidate) = &mut work.task {
            if candidate.kind == Kind::Character && !prepare_portrait(rt, candidate) {
                continue;
            }
        }
        if let Task::Picture {
            character,
            portrait,
            source,
            look,
            location,
            ..
        } = &mut work.task
        {
            if !portrait
                .as_ref()
                .is_some_and(DialogVisualAsset::has_scene_portrait)
            {
                *portrait = rt
                    .visual_assets
                    .characters
                    .get(character)
                    .filter(|asset| asset.has_scene_portrait())
                    .cloned();
                if portrait.is_none()
                    && rt
                        .visual_assets
                        .pending
                        .contains_key(&format!("character/{character}"))
                {
                    continue;
                }
                if portrait.as_ref().is_some_and(|p| {
                    &p.look == look && (location.is_none() || &p.portrait_location == location)
                }) {
                    *source = PortraitReference::Current;
                } else {
                    *source = PortraitReference::Base;
                }
            }
        }
        batch.push((key.clone(), saved.clone(), work));
    }
    let player = format!("character/{}", crate::PLAYER_VISUAL_ID);
    batch.sort_by_key(|(key, _, _)| key != &player);
    batch
}

fn prepare_portrait(rt: &DialogRuntime, candidate: &mut Candidate) -> bool {
    let world = &rt.session.world;
    if candidate.portrait_location.is_none() {
        if let Some(look) = dialog::look_of(world, &candidate.key) {
            candidate.portrait_location = dialog::portrait_location(world, &candidate.key);
            candidate.prompt = look.scene_prompt(world);
        }
    }
    if candidate.portrait_location.as_ref().is_some_and(|key| {
        rt.visual_assets
            .pending
            .contains_key(&format!("place/{key}"))
    }) {
        return false;
    }
    candidate.attach_backdrop(&rt.visual_assets);
    true
}

fn apply_asset(
    rt: &mut DialogRuntime,
    candidate: &Candidate,
    asset: DialogVisualAsset,
    work: &Work,
) {
    if candidate.kind == Kind::Location {
        let current = rt.visual_assets.locations.get(&candidate.key);
        if current.map(|p| p.url.as_str()).unwrap_or_default() != candidate.replaces
            || !super::scene::still_matches(&rt.session.world, &candidate.key, &candidate.variant)
        {
            return;
        }
        rt.visual_assets.location_meta.insert(
            candidate.key.clone(),
            LocationArtMeta {
                variant: candidate.variant.clone(),
                prompt: candidate.prompt.clone(),
            },
        );
        rt.visual_assets
            .locations
            .insert(candidate.key.clone(), asset);
        crate::decorate_turn_scene_visuals(rt, work.turn);
        return;
    }
    if !candidate.matches_character(&rt.session.world) {
        return;
    }
    if !dialog::merge_redraw(&mut rt.visual_assets, candidate, asset, work.turn) {
        return;
    }
    if candidate.kind == Kind::CharacterBase {
        if let Some(next) = dialog::character_candidate(
            &rt.session.world,
            &rt.visual_assets,
            &candidate.key,
            PortraitTarget::Scene(PortraitReference::Base),
        ) {
            enqueue_asset(rt, next, &work.request, work.turn);
        }
    } else if let Some(url) =
        crate::safe_dialog_visual_url(&rt.visual_assets.characters[&candidate.key].url)
    {
        for row in &mut rt.transcript {
            if row["turn"].as_i64().is_some_and(|t| t >= work.turn)
                && row
                    .get("portrait_location")
                    .is_none_or(|place| place.as_str() == candidate.portrait_location.as_deref())
                && matches!(
                    row.pointer("/event/kind").and_then(Value::as_str),
                    Some("npc_speech" | "npc_start")
                )
                && row.pointer("/event/data/npc_id").and_then(Value::as_str)
                    == Some(candidate.key.as_str())
            {
                row["event"]["data"]["portrait_url"] = json!(url);
                row["portrait_updated"] = Value::Bool(true);
            }
        }
    }
}

async fn render(
    state: &AppState,
    writer: &PromptModel<'_>,
    work: &mut Work,
    setting: &str,
) -> Result<DialogVisualAsset, ImageServiceError> {
    match &mut work.task {
        Task::Romance { scene, .. } => super::romance::draw(state, scene).await,
        Task::Asset(candidate) => {
            let (finished, result) = dialog::draw(state, writer, candidate.clone(), setting).await;
            *candidate = finished;
            result
        }
        Task::Picture {
            prompt,
            portrait,
            source,
            ..
        } => illustrations::draw(state, writer, prompt, setting, portrait.as_ref(), *source).await,
        Task::Handout { kind, prompt, .. } => {
            illustrations::draw_handout(state, writer, *kind, prompt).await
        }
    }
}

fn complete(
    rt: &mut DialogRuntime,
    key: &str,
    saved: &Value,
    work: Work,
    result: Result<DialogVisualAsset, ImageServiceError>,
) {
    if rt.visual_assets.pending.get(key) != Some(saved) {
        return;
    }
    rt.visual_assets.pending.remove(key);
    match (&work.task, result) {
        (Task::Asset(candidate), Ok(asset)) => apply_asset(rt, candidate, asset, &work),
        (
            Task::Picture { id, .. } | Task::Handout { id, .. } | Task::Romance { id, .. },
            Ok(asset),
        ) => {
            illustrations::replace_picture(rt, id, &asset);
        }
        (task, Err(error)) => {
            tracing::warn!(visual=key, status=%error.status, error=%error.message, "background visual failed");
            match task {
                Task::Asset(_) => super::redraw::failed(&rt.chat_id, key),
                Task::Picture { id, .. } | Task::Handout { id, .. } | Task::Romance { id, .. } => {
                    if let Some((index, _)) = illustrations::find(rt, id) {
                        rt.transcript[index]["event"]["data"]["status"] = json!("failed");
                    }
                }
            }
        }
    }
}

struct VisualJob {
    setting: String,
    key: String,
    saved: Value,
    work: Work,
    binding: gml_llm::ModelBinding,
}

type Rendered = (VisualJob, Result<DialogVisualAsset, ImageServiceError>);

fn prepare_jobs(runtime: &DialogRuntime) -> Vec<VisualJob> {
    ready(runtime)
        .into_iter()
        .map(|(key, saved, work)| VisualJob {
            setting: super::prompts::setting_context(&runtime.session.world),
            key,
            saved,
            work,
            binding: runtime.session.model_binding().clone(),
        })
        .collect()
}

async fn render_job(state: AppState, mut job: VisualJob) -> Rendered {
    let writer = PromptModel::new(&state, &job.binding);
    let result = crate::image_debug::track(
        &state,
        "background",
        &job.key,
        render(&state, &writer, &mut job.work, &job.setting),
    )
    .await;
    (job, result)
}

fn publish_job(runtime: &mut DialogRuntime, (job, result): Rendered) {
    complete(runtime, &job.key, &job.saved, job.work, result);
}

pub(crate) fn schedule(state: &AppState, chat_id: &str) {
    crate::background::schedule(
        state,
        chat_id,
        "visuals",
        prepare_jobs,
        render_job,
        publish_job,
    );
}

pub(crate) fn status(rt: &DialogRuntime) -> Value {
    let pictures: Vec<_> = rt
        .transcript
        .iter()
        .filter(|row| {
            row.pointer("/event/kind").and_then(Value::as_str)
                == Some(illustrations::ILLUSTRATION_EVENT)
        })
        .filter_map(|row| row.pointer("/event/data"))
        .filter(|data| data.get("status").is_some())
        .map(|data| json!({"id": data["id"], "status": data["status"], "url": data["image_url"]}))
        .collect();
    let portraits: Map<String, Value> = rt
        .transcript
        .iter()
        .filter(|row| row["portrait_updated"].as_bool() == Some(true))
        .filter_map(|row| {
            let sid = row.pointer("/event/sid")?.as_str()?;
            let url = row.pointer("/event/data/portrait_url")?.as_str()?;
            Some((sid.to_owned(), json!(url)))
        })
        .collect();
    json!({
        "pending": !rt.visual_assets.pending.is_empty(),
        "chat_id": rt.chat_id,
        "turn": rt.turn_count,
        "pictures": pictures,
        "portraits": portraits,
    })
}
