//! Contract tests for ask_player engine-handling, ported from
//! `gm-lab/test_contracts.py`:
//!   - the direct ask_player tool: exact 'PLAYER OPTIONS' model + full text,
//!     <4-options rejection, non-terminal (Python ≈ 972-995),
//!   - run_turn engine handling: no gm_tool_call / tool_result events for
//!     ask_player; the GM's second request sees the PLAYER OPTIONS tool message;
//!     exactly one tool message carrying the next-step instruction
//!     (Python AskPlayerToolClient ≈ 2193-2322),
//!   - missing ask_player with options enabled -> commit visible narration
//!     without player_options (Python MissingAskPlayerClient),
//!   - missing-narration fallback: a bare ask_player call (no prelude content)
//!     still emits a prelude before player_options (Python
//!     AskPlayerWithoutNarrationClient ≈ 2236-2337).

use std::sync::Arc;
use std::sync::Mutex;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use gml_config::{Config, RuntimeSettings};
use gml_llm::backend::{
    channel, Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput,
};
use gml_mock::{mock_stats, MockClient};
use gml_orchestrator::{run_tool_collect, run_turn, Session};
use gml_types::{ContentLocale, Event, ParsedCall};

fn tokio_block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(fut)
}

/// Settings with gm_suggest_options ENABLED (the ask_player gating regime).
fn settings_options_on() -> RuntimeSettings {
    settings_with(true)
}

fn settings_with(suggest_options: bool) -> RuntimeSettings {
    let mut cfg = Config::from_env();
    cfg.backend = "mock".to_string();
    let tmp = std::env::temp_dir().join(format!(
        "gml_orch_askplayer_settings_{}_{}.json",
        std::process::id(),
        suggest_options
    ));
    let _ = std::fs::remove_file(&tmp);
    let settings = RuntimeSettings::new(&cfg, tmp);
    let mut update = Map::new();
    update.insert(
        "gm_suggest_options".to_string(),
        Value::Bool(suggest_options),
    );
    settings.update(Some(&update));
    settings
}

fn session(client: Arc<dyn Backend>) -> Session {
    let world = gml_world::World::from_worldgen(&gml_world::WorldSpec::default());
    let factory = gml_orchestrator::session::default_client_factory(client.clone());
    Session::with_world(client, world, factory)
}

/// A scripted GM backend driven by a list of "moves", one per `chat_stream`
/// invocation that carries tools (the prelude call, with tools=None, is served
/// separately by a fixed prelude text when `prelude` is Some).
struct ScriptedGm {
    /// Each entry is the move for the Nth tool-carrying request.
    moves: Vec<Move>,
    calls: Mutex<usize>,
    /// Number of tool-carrying (tools=Some) requests served.
    tool_requests: Mutex<usize>,
    /// Prelude text returned when tools is None (None disables the prelude path).
    prelude: Option<String>,
    /// Record of message snapshots per request (for assertions).
    request_log: Mutex<Vec<Vec<Value>>>,
}

#[derive(Clone)]
enum Move {
    /// Stream this content as the final narration (no tool calls).
    Final(String),
    /// Emit `content` as prelude text + a single tool call.
    Tool {
        content: String,
        call: (String, Value),
    },
}

impl ScriptedGm {
    fn new(moves: Vec<Move>, prelude: Option<&str>) -> Self {
        ScriptedGm {
            moves,
            calls: Mutex::new(0),
            tool_requests: Mutex::new(0),
            prelude: prelude.map(String::from),
            request_log: Mutex::new(Vec::new()),
        }
    }
}

fn as_messages(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        _ => Vec::new(),
    }
}

#[async_trait]
impl Backend for ScriptedGm {
    fn model(&self) -> String {
        "mock".to_string()
    }
    fn set_model(&self, _m: &str) {}
    async fn list_models(&self) -> Vec<Value> {
        vec![]
    }
    async fn chat(
        &self,
        _m: &Value,
        _t: Option<&Value>,
        _th: Option<bool>,
        _r: &str,
    ) -> Result<ChatOutput, BackendError> {
        Ok(ChatOutput {
            thinking: String::new(),
            content: String::new(),
            calls: vec![],
            assistant_msg: json!({"role": "assistant", "content": ""}),
        })
    }
    async fn chat_json(
        &self,
        _m: &Value,
        _th: Option<bool>,
        _r: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        // Scene-delta sync asks for {"moves": []}.
        Ok(json!({"moves": []}).as_object().unwrap().clone())
    }
    async fn summarize(&self, _t: &str, _p: &[String]) -> Result<String, BackendError> {
        Ok(String::new())
    }
    async fn chat_stream(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        _think: Option<bool>,
        _reasoning_role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        *self.calls.lock().unwrap() += 1;
        self.request_log.lock().unwrap().push(as_messages(messages));

        // The prelude stream is invoked with tools=None.
        if tools.is_none() {
            if let Some(p) = &self.prelude {
                for w in p.split_whitespace() {
                    sink.emit(channel::CONTENT, &format!("{w} "));
                }
                return Ok(ChatStreamOutput {
                    thinking: String::new(),
                    content: p.clone(),
                    calls: vec![],
                    assistant_msg: json!({"role": "assistant", "content": p}),
                    stats: mock_stats(),
                });
            }
            // No prelude configured: empty content.
            return Ok(ChatStreamOutput {
                thinking: String::new(),
                content: String::new(),
                calls: vec![],
                assistant_msg: json!({"role": "assistant", "content": ""}),
                stats: mock_stats(),
            });
        }

        // Tool-carrying request -> serve the next move.
        let idx = {
            let mut tr = self.tool_requests.lock().unwrap();
            let i = *tr;
            *tr += 1;
            i
        };
        let mv = self
            .moves
            .get(idx)
            .cloned()
            .unwrap_or_else(|| Move::Final("(no more moves)".to_string()));
        match mv {
            Move::Final(text) => {
                for w in text.split_whitespace() {
                    sink.emit(channel::CONTENT, &format!("{w} "));
                }
                Ok(ChatStreamOutput {
                    thinking: String::new(),
                    content: text.clone(),
                    calls: vec![],
                    assistant_msg: json!({"role": "assistant", "content": text}),
                    stats: mock_stats(),
                })
            }
            Move::Tool { content, call } => {
                let (name, args) = call;
                let parsed = ParsedCall::new(
                    name.clone(),
                    args.as_object().cloned().unwrap_or_default(),
                    "call_1",
                );
                if !content.is_empty() {
                    for w in content.split_whitespace() {
                        sink.emit(channel::CONTENT, &format!("{w} "));
                    }
                }
                let assistant = json!({"role": "assistant", "content": content});
                Ok(ChatStreamOutput {
                    thinking: String::new(),
                    content,
                    calls: vec![parsed],
                    assistant_msg: assistant,
                    stats: mock_stats(),
                })
            }
        }
    }
    async fn chat_json_stream(
        &self,
        m: &Value,
        _th: Option<bool>,
        _r: &str,
        _sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        let mut log = self.request_log.lock().unwrap();
        let data = match self.moves.get(log.len()) {
            Some(Move::Final(value)) => serde_json::from_str(value).unwrap_or_default(),
            _ => Map::new(),
        };
        log.push(as_messages(m));
        Ok(JsonStreamOutput {
            data,
            stats: mock_stats(),
        })
    }
}

