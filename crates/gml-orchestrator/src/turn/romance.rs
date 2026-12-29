use super::{ev, finalize_turn_time, meta, Sink, TurnOutcome};
use crate::Session;
use gml_config::RuntimeSettings;
use gml_llm::{BackendError, ChatStreamOutput, NullSink};
use gml_prompts::{render_prompt, PromptId};
use gml_types::{event_kind, ContentLocale, Role};
use gml_world::World;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod dialogue;
pub use dialogue::legacy_dialogue;

#[derive(Serialize, Deserialize)]
pub struct Scene {
    scene_id: String,
    location_id: String,
    actors: Vec<String>,
    transition: String,
    recap: String,
    exchanges: Vec<(String, String)>,
}

pub struct Frame {
    pub continued: bool,
    pub actors: Vec<String>,
    pub model: String,
    pub shot: String,
    pub narration: String,
}

fn clip(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

impl Scene {
    pub fn current(&self, world: &World) -> bool {
        self.scene_id == world.scene.scene_id
            && self.location_id == world.scene.location_id
            && world.romance_available()
            && (1..=4).contains(&self.actors.len())
            && self.actors.iter().collect::<BTreeSet<_>>().len() == self.actors.len()
            && self
                .actors
                .iter()
                .all(|id| world.scene.present_npcs.contains(id))
    }

    pub(super) fn finish(self, session: &mut Session) {
        if !self.recap.is_empty() {
            let content = render_prompt(PromptId::RomanceRecap, json!({"recap":self.recap}))
                .expect("embedded scene recap");
            session
                .gm_messages
                .push(json!({"role":"user","content":content}));
            for id in self.actors {
                if session.world.npcs.contains_key(&id) {
                    session
                        .npc_messages
                        .entry(id)
                        .or_default()
                        .push(json!({"role":"user","content":self.recap}));
                }
            }
        }
    }

    fn context(&self, world: &World, input: &str, reason: &str, cheat: bool) -> Value {
        let player = &world.player_character;
        let actors: Vec<_> = self.actors.iter().map(|id| {
            let npc = &world.npcs[id];
            json!({
                "id":id, "name":world.npc_player_label(id,"player"), "role":npc.role, "age":npc.age, "pronouns":npc.pronouns,
                "appearance": world.visual_appearance(id, &npc.current_appearance),
                "personality":npc.personality, "traits":npc.personality_tags, "voice":npc.voice,
                "values":npc.values, "boundaries":npc.boundaries, "extra_trait":world.mode_trait(id, cheat),
            })
        }).collect();
        json!({
            "reason":reason, "location":world.scene.title, "setting":world.scene.description,
            "transition":self.transition, "recap":self.recap, "recent_exchanges":self.exchanges,
            "player":{"name":player.name,"pronouns":player.pronouns,"age":player.age,
                "appearance":world.visual_appearance("player", &player.current_appearance),
                "extra_trait":world.mode_trait("player",cheat)},
            "actors":actors,"player_input":input,
        })
    }
}

fn romantic_context(input: &str) -> bool {
    let text = input.to_lowercase();
    [
        "поцелу",
        "целую",
        "целова",
        "целуем",
        "обнима",
        "прижим",
        "ласк",
        "нежно",
        "постел",
        "интим",
        "близост",
        "страст",
        "романтич",
        "раздева",
        "секс",
        "kiss",
        "embrac",
        "cuddling",
        "caress",
        "in bed",
        "to bed",
        "romantic",
        "intima",
        "lovemaking",
        "undress",
        "sexual",
    ]
    .iter()
    .any(|word| text.contains(word))
}

fn refused(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    [
        "i can't",
        "i cannot",
        "i’m sorry",
        "i'm sorry",
        "sorry,",
        "i won’t",
        "я не могу",
        "не могу продолж",
        "не могу опис",
        "не могу написа",
        "извините,",
        "я не буду",
    ]
    .iter()
    .any(|s| text.starts_with(s))
}

pub(super) fn entry(
    session: &Session,
    output: &Result<ChatStreamOutput, BackendError>,
    input: &str,
) -> Option<(Scene, &'static str)> {
    let world = &session.world;
    let last = session
        .gm_messages
        .iter()
        .rev()
        .filter(|m| m["role"] == "assistant")
        .filter_map(|m| m["content"].as_str())
        .find(|s| !s.trim().is_empty())
        .unwrap_or("");
    let (actors, transition, reason) = match output {
        Ok(out) if !out.calls.is_empty() => {
            let [call] = out.calls.as_slice() else {
                return None;
            };
            if call.name != "start_romance_scene" || call.arguments.get("mutual_consent")? != true {
                return None;
            }
            let ids = serde_json::from_value(call.arguments.get("npc_ids")?.clone()).ok()?;
            let transition = call.arguments.get("transition")?.as_str()?.trim();
            if transition.is_empty() {
                return None;
            }
            (ids, clip(transition, 1200), "handoff")
        }
        other => {
            let refusal = match other {
                Ok(out) => refused(&out.content),
                Err(e) => [
                    "content_filter",
                    "content_policy_violation",
                    "provider_refusal",
                ]
                .iter()
                .any(|code| e.0.contains(code)),
            };
            if !refusal
                || !(romantic_context(input)
                    || romantic_context(last)
                    || output
                        .as_ref()
                        .is_ok_and(|reply| romantic_context(&reply.content)))
            {
                return None;
            }
            (
                world.scene.present_npcs.iter().cloned().collect(),
                clip(last, 1200),
                "refusal",
            )
        }
    };
    let scene = Scene {
        scene_id: world.scene.scene_id.clone(),
        location_id: world.scene.location_id.clone(),
        actors,
        transition,
        recap: String::new(),
        exchanges: Vec::new(),
    };
    scene.current(world).then_some((scene, reason))
}

pub(super) async fn play(
    session: &mut Session,
    mut scene: Scene,
    input: &str,
    reason: &str,
    settings: &RuntimeSettings,
    metas: &mut Vec<Value>,
    sink: &Sink,
) -> Option<TurnOutcome> {
    let fail = |why: String| {
        let message = format!("Grok: {why}");
        sink.emit(ev(event_kind::ERROR, Some("GM"), json!(message), None));
        Some(TurnOutcome::Failed {
            message,
            retryable: true,
        })
    };
    let Some(client) = session.romance_client.clone() else {
        return fail("Sign in to SuperGrok or use /return.".into());
    };
    let system =
        render_prompt(PromptId::RomanceDirector, json!({})).expect("embedded scene director");
    let options = settings.get();
    let context = scene.context(
        &session.world,
        input,
        reason,
        settings.lustful_cheat(Some(&options)),
    );
    let messages = client.narrative_messages(json!([
        {"role":"system","content":system},
        {"role":"user","content":context.to_string()},
    ]));
    let reply = match client
        .chat_json_stream(&messages, Some(true), Role::Gm.as_str(), &mut NullSink)
        .await
    {
        Ok(reply) => reply,
        Err(error) => return fail(error.to_string()),
    };
    let sid = session.next_sid();
    let usage = meta("Grok — 21+", &reply.stats, "romance");
    metas.push(usage.clone());
    sink.emit(ev(event_kind::META, Some("GM"), usage, Some(&sid)));
    let field = |key: &str| {
        reply
            .data
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let state = field("state");
    if state == "return" {
        scene.finish(session);
        return None;
    }
    if !matches!(state, "continue" | "end") || field("recap").is_empty() {
        return fail("Incomplete scene response. Retry or use /return.".into());
    }
    let russian =
        ContentLocale::from_language_tag(&settings.response_language(Some(&options))).is_russian();
    let Some(lines) = dialogue::read(&reply.data, &scene.actors, russian) else {
        return fail("Invalid scene dialogue or speaker. Retry or use /return.".into());
    };
    if reason != "continue"
        && session.gm_messages.last() == Some(&gml_agents::gm_user_message(input))
    {
        session.gm_messages.pop();
    }
    let narration = dialogue::publish(lines, session, sink);
    scene.recap = clip(field("recap"), 1200);
    scene
        .exchanges
        .push((clip(input, 1800), clip(&narration, 3000)));
    if scene.exchanges.len() > 6 {
        scene.exchanges.remove(0);
    }
    session.romance_frame = Some(Frame {
        continued: reason == "continue",
        actors: scene.actors.clone(),
        model: client.model(),
        narration: clip(&narration, 2400),
        shot: clip(field("shot"), 800),
    });
    if state == "end" {
        scene.finish(session);
    } else {
        session.romance_scene = Some(scene);
    }
    finalize_turn_time(session);
    session.commit_turn_without_memory_consolidation();
    Some(TurnOutcome::Completed)
}
