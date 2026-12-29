use gml_persistence::{DialogRuntime, DialogVisualAssets};
use gml_types::event_kind;
use serde_json::{json, Map, Value};

use super::super::{
    dialog::look_of,
    prompts::{setting_context, TimePhase},
};
use crate::PLAYER_VISUAL_ID;

fn location_keys(scene: &Map<String, Value>) -> impl Iterator<Item = &str> {
    ["location_id", "scene_id", "title"]
        .into_iter()
        .filter_map(|field| scene.get(field)?.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn background(
    scene: &Map<String, Value>,
    assets: &DialogVisualAssets,
) -> Option<String> {
    let asset = location_keys(scene).find_map(|key| assets.locations.get(key))?;
    crate::safe_dialog_visual_url(&asset.url)
}

fn visible_npcs(scene: &Map<String, Value>) -> impl Iterator<Item = &str> {
    scene
        .get("present_npcs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| {
            *id != PLAYER_VISUAL_ID
                && scene
                    .get("presence")
                    .and_then(|presence| presence.get(id))
                    .and_then(|p| p.get("visible"))
                    .and_then(Value::as_bool)
                    != Some(false)
        })
}

fn creatures(scene: &Map<String, Value>) -> impl Iterator<Item = &Value> {
    scene
        .get("creatures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn cast_ids(scene: &Map<String, Value>) -> impl Iterator<Item = &str> {
    std::iter::once(PLAYER_VISUAL_ID)
        .chain(visible_npcs(scene))
        .chain(creatures(scene).filter_map(|c| c["id"].as_str()))
}

pub(crate) fn displayed<'a>(
    scene: &Map<String, Value>,
    assets: &'a DialogVisualAssets,
    background: &str,
) -> Option<&'a str> {
    let moment = assets.scene_moment.as_ref()?;
    (location_keys(scene).next() == Some(&moment.location)
        && scene
            .get("scene_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            == moment.scene_id
        && moment.background == background
        && cast_ids(scene).eq(moment.cast.iter().map(String::as_str)))
    .then_some(moment.image.url.as_str())
}

#[derive(PartialEq)]
pub(super) struct Subject {
    pub id: String,
    pub portrait: Option<String>,
    pub facts: Value,
}

#[derive(PartialEq)]
pub(super) struct MomentInput {
    pub romance: Option<super::super::romance::SceneImage>,
    pub turn: i64,
    receipt: Option<String>,
    pub location: String,
    pub scene_id: String,
    pub background: String,
    pub subjects: Vec<Subject>,
    pub situation: Value,
    pub setting: String,
    pub binding: gml_llm::ModelBinding,
}

fn visible_events(runtime: &DialogRuntime, subjects: &[Subject]) -> Vec<Value> {
    let mut events: Vec<_> = runtime
        .transcript
        .iter()
        .rev()
        .take_while(|row| row["turn"].as_i64() == Some(runtime.turn_count))
        .filter_map(|row| {
            let event = &row["event"];
            let data = &event["data"];
            let (source, text) = match event["kind"].as_str()? {
                event_kind::PLAYER => ("player intent", data.as_str()?),
                event_kind::GM_NARRATION => ("narration", data.as_str()?),
                event_kind::NPC_SPEECH => {
                    let id = data["npc_id"].as_str()?;
                    if !subjects.iter().any(|subject| subject.id == id) {
                        return None;
                    }
                    let action = data["action"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| data["response"].as_str())?;
                    (id, action)
                }
                _ => return None,
            };
            let start = text
                .char_indices()
                .rev()
                .nth(999)
                .map_or(0, |(offset, _)| offset);
            Some(json!({"source": source, "text": &text[start..]}))
        })
        .take(8)
        .collect();
    events.reverse();
    events
}

impl MomentInput {
    pub(super) fn capture(runtime: &mut DialogRuntime) -> Option<Self> {
        let world = &mut runtime.session.world;
        let scene = world.scene_export();
        let scene = scene.as_object()?;
        let location = location_keys(scene).next()?.to_owned();
        let background = background(scene, &runtime.visual_assets)?;
        let latest = || {
            runtime
                .transcript
                .iter()
                .rev()
                .take_while(|row| row["turn"] == runtime.turn_count)
        };
        let receipt = latest()
            .find_map(|row| row["request_id"].as_str())
            .map(str::to_owned);
        if runtime.session.romance_scene.is_some()
            || latest().any(|row| {
                row["event"]["kind"] == "meta" && row["event"]["data"]["scope"] == "romance"
            })
        {
            let source = latest()
                .map(|row| &row["event"]["data"])
                .find(|data| data["romance"] == true)?;
            let mut frame: super::super::romance::SceneImage =
                serde_json::from_str(source["prompt"].as_str()?).ok()?;
            frame.include_actions(&runtime.transcript, runtime.turn_count);
            return Some(Self {
                romance: Some(frame),
                turn: runtime.turn_count,
                receipt,
                location,
                scene_id: runtime.session.world.scene.scene_id.clone(),
                background,
                subjects: cast_ids(scene)
                    .map(|id| Subject {
                        id: id.into(),
                        portrait: None,
                        facts: Value::Null,
                    })
                    .collect(),
                situation: Value::Null,
                setting: String::new(),
                binding: runtime.session.model_binding().clone(),
            });
        }
        let mut subjects = Vec::new();
        for id in std::iter::once(PLAYER_VISUAL_ID).chain(visible_npcs(scene)) {
            let look = look_of(world, id);
            let presence = world.scene.presence.get(id);
            let name = if id == PLAYER_VISUAL_ID {
                world.player_character.name.clone()
            } else {
                world.npc_player_label(id, PLAYER_VISUAL_ID)
            };
            let portrait = runtime
                .visual_assets
                .characters
                .get(id)
                .map(|p| p.identity_url())
                .filter(|url| !url.is_empty())
                .map(str::to_owned);
            let facts = json!({
                "id": id, "name": name,
                "appearance": look.as_ref().map(|l| l.card_fields()),
                "condition": look.as_ref().map(|l| &l.condition),
                "position": presence.map(|p| &p.location),
                "activity": presence.map(|p| &p.activity),
            });
            subjects.push(Subject {
                id: id.into(),
                portrait,
                facts,
            });
        }
        for creature in creatures(scene) {
            let mut facts = creature.clone();
            facts.as_object_mut()?.remove("image_pending");
            let portrait = facts
                .as_object_mut()?
                .remove("image")
                .and_then(|url| url.as_str().filter(|s| !s.is_empty()).map(str::to_owned));
            subjects.push(Subject {
                id: creature["id"].as_str()?.into(),
                facts,
                portrait,
            });
        }
        let mut situation = json!({
            "location": scene.get("title"), "description":scene.get("description"),
            "environment":scene.get("narrative_environment"), "lighting":TimePhase::of(world).lighting(),
            "visible_items":world.scene.visible_items(), "tension":world.scene.tension,
        });
        let setting = setting_context(world);
        situation["events_in_order"] = json!(visible_events(runtime, &subjects));
        Some(Self {
            romance: None,
            turn: runtime.turn_count,
            receipt,
            location,
            scene_id: runtime.session.world.scene.scene_id.clone(),
            background,
            subjects,
            situation,
            setting,
            binding: runtime.session.model_binding().clone(),
        })
    }

    pub(super) fn still_current(&self, runtime: &mut DialogRuntime) -> bool {
        let Some(mut latest) = Self::capture(runtime) else {
            return false;
        };
        for (used, current) in self.subjects.iter().zip(&mut latest.subjects) {
            if used.portrait.is_none() {
                current.portrait = None;
            }
        }
        *self == latest
    }
}