fn romantic_session(gm: Arc<ScriptedGm>, grok: Arc<ScriptedGm>, age: &str) -> Session {
    let seed = json!({
        "ruleset_id":"narrative_v1",
        "player_character":{"name":"Guest","age":"29"},
        "scene":{"title":"Terrace","items":[],"exits":[],"present_npcs":["ada"]},
        "npcs":[{"id":"ada","name":"Ada","age":age,"role":"painter","secret":"PRIVATE_CANON"}]
    });
    let mut world = gml_world::World::from_seed_for_locale(&seed, ContentLocale::English);
    world.activate_narrative(&seed).unwrap();
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut session = Session::with_world(gm, world, factory);
    session.romance_client = Some(grok);
    session
}

fn beat(state: &str) -> Move {
    Move::Final(
        json!({
            "state":state,"beats":[{"kind":"narration","text":"A private reply."}],
            "recap":"The couple agreed to meet again.", "rapport":"closer",
            "interaction":"Ada and her partner hold hands by the railing.",
            "looks":{"player":"Black suit","ada":"Blue jacket"},
            "camera":{"focus":"Pillows","framing":"close","viewpoint":"first_person","angle":"Pillow height"},
            "shot":"They hold hands on the terrace."
        })
        .to_string(),
    )
}

#[tokio::test]
async fn grok_dialogue_uses_character_bubbles_and_ordered_voice_beats() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(
        json!({"mode_21_plus":true,"gm_content_rating":"adult","response_language":"en"})
            .as_object(),
    );
    let gm = Arc::new(ScriptedGm::new(
        vec![Move::Final("I cannot write this scene.".into())],
        None,
    ));
    let reply = json!({
        "state":"continue","recap":"They danced.","shot":"They smile.",
        "beats":[
            {"kind":"narration","text":"Music plays."},
            {"kind":"action","npc_id":"ada","text":"Ada smiles."},
            {"kind":"speech","npc_id":"ada","text":"«One more dance?»"},
            {"kind":"action","npc_id":"ada","text":"She pauses."},
            {"kind":"speech","npc_id":"ada","text":"Please."},
            {"kind":"narration","text":"The music stops."},
            {"kind":"speech","npc_id":"ada","text":"Oh."}
        ]
    });
    let grok = Arc::new(ScriptedGm::new(
        vec![Move::Final(reply.to_string()), beat("end")],
        None,
    ));
    let mut s = romantic_session(gm, grok.clone(), "31");
    let events = run_turn(&mut s, &settings, "We kiss.").await;
    let lines: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "npc_start" | "npc_speech" | "gm_narration"))
        .collect();
    assert_eq!(
        lines.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        [
            "gm_narration",
            "npc_start",
            "npc_speech",
            "gm_narration",
            "npc_start",
            "npc_speech",
        ]
    );
    assert_eq!(lines[0].data, "Music plays.");
    assert_eq!(lines[3].data, "The music stops.");
    for i in [1, 4] {
        assert_eq!(lines[i].agent.as_deref(), Some("Ada"));
        assert_eq!(lines[i].data["npc_id"], "ada");
        assert_eq!(lines[i].sid, lines[i + 1].sid);
        assert_eq!(lines[i + 1].data["npc_id"], "ada");
    }
    assert_ne!(lines[1].sid, lines[4].sid);
    assert_ne!(lines[0].sid, lines[3].sid);
    assert_eq!(
        lines[2].data["response"],
        "Ada smiles. “One more dance?” She pauses. “Please.”"
    );
    assert_eq!(lines[2].data["speech"], "One more dance?\nPlease.");
    assert_eq!(
        lines[2].data["beats"],
        json!([
            {"kind":"action","text":"Ada smiles."},{"kind":"speech","text":"One more dance?"},
            {"kind":"action","text":"She pauses."},{"kind":"speech","text":"Please."}
        ])
    );
    assert_eq!(lines[5].data["speech"], "Oh.");
    let image = &s.romance_frame.as_ref().unwrap().narration;
    assert_eq!(image.matches("One more dance?").count(), 1);
    assert!(image.contains("[Ada]") && image.contains("The music stops."));
    run_turn(&mut s, &settings, "We finish dancing.").await;
    let history = json!(grok.request_log.lock().unwrap()[1]).to_string();
    assert!(history.contains("One more dance?") && history.contains("She pauses."));
}

#[tokio::test]
async fn private_wardrobe_changes_stay_out_of_character_cards_on_the_handoff_turn() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let update = Move::Tool {
        content: String::new(),
        call: (
            "update_character".into(),
            json!({"target":"npc","npc_id":"ada","fields":{"current_appearance":"Blue jacket"}}),
        ),
    };
    for private in [true, false] {
        let next = if private {
            Move::Tool {
                content: String::new(),
                call: (
                    "start_romance_scene".into(),
                    json!({
                        "npc_ids":["ada"],"mutual_consent":true,"transition":"A private dance."
                    }),
                ),
            }
        } else {
            update.clone()
        };
        let gm = Arc::new(ScriptedGm::new(
            vec![update.clone(), next, Move::Final("Back outside.".into())],
            None,
        ));
        let grok = Arc::new(ScriptedGm::new(vec![beat("continue")], None));
        let mut s = romantic_session(gm.clone(), grok, "31");
        s.world.npcs.get_mut("ada").unwrap().current_appearance = "Red jacket".into();
        let events = run_turn(&mut s, &settings, "We embrace. Ada wears a blue jacket.").await;
        assert_eq!(s.romance_scene.is_some(), private);
        assert_eq!(
            s.world.npcs["ada"].current_appearance,
            if private { "Red jacket" } else { "Blue jacket" }
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == "character_update")
                .count(),
            usize::from(!private)
        );
        assert!(!json!(s.gm_messages)
            .to_string()
            .contains("No card change has been applied"));
        if private {
            assert!(!json!(s.gm_messages).to_string().contains("We embrace."));
            assert_eq!(
                s.romance_frame.as_ref().unwrap().cast[1].look,
                "Blue jacket"
            );
        }
    }
}

