use super::*;
use gml_persistence::DialogVisualAsset;
use image::{Rgb, RgbImage};
use std::path::Path;

fn reference(state: &AppState, id: &str, color: [u8; 3]) -> DialogVisualAsset {
    let dir = Path::new(&state.config.image_output_dir).join("moment");
    std::fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(12, 12, Rgb(color))
        .save(dir.join(format!("{id}.png")))
        .unwrap();
    DialogVisualAsset {
        url: format!("/image-files/moment/{id}.png"),
        ..Default::default()
    }
}

async fn scene(state: &AppState, cast: &[(&str, [u8; 3])]) -> (String, Value) {
    get(state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    let w = &mut rt.session.world;
    let location = w.scene.location_id.clone();
    w.scene.present_npcs.clear();
    w.scene.presence.clear();
    w.player_character.name = "Courier".into();
    w.scene.description = if cast.is_empty() {
        "A path through the pine forest."
    } else {
        "Oak tables in a tavern."
    }
    .into();
    rt.visual_assets
        .locations
        .insert(location.clone(), reference(state, "place", [1, 2, 3]));
    let mut hero = reference(state, "hero", [4, 5, 6]);
    hero.base = hero.url.clone();
    hero.url = "/image-files/moment/old-outfit.png".into();
    hero.neutral_base = true;
    rt.visual_assets.characters.insert("player".into(), hero);
    for (id, color) in cast {
        w.npcs.insert(
            (*id).into(),
            serde_json::from_value(json!({
                "npc_id":id, "name":id, "persona":"", "voice":"", "knowledge":"",
                "secret":"ULTRAVIOLET SECRET", "goals":"", "current_appearance":"a wool coat"
            }))
            .unwrap(),
        );
        if *id != "offstage" {
            w.set_npc_presence(
                id,
                true,
                "behind the bar",
                true,
                true,
                "polishing a glass",
                "",
            )
            .unwrap();
        }
        rt.visual_assets
            .characters
            .insert((*id).into(), reference(state, id, *color));
    }
    if let Some(hidden) = w.scene.presence.get_mut("hidden") {
        hidden.visible = false;
    }
    rt.transcript.push(
        json!({"turn":rt.turn_count, "event":{"kind":"gm_thinking", "data":"ULTRAVIOLET SECRET"}}),
    );
    let narration = if cast.is_empty() {
        "The courier follows the forest path."
    } else {
        "The courier sits at the corner table."
    };
    rt.transcript
        .push(json!({"turn":rt.turn_count, "event":{"kind":"gm_narration", "data":narration}}));
    let request = json!({"turn":rt.turn_count,"location":location,"scene_id":w.scene.scene_id});
    state.store.save_owned(rt).unwrap();
    (chat, request)
}

async fn request_moment(state: &AppState, chat: &str, request: &Value) -> (StatusCode, Value) {
    let (status, body) = post(
        state,
        &format!("/chats/{chat}/visuals/scene-moment"),
        request.clone(),
    )
    .await;
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn scene_moment_uses_the_base_and_every_visible_portrait_in_order() {
    for (cast, colors) in [
        (vec![], vec![[1, 2, 3], [4, 5, 6]]),
        (
            vec![
                ("offstage", [9, 9, 9]),
                ("barkeep", [7, 8, 9]),
                ("hidden", [1, 1, 1]),
            ],
            vec![[1, 2, 3], [4, 5, 6], [7, 8, 9]],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (state, images) = image_state(&tmp);
        let (chat, request) = scene(&state, &cast).await;
        assert!(images.prompts.lock().unwrap().is_empty());
        let mut previous = json!(null);
        for _ in 0..2 {
            let (status, answer) = request_moment(&state, &chat, &request).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let shown = &answer["state"]["scene"];
            assert_eq!(shown["base_image_url"], "/image-files/moment/place.png");
            assert_ne!(shown["image_url"], shown["base_image_url"]);
            assert_ne!(shown["image_url"], previous);
            let nodes = answer["state"]["location_graph"]["nodes"]
                .as_array()
                .unwrap();
            let place = nodes
                .iter()
                .find(|node| node["id"] == request["location"])
                .unwrap();
            assert_eq!(place["image_url"], shown["base_image_url"]);
            previous = shown["image_url"].clone();
            let rt = state.store.load_chat("shared", &chat).unwrap();
            assert_eq!(
                rt.visual_assets.locations[request["location"].as_str().unwrap()].url,
                shown["base_image_url"]
            );
            assert_eq!(
                rt.visual_assets.scene_moment.unwrap().image.url,
                shown["image_url"]
            );
            let actual: Vec<_> = images
                .last_references
                .lock()
                .unwrap()
                .iter()
                .map(|r| {
                    image::load_from_memory(&r.bytes)
                        .unwrap()
                        .to_rgb8()
                        .get_pixel(0, 0)
                        .0
                })
                .collect();
            assert_eq!(actual, colors);
        }
        assert_eq!(
            image_log(&state, "/state").await["scene"]["image_url"],
            previous
        );
        let brief = images.artist.requests.lock().unwrap()[0].to_string();
        assert!(!brief.contains("ULTRAVIOLET SECRET") && !brief.contains("offstage"));
        if cast.is_empty() {
            assert!(brief.contains("courier follows the forest path"));
        } else {
            assert!(brief.contains("courier sits at the corner table"));
            assert!(brief.contains("behind the bar") && brief.contains("polishing a glass"));
            assert!(!brief.contains(r#"\"id\":\"hidden\""#));
        }
    }
}

#[tokio::test]
async fn scene_moment_uses_encounter_art_and_describes_an_actor_awaiting_a_portrait() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let (chat, request) = scene(&state, &[("scout", [2, 3, 4])]).await;
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.visual_assets.characters.remove("scout");
    rt.session
        .world
        .spawn_creatures(
            &json!([
                {"id":"doe","template_id":"deer","name":"Spotted Doe"},
                {"id":"unseen","template_id":"deer","name":"Hidden Fawn","visible":false}
            ]),
            state.store.as_ref(),
        )
        .unwrap();
    state.store.save_owned(rt).unwrap();
    let (status, answer) = request_moment(&state, &chat, &request).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let brief = images.artist.requests.lock().unwrap()[0].to_string();
    assert!(brief.contains("scout") && brief.contains("a wool coat"));
    assert!(brief.contains("Spotted Doe") && !brief.contains("Hidden Fawn"));
    let portrait = answer["state"]["scene"]["creatures"][0]["image"]
        .as_str()
        .unwrap();
    let (status, bytes) = get(&state, portrait).await;
    assert_eq!(status, StatusCode::OK);
    {
        let refs = images.last_references.lock().unwrap();
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[2].bytes, bytes);
    }
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.session.world.scene.present_npcs.remove("scout");
    state.store.save_owned(rt).unwrap();
    let next = image_log(&state, "/state").await;
    assert_eq!(next["scene"]["image_url"], "/image-files/moment/place.png");
    assert!(next["scene"].get("base_image_url").is_none());
    assert_eq!(images.prompts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn scene_moment_packs_overflow_portraits_without_dropping_an_actor() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let (chat, request) = scene(&state, &[("ada", [255, 0, 0]), ("bo", [0, 0, 255])]).await;
    let (status, answer) = request_moment(&state, &chat, &request).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let refs = images.last_references.lock().unwrap();
    assert_eq!(refs.len(), 3);
    let sheet = image::load_from_memory(&refs[2].bytes).unwrap().to_rgb8();
    let (w, h) = sheet.dimensions();
    assert_eq!(sheet.get_pixel(w / 4, h / 2).0, [255, 0, 0]);
    assert_eq!(sheet.get_pixel(3 * w / 4, h / 2).0, [0, 0, 255]);
    let prompts = images.prompts.lock().unwrap();
    assert!(prompts[0].contains("Figure 2 uses image 3, row 1, column 1"));
    assert!(prompts[0].contains("Figure 3 uses image 3, row 1, column 2"));
}

#[tokio::test]
async fn scene_moment_rejects_duplicate_clicks_and_a_turn_that_changed_while_drawing() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    let (chat, request) = scene(&state, &[]).await;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    *images.artist.hold_write.lock().unwrap() = Some((started_tx, release_rx));
    let generation = {
        let (state, chat, request) = (state.clone(), chat.clone(), request.clone());
        tokio::spawn(async move { request_moment(&state, &chat, &request).await })
    };
    timeout(Duration::from_secs(8), started_rx)
        .await
        .unwrap()
        .unwrap();
    let (status, duplicate) = request_moment(&state, &chat, &request).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(duplicate["code"], "scene_moment_busy");
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.turn_count += 1;
    state.store.save_owned(rt).unwrap();
    release_tx.send(()).unwrap();
    let (status, stale) = generation.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stale["code"], "scene_moment_changed");
    assert!(state
        .store
        .load_chat("shared", &chat)
        .unwrap()
        .visual_assets
        .scene_moment
        .is_none());
    assert_eq!(images.prompts.lock().unwrap().len(), 1);
}
