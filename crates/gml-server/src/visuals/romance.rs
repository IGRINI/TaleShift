use super::{english, prompt_model::PromptModel, references::reference_image};
use crate::{image_debug, AppState, ImageServiceError};
use axum::http::StatusCode;
use gml_config::{comfy::ComfyTarget, IMAGE_PROVIDER_LOCAL};
use gml_orchestrator::turn::romance::{EntryArt, Frame};
use gml_persistence::{DialogRuntime, DialogVisualAsset};
use gml_prompts::{render_prompt, PromptId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SceneImage {
    model: String,
    brief: Value,
    references: Vec<(String, String)>,
}

impl SceneImage {
    fn directions(&self) -> Value {
        if self.brief.get("camera").is_some() {
            return self.brief.clone();
        }
        let cast: Vec<_> = self.brief["cast"].as_array().into_iter().flatten().map(|actor| {
            json!({"figure":actor["figure"],"name":actor["name"],"age":actor["appearance"]["age"]})
        }).collect();
        json!({"cast":cast,"shot":self.brief["shot"],"narration":self.brief["narration"]})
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
        cast.push(json!({"figure":figure, "name":actor.name, "age":actor.age, "look":actor.look, "viewer":viewer}));
    }
    let brief = json!({
        "cast":cast, "camera":frame.camera,
        "shot":if frame.shot.is_empty() { &frame.narration } else { &frame.shot },
    });
    if frame.camera.framing == "wide" {
        if let Some(url) = art.location {
            references.push(("location".into(), url));
        }
    }
    references.truncate(5);
    SceneImage {
        model: frame.model,
        brief,
        references,
    }
}

fn error(why: impl Into<String>) -> ImageServiceError {
    ImageServiceError::new(StatusCode::BAD_GATEWAY, why.into())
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
    let mut refs = Vec::new();
    let mut legend = Vec::new();
    for (subject, url) in scene.references.iter().take(5) {
        if subject == "previous frame"
            || (subject == "location" && brief["camera"]["framing"] != "wide")
        {
            continue;
        }
        if let Some(image) = reference_image(state, url).await {
            refs.push(image);
            legend.push(format!("Image {}: {subject}", refs.len()));
        }
    }
    brief["references"] = json!(legend);
    brief["style"] = json!(state.settings.image_style(Some(&settings)));
    let system =
        render_prompt(PromptId::RomanceImage, json!({})).expect("embedded romantic illustration");
    image_debug::stage("prompt_write");
    let client = writer.client()?;
    let reply = english::ask(
        client,
        &[
            json!({"role":"system","content":system}),
            json!({"role":"user","content":brief.to_string()}),
        ],
    )
    .await?;
    let prompt = reply
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| error("Grok returned no scene prompt"))?;
    let prompt = english::ensure(client, prompt).await?;
    let port = ComfyTarget::from(&settings).port;
    let request = json!({
        "taleshift_scene":true, "comfy_port":port, "batch":1,
        "require_references":!refs.is_empty(), "edit_picture":!refs.is_empty(),
        "prompt":format!("Stylized illustration of clothed adults, opaque coverage, non-explicit affection. Use portraits for likeness only. Replace their outfits, poses and framing with the current scene. {} {}",
            legend.join(". "), prompt.as_str()),
    });
    let request = crate::image_content::prepare_request(
        request.as_object().unwrap(),
        state.settings.image_content_rating(None),
    )?;
    if !crate::image_generation_enabled(state) || !state.settings.romance_enabled(None) {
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
    use gml_orchestrator::turn::romance::{Camera, Figure};

    #[test]
    fn old_saved_shots_keep_the_visible_action_without_reinjecting_the_card() {
        let saved = SceneImage {
            model: "grok-4.7".into(),
            brief: json!({
                "cast":[{"name":"Ada","figure":"Figure 2","appearance":{"age":"28","current_appearance":"red coat"}}],
                "shot":"Ada leans into the cushions in a blue coat.","setting":"old establishing shot"
            }),
            references: Vec::new(),
        };
        let request = saved.directions();
        assert_eq!(request["cast"][0]["age"], "28");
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
                        look: "Suit".into(),
                    },
                    Figure {
                        id: "ada".into(),
                        name: "Ada".into(),
                        age: "25".into(),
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
                continued: turn > 1,
                model: "grok-4.7".into(),
                narration: "Private conversation".into(),
                shot: format!("Beat {turn}"),
            });
            assert!(deferred::stage(&state, &mut rt, &format!("request-{turn}")));
            assert_eq!(rt.visual_assets.pending.len(), 1);
            let data = &rt.transcript.last().unwrap()["event"]["data"];
            let source = data["prompt"].as_str().unwrap();
            assert!(!source.contains("not for image prompts"));
            let shot: SceneImage = serde_json::from_str(source).unwrap();
            assert_eq!(shot.brief["shot"], format!("Beat {turn}"));
            assert_eq!(shot.brief["cast"][1]["look"], "Blue jacket");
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