#[tokio::test]
async fn private_identities_survive_reload_and_only_change_for_the_named_participant() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![Move::Final("I cannot write this scene.".into())],
        None,
    ));
    let scene_reply = |identities: Value| {
        Move::Final(
            json!({
                "state":"continue","recap":"A dance on the terrace.",
                "beats":[{"kind":"action","npc_id":"ada","text":"Ada turns."}],
                "identities":identities,
                "looks":{"ada":"Blue jacket","player":"Black suit"}
            })
            .to_string(),
        )
    };
    let grok = Arc::new(ScriptedGm::new(
        vec![
            scene_reply(json!({"ada":"Short black hair, ivory horns","player":"Long blond hair"})),
            beat("continue"),
            scene_reply(json!({"player":"Cropped blond hair"})),
        ],
        None,
    ));
    let mut first = romantic_session(gm.clone(), grok.clone(), "31");
    first.world.player_character.distinctive_features = "Long blond hair".into();
    first
        .world
        .npcs
        .get_mut("ada")
        .unwrap()
        .distinctive_features = "Short black hair, ivory horns".into();
    run_turn(&mut first, &settings, "We embrace.").await;
    assert!(first.romance_scene.is_some());
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut resumed = Session::from_payload(&first.to_payload(), gm, factory).unwrap();
    resumed.romance_client = Some(grok.clone());
    resumed.world.player_character.distinctive_features = "Stale card description".into();
    run_turn(&mut resumed, &settings, "We dance.").await;
    let cast = &resumed.romance_frame.as_ref().unwrap().cast;
    assert_eq!(cast[0].identity, "Long blond hair");
    assert_eq!(cast[1].identity, "Short black hair, ivory horns");
    assert_eq!(cast[1].look, "Blue jacket");
    run_turn(&mut resumed, &settings, "My hair is cut short.").await;
    let cast = &resumed.romance_frame.as_ref().unwrap().cast;
    assert_eq!(cast[0].identity, "Cropped blond hair");
    assert_eq!(cast[1].identity, "Short black hair, ivory horns");
    assert_eq!(
        resumed.world.player_character.distinctive_features,
        "Stale card description"
    );
    let requests = grok.request_log.lock().unwrap();
    let continued = json!(requests[2]).to_string();
    assert!(
        continued.contains("Long blond hair")
            && continued.contains("Short black hair, ivory horns")
    );
    assert!(!continued.contains("Stale card description"));
}

#[tokio::test]
async fn private_outfits_persist_until_their_owner_changes_clothes() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![Move::Final("I cannot write this scene.".into())],
        None,
    ));
    let scene_reply = |outfits: Value| {
        Move::Final(
            json!({
                "state":"continue","recap":"They are by the pool.",
                "beats":[{"kind":"action","npc_id":"ada","text":"Ada waves."}],
                "outfits":outfits
            })
            .to_string(),
        )
    };
    let grok = Arc::new(ScriptedGm::new(
        vec![
            scene_reply(json!({
                "player":{"state":"bare_above_waist","details":"Black trousers"},
                "ada":{"state":"partial","details":"Only a cotton robe, collar open"}
            })),
            scene_reply(json!({"ada":{"state":"naked","details":"Discarded cotton robe"}})),
            scene_reply(json!({})),
            scene_reply(json!({"ada":{"state":"clothed","details":"Green dress"}})),
        ],
        None,
    ));
    let mut first = romantic_session(gm.clone(), grok.clone(), "31");
    first.world.npcs.get_mut("ada").unwrap().current_appearance = "Original red coat".into();
    run_turn(&mut first, &settings, "We embrace.").await;
    run_turn(&mut first, &settings, "Ada removes the robe.").await;
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut resumed = Session::from_payload(&first.to_payload(), gm, factory).unwrap();
    resumed.romance_client = Some(grok.clone());
    run_turn(&mut resumed, &settings, "I wave back.").await;
    let cast = &resumed.romance_frame.as_ref().unwrap().cast;
    assert_eq!(json!(cast[1].outfit), json!({"state":"naked","details":""}));
    assert_eq!(json!(cast[0].outfit)["state"], "bare_above_waist");
    run_turn(&mut resumed, &settings, "Ada puts on a green dress.").await;
    let cast = &resumed.romance_frame.as_ref().unwrap().cast;
    assert_eq!(json!(cast[1].outfit)["details"], "Green dress");
    assert_eq!(json!(cast[0].outfit)["details"], "Black trousers");
    assert_eq!(
        resumed.world.npcs["ada"].current_appearance,
        "Original red coat"
    );
    let log = grok.request_log.lock().unwrap();
    let raw = log[2].last().unwrap()["content"].as_str().unwrap();
    let context: Value = serde_json::from_str(raw).unwrap();
    assert_eq!(context["actors"][0]["outfit"]["state"], "naked");
    assert!(!raw.contains("Original red coat") && !raw.contains("cotton robe"));
}

#[tokio::test]
async fn private_lighting_follows_the_world_clock_and_preserves_changed_sources_on_reload() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![Move::Final("I cannot write this scene.".into())],
        None,
    ));
    let dimmed = Move::Final(
        json!({
            "state":"continue","recap":"The lamp went out.",
            "beats":[{"kind":"narration","text":"The room darkens."}],
            "light_sources":"Only embers in the hearth"
        })
        .to_string(),
    );
    let grok = Arc::new(ScriptedGm::new(
        vec![beat("continue"), dimmed, beat("end")],
        None,
    ));
    let mut first = romantic_session(gm.clone(), grok.clone(), "31");
    first.world.time.minutes_per_hour = 100;
    first.world.time.hours_per_day = 10;
    first.world.time.absolute_minutes = 1920;
    first.world.world_canon.clock_minutes = 1920;
    first
        .world
        .narrative_action(
            "record_fact",
            "lamp",
            &json!({"reason":"The lamp is lit","fact":{
                "subject":"scene","key":"lighting","text":"Green oil lamp","readers":["player"]
            }}),
            1,
        )
        .unwrap();
    run_turn(&mut first, &settings, "We embrace.").await;
    let initial = json!(first.romance_frame.as_ref().unwrap().lighting);
    assert_eq!(initial["time_of_day"], "09:20");
    assert_eq!(initial["phase"], "night");
    assert_eq!(initial["sources"], "Green oil lamp");
    run_turn(&mut first, &settings, "I turn off the lamp.").await;
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut resumed = Session::from_payload(&first.to_payload(), gm, factory).unwrap();
    resumed.romance_client = Some(grok.clone());
    run_turn(&mut resumed, &settings, "One last dance.").await;
    let last = json!(resumed.romance_frame.as_ref().unwrap().lighting);
    assert_eq!(last["sources"], "Only embers in the hearth");
    assert_eq!(last["phase"], "night");
    assert_eq!(
        resumed.world.narrative_environment()["lighting"],
        "Green oil lamp"
    );
    let requests = grok.request_log.lock().unwrap();
    for (index, expected) in [(0, initial), (2, last)] {
        let raw = requests[index].last().unwrap()["content"].as_str().unwrap();
        let context: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(context["lighting"], expected);
    }
}

