//! The background job that gives a scene its sprites and its stage.
//!
//! It runs after a turn has been committed, so the story never waits for it:
//! characters without a sprite get one drawn (anchored on their portrait), the
//! stage director places everyone present and may ask for a new outfit, and each
//! result is merged into the saved chat under its lock as soon as it exists. The
//! interface polls the state while [`is_busy`] says work is pending.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gml_llm::Backend;
use gml_persistence::{DialogRuntime, DialogSprite, DialogStage, MAX_SPRITES_PER_CHARACTER};
use serde_json::Value;

use axum::http::StatusCode;

use super::super::{
    image_generation_enabled, scene_visual_key, with_chat, with_chat_saved, AppState,
    ImageServiceError, PLAYER_VISUAL_ID,
};
use super::cutout;
use super::director::{self, StageInput};
use super::layout::{self, LayoutActor};
use super::prompts::CharacterLook;
use super::sprites::{generate_sprite, SpriteAnchor, SpriteSpec};

const FAILURE_BACKOFF: Duration = Duration::from_secs(600);
const NARRATION_CHARS: usize = 1_800;

#[derive(Default)]
struct Slot {
    pending: Option<i64>,
}

/// Which chats have sprite work queued or running, and which characters failed
/// recently enough that retrying every turn would only burn time.
#[derive(Default)]
pub(crate) struct VisualJobs {
    slots: Mutex<HashMap<String, Slot>>,
    failures: Mutex<HashMap<String, Instant>>,
}

impl VisualJobs {
    /// Queue `turn` for the chat. Returns true when the caller has to start the
    /// runner; a runner that is already going will pick the newest turn up.
    fn request(&self, chat_id: &str, turn: i64) -> bool {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        match slots.get_mut(chat_id) {
            Some(slot) => {
                slot.pending = Some(slot.pending.map_or(turn, |queued| queued.max(turn)));
                false
            }
            None => {
                slots.insert(
                    chat_id.to_string(),
                    Slot {
                        pending: Some(turn),
                    },
                );
                true
            }
        }
    }

    /// The next turn to work on, or `None` once the queue is empty (which also
    /// frees the chat's slot).
    fn next(&self, chat_id: &str) -> Option<i64> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let next = slots.get_mut(chat_id).and_then(|slot| slot.pending.take());
        if next.is_none() {
            slots.remove(chat_id);
        }
        next
    }

    fn release(&self, chat_id: &str) {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(chat_id);
    }

    fn busy(&self, chat_id: &str) -> bool {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(chat_id)
    }

    fn note_failure(&self, key: &str) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_string(), Instant::now());
    }

    fn recently_failed(&self, key: &str) -> bool {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .is_some_and(|at| at.elapsed() < FAILURE_BACKOFF)
    }
}

static JOBS: LazyLock<VisualJobs> = LazyLock::new(VisualJobs::default);

/// Whether sprite work is queued or running for this chat.
pub(crate) fn is_busy(chat_id: &str) -> bool {
    JOBS.busy(chat_id)
}

/// Whether this installation can draw and cut out sprites right now.
pub(crate) fn enabled(state: &AppState) -> bool {
    image_generation_enabled(state)
        && state.settings.image_sprites_enabled(None)
        && cutout::available(state)
}

/// Start (or extend) the sprite job of a chat after `turn` was committed.
pub(crate) fn schedule(state: &AppState, chat_id: &str, turn: i64) {
    if !enabled(state) || !JOBS.request(chat_id, turn) {
        return;
    }
    let state = state.clone();
    let chat_id = chat_id.to_string();
    tokio::spawn(async move {
        struct Release(String);
        impl Drop for Release {
            fn drop(&mut self) {
                JOBS.release(&self.0);
            }
        }
        let _release = Release(chat_id.clone());
        while let Some(turn) = JOBS.next(&chat_id) {
            process(&state, &chat_id, turn).await;
        }
    });
}

struct Actor {
    look: CharacterLook,
    description: String,
}

