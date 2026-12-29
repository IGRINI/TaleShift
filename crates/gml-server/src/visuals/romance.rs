use super::{dialog, english, prompt_model::PromptModel, prompts, references::reference_image};
use crate::{image_debug, AppState, ImageServiceError};
use axum::http::StatusCode;
use gml_config::{comfy::ComfyTarget, IMAGE_PROVIDER_LOCAL};
use gml_orchestrator::turn::romance::Frame;
use gml_persistence::{DialogRuntime, DialogVisualAsset};
use gml_prompts::{render_prompt, PromptId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SceneImage {
    model: String,
    brief: Value,
    references: Vec<(String, String)>,
}

pub(super) fn capture(rt: &DialogRuntime, frame: Frame) -> Option<SceneImage> {
    let world = &rt.session.world;
    let mut cast = Vec::new();
    let mut references = Vec::new();
    let assets = &rt.visual_assets;
    for id in
        std::iter::once(crate::PLAYER_VISUAL_ID).chain(frame.actors.iter().map(String::as_str))
    {
        if !world.adult_character(id) {
            return None;
        }
        let look = dialog::look_of(world, id)?;
        let figure = format!("Figure {}", cast.len() + 1);
        let name = if id == crate::PLAYER_VISUAL_ID {
            look.name.clone()
        } else {
            world.npc_player_label(id, "player")
        };
        cast.push(json!({"figure":figure, "name":name,"appearance":look.card_fields()}));
        if let Some(portrait) = assets
            .characters
            .get(id)
            .filter(|p| !p.identity_url().is_empty())
        {
            references.push((figure, portrait.identity_url().to_owned()));
        }
    }
    if let Some(place) =
        crate::scene_visual_key(&world.scene).and_then(|k| assets.locations.get(&k))
    {
        references.push(("location".into(), place.url.clone()));
    }
    if frame.continued {
        if let Some(previous) = rt.transcript.iter().rev().find_map(|row| {
            let data = &row["event"]["data"];
            (row["turn"] == rt.turn_count - 1
                && data["romance"] == true
                && data["status"] == "ready")
                .then(|| data["image_url"].as_str())
                .flatten()
        }) {
            references.push(("previous frame".into(), previous.into()));
        }
    }
    references.truncate(5);
    Some(SceneImage {
        model: frame.model,
        brief: json!({
            "setting": prompts::setting_context(world), "place":world.scene.title,
            "surroundings":world.scene.description, "lighting":prompts::TimePhase::of(world).lighting(),
            "cast":cast, "shot":frame.shot, "narration":frame.narration,
        }),
        references,
    })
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
    let mut brief = scene.brief.clone();
    let mut refs = Vec::new();
    let mut legend = Vec::new();
    for (subject, url) in scene.references.iter().take(5) {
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
        "prompt":format!("Stylized illustration of clothed adults, opaque coverage, non-explicit affection. {} {}",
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
        for turn in 1..=2 {
            rt.turn_count = turn;
            rt.session.romance_frame = Some(Frame {
                actors: vec!["ada".into()],
                continued: turn > 1,
                model: "grok-4.7".into(),
                narration: format!("Beat {turn}"),
                shot: "Dancing".into(),
            });
            assert!(deferred::stage(&state, &mut rt, &format!("request-{turn}")));
            assert_eq!(rt.visual_assets.pending.len(), 1);
            let data = &rt.transcript.last().unwrap()["event"]["data"];
            let source = data["prompt"].as_str().unwrap();
            assert!(!source.contains("not for image prompts"));
            let shot: SceneImage = serde_json::from_str(source).unwrap();
            assert_eq!(shot.brief["narration"], format!("Beat {turn}"));
            assert_eq!(shot.references[0].1, "player-base");
            assert_eq!(shot.references[1].1, "ada-base");
            assert_eq!(shot.references[2].1, "terrace");
            if turn == 2 {
                assert_eq!(shot.references[3].1, "drawn-1");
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
            2
        );
        assert_eq!(state.settings.image_provider(None), "codex");
        assert_eq!(
            state.settings.image_prompt_binding().unwrap().model_id(),
            "main"
        );
    }
}