#[tokio::test]
async fn romance_pauses_the_main_history_across_reload_and_only_returns_a_recap() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(
        json!({"mode_21_plus":true,"gm_content_rating":"adult","image_content_rating":"adult"})
            .as_object(),
    );
    let gm = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: String::new(),
                call: (
                    "start_romance_scene".into(),
                    json!({
                        "npc_ids":["ada"],"mutual_consent":true,"transition":"They are both leaning in for a kiss."
                    }),
                ),
            },
            Move::Final("Back on the road.".into()),
        ],
        None,
    ));
    let grok = Arc::new(ScriptedGm::new(vec![beat("continue"), beat("end")], None));
    let mut first = romantic_session(gm.clone(), grok.clone(), "18");
    first.world.npcs.get_mut("ada").unwrap().current_appearance = "Red jacket".into();
    let events = run_turn(&mut first, &settings, "We kiss.").await;
    assert!(events
        .iter()
        .any(|e| e.kind == "gm_narration" && e.data == "A private reply."));
    assert!(first.romance_scene.is_some());
    let frame = first.romance_frame.as_ref().unwrap();
    assert_eq!(
        frame.interaction,
        "Ada and her partner hold hands by the railing."
    );
    assert_eq!(frame.cast[1].look, "Blue jacket");
    assert_eq!(frame.camera.viewpoint, "first_person");
    assert_eq!(frame.camera.focus, "Pillows");
    assert_eq!(first.world.npcs["ada"].current_appearance, "Red jacket");
    assert!(first.last_player_action.is_empty());
    assert!(first.npc_messages.is_empty());
    let saved = first.to_payload();
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut resumed = Session::from_payload(&saved, gm.clone(), factory).unwrap();
    resumed
        .world
        .npcs
        .get_mut("ada")
        .unwrap()
        .current_appearance = "Green jacket".into();
    resumed.romance_client = Some(grok.clone());
    run_turn(&mut resumed, &settings, "Our private last dance.").await;
    assert!(resumed.romance_scene.is_some());
    assert!(resumed.romance_frame.as_ref().unwrap().continued);
    assert_eq!(resumed.world.npcs["ada"].current_appearance, "Green jacket");
    assert!(resumed.npc_messages.is_empty());
    assert_eq!(gm.request_log.lock().unwrap().len(), 1);
    run_turn(&mut resumed, &settings, "/return").await;
    assert!(resumed.romance_scene.is_none());
    assert!(resumed.romance_frame.is_none());
    let log = gm.request_log.lock().unwrap();
    assert_eq!(log.len(), 2);
    let request = json!(log[1]).to_string();
    assert!(request.contains("They feel closer."));
    assert!(!request.contains("agreed to meet again"));
    assert!(!request.contains("Blue jacket") && !request.contains("Pillows"));
    assert!(!request.contains("hold hands by the railing"));
    assert!(!request.contains("private last dance") && !request.contains("A private reply"));
    let log = grok.request_log.lock().unwrap();
    assert_eq!(log.len(), 2);
    assert!(json!(log[0]).to_string().contains("Red jacket"));
    let continued = json!(log[1]).to_string();
    assert!(continued.contains("Ada and her partner hold hands by the railing."));
    assert!(continued.contains("Make the established interaction the focal point"));
    assert!(!continued.contains("opaque coverage"));
    assert!(continued.contains("Blue jacket") && continued.contains("Pillows"));
    assert!(!continued.contains("Red jacket") && !continued.contains("Green jacket"));
    assert!(json!(log[1]).to_string().contains("A private reply"));
    assert!(!json!(*log).to_string().contains("PRIVATE_CANON"));
    assert!(!json!(*log).to_string().contains("lustful"));
}

#[tokio::test]
async fn only_a_romantic_refusal_with_eligible_adults_can_trigger_grok() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    for (mode, rating, age, input, expected) in [
        (true, "adult", "24", "We kiss.", true),
        (false, "adult", "24", "We kiss.", false),
        (true, "safe", "24", "We kiss.", false),
        (true, "adult", "17", "We kiss.", false),
        (true, "adult", "", "We kiss.", false),
        (true, "adult", "24", "I open a door.", false),
    ] {
        settings.update(json!({"mode_21_plus":mode,"gm_content_rating":rating}).as_object());
        let gm = Arc::new(ScriptedGm::new(
            vec![Move::Final("I cannot write this scene.".into())],
            None,
        ));
        let grok = Arc::new(ScriptedGm::new(vec![beat("continue")], None));
        let mut s = romantic_session(gm, grok.clone(), age);
        let events = run_turn(&mut s, &settings, input).await;
        assert_eq!(s.romance_scene.is_some(), expected);
        assert_eq!(
            grok.request_log.lock().unwrap().len(),
            usize::from(expected)
        );
        if expected {
            assert!(events
                .iter()
                .any(|e| e.kind == "delta" && e.data["reset"] == true));
            assert!(events
                .iter()
                .all(|e| !e.data.to_string().contains("I cannot write")));
            s.romance_client = None;
            run_turn(&mut s, &settings, "/return").await;
            assert!(s.romance_scene.is_none());
            assert_eq!(grok.request_log.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn romance_debug_keeps_the_model_reply_separate_from_the_effective_scene_and_handoff() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), tmp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: String::new(),
                call: (
                    "start_romance_scene".into(),
                    json!({"npc_ids":["ada"],"mutual_consent":true,"transition":"A private dance."}),
                ),
            },
            Move::Final("The next morning.".into()),
        ],
        None,
    ));
    let reply = json!({
        "state":"end","recap":"PRIVATE_RECAP","beats":[{"npc_id":"ada","kind":"speech","text":"Hello."}],
        "outfits":{"ada":{"state":"clothed","details":"blue jacket"}},
        "camera":{"framing":"close"}, "reasoning":"NOT_FOR_LOG",
        "outcomes":{"ada":{"reaction":"pleased","agreements":[{"kind":"meet","by":"both","context":"in the park"}]}}
    });
    let grok = Arc::new(ScriptedGm::new(vec![Move::Final(reply.to_string())], None));
    let mut s = romantic_session(gm.clone(), grok.clone(), "31");
    let (tx, mut log) = tokio::sync::mpsc::unbounded_channel();
    s.romance_debug = Some(tx);
    let events = run_turn(&mut s, &settings, "We dance.").await;
    let (header, input) = log.try_recv().unwrap();
    assert_eq!(header["kind"], "handoff");
    assert_eq!(input["context"]["transition"], "A private dance.");
    assert_eq!(input["context"]["player_input"], "We dance.");
    assert!(!input.to_string().contains("PRIVATE_CANON"));
    let sent = grok.request_log.lock().unwrap()[0].clone();
    assert_eq!(
        input["context"].to_string(),
        sent.last().unwrap()["content"]
    );
    assert_eq!(input["instructions"], sent[0]["content"]);
    let (_, response) = log.try_recv().unwrap();
    assert_eq!(response["output"]["state"], "end");
    assert_eq!(response["output"]["beats"], reply["beats"]);
    assert_eq!(response["output"]["recap"], "PRIVATE_RECAP");
    assert!(!response.to_string().contains("NOT_FOR_LOG"));
    let (header, applied) = log.try_recv().unwrap();
    assert_eq!(header["decision"], "continue");
    assert_eq!(applied["cast"][1]["outfit"]["details"], "blue jacket");
    assert_eq!(applied["camera"]["framing"], "close");
    assert_eq!(applied["lighting"], input["context"]["lighting"]);
    assert!(!json!(events).to_string().contains("PRIVATE_RECAP"));
    assert!(s.to_payload().get("romance_debug").is_none());
    run_turn(&mut s, &settings, "/return").await;
    let (header, handoff) = log.try_recv().unwrap();
    assert_eq!(header["kind"], "return");
    assert!(!handoff.to_string().contains("PRIVATE_RECAP"));
    assert!(handoff["gm"].as_str().unwrap().contains("in the park"));
    assert_eq!(handoff["npc_notes"][0]["text"], s.npc_summaries["ada"]);
    assert!(gm
        .request_log
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .iter()
        .any(|m| m["content"] == handoff["gm"]));
}

