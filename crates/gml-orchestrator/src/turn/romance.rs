use super::{ev, finalize_turn_time, meta, Sink, TurnOutcome};
use crate::Session;
use gml_config::{ContentRating, RuntimeSettings};
use gml_llm::{BackendError, ChatStreamOutput};
use gml_prompts::{render_prompt, PromptId};
use gml_types::{event_kind, ContentLocale, Role};
use gml_world::{model::TimePhase, World};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub mod debug;
mod dialogue;
mod memory;
pub use dialogue::legacy_dialogue;

#[derive(Clone, Serialize, Deserialize)]
pub struct Scene {
    scene_id: String,
    location_id: String,
    actors: Vec<String>,
    transition: String,
    recap: String,
    exchanges: Vec<(String, String)>,
    #[serde(default)]
    interaction: String,
    #[serde(default)]
    cast: Vec<Member>,
    #[serde(default)]
    camera: Camera,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    light_sources: String,
    #[serde(default)]
    rapport: Rapport,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    outcomes: BTreeMap<String, memory::Outcome>,
    #[serde(default)]
    pub entry_art: Option<EntryArt>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Member {
    id: String,
    name: String,
    age: String,
    role: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outfit: Option<Outfit>,
    look: Value,
    trait_override: Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Dress {
    Clothed,
    Partial,
    BareAboveWaist,
    Naked,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Outfit {
    state: Dress,
    #[serde(default)]
    details: String,
}

impl Outfit {
    fn read(value: &Value) -> Option<Self> {
        let state = serde_json::from_value(value.get("state")?.clone()).ok()?;
        let details = match state {
            Dress::Naked => String::new(),
            _ => clip(value["details"].as_str().unwrap_or_default(), 300),
        };
        Some(Self { state, details })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct EntryArt {
    pub portraits: BTreeMap<String, String>,
    pub location: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Camera {
    pub focus: String,
    pub framing: String,
    pub viewpoint: String,
    pub angle: String,
}

#[derive(Serialize)]
pub struct Lighting {
    time_of_day: String,
    phase: &'static str,
    ambient: &'static str,
    sources: String,
}

impl Lighting {
    pub fn of(world: &World, sources: &str) -> Self {
        let phase = TimePhase::of(world);
        Self {
            time_of_day: world.time_export()["time_of_day"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            phase: phase.as_str(),
            ambient: phase.lighting(),
            sources: clip(sources, 200),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Rapport {
    Closer,
    Distant,
    #[default]
    Unchanged,
}

pub struct Figure {
    pub id: String,
    pub name: String,
    pub age: String,
    pub pronouns: String,
    pub identity: String,
    pub outfit: Option<Outfit>,
    pub look: String,
}

pub struct Frame {
    pub continued: bool,
    pub cast: Vec<Figure>,
    pub entry_art: Option<EntryArt>,
    pub camera: Camera,
    pub lighting: Lighting,
    pub model: String,
    pub shot: String,
    pub interaction: String,
    pub narration: String,
}

fn clip(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

pub fn visible_action(input: &str) -> String {
    crate::player_input::PlayerInput::parse(input)
        .map(|p| clip(&p.action, 1800))
        .unwrap_or_default()
}

pub fn private_turns(rows: &[Value]) -> BTreeSet<i64> {
    rows.iter()
        .filter_map(|row| {
            let event = row.get("event").unwrap_or(row);
            let private = event["kind"] == "meta" && event["data"]["scope"] == "romance"
                || event["kind"] == "illustration" && event["data"]["romance"] == true;
            private.then(|| row["turn"].as_i64()).flatten()
        })
        .collect()
}

impl Scene {
    fn remember(&mut self, input: &str, narration: &str) {
        self.exchanges
            .push((clip(input, 1800), clip(narration, 3000)));
        if self.exchanges.len() > 6 {
            self.exchanges.remove(0);
        }
    }

    pub fn current(&self, world: &World) -> bool {
        self.scene_id == world.scene.scene_id
            && self.location_id == world.scene.location_id
            && world.romance_available()
            && (1..=4).contains(&self.actors.len())
            && self.actors.iter().collect::<BTreeSet<_>>().len() == self.actors.len()
            && (self.cast.is_empty()
                || self
                    .cast
                    .iter()
                    .map(|m| m.id.as_str())
                    .eq(std::iter::once("player").chain(self.actors.iter().map(String::as_str))))
            && self
                .actors
                .iter()
                .all(|id| world.scene.present_npcs.contains(id))
    }

    fn enter(&mut self, world: &World) {
        if !self.cast.is_empty() {
            return;
        }
        let initial = self.exchanges.is_empty();
        if initial {
            if let Some(sources) = world.narrative_environment().get("lighting") {
                self.light_sources = clip(sources, 200);
            }
        }
        let p = &world.player_character;
        self.cast.push(Member {
            id: "player".into(),
            name: p.name.clone(),
            age: p.age.clone(),
            role: json!({"pronouns":p.pronouns}),
            identity: String::new(),
            outfit: None,
            look: if initial {
                json!({
                    "appearance":world.visual_appearance("player",&p.current_appearance),
                    "build":p.physical_type,"features":p.distinctive_features,
                    "condition":p.condition,"equipment":p.worn_appearance(),
                })
            } else {
                Value::Null
            },
            trait_override: json!(world.mode_trait("player", true)),
        });
        for id in &self.actors {
            let npc = &world.npcs[id];
            self.cast.push(Member {
                id: id.clone(),
                name: world.npc_player_label(id, "player"),
                age: npc.age.clone(),
                role: json!({
                    "role":npc.role,"pronouns":npc.pronouns, "personality":npc.personality,
                    "traits":npc.personality_tags,"voice":npc.voice,
                    "values":npc.values,"boundaries":npc.boundaries,
                }),
                identity: String::new(),
                outfit: None,
                look: if initial {
                    json!({
                        "appearance":world.visual_appearance(id,&npc.current_appearance),
                        "build":npc.physical_type,"features":npc.distinctive_features,
                        "condition":npc.condition,"equipment":npc.equipment_slots,
                    })
                } else {
                    Value::Null
                },
                trait_override: json!(world.mode_trait(id, true)),
            });
        }
    }

    fn context(
        &self,
        world: &World,
        lighting: &Lighting,
        input: &str,
        reason: &str,
        cheat: bool,
    ) -> Value {
        let member = |m: &Member| {
            let mut data = m.role.clone();
            data["id"] = json!(m.id);
            data["name"] = json!(m.name);
            data["age"] = json!(m.age);
            data["identity"] = json!(m.identity);
            data["outfit"] = json!(m.outfit);
            data["look"] = m.look.clone();
            if cheat {
                data["extra_trait"] = m.trait_override.clone();
            }
            data
        };
        json!({
            "reason":reason, "location":world.scene.title, "lighting":lighting,
            "entry_setting":self.exchanges.is_empty().then_some(&world.scene.description),
            "transition":self.exchanges.is_empty().then_some(&self.transition),
            "private_recap":self.recap, "recent_exchanges":self.exchanges,
            "previous_camera":self.camera,"rapport":self.rapport, "previous_outcomes":self.outcomes,
            "ongoing_interaction":self.interaction,
            "player":member(&self.cast[0]),"actors":self.cast[1..].iter().map(member).collect::<Vec<_>>(),
            "player_input":input,
        })
    }

    fn update_visuals(&mut self, reply: &serde_json::Map<String, Value>) -> Vec<Figure> {
        let identities = reply.get("identities").and_then(Value::as_object);
        let outfits = reply.get("outfits").and_then(Value::as_object);
        let looks = reply.get("looks").and_then(Value::as_object);
        let camera = reply.get("camera").unwrap_or(&Value::Null);
        let value = |key: &str| camera[key].as_str().unwrap_or("").trim();
        self.camera = Camera {
            focus: clip(value("focus"), 300),
            framing: match value("framing") {
                "wide" | "medium" | "close" | "detail" => value("framing"),
                _ => "medium",
            }
            .into(),
            viewpoint: if value("viewpoint") == "first_person" {
                "first_person"
            } else {
                "third_person"
            }
            .into(),
            angle: clip(value("angle"), 300),
        };
        self.cast
            .iter_mut()
            .map(|member| {
                if let Some(identity) = identities
                    .and_then(|map| map.get(&member.id))
                    .and_then(Value::as_str)
                {
                    member.identity = clip(identity, 160);
                }
                if let Some(outfit) = outfits
                    .and_then(|map| map.get(&member.id))
                    .and_then(Outfit::read)
                {
                    member.outfit = Some(outfit);
                    member.look = Value::Null;
                }
                let look = looks
                    .and_then(|map| map.get(&member.id))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| member.look.as_str())
                    .map(|s| clip(s, 900))
                    .unwrap_or_default();
                member.look = json!(look);
                Figure {
                    id: member.id.clone(),
                    name: member.name.clone(),
                    age: member.age.clone(),
                    pronouns: member.role["pronouns"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    identity: member.identity.clone(),
                    outfit: member.outfit.clone(),
                    look,
                }
            })
            .collect()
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

pub(super) fn check_before_wardrobe(reply: &ChatStreamOutput, input: &str) -> bool {
    romantic_context(input)
        && reply.calls.iter().any(|call| {
            let fields = if call.name == "invoke_loaded_tool" {
                call.arguments
                    .get("arguments")
                    .and_then(|args| args.get("fields"))
            } else {
                call.arguments.get("fields")
            };
            (super::call_targets_tool(call, "update_character")
                || super::call_targets_tool(call, "update_player_character"))
                && fields.is_some_and(|v| v.get("current_appearance").is_some())
        })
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
        interaction: String::new(),
        cast: Vec::new(),
        camera: Camera::default(),
        light_sources: String::new(),
        rapport: Rapport::default(),
        outcomes: BTreeMap::new(),
        entry_art: None,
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
        debug::record(session, || {
            (json!({"kind":reason,"problem":"unavailable"}), json!({}))
        });
        return fail("Sign in to SuperGrok or press Return to GM.".into());
    };
    let options = settings.get();
    let system = render_prompt(
        PromptId::RomanceDirector,
        json!({
            "adult_images":settings.image_content_rating(Some(&options)) == ContentRating::Adult
        }),
    )
    .expect("embedded scene director");
    scene.enter(&session.world);
    let mut lighting = Lighting::of(&session.world, &scene.light_sources);
    let context = scene.context(
        &session.world,
        &lighting,
        input,
        reason,
        settings.lustful_cheat(Some(&options)),
    );
    let messages = client.narrative_messages(json!([
        {"role":"system","content":system},
        {"role":"user","content":context.to_string()},
    ]));
    let mut observer = debug::Request::begin(session, &scene, reason, &messages, &context);
    let reply = match client
        .chat_json_stream(&messages, Some(true), Role::Gm.as_str(), &mut observer)
        .await
    {
        Ok(reply) => reply,
        Err(error) => {
            debug::record(session, || (json!({"problem":"provider"}), json!({})));
            return fail(error.to_string());
        }
    };
    let sid = session.next_sid();
    let field = |key: &str| {
        reply
            .data
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let state = field("state");
    let pause = matches!(state, "pause" | "return" | "decline");
    let declined = pause && reason != "continue";
    let usage = meta(
        "Grok — 21+",
        &reply.stats,
        if declined {
            "romance_control"
        } else {
            "romance"
        },
    );
    observer.response(&reply.data, &usage);
    metas.push(usage.clone());
    sink.emit(ev(event_kind::META, Some("GM"), usage, Some(&sid)));
    if declined {
        debug::record(session, || (json!({"decision":"decline"}), json!({})));
        return None;
    }
    let russian =
        ContentLocale::from_language_tag(&settings.response_language(Some(&options))).is_russian();
    if pause {
        debug::record(session, || (json!({"decision":"pause"}), json!({})));
        let message = if russian {
            "Сцена приостановлена. Чтобы продолжить обычную игру, нажмите «Вернуться к мастеру»."
        } else {
            "Scene paused. Press Return to GM to resume ordinary play."
        };
        dialogue::publish(
            vec![dialogue::Line::Narration(message.into())],
            session,
            sink,
        );
        scene.interaction.clear();
        scene.remember(input, message);
        session.last_player_action.clear();
        session.romance_scene = Some(scene);
        finalize_turn_time(session);
        session.commit_turn_without_memory_consolidation();
        return Some(TurnOutcome::Completed);
    }
    if !matches!(state, "continue" | "end") || field("recap").is_empty() {
        debug::record(session, || (json!({"problem":"incomplete"}), json!({})));
        return fail("Incomplete scene response. Retry or press Return to GM.".into());
    }
    let Some(lines) = dialogue::read(&reply.data, &scene.actors, russian) else {
        debug::record(session, || (json!({"problem":"dialogue"}), json!({})));
        return fail("Invalid scene dialogue or speaker. Retry or press Return to GM.".into());
    };
    if reason != "continue"
        && session.gm_messages.last() == Some(&gml_agents::gm_user_message(input))
    {
        session.gm_messages.pop();
    }
    let narration = dialogue::publish(lines, session, sink);
    session.last_player_action.clear();
    scene.transition.clear();
    scene.recap = clip(field("recap"), 1200);
    scene.record_outcomes(reply.data.get("outcomes"));
    scene.interaction = clip(field("interaction"), 1200);
    if !field("light_sources").is_empty() {
        scene.light_sources = clip(field("light_sources"), 200);
        lighting.sources.clone_from(&scene.light_sources);
    }
    if let Some(rapport) = reply
        .data
        .get("rapport")
        .and_then(|r| serde_json::from_value(r.clone()).ok())
    {
        scene.rapport = rapport;
    }
    scene.remember(input, &narration);
    session.romance_frame = Some(Frame {
        continued: reason == "continue",
        cast: scene.update_visuals(&reply.data),
        entry_art: scene.entry_art.clone(),
        camera: scene.camera.clone(),
        lighting,
        model: client.model(),
        narration: clip(&narration, 2400),
        shot: clip(field("shot"), 800),
        interaction: scene.interaction.clone(),
    });
    debug::record(session, || {
        (
            json!({"decision":"continue"}),
            json!({
                "outcomes":scene.outcomes, "rapport":scene.rapport,
                "camera":scene.camera,
                "lighting":session.romance_frame.as_ref().map(|f| &f.lighting),
                "cast":scene.cast.iter().map(|m| json!({"id":m.id,"name":m.name,"identity":m.identity,"look":m.look,"outfit":m.outfit})).collect::<Vec<_>>()
            }),
        )
    });
    session.romance_scene = Some(scene);
    finalize_turn_time(session);
    session.commit_turn_without_memory_consolidation();
    Some(TurnOutcome::Completed)
}
