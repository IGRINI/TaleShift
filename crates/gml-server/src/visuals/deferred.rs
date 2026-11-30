use std::collections::BTreeSet;

use futures::future::join_all;
use gml_orchestrator::session::PortraitReference;
use gml_persistence::{DialogRuntime, DialogVisualAsset, LocationArtMeta};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::dialog::{self, Candidate, Kind};
use super::illustrations;
use super::references::chat_client;
use crate::{scene_visual_key, with_chat, with_chat_saved, AppState, ImageServiceError};

#[derive(Clone, Deserialize, Serialize)]
enum Task {
    Asset(Candidate),
    Picture {
        id: String,
        character: String,
        prompt: String,
        source: PortraitReference,
        portrait: Option<DialogVisualAsset>,
        look: String,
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

pub(crate) fn stage(state: &AppState, rt: &mut DialogRuntime, request: &str) -> bool {
    if !dialog::capable(state) {
        return false;
    }
    let turn = rt.turn_count;
    let mut subjects = BTreeSet::new();
    for picture in rt.session.take_pending_pictures() {
        let world = &rt.session.world;
        let Some(look) = dialog::look_of(world, &picture.character_id) else {
            continue;
        };
        subjects.insert(picture.character_id.clone());
        let prompt =
            look.illustration_prompt(&picture.view, &picture.details, &look.scene_context(world));
        let portrait = rt
            .visual_assets
            .characters
            .get(&picture.character_id)
            .filter(|asset| asset.has_scene_portrait())
            .cloned();
        let source = if portrait
            .as_ref()
            .is_some_and(|p| p.look == look.signature())
        {
            PortraitReference::Current
        } else {
            dialog::source_for(&rt.session, &picture.character_id)
        };
        let mut data = illustrations::event_data(&picture, &prompt, &DialogVisualAsset::default());
        data["status"] = json!("pending");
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
                task: Task::Picture {
                    id: picture.id,
                    character: picture.character_id,
                    prompt,
                    source,
                    portrait,
                    look: look.signature()
                },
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
        if let Task::Picture {
            character,
            portrait,
            source,
            look,
            ..
        } = &mut work.task
        {
            if portrait.is_none() {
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
                if portrait.as_ref().is_some_and(|p| &p.look == look) {
                    *source = PortraitReference::Current;
                } else {
                    *source = PortraitReference::Base;
                }
            }
        }
        batch.push((key.clone(), saved.clone(), work));
    }
    batch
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
    if dialog::look_of(&rt.session.world, &candidate.key)
        .is_none_or(|look| look.signature() != candidate.look)
    {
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
            PortraitReference::Base,
        ) {
            enqueue_asset(rt, next, &work.request, work.turn);
        }
    } else {
        for row in &mut rt.transcript {
            if row["turn"].as_i64().is_some_and(|t| t >= work.turn)
                && matches!(
                    row.pointer("/event/kind").and_then(Value::as_str),
                    Some("npc_speech" | "npc_start")
                )
                && row.pointer("/event/data/npc_id").and_then(Value::as_str)
                    == Some(candidate.key.as_str())
                && row.pointer("/event/data/portrait_url").is_none()
            {
                row["event"]["data"]["portrait_url"] =
                    json!(rt.visual_assets.characters[&candidate.key].url);
            }
        }
    }
}

async fn render(
    state: &AppState,
    artist: &dyn gml_llm::Backend,
    work: &mut Work,
) -> Result<DialogVisualAsset, ImageServiceError> {
    match &mut work.task {
        Task::Asset(candidate) => {
            let (finished, result) = dialog::draw(state, artist, candidate.clone()).await;
            *candidate = finished;
            result
        }
        Task::Picture {
            prompt,
            portrait,
            source,
            ..
        } => illustrations::draw(state, artist, prompt, portrait.as_ref(), *source).await,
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
        (Task::Picture { id, .. }, Ok(asset)) => {
            illustrations::replace_picture(rt, id, &asset);
        }
        (task, Err(error)) => {
            tracing::warn!(visual=key, status=%error.status, error=%error.message, "background visual failed");
            match task {
                Task::Asset(_) => super::redraw::failed(&rt.chat_id, key),
                Task::Picture { id, .. } => {
                    if let Some((index, _)) = illustrations::find(rt, id) {
                        rt.transcript[index]["event"]["data"]["status"] = json!("failed");
                    }
                }
            }
        }
    }
}

pub(crate) fn schedule(state: &AppState, chat_id: &str) {
    let lock = state.resource_lock(format!("deferred-visuals/{chat_id}"));
    let Ok(mut permit) = lock.try_lock_owned() else {
        return;
    };
    let state = state.clone();
    let chat_id = chat_id.to_string();
    tokio::spawn(async move {
        loop {
            let batch = with_chat(&state, chat_id.clone(), move |rt| {
                let jobs = ready(rt);
                if jobs.is_empty() {
                    drop(permit);
                    None
                } else {
                    Some((permit, chat_client(rt), jobs))
                }
            })
            .await;
            let Ok(Some((guard, client, jobs))) = batch else {
                break;
            };
            permit = guard;
            let completed = join_all(jobs.into_iter().map(|(key, saved, mut work)| {
                let client = client.clone();
                let state = state.clone();
                let chat_id = chat_id.clone();
                async move {
                    let result = render(&state, client.as_ref(), &mut work).await;
                    with_chat_saved(&state, chat_id, move |rt| {
                        complete(rt, &key, &saved, work, result)
                    })
                    .await
                }
            }))
            .await;
            if completed.iter().any(Result::is_err) {
                break;
            }
        }
    });
}

pub(crate) fn picture_statuses(rt: &DialogRuntime) -> Vec<Value> {
    rt.transcript
        .iter()
        .filter(|row| {
            row.pointer("/event/kind").and_then(Value::as_str)
                == Some(illustrations::ILLUSTRATION_EVENT)
        })
        .filter_map(|row| row.pointer("/event/data"))
        .filter(|data| data.get("status").is_some())
        .map(|data| json!({"id": data["id"], "status": data["status"], "url": data["image_url"]}))
        .collect()
}