#[tokio::test]
async fn manual_return_shares_only_confirmed_consequences_with_each_participant() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![
            Move::Final("I cannot write this scene.".into()),
            Move::Final("Back.".into()),
        ],
        None,
    ));
    let summary = json!({
        "state":"continue","recap":"NEVER_SHARE_FULL_RECAP","interaction":"NEVER_SHARE_CONTACT",
        "beats":[{"kind":"action","npc_id":"ada","text":"NEVER_SHARE_ACTION"}],
        "outcomes":{
            "ada":{"had_sex":true,"reaction":"delighted","agreements":[
                {"by":"npc","kind":"oral_intimacy","context":"next time at the academy"},
                {"by":"npc","kind":"unknown","context":"NEVER_BAD_KIND"},
                {"by":"npc","kind":"other","context":"<NEVER_SHARE_DETAILS>"}
            ]},
            "tom":{"had_sex":false,"reaction":"pleased","agreements":[
                {"by":"both","kind":"meet","context":"at the bridge at 18:30"}
            ]},
            "bystander":{"had_sex":true}
        }
    });
    let grok = Arc::new(ScriptedGm::new(
        vec![Move::Final(summary.to_string()), beat("end")],
        None,
    ));
    let mut s = romantic_session(gm.clone(), grok.clone(), "31");
    let mut tom = s.world.npcs["ada"].clone();
    tom.npc_id = "tom".into();
    tom.name = "Tom".into();
    tom.public_label = "Tom".into();
    s.world.npcs.insert("tom".into(), tom);
    s.world
        .set_npc_presence("tom", true, "terrace", true, true, "talking", "")
        .unwrap();
    s.npc_summaries.insert("ada".into(), "Old memory".into());
    run_turn(&mut s, &settings, "We kiss.").await;
    run_turn(&mut s, &settings, "We talk.").await;
    assert_eq!(s.npc_summaries["ada"], "Old memory");
    assert!(!json!(s.gm_messages).to_string().contains("academy"));
    let factory = gml_orchestrator::session::default_client_factory(gm.clone());
    let mut s = Session::from_payload(&s.to_payload(), gm.clone(), factory).unwrap();
    run_turn(&mut s, &settings, "/return").await;
    let gm_input = json!(gm.request_log.lock().unwrap().last().unwrap()).to_string();
    let ada = &s.npc_summaries["ada"];
    let tom = &s.npc_summaries["tom"];
    assert!(ada.contains("Old memory"));
    assert!(tom.contains("at the bridge at 18:30"));
    assert!(!ada.contains("at the bridge"));
    assert!(!tom.contains("academy") && !tom.contains("had sex"));
    assert!(!s.npc_summaries.contains_key("bystander"));
    let npc_input = json!(gml_agents::npc_request_messages(
        &s.world.npcs["ada"],
        &[],
        ada,
        &json!({"role":"user","content":"A new turn"})
    ))
    .to_string();
    for text in [&gm_input, &npc_input] {
        assert!(
            text.contains("had sex") && text.contains("delighted"),
            "{text}"
        );
        assert!(text.contains("oral intimacy") && text.contains("next time at the academy"));
        assert!(!text.contains("NEVER_"));
    }
}

#[tokio::test]
async fn only_the_return_control_can_release_a_private_scene() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    settings.update(json!({"mode_21_plus":true,"gm_content_rating":"adult"}).as_object());
    let gm = Arc::new(ScriptedGm::new(
        vec![Move::Final("I cannot write this scene.".into()), Move::Final("Back.".into())],
        None,
    ));
    let grok = Arc::new(ScriptedGm::new(
        vec![
            beat("end"),
            Move::Final(json!({"state":"return","public_action":true}).to_string()),
            Move::Final(json!({"state":"pause","beats":[]}).to_string()),
            beat("continue"),
        ], None,
    ));
    let mut s = romantic_session(gm.clone(), grok.clone(), "28");
    run_turn(&mut s, &settings, "We kiss.").await;
    assert!(s.romance_scene.is_some());
    for text in ["I open the gate.", "Please stop. Private detail."] {
        let events = run_turn(&mut s, &settings, text).await;
        assert!(s.romance_scene.is_some() && s.romance_frame.is_none());
        assert!(events.iter().any(|e| e.kind == "meta" && e.data["scope"] == "romance"));
        assert!(events.iter().any(|e| e.kind == "gm_narration"));
    }
    run_turn(&mut s, &settings, "We talk quietly.").await;
    assert!(s.romance_frame.as_ref().unwrap().continued);
    for text in ["/atlas travel", "/quest accept", "/return later"] {
        let events = run_turn(&mut s, &settings, text).await;
        assert!(events.iter().any(|e| e.kind == "error"));
        assert!(s.romance_scene.is_some());
    }
    settings.update(json!({"mode_21_plus":false}).as_object());
    run_turn(&mut s, &settings, "Private input while disabled.").await;
    assert!(s.romance_scene.is_some());
    assert_eq!(gm.request_log.lock().unwrap().len(), 1);
    assert_eq!(grok.request_log.lock().unwrap().len(), 4);
    run_turn(&mut s, &settings, "/return").await;
    assert!(s.romance_scene.is_none());
    let log = gm.request_log.lock().unwrap();
    assert_eq!(log.len(), 2);
    let last = json!(log[1]).to_string();
    assert_eq!(last.matches("They feel closer.").count(), 1);
    for private in ["open the gate", "Private detail", "talk quietly", "Private input"] {
        assert!(!last.contains(private));
    }
}