struct Snapshot {
    scene_key: String,
    scene_title: String,
    time: String,
    mood: String,
    story_title: String,
    narration: String,
    actors: Vec<Actor>,
    sprites: BTreeMap<String, Vec<DialogSprite>>,
    portraits: BTreeMap<String, String>,
    previous: Option<DialogStage>,
    client: Arc<dyn Backend>,
}

fn describe(look: &CharacterLook, activity: &str, attitude: &str) -> String {
    let mut parts = vec![[look.name.as_str(), look.role.as_str()]
        .iter()
        .filter(|part| !part.trim().is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")];
    for (label, value) in [
        ("wearing", look.current_appearance.as_str()),
        ("condition", look.condition.as_str()),
        ("doing", activity),
        ("attitude", attitude),
    ] {
        if !value.trim().is_empty() {
            parts.push(format!("{label}: {}", value.trim().trim_end_matches('.')));
        }
    }
    parts.join("; ")
}

fn event_text(data: &Value) -> String {
    match data {
        Value::String(text) => text.clone(),
        Value::Object(map) => ["text", "speech", "response"]
            .iter()
            .find_map(|key| map.get(*key).and_then(Value::as_str))
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

/// What the player did and what was narrated in one turn, newest text kept.
fn turn_narration(transcript: &[Value], turn: i64) -> String {
    let mut lines = Vec::new();
    for row in transcript
        .iter()
        .filter(|row| row.get("turn").and_then(Value::as_i64) == Some(turn))
    {
        let Some(event) = row.get("event") else {
            continue;
        };
        let data = event.get("data").unwrap_or(&Value::Null);
        match event.get("kind").and_then(Value::as_str) {
            Some("player") => lines.push(format!("Player: {}", event_text(data))),
            Some("gm_narration") => lines.push(event_text(data)),
            Some("npc_speech") => {
                let action = data
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let speech = data
                    .get("speech")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let who = event.get("name").and_then(Value::as_str).unwrap_or("NPC");
                if !action.is_empty() || !speech.is_empty() {
                    lines.push(format!("{who}: {action} {speech}").trim().to_string());
                }
            }
            _ => {}
        }
    }
    let joined = lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let chars: Vec<char> = joined.chars().collect();
    if chars.len() <= NARRATION_CHARS {
        joined
    } else {
        chars[chars.len() - NARRATION_CHARS..].iter().collect()
    }
}

impl Snapshot {
    fn capture(runtime: &mut DialogRuntime, turn: i64) -> Option<Snapshot> {
        if runtime.turn_count < turn {
            return None;
        }
        let world = &runtime.session.world;
        let scene_key = scene_visual_key(&world.scene)?;
        let mut actors = Vec::new();
        let player = &world.player_character;
        if !player.name.trim().is_empty() {
            let look = CharacterLook::from_player(PLAYER_VISUAL_ID, player);
            let description = describe(&look, "", "");
            actors.push(Actor { look, description });
        }
        for npc_id in &world.scene.present_npcs {
            let Some(npc) = world.npcs.get(npc_id) else {
                continue;
            };
            let presence = world.scene.presence.get(npc_id);
            if presence.is_some_and(|presence| !presence.visible) {
                continue;
            }
            let look = CharacterLook::from_npc(npc);
            let description = describe(
                &look,
                presence.map(|p| p.activity.as_str()).unwrap_or_default(),
                presence.map(|p| p.attitude.as_str()).unwrap_or_default(),
            );
            actors.push(Actor { look, description });
        }
        if actors.is_empty() {
            return None;
        }
        let client = (runtime.session.npc_client_factory)();
        client.set_model(runtime.session.model_binding().model_id());
        Some(Snapshot {
            scene_key,
            scene_title: world.scene.title.clone(),
            time: world.model_time_summary(),
            mood: world.scene.tension.clone(),
            story_title: world.story_title.clone(),
            narration: turn_narration(&runtime.transcript, turn),
            actors,
            sprites: runtime.visual_assets.sprites.clone(),
            portraits: runtime
                .visual_assets
                .characters
                .iter()
                .map(|(id, asset)| (id.clone(), asset.url.clone()))
                .collect(),
            previous: runtime.visual_assets.stage.clone(),
            client,
        })
    }

    fn has_sprite(&self, id: &str) -> bool {
        self.sprites.get(id).is_some_and(|list| !list.is_empty())
    }

    fn layout_actors(&self) -> Vec<LayoutActor> {
        self.actors
            .iter()
            .filter(|actor| self.has_sprite(&actor.look.id))
            .map(|actor| LayoutActor {
                id: actor.look.id.clone(),
                sprites: self.sprites[&actor.look.id]
                    .iter()
                    .map(|sprite| sprite.id.clone())
                    .collect(),
            })
            .collect()
    }

    fn stage_input(&self) -> StageInput {
        let characters = self
            .actors
            .iter()
            .filter(|actor| self.has_sprite(&actor.look.id))
            .map(|actor| {
                director::cast_line(
                    &actor.look.id,
                    &actor.description,
                    self.sprites
                        .get(&actor.look.id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let previous = self
            .previous
            .as_ref()
            .filter(|stage| stage.location_key == self.scene_key)
            .map(|stage| {
                stage
                    .actors
                    .iter()
                    .map(|actor| {
                        format!(
                            "- {}: sprite {}, x {:.2}, y {:.2}{}",
                            actor.id,
                            actor.sprite,
                            actor.x,
                            actor.y,
                            if actor.flip { ", facing left" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        StageInput {
            scene: self.scene_title.clone(),
            time: self.time.clone(),
            mood: self.mood.clone(),
            narration: self.narration.clone(),
            characters,
            previous,
        }
    }
}

async fn store_sprite(state: &AppState, chat_id: &str, character_id: &str, sprite: DialogSprite) {
    let id = character_id.to_string();
    if with_chat_saved(state, chat_id.to_string(), move |runtime| {
        runtime.visual_assets.upsert_sprite(&id, sprite);
    })
    .await
    .is_err()
    {
        tracing::warn!(chat_id, character_id, "could not store a generated sprite");
    }
}

async fn process(state: &AppState, chat_id: &str, turn: i64) {
    let captured = with_chat(state, chat_id.to_string(), move |runtime| {
        Snapshot::capture(runtime, turn)
    })
    .await;
    let Ok(Some(mut snapshot)) = captured else {
        return;
    };

    let mut drawn: Vec<(String, DialogSprite)> = Vec::new();
    for actor in &snapshot.actors {
        let look = &actor.look;
        if snapshot.has_sprite(&look.id) {
            continue;
        }
        let failure_key = format!("{chat_id}:{}", look.id);
        if JOBS.recently_failed(&failure_key) {
            continue;
        }
        let anchor = snapshot
            .portraits
            .get(&look.id)
            .cloned()
            .map(SpriteAnchor::Portrait)
            .unwrap_or(SpriteAnchor::Fresh);
        let spec = SpriteSpec {
            outfit: look.current_appearance.clone(),
            sprite_id: "base".to_string(),
            label: String::new(),
            instruction: String::new(),
            context: snapshot.story_title.clone(),
            anchor,
            look: look.clone(),
        };
        match generate_sprite(state, &spec).await {
            Ok(sprite) => {
                store_sprite(state, chat_id, &look.id, sprite.clone()).await;
                drawn.push((look.id.clone(), sprite));
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    character = %look.id,
                    status = %error.status,
                    error = %error.message,
                    "character sprite generation failed"
                );
                JOBS.note_failure(&failure_key);
            }
        }
    }
    for (id, sprite) in drawn {
        snapshot.sprites.entry(id).or_default().push(sprite);
    }

    let allowed = snapshot.layout_actors();
    if allowed.is_empty() {
        return;
    }
    let direction = if snapshot.narration.trim().is_empty() {
        None
    } else {
        director::direct_stage(snapshot.client.as_ref(), &snapshot.stage_input(), &allowed).await
    };
    finish_stage(state, chat_id, turn, &snapshot, direction).await;
}

/// Ask the stage director again for the current scene, whatever was shown.
pub(crate) async fn restage(state: &AppState, chat_id: &str) -> Result<(), ImageServiceError> {
    let captured = with_chat(state, chat_id.to_string(), |runtime| {
        let turn = runtime.turn_count;
        Snapshot::capture(runtime, turn).map(|snapshot| (turn, snapshot))
    })
    .await
    .map_err(|_| ImageServiceError::new(StatusCode::NOT_FOUND, "chat not found"))?;
    let Some((turn, snapshot)) = captured else {
        return Err(ImageServiceError::new(
            StatusCode::CONFLICT,
            "there is no scene to arrange yet",
        ));
    };
    let allowed = snapshot.layout_actors();
    if allowed.is_empty() {
        return Err(ImageServiceError::new(
            StatusCode::CONFLICT,
            "no character in the scene has a sprite yet",
        ));
    }
    let direction =
        director::direct_stage(snapshot.client.as_ref(), &snapshot.stage_input(), &allowed)
            .await
            .ok_or_else(|| {
                ImageServiceError::new(
                    StatusCode::BAD_GATEWAY,
                    "the stage director returned no arrangement",
                )
            })?;
    finish_stage(state, chat_id, turn, &snapshot, Some(direction)).await;
    Ok(())
}

/// Turn the director's arrangement (or, without one, the previous layout and
/// the default row for newcomers) into the saved stage, drawing a requested new
/// outfit first.
async fn finish_stage(
    state: &AppState,
    chat_id: &str,
    turn: i64,
    snapshot: &Snapshot,
    direction: Option<layout::Direction>,
) {
    let allowed = snapshot.layout_actors();
    let stored: Vec<_> = snapshot
        .previous
        .as_ref()
        .filter(|stage| stage.location_key == snapshot.scene_key)
        .map(|stage| stage.actors.clone())
        .unwrap_or_default();
    let (mut actors, outfit, note) = match direction {
        Some(direction) => (direction.actors, direction.outfit, direction.note),
        None => (layout::arrange(&stored, &allowed), None, String::new()),
    };

    if let Some(request) = outfit {
        if let Some(sprite) = new_outfit(state, chat_id, snapshot, &request).await {
            if let Some(actor) = actors
                .iter_mut()
                .find(|actor| actor.id == request.character_id)
            {
                actor.sprite = sprite.id.clone();
            }
            store_sprite(state, chat_id, &request.character_id, sprite).await;
        }
    }

    let stage = DialogStage {
        location_key: snapshot.scene_key.clone(),
        turn,
        actors,
        note,
    };
    let scene_key = snapshot.scene_key.clone();
    let _ = with_chat_saved(state, chat_id.to_string(), move |runtime| {
        let still_here = runtime.turn_count >= turn
            && scene_visual_key(&runtime.session.world.scene).as_deref() == Some(&scene_key);
        if still_here && runtime.visual_assets.stage.as_ref() != Some(&stage) {
            runtime.visual_assets.stage = Some(stage);
        }
    })
    .await;
}

/// Draw the outfit the director asked for, as an edit of the base sprite.
async fn new_outfit(
    state: &AppState,
    chat_id: &str,
    snapshot: &Snapshot,
    request: &layout::OutfitRequest,
) -> Option<DialogSprite> {
    let actor = snapshot
        .actors
        .iter()
        .find(|actor| actor.look.id == request.character_id)?;
    let existing = snapshot.sprites.get(&actor.look.id)?;
    if existing.len() >= MAX_SPRITES_PER_CHARACTER
        || existing
            .iter()
            .any(|sprite| sprite.label.eq_ignore_ascii_case(&request.label))
    {
        return None;
    }
    let failure_key = format!("{chat_id}:{}:outfit", actor.look.id);
    if JOBS.recently_failed(&failure_key) {
        return None;
    }
    let taken: Vec<String> = existing.iter().map(|sprite| sprite.id.clone()).collect();
    let anchor = existing
        .iter()
        .find(|sprite| !sprite.source_url.is_empty())
        .map(|sprite| SpriteAnchor::BaseSprite(sprite.source_url.clone()))
        .unwrap_or(SpriteAnchor::Fresh);
    let spec = SpriteSpec {
        look: actor.look.clone(),
        sprite_id: layout::sprite_slug(&request.label, &taken),
        label: request.label.clone(),
        outfit: request.outfit.clone(),
        instruction: request.instruction.clone(),
        context: snapshot.story_title.clone(),
        anchor,
    };
    match generate_sprite(state, &spec).await {
        Ok(sprite) => Some(sprite),
        Err(error) => {
            tracing::warn!(
                chat_id,
                character = %actor.look.id,
                status = %error.status,
                error = %error.message,
                "outfit sprite generation failed"
            );
            JOBS.note_failure(&failure_key);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_coalesce_into_one_runner_that_sees_the_newest_turn() {
        let jobs = VisualJobs::default();
        assert!(jobs.request("chat", 3));
        assert!(jobs.busy("chat"));
        assert!(!jobs.request("chat", 4), "a runner is already queued");
        assert!(!jobs.request("chat", 2));
        assert_eq!(jobs.next("chat"), Some(4));
        assert!(jobs.busy("chat"), "the runner is still going");
        assert!(!jobs.request("chat", 5));
        assert_eq!(jobs.next("chat"), Some(5));
        assert_eq!(jobs.next("chat"), None);
        assert!(!jobs.busy("chat"));
        assert!(jobs.request("chat", 6), "a finished chat can start again");
        jobs.release("chat");
        assert!(!jobs.busy("chat"));
        assert!(!jobs.busy("other"));
    }

    #[test]
    fn failures_back_off_per_key() {
        let jobs = VisualJobs::default();
        assert!(!jobs.recently_failed("chat:mira"));
        jobs.note_failure("chat:mira");
        assert!(jobs.recently_failed("chat:mira"));
        assert!(!jobs.recently_failed("chat:brann"));
    }

    #[test]
    fn narration_collects_the_turn_and_keeps_the_newest_text() {
        let transcript = vec![
            json!({"turn": 1, "event": {"kind": "gm_narration", "data": "Old turn."}}),
            json!({"turn": 2, "event": {"kind": "player", "data": "I draw my sword."}}),
            json!({"turn": 2, "event": {"kind": "gm_narration", "data": "Mira steps back."}}),
            json!({"turn": 2, "event": {"kind": "npc_speech", "name": "Mira",
                   "data": {"action": "raises her bow", "speech": "Stay away."}}}),
            json!({"turn": 2, "event": {"kind": "gm_tool_call", "data": {"name": "x"}}}),
        ];
        let text = turn_narration(&transcript, 2);
        assert_eq!(
            text,
            "Player: I draw my sword.\nMira steps back.\nMira: raises her bow Stay away."
        );
        assert!(!text.contains("Old turn."));

        let long = vec![json!({"turn": 1, "event": {"kind": "gm_narration",
            "data": format!("{}END", "x".repeat(3_000))}})];
        let clipped = turn_narration(&long, 1);
        assert_eq!(clipped.chars().count(), NARRATION_CHARS);
        assert!(clipped.ends_with("END"));
    }

    #[test]
    fn actor_descriptions_skip_what_is_unknown() {
        let look = CharacterLook {
            name: "Mira".into(),
            role: "ranger".into(),
            current_appearance: "green cloak.".into(),
            ..CharacterLook::default()
        };
        assert_eq!(
            describe(&look, "", ""),
            "Mira, ranger; wearing: green cloak"
        );
        assert_eq!(
            describe(&look, "keeping watch", "wary"),
            "Mira, ranger; wearing: green cloak; doing: keeping watch; attitude: wary"
        );
    }
}
