use super::{english, prompt_model::PromptModel, references::reference_image};
use crate::{image_debug, AppState, ImageServiceError};
use axum::http::StatusCode;
use gml_config::{comfy::ComfyTarget, ContentRating, IMAGE_PROVIDER_LOCAL};
use gml_orchestrator::turn::romance::{visible_action, EntryArt, Frame};
use gml_persistence::{DialogRuntime, DialogVisualAsset};
use gml_prompts::{render_prompt, PromptId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod casting;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SceneImage {
    model: String,
    brief: Value,
    references: Vec<(String, String)>,
}

impl SceneImage {
    pub(super) fn include_actions(&mut self, rows: &[Value], turn: i64) {
        if !self.brief.is_object() || self.brief.get("player_action").is_some() {
            return;
        }
        let mut player = String::new();
        let mut actions = Vec::new();
        for row in rows
            .iter()
            .rev()
            .skip_while(|row| row["turn"] != turn)
            .take_while(|row| row["turn"] == turn)
        {
            let event = &row["event"];
            let data = &event["data"];
            let text = match event["kind"].as_str() {
                Some("player") => {
                    player = visible_action(data.as_str().unwrap_or_default());
                    break;
                }
                Some("gm_narration") => data.as_str(),
                Some("npc_speech") => data["action"].as_str(),
                _ => None,
            };
            if let Some(text) = text.map(visible_action).filter(|t| !t.is_empty()) {
                actions.push(json!({"actor":event["agent"], "action":text}));
            }
        }
        actions.reverse();
        self.brief["player_action"] = json!(player);
        self.brief["visible_actions"] = json!(actions);
    }

    fn directions(&self) -> Value {
        if self.brief.get("camera").is_some() {
            return self.brief.clone();
        }
        let cast: Vec<_> = self.brief["cast"].as_array().into_iter().flatten().map(|actor| {
            json!({"figure":actor["figure"],"name":actor["name"],"age":actor["appearance"]["age"],
                "pronouns":actor["appearance"]["pronouns"]})
        }).collect();
        json!({"cast":cast,"shot":self.brief["shot"],"lighting":self.brief["lighting"],"player_action":self.brief["player_action"],
            "visible_actions":self.brief["visible_actions"],"narration":self.brief["narration"]})
    }
}

fn previous_entry(rt: &DialogRuntime, frame: &Frame) -> EntryArt {
    let mut turn = rt.turn_count - 1;
    let mut first = None;
    for row in rt.transcript.iter().rev() {
        let data = &row["event"]["data"];
        if data["romance"] != true {
            continue;
        }
        if row["turn"] != turn {
            break;
        }
        first = data["prompt"].as_str();
        turn -= 1;
    }
    let Some(saved) = first.and_then(|p| serde_json::from_str::<SceneImage>(p).ok()) else {
        return EntryArt::default();
    };
    let mut art = EntryArt::default();
    for (subject, url) in saved.references {
        if subject == "location" {
            art.location = Some(url);
        } else if let Some(index) = subject
            .strip_prefix("Figure ")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
        {
            if let Some(actor) = frame.cast.get(index) {
                if saved.brief["cast"][index]["name"] == actor.name {
                    art.portraits.insert(actor.id.clone(), url);
                }
            }
        }
    }
    art
}

fn entry_art(rt: &DialogRuntime, frame: &Frame) -> EntryArt {
    if frame.continued {
        return previous_entry(rt, frame);
    }
    let world = &rt.session.world;
    let assets = &rt.visual_assets;
    let portraits = frame
        .cast
        .iter()
        .filter_map(|actor| {
            let p = assets.characters.get(&actor.id)?;
            let url = if p.url.is_empty() {
                p.identity_url()
            } else {
                &p.url
            };
            (!url.is_empty()).then(|| (actor.id.clone(), url.to_owned()))
        })
        .collect();
    EntryArt {
        portraits,
        location: crate::scene_visual_key(&world.scene)
            .and_then(|k| assets.locations.get(&k))
            .map(|p| p.url.clone()),
    }
}

pub(super) fn capture(rt: &mut DialogRuntime, mut frame: Frame) -> SceneImage {
    let art = frame
        .entry_art
        .take()
        .unwrap_or_else(|| entry_art(rt, &frame));
    if let Some(scene) = rt.session.romance_scene.as_mut() {
        scene.entry_art.get_or_insert_with(|| art.clone());
    }
    let mut references = Vec::new();
    let mut cast = Vec::new();
    for (index, actor) in frame.cast.iter().enumerate() {
        let figure = format!("Figure {}", index + 1);
        let viewer = index == 0 && frame.camera.viewpoint == "first_person";
        if !viewer {
            if let Some(url) = art.portraits.get(&actor.id) {
                references.push((figure.clone(), url.clone()));
            }
        }
        cast.push(json!({
            "figure":figure, "name":actor.name, "age":actor.age, "pronouns":actor.pronouns,
            "identity":actor.identity, "outfit":actor.outfit, "look":actor.look, "viewer":viewer
        }));
    }
    let brief = json!({
        "cast":cast, "camera":frame.camera, "lighting":frame.lighting,
        "interaction":frame.interaction,
        "shot":if frame.shot.is_empty() { &frame.narration } else { &frame.shot },
    });
    if frame.camera.framing == "wide" {
        if let Some(url) = art.location {
            references.push(("location".into(), url));
        }
    }
    references.truncate(5);
    let mut image = SceneImage {
        model: frame.model,
        brief,
        references,
    };
    image.include_actions(&rt.transcript, rt.turn_count);
    image
}

fn error(why: impl Into<String>) -> ImageServiceError {
    ImageServiceError::new(StatusCode::BAD_GATEWAY, why.into())
}

fn photographic(text: &str) -> bool {
    let text = text
        .to_lowercase()
        .replace("non-photorealistic", "")
        .replace("nonphotorealistic", "");
    [
        "photo",
        "realistic",
        "hyperreal",
        "live action",
        "live-action",
        "dslr",
        "фото",
        "реалист",
    ]
    .iter()
    .any(|word| text.contains(word))
}

async fn write_prompt(
    client: &dyn gml_llm::Backend,
    brief: &Value,
    cast: &casting::Cast,
) -> Result<String, ImageServiceError> {
    let system = render_prompt(
        PromptId::RomanceImage,
        json!({"adult_images":brief["adult_scene"]}),
    )
    .expect("embedded romantic illustration");
    let mut messages = vec![
        json!({"role":"system","content":system}),
        json!({"role":"user","content":brief.to_string()}),
    ];
    for attempt in 1..=2 {
        image_debug::step("prompt_write", Some(attempt));
        let reply = english::ask(client, &messages).await?;
        let prompt = reply
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let correction = if prompt.is_empty() {
            "Supply the complete English illustration prompt.".into()
        } else {
            match cast.resolve(prompt, reply.get("people"), brief) {
                Err(reason) => reason,
                Ok((resolved, _)) if photographic(&resolved) => {
                    "Use only hand-drawn illustration terms, omitting any photographic or realism tags.".into()
                }
                Ok((resolved, check)) => {
                    let Some(reason) =
                        english::rejection(client, &resolved, Some(&check), Some(attempt)).await?
                    else {
                        return Ok(resolved);
                    };
                    reason
                }
            }
        };
        image_debug::rejection(&correction);
        messages.push(json!({"role":"assistant","content":json!(reply).to_string()}));
        messages.push(json!({"role":"user","content":format!("Revise the complete JSON using the original scene. {correction} Use the original cast tokens throughout the prompt.")}));
    }
    Err(error(
        "Grok did not produce a matching scene illustration prompt.",
    ))
}

fn render_text(prompt: &str, cast: &casting::Cast, brief: &Value) -> String {
    let crop = match brief["camera"]["framing"].as_str().unwrap_or_default() {
        "close" => "Tight close-up. ",
        "detail" => "Extreme close-up of the focal detail. ",
        _ => "",
    };
    let time = match brief["lighting"]["phase"].as_str() {
        Some("dawn") => " at dawn",
        Some("day") => " during the day",
        Some("dusk") => " at dusk",
        Some("night") => " at night",
        _ => "",
    };
    let mut text = format!(
        "{crop}{}. Hand-drawn, stylized illustration of adults{time}.",
        prompt.trim_end_matches('.')
    );
    if cast.has_portraits() {
        text.push_str(" Use portraits for likeness only. Follow the described state of dress instead of the reference outfits.");
    }
    if let Some(slot) = cast.location {
        text.push_str(&format!(" Use <Image {slot}> for the setting only."));
    }
    text
}

pub(super) async fn draw(
    state: &AppState,
    scene: &SceneImage,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let settings = state.settings.get();
    if !crate::image_generation_enabled(state) || !state.settings.romance_enabled(Some(&settings)) {
        return Err(error("Private scene illustration is disabled"));
    }
    let binding = state
        .settings
        .romance_binding()
        .with_model(&scene.model)
        .map_err(|e| error(e.to_string()))?;
    let writer = PromptModel::fixed(state, &binding);
    image_debug::fields(|fields| {
        fields.insert("provider".into(), json!(IMAGE_PROVIDER_LOCAL));
    });
    let mut brief = scene.directions();
    let rating = state.settings.image_content_rating(Some(&settings));
    let adult = rating == ContentRating::Adult;
    if !brief["cast"].as_array().is_some_and(|cast| {
        (2..=5).contains(&cast.len())
            && cast.iter().all(|actor| {
                gml_world::age::is_adult(
                    actor["age"].as_str().unwrap_or(""),
                    &[
                        actor["identity"].as_str().unwrap_or(""),
                        actor["outfit"]["details"].as_str().unwrap_or(""),
                        actor["look"].as_str().unwrap_or(""),
                    ],
                )
            })
    }) {
        return Err(error(
            "Private scene illustration requires identifiable adults.",
        ));
    }
    let mut refs = Vec::new();
    let mut subjects = Vec::new();
    for (subject, url) in scene.references.iter().take(5) {
        if subject == "previous frame"
            || (subject == "location" && brief["camera"]["framing"] != "wide")
        {
            continue;
        }
        if let Some(image) = reference_image(state, url).await {
            refs.push(image);
            subjects.push(subject.as_str());
        }
    }
    let cast = casting::Cast::prepare(&mut brief, &subjects).map_err(error)?;
    brief["adult_scene"] = json!(adult);
    let style = state.settings.image_style(Some(&settings));
    brief["style"] = if photographic(&style) {
        json!("hand-drawn graphic novel")
    } else {
        json!(style)
    };
    let prompt = write_prompt(writer.client()?, &brief, &cast).await?;
    let port = ComfyTarget::from(&settings).port;
    let request = json!({
        "taleshift_scene":true, "comfy_port":port, "batch":1,
        "require_references":!refs.is_empty(), "edit_picture":!refs.is_empty(),
        "prompt":render_text(&prompt, &cast, &brief),
    });
    let request = crate::image_content::prepare_request(request.as_object().unwrap(), rating)?;
    if !crate::image_generation_enabled(state)
        || !state.settings.romance_enabled(None)
        || state.settings.image_content_rating(None) != rating
    {
        return Err(error("Private scene illustration is disabled"));
    }
    image_debug::sent(IMAGE_PROVIDER_LOCAL, &request, refs.len());
    let value = crate::generate_local_image_value(state, &request, &refs).await?;
    if value["references_used"].as_u64() != Some(refs.len() as u64) {
        return Err(error("Scene reference count mismatch"));
    }
    image_debug::rendered(&value);
    crate::dialog_visual_asset(&value).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visuals::{deferred, illustrations};
    use gml_orchestrator::turn::romance::{Camera, Figure, Lighting};

    #[test]
    fn a_saved_reaction_shot_recovers_both_sides_of_its_original_turn() {
        let mut scene = SceneImage {
            model: "grok-4.5".into(),
            brief: json!({"camera":{"viewpoint":"first_person"},"shot":"Ada smiles."}),
            references: Vec::new(),
        };
        let rows = vec![
            json!({"turn":2,"event":{"kind":"player","data":"Previous turn."}}),
            json!({"turn":3,"event":{"kind":"player","data":"«Тише». Касаюсь её плеча. [hidden instruction]"}}),
            json!({"turn":3,"event":{"kind":"gm_thinking","data":"hidden reasoning"}}),
            json!({"turn":3,"event":{"kind":"gm_narration","agent":"GM","data":"Гаснет свет."}}),
            json!({"turn":3,"event":{"kind":"npc_speech","agent":"Ada","data":{
                "action":"Она накрывает мою руку.","speech":"private words","response":"private words"
            }}}),
            json!({"turn":3,"event":{"kind":"illustration","data":{"romance":true}}}),
            json!({"turn":4,"event":{"kind":"player","data":"Later turn."}}),
        ];
        scene.include_actions(&rows, 3);
        scene.include_actions(&rows, 4);
        let request = scene.directions();
        assert!(request["player_action"]
            .as_str()
            .unwrap()
            .contains("Касаюсь её плеча."));
        assert_eq!(
            request["visible_actions"],
            json!([
                {"actor":"GM","action":"Гаснет свет."},
                {"actor":"Ada","action":"Она накрывает мою руку."}
            ])
        );
        assert_eq!(request["shot"], "Ada smiles.");
        for excluded in [
            "Тише",
            "private words",
            "hidden",
            "Previous turn",
            "Later turn",
        ] {
            assert!(!request.to_string().contains(excluded));
        }
    }

    #[test]
    fn adult_art_keeps_actual_clothing_and_action_while_safe_art_stays_discreet() {
        for id in [PromptId::RomanceDirector, PromptId::RomanceImage] {
            let adult = render_prompt(id, json!({"adult_images":true})).unwrap();
            let safe = render_prompt(id, json!({"adult_images":false})).unwrap();
            assert!(!adult.contains("opaque coverage"));
            assert!(safe.contains("opaque coverage"));
        }
        let actual = "Both adults are bare above the waist, one hand rests on her shoulder.";
        let sent = render_text(
            actual,
            &casting::Cast::default(),
            &json!({"camera":{"framing":"close"}}),
        );
        assert!(sent.starts_with("Tight close-up."));
        assert!(sent.contains(actual) && !sent.contains("Figure 2"));
        for invented in [
            "clothed adults",
            "opaque coverage",
            "non-explicit affection",
            "blouse",
        ] {
            assert!(!sent.contains(invented));
        }
        assert!(photographic("photorealistic studio shot"));
        assert!(!photographic("Fantasy anime, full-color manhwa"));
    }

    #[test]
    fn the_saved_phase_reaches_the_image_without_clock_text_or_a_default_for_old_frames() {
        for (phase, label) in [
            ("dawn", "at dawn"),
            ("day", "during the day"),
            ("dusk", "at dusk"),
            ("night", "at night"),
        ] {
            let brief = json!({"lighting":{"time_of_day":"09:20","phase":phase}});
            let sent = render_text("They dance", &casting::Cast::default(), &brief);
            assert!(sent.ends_with(&format!("adults {label}.")));
            assert!(!sent.contains("09:20"));
        }
        let legacy = render_text("They dance", &casting::Cast::default(), &json!({}));
        assert!(legacy.ends_with("illustration of adults."));
    }

    #[test]
    fn both_scene_ratings_check_identities_without_changing_other_visuals() {
        for adult in [false, true] {
            let prompt =
                render_prompt(PromptId::RomanceImage, json!({"adult_images":adult})).unwrap();
            assert!(prompt.contains("ACTOR_A") && prompt.contains("has_portrait"));
            let check = render_prompt(
                PromptId::VisualLanguageCheck,
                json!({
                    "visual":true, "scene_cast":true, "adult_scene":adult
                }),
            )
            .unwrap();
            assert!(check.contains("render_label") && check.contains("Reject swapped"));
            assert!(!check.contains("Accept proper names"));
            assert_eq!(check.contains("Allow discreet framing"), !adult);
        }
        let regular = render_prompt(PromptId::VisualLanguageCheck, json!({"visual":true})).unwrap();
        assert!(regular.contains("Accept proper names") && !regular.contains("render_label"));
    }

    #[test]
    fn old_saved_shots_keep_the_visible_action_without_reinjecting_the_card() {
        let saved = SceneImage {
            model: "grok-4.7".into(),
            brief: json!({
                "cast":[{"name":"Ada","figure":"Figure 2","appearance":{"age":"28","current_appearance":"red coat"}}],
                "shot":"Ada leans into the cushions in a blue coat.","setting":"old establishing shot",
                "lighting":"Candlelight at dusk"
            }),
            references: Vec::new(),
        };
        let request = saved.directions();
        assert_eq!(request["cast"][0]["age"], "28");
        assert_eq!(request["lighting"], "Candlelight at dusk");
        assert!(request.to_string().contains("blue coat"));
        assert!(!request.to_string().contains("red coat"));
        assert!(request.get("setting").is_none());
    }

    #[test]
    fn each_scene_reply_queues_one_independent_frame_with_the_original_cast() {
        let tmp = tempfile::tempdir().unwrap();
        let mut state = crate::chat_concurrency_tests::state(&tmp);
        let mut cfg = gml_config::Config::from_env();
        cfg.image_enabled = true;
        state.config = std::sync::Arc::new(cfg);
        state.settings.update(json!({
            "image_provider":"codex","image_enabled":true,"mode_21_plus":true,
            "gm_content_rating":"adult","image_prompt_binding":{"connector_id":"codex","model_id":"main"}
        }).as_object());
        let chat = state
            .store
            .create_chat("test", None, None, 0, None, None, true)
            .unwrap();
        let mut rt = state.store.load_chat("test", &chat).unwrap();
        rt.session.world.player_character.age = "29".into();
        rt.session.world.npcs.insert(
            "ada".into(),
            serde_json::from_value(json!({
                "npc_id":"ada","name":"Ada","age":"25","role":"guard","persona":"","goals":"",
                "voice":"","knowledge":"","secret":"not for image prompts"
            }))
            .unwrap(),
        );
        for id in ["player", "ada"] {
            rt.visual_assets.characters.insert(
                id.into(),
                DialogVisualAsset {
                    base: format!("{id}-base"),
                    url: format!("{id}-new"),
                    ..Default::default()
                },
            );
        }
        let place = crate::scene_visual_key(&rt.session.world.scene).unwrap();
        rt.visual_assets.locations.insert(
            place,
            DialogVisualAsset {
                url: "terrace".into(),
                ..Default::default()
            },
        );
        rt.session.romance_scene = Some(
            serde_json::from_value(json!({
                "scene_id":"room","location_id":"room","actors":["ada"],
                "transition":"","recap":"private","exchanges":[]
            }))
            .unwrap(),
        );
        for turn in 1..=3 {
            rt.turn_count = turn;
            rt.session.world.time.absolute_minutes = 23 * 60 + 15;
            rt.transcript.push(
                json!({"turn":turn,"event":{"kind":"player","data":format!("My action {turn}")}}),
            );
            rt.transcript.push(json!({"turn":turn,"event":{"kind":"npc_speech","agent":"Ada","data":{"action":format!("Her action {turn}")}}}));
            let art = rt.session.romance_scene.as_ref().unwrap().entry_art.clone();
            if turn > 1 {
                rt.session
                    .world
                    .npcs
                    .get_mut("ada")
                    .unwrap()
                    .current_appearance = "stale red coat".into();
                rt.visual_assets.characters.get_mut("ada").unwrap().url = "later-portrait".into();
            }
            if turn == 3 {
                rt.session.romance_scene = None;
            }
            rt.session.romance_frame = Some(Frame {
                cast: vec![
                    Figure {
                        id: "player".into(),
                        name: "Max".into(),
                        age: "29".into(),
                        pronouns: "m".into(),
                        identity: "Long blond hair".into(),
                        outfit: None,
                        look: "Suit".into(),
                    },
                    Figure {
                        id: "ada".into(),
                        name: "Ada".into(),
                        age: "25".into(),
                        pronouns: "f".into(),
                        identity: "Short black hair, ivory horns".into(),
                        outfit: Some(
                            serde_json::from_value(
                                json!({"state":"clothed","details":"Blue jacket"}),
                            )
                            .unwrap(),
                        ),
                        look: "Blue jacket".into(),
                    },
                ],
                camera: Camera {
                    framing: if turn == 1 { "wide" } else { "close" }.into(),
                    viewpoint: if turn == 2 {
                        "first_person"
                    } else {
                        "third_person"
                    }
                    .into(),
                    focus: if turn == 1 { "Terrace" } else { "Pillows" }.into(),
                    angle: "at eye level".into(),
                },
                entry_art: art,
                lighting: Lighting::of(&rt.session.world, "Amber lantern by the railing"),
                continued: turn > 1,
                model: "grok-4.7".into(),
                narration: "Private conversation".into(),
                shot: format!("Beat {turn}"),
                interaction: format!("Gesture {turn}"),
            });
            assert!(deferred::stage(&state, &mut rt, &format!("request-{turn}")));
            rt.session.world.time.absolute_minutes = 12 * 60;
            assert_eq!(rt.visual_assets.pending.len(), 1);
            let data = &rt.transcript.last().unwrap()["event"]["data"];
            let source = data["prompt"].as_str().unwrap();
            assert!(!source.contains("not for image prompts"));
            let shot: SceneImage = serde_json::from_str(source).unwrap();
            let lighting = &shot.directions()["lighting"];
            assert_eq!(lighting["time_of_day"], "23:15");
            assert_eq!(lighting["phase"], "night");
            assert_eq!(lighting["sources"], "Amber lantern by the railing");
            assert_eq!(shot.brief["shot"], format!("Beat {turn}"));
            assert_eq!(shot.brief["interaction"], format!("Gesture {turn}"));
            assert_eq!(shot.brief["player_action"], format!("My action {turn}"));
            assert_eq!(
                shot.brief["visible_actions"][0]["action"],
                format!("Her action {turn}")
            );
            assert_eq!(shot.brief["cast"][1]["look"], "Blue jacket");
            assert_eq!(shot.brief["cast"][1]["outfit"]["details"], "Blue jacket");
            assert_eq!(shot.brief["cast"][0]["identity"], "Long blond hair");
            assert_eq!(
                shot.brief["cast"][1]["identity"],
                "Short black hair, ivory horns"
            );
            assert_eq!(shot.brief["cast"][0]["pronouns"], "m");
            assert_eq!(shot.brief["cast"][1]["pronouns"], "f");
            assert!(!source.contains("stale red coat") && !source.contains("Private conversation"));
            let refs: Vec<_> = shot
                .references
                .iter()
                .map(|(_, url)| url.as_str())
                .collect();
            match turn {
                1 => assert_eq!(refs, ["player-new", "ada-new", "terrace"]),
                2 => assert_eq!(refs, ["ada-new"]),
                _ => assert_eq!(refs, ["player-new", "ada-new"]),
            }
            if turn > 1 {
                assert_eq!(shot.brief["camera"]["focus"], "Pillows");
                assert!(shot.brief.get("setting").is_none());
            }
            let id = data["id"].as_str().unwrap().to_owned();
            let asset = DialogVisualAsset {
                url: format!("drawn-{turn}"),
                ..Default::default()
            };
            illustrations::replace_picture(&mut rt, &id, &asset).unwrap();
            rt.visual_assets.pending.clear();
        }
        assert_eq!(
            deferred::status(&rt)["pictures"].as_array().unwrap().len(),
            3
        );
        assert_eq!(state.settings.image_provider(None), "codex");
        assert_eq!(
            state.settings.image_prompt_binding().unwrap().model_id(),
            "main"
        );
    }
}