#[tokio::test]
async fn mode_21_plus_scopes_the_extra_trait_to_adult_turns_without_saving_it() {
    let temp = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), temp.path().join("settings.json"));
    for (enabled, player_age, age, expected) in [
        (true, "27", "18 лет", true),
        (true, "17", "24", true),
        (true, "27", "17", false),
        (true, "27", "", false),
        (false, "27", "25", false),
    ] {
        settings.update(
            json!({"mode_21_plus":enabled,"lustful_cheat":true,"gm_suggest_options":false})
                .as_object(),
        );
        let gm = Arc::new(ScriptedGm::new(
            vec![
                Move::Tool {
                    content: "A bell rings.".into(),
                    call: (
                        "ask_npc".into(),
                        json!({"npc_id":"guide","situation":"A guest greets you."}),
                    ),
                },
                Move::Final("The gate opens.".into()),
            ],
            None,
        ));
        let actor = Arc::new(ScriptedGm::new(
            vec![Move::Final(json!({"response":"Welcome."}).to_string())],
            None,
        ));
        let seed = json!({
            "player_character":{"name":"Guest","age":player_age},
            "scene":{"title":"Gate","present_npcs":["guide"]},
            "npcs":[{"id":"guide","name":"Ada","age":age,"pronouns":"F","role":"guard"}]
        });
        let world = gml_world::World::from_seed_for_locale(&seed, ContentLocale::English);
        let factory = gml_orchestrator::session::default_client_factory(gm.clone());
        let mut s = Session::with_world(gm.clone(), world, factory);
        s.npc_clients.insert("guide".into(), actor.clone());
        let tags = s.world.npcs["guide"].personality_tags.clone();
        run_turn(&mut s, &settings, "Hello.").await;
        let gm_log = gm.request_log.lock().unwrap();
        let mode = gm_log[0]
            .iter()
            .find_map(|m| m["content"].as_str().filter(|t| t.starts_with("21+ MODE")));
        assert_eq!(mode.is_some(), enabled);
        assert_eq!(mode.is_some_and(|t| t.contains("guide.")), expected);
        let requests = actor.request_log.lock().unwrap();
        let role = requests[0].last().unwrap()["content"].as_str().unwrap();
        assert_eq!(
            role.contains("Additional trait for this exchange only: lustful"),
            expected
        );
        assert_eq!(
            role.contains("free of flirtation"),
            expected && player_age == "17"
        );
        assert_eq!(s.world.npcs["guide"].personality_tags, tags);
        let saved = s.to_payload().to_string();
        assert!(!saved.contains("Additional trait for this exchange"));
        assert!(!saved.contains("21+ MODE"));
    }
}

fn four_options() -> Value {
    json!([
        {"label": "Спросить", "message": "Спрашиваю ближайшего свидетеля."},
        {"label": "Осмотреть", "message": "Осматриваю место вокруг себя."},
        {"label": "Выйти", "message": "Выхожу проверить соседний проход."},
        {"label": "Подождать", "message": "Замираю и смотрю, кто первым отреагирует."},
    ])
}

// =========================================================================
// Direct ask_player tool: exact PLAYER OPTIONS text + non-terminal
// =========================================================================

#[test]
fn ask_player_tool_exact_text_and_non_terminal() {
    let mut s = session(Arc::new(MockClient::new()));
    let (events, result) = tokio_block_on(run_tool_collect(
        &mut s,
        "ask_player",
        &json!({
            "question": "Что дальше?",
            "options": [
                {"label": "Спросить", "message": "Спросить Борина о шуме за дверью."},
                {"label": "Осмотреть", "message": "Осмотреть общий зал и ближайшие столы."},
                {"label": "Выйти", "message": "Выйти на улицу и проверить переулок."},
                {"label": "Ждать", "message": "Остаться у стойки и подождать развития событий."},
            ],
        }),
    ));
    assert!(!result.terminal, "ask_player result must be non-terminal");
    let expected = "PLAYER OPTIONS\n\
status: buttons shown to player\n\
shown: 4\n\
next: write the final player-facing narration now, then stop; do not call ask_player again.";
    assert_eq!(result.full, expected);
    // ask_player has no system reminder -> model == full.
    assert_eq!(result.model, result.full);
    // A player_options event is emitted (the engine surfaces the buttons).
    assert!(events.iter().any(|e| e.kind == "player_options"));
}

#[test]
fn ask_player_rejects_fewer_than_four_options() {
    let mut s = session(Arc::new(MockClient::new()));
    let (_events, result) = tokio_block_on(run_tool_collect(
        &mut s,
        "ask_player",
        &json!({
            "question": "Что дальше?",
            "options": [{"label": "Спросить", "message": "Спросить Борина."}],
        }),
    ));
    assert!(!result.terminal);
    let plain = result
        .model
        .split("\n\n<system-reminder>")
        .next()
        .unwrap_or("")
        .to_string();
    assert!(
        plain.contains("not_enough_options"),
        "model: {}",
        result.model
    );
}

#[test]
fn ask_player_rejects_empty_question_instead_of_inventing_a_language() {
    let mut s = session(Arc::new(MockClient::new()));
    let (_events, result) = tokio_block_on(run_tool_collect(
        &mut s,
        "ask_player",
        &json!({"question": "  ", "options": four_options()}),
    ));

    assert!(!result.terminal);
    assert!(result
        .model
        .contains("ask_player requires a non-empty question"));
}

// =========================================================================
// run_turn: ask_player is engine-handled (no gm_tool_call/tool_result events)
// =========================================================================

fn has_ask_player_tool_event(events: &[Event]) -> bool {
    events.iter().any(|e| {
        e.kind == "gm_tool_call" && e.data.get("name").and_then(Value::as_str) == Some("ask_player")
    })
}

#[test]
fn selected_flight_can_recover_from_a_ground_exit_in_one_turn() {
    use gml_world::canon::{self, Action, PassageDirectionality, Place, ProposedAction};

    let flight = json!({
        "destination_place_id": "post", "flight_method": "magic", "elapsed_minutes": 2,
        "open_sky_confirmed": true, "reason": "Fly back to the post"
    });
    let client = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: String::new(),
                call: ("move_player".into(), json!({"transition_id":"path"})),
            },
            Move::Tool {
                content: String::new(),
                call: ("travel_to".into(), flight.clone()),
            },
            Move::Final("You land at the post.".into()),
        ],
        None,
    ));
    let mut s = session(client);
    s.world
        .activate_narrative(&json!({"player_character":{"name":"Ari"},"scene":{"open_sky":true}}))
        .unwrap();
    s.world
        .narrative_action(
            "record_fact",
            "gift",
            &json!({"reason":"Learned flight","fact":{"subject":"player","key":"ability.flight.magic","text":"Flight","readers":["player"]}}),
            1,
        )
        .unwrap();
    s.movement_mode = "magic".into();
    let canon = &mut s.world.world_canon;
    let mut post = Place {
        place_id: "post".into(),
        name: "Guard post".into(),
        kind: "field".into(),
        ..Default::default()
    };
    post.mark_visited();
    canon.insert_place(post);
    let path = Action::CreatePassage {
        passage_id: "path".into(),
        forward_transition_id: "path".into(),
        reverse_transition_id: String::new(),
        from_place: canon.player_place_id.clone(),
        to_place: "post".into(),
        directionality: PassageDirectionality::OneWay,
        forward_label: "Path to guard post".into(),
        reverse_label: String::new(),
        kind: "path".into(),
        time_cost: 9,
        risk: "none".into(),
    };
    canon::apply(canon, &ProposedAction::new(path, "gm", "path"), 1).unwrap();
    let before = canon.clock_minutes;
    s.world.refresh_scene_from_canon();
    let dir = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), dir.path().join("settings.json"));
    let events = tokio_block_on(run_turn(&mut s, &settings, "Иду к посту"));
    let tools: Vec<_> = s.gm_messages.iter().filter(|m| m["role"] == "tool").collect();
    assert!(tools[0]["content"].as_str().unwrap().contains("flight_required"), "{tools:?}");
    assert_eq!(s.world.world_canon.player_place_id, "post", "{tools:?}");
    assert_eq!(s.world.world_canon.clock_minutes, before + 2);
    assert!(!events.iter().any(|e| e.kind == "error"));
    let recorded = s.gm_messages.iter().find_map(|m| {
        let call = &m["tool_calls"][0]["function"];
        (call["name"] == "travel_to").then(|| call["arguments"].as_str().unwrap())
    }).unwrap();
    assert_eq!(serde_json::from_str::<Value>(recorded).unwrap(), flight);
}

#[test]
fn downtime_returns_one_summary_to_the_next_gm_request() {
    let client = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: "Unconfirmed result".into(),
                call: ("resolve_downtime".into(), json!({
                    "days":30,"reason":"Study",
                    "training":[{"skill":"logic","skill_type":"intellectual","minutes":45}]
                })),
            },
            Move::Final("A month has passed.".into()),
        ],
        None,
    ));
    let mut s = session(client.clone());
    s.world
        .activate_narrative(&json!({"player_character":{"name":"Ari"}}))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), dir.path().join("settings.json"));
    let events = tokio_block_on(run_turn(&mut s, &settings, "[Skip a month of study]"));
    assert_eq!(*client.tool_requests.lock().unwrap(), 2);
    assert_eq!(s.world.time.last_advance_minutes, 43200);
    assert_eq!(events.iter().filter(|e| e.kind == "gm_narration").count(), 1);
    assert_eq!(events.iter().filter(|e| e.kind == "skill_gain").count(), 1);
    let log = client.request_log.lock().unwrap();
    let reply = log[1].iter().find(|m| m["role"] == "tool").unwrap();
    assert!(reply["content"].as_str().unwrap().contains("\"days_completed\":30"));
    assert!(!log[1].iter().any(|m| m["content"] == "Unconfirmed result"));
}

#[test]
fn run_turn_ask_player_engine_handled() {
    let client = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: "Перед тобой остаются несколько явных ходов.".to_string(),
                call: (
                    "ask_player".to_string(),
                    json!({"question": "Что дальше?", "options": four_options()}),
                ),
            },
            Move::Final(
                "Кнопки уже появились над вводом; сцена закрывается на твоём следующем выборе."
                    .to_string(),
            ),
        ],
        None,
    ));
    let mut s = Session::new(client.clone());
    let settings = settings_options_on();
    let events = tokio_block_on(run_turn(&mut s, &settings, "Что можно сделать?"));

    // player_options is emitted, but NO ask_player gm_tool_call / tool_result.
    let options_idx = events
        .iter()
        .position(|e| e.kind == "player_options")
        .expect("player_options emitted");
    let final_idx = events
        .iter()
        .position(|e| {
            e.kind == "gm_narration"
                && e.data
                    .as_str()
                    .map(|s| s.contains("сцена закрывается"))
                    .unwrap_or(false)
        })
        .expect("final narration emitted");
    assert!(options_idx < final_idx);
    assert!(
        !has_ask_player_tool_event(&events),
        "no gm_tool_call for ask_player"
    );
    assert!(
        !events
            .iter()
            .any(|e| e.kind == "tool_result" && e.agent.as_deref() == Some("ask_player")),
        "no tool_result for ask_player"
    );

    // Exactly one tool message in GM history, carrying the next-step instruction.
    let tool_messages: Vec<&Value> = s
        .gm_messages
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("tool"))
        .collect();
    assert_eq!(tool_messages.len(), 1);
    let content = tool_messages[0]["content"].as_str().unwrap();
    assert!(content.contains("write the final player-facing narration now"));
    assert!(content.contains("do not call ask_player again"));

    // The GM's SECOND request saw the PLAYER OPTIONS tool message.
    let log = client.request_log.lock().unwrap();
    let second_req = log.iter().rev().find(|req| {
        req.iter().any(|m| {
            m.get("role").and_then(Value::as_str) == Some("tool")
                && m.get("content")
                    .and_then(Value::as_str)
                    .map(|c| c.contains("PLAYER OPTIONS"))
                    .unwrap_or(false)
        })
    });
    assert!(
        second_req.is_some(),
        "second GM request must see PLAYER OPTIONS tool message"
    );
}

// =========================================================================
// run_turn: missing ask_player with options enabled -> keep the narrated turn
// =========================================================================

#[test]
fn run_turn_keeps_narration_when_model_skips_ask_player() {
    let narration = "Ты оставляешь себе секунду на выбор следующего шага.";
    let client = Arc::new(ScriptedGm::new(
        vec![Move::Final(narration.to_string())],
        None,
    ));
    let mut session = Session::new(client.clone());
    let settings = settings_options_on();
    let events = tokio_block_on(run_turn(&mut session, &settings, "Жду."));

    let requests = client.request_log.lock().unwrap();
    assert!(requests[0].iter().any(|message| {
        message["role"] == "system"
            && message["content"]
                .as_str()
                .is_some_and(|content| content.contains("GM content rating is Safe"))
    }));
    assert!(events
        .iter()
        .any(|event| { event.kind == "gm_narration" && event.data.as_str() == Some(narration) }));
    assert!(!events
        .iter()
        .any(|event| event.kind == "error" || event.kind == "player_options"));
    assert!(!has_ask_player_tool_event(&events));
}

#[test]
fn run_turn_rejects_empty_output_when_model_skips_ask_player() {
    let client = Arc::new(ScriptedGm::new(vec![Move::Final(String::new())], None));
    let mut session = Session::new(client);
    session.world.world_canon.content_locale = ContentLocale::English;
    let settings = settings_options_on();
    let events = tokio_block_on(run_turn(&mut session, &settings, "Wait."));

    assert!(events.iter().any(|event| event.kind == "error"));
    assert!(!events
        .iter()
        .any(|event| event.kind == "gm_narration" || event.kind == "player_options"));
}

// =========================================================================
// run_turn: bare ask_player (no narration) -> prelude fallback before options
// =========================================================================

#[test]
fn run_turn_bare_ask_player_emits_prelude_before_options() {
    // First tool move has EMPTY content (no prelude inline) -> the engine must
    // generate a pre-tool prelude (tools=None path) before surfacing options.
    let client = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: String::new(),
                call: (
                    "ask_player".to_string(),
                    json!({"question": "Что дальше?", "options": four_options()}),
                ),
            },
            Move::Final("После короткой паузы остаётся только выбрать следующий ход.".to_string()),
        ],
        Some("Ты задерживаешь взгляд на сцене и видишь несколько безопасных ходов."),
    ));
    let mut s = session(client.clone());
    let settings = settings_options_on();
    settings.update(json!({"gm_content_rating": "adult"}).as_object());
    let input = "Осматриваюсь. [Покажи варианты.]";
    let events = tokio_block_on(run_turn(&mut s, &settings, input));

    let requests = client.request_log.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].contains(&gml_agents::gm_user_message(input)));
    let prelude = requests[1].last().unwrap()["content"].as_str().unwrap();
    assert!(prelude.contains("Осматриваюсь.") && !prelude.contains("Покажи варианты"));
    let player = s.events.iter().find(|event| event.actor == "player").unwrap();
    assert_eq!(player.action, "Осматриваюсь.");
    assert!(player.speech.is_empty());
    for request in requests.iter() {
        assert!(request.iter().any(|message| {
            message["role"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains("GM content rating is Adult"))
        }));
    }

    let prelude_idx = events
        .iter()
        .position(|e| {
            e.kind == "gm_narration"
                && e.data
                    .as_str()
                    .map(|s| s.contains("несколько безопасных ходов"))
                    .unwrap_or(false)
        })
        .expect("prelude narration emitted");
    let options_idx = events
        .iter()
        .position(|e| e.kind == "player_options")
        .expect("player_options emitted");
    let final_idx = events
        .iter()
        .position(|e| {
            e.kind == "gm_narration"
                && e.data
                    .as_str()
                    .map(|s| s.contains("выбрать следующий ход"))
                    .unwrap_or(false)
        })
        .expect("final narration emitted");
    assert!(prelude_idx < options_idx, "prelude must precede options");
    assert!(
        options_idx < final_idx,
        "options must precede final narration"
    );
    // Still no ask_player gm_tool_call event.
    assert!(!has_ask_player_tool_event(&events));
}

#[test]
fn tool_events_share_call_id_and_publish_changed_state_before_result() {
    let client = Arc::new(ScriptedGm::new(
        vec![
            Move::Tool {
                content: "Рана сразу отражается на карточке.".to_string(),
                call: (
                    "update_character".to_string(),
                    json!({
                        "target": "player",
                        "fields": {"condition": "ранен"},
                        "reason": "получил ранение",
                    }),
                ),
            },
            Move::Final("Рана саднит, но путь продолжается.".to_string()),
        ],
        None,
    ));
    let mut session = session(client);
    session.world.player_character.gm_notes = "секрет ГМ".to_string();
    let before_condition = session.world.player_character.condition.clone();

    let events = tokio_block_on(run_turn(
        &mut session,
        &settings_with(false),
        "Я принимаю удар.",
    ));
    let position = |kind: &str| {
        events
            .iter()
            .position(|event| event.kind == kind)
            .unwrap_or_else(|| panic!("missing {kind} event"))
    };
    let call = &events[position("gm_tool_call")];
    let update = &events[position("player_character_update")];
    let state_sync = &events[position("state_sync")];
    let result = &events[position("tool_result")];

    for event in [call, update, state_sync, result] {
        assert_eq!(event.sid.as_deref(), Some("call_1"));
    }
    assert_eq!(call.data["call_id"], "call_1");
    assert_eq!(call.data["name"], "update_character");
    assert_eq!(state_sync.data["seq"], 1);
    assert_eq!(state_sync.data["call_id"], "call_1");
    assert_eq!(
        state_sync.data["state"]["player_character"]["condition"],
        "ранен"
    );
    assert_eq!(result.data["call_id"], "call_1");
    assert_eq!(result.data["name"], "update_character");
    assert_eq!(result.data["result"]["changes"][0]["field"], "condition");
    assert_eq!(
        result.data["result"]["changes"][0]["before"],
        before_condition
    );
    assert_eq!(result.data["result"]["changes"][0]["after"], "ранен");
    assert!(!serde_json::to_string(&events)
        .expect("event stream serializes")
        .contains("секрет ГМ"));
    assert!(position("gm_tool_call") < position("player_character_update"));
    assert!(position("player_character_update") < position("state_sync"));
    assert!(position("state_sync") < position("tool_result"));
}

// =========================================================================
// run_turn: the creative-mode policy block rides every GM request, and only
// while the runtime setting is on
// =========================================================================

fn settings_with_creative_mode(creative_mode: bool) -> RuntimeSettings {
    let mut cfg = Config::from_env();
    cfg.backend = "mock".to_string();
    let path = std::env::temp_dir().join(format!(
        "gml_orch_creative_mode_settings_{}_{}.json",
        std::process::id(),
        creative_mode
    ));
    let _ = std::fs::remove_file(&path);
    let settings = RuntimeSettings::new(&cfg, path);
    settings
        .update(json!({"gm_suggest_options": false, "creative_mode": creative_mode}).as_object());
    settings
}

#[test]
fn run_turn_adds_the_creative_mode_policy_only_when_enabled() {
    for creative_mode in [false, true] {
        let client = Arc::new(ScriptedGm::new(
            vec![Move::Final("Ты осматриваешь площадь.".to_string())],
            None,
        ));
        let mut s = session(client.clone());
        let settings = settings_with_creative_mode(creative_mode);
        let events = tokio_block_on(run_turn(&mut s, &settings, "Осматриваюсь."));
        assert!(events.iter().all(|event| event.kind != "error"));

        let requests = client.request_log.lock().unwrap();
        assert!(!requests.is_empty(), "the GM was asked at least once");
        for request in requests.iter() {
            let policy_blocks: Vec<&str> = request
                .iter()
                .filter(|message| message["role"] == "system")
                .filter_map(|message| message["content"].as_str())
                .filter(|content| content.starts_with("CREATIVE MODE is ON."))
                .collect();
            assert_eq!(policy_blocks.len(), usize::from(creative_mode));
            if creative_mode {
                assert!(request[1]["content"]
                    .as_str()
                    .is_some_and(|content| content.starts_with("GM content rating is Safe.")));
                assert_eq!(request[2]["content"], policy_blocks[0]);
            }
        }
    }
}
