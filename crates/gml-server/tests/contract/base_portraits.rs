use super::*;
use gml_persistence::DialogVisualAsset;

async fn redraw(state: &AppState, kind: &str, key: &str) -> Value {
    let (status, body) = post(
        state,
        "/visuals/regenerate",
        json!({ "kind": kind, "key": key }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn a_fresh_base_replaces_only_the_selected_character_and_guides_later_drawings() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug": true}).as_object());
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.session.world.npcs.insert(
        "guide".into(),
        serde_json::from_value(json!({
            "npc_id": "guide", "name": "Ada", "persona": "", "voice": "", "goals": "",
            "knowledge": "", "secret": "", "distinctive_features": "freckles"
        }))
        .unwrap(),
    );
    for key in ["guide", "player"] {
        rt.visual_assets.characters.insert(
            key.into(),
            DialogVisualAsset {
                url: format!("/image-files/old/{key}-scene.png"),
                base: format!("/image-files/old/{key}-base.png"),
                neutral_base: key == "player",
                ..Default::default()
            },
        );
    }
    let original = rt.visual_assets.characters.clone();
    rt.transcript.push(
        json!({"turn": 1, "event": {"kind": "illustration", "data": {
            "id": "guide-picture", "character_id": "guide", "prompt": "The guide waves.",
            "image_url": "/image-files/old/guide-picture.png"
        }}}),
    );
    let history = rt.transcript.clone();
    state.store.save_owned(rt).unwrap();

    for key in ["guide", "player"] {
        let response = redraw(&state, "portrait_base", key).await;
        let rt = state.store.load_chat("shared", &chat).unwrap();
        let base = rt.visual_assets.characters[key].clone();
        assert!(base.has_neutral_base());
        assert_eq!(base.url, base.base);
        assert_ne!(base.base, original[key].base);
        assert!(base.previous.contains(&original[key].url));
        assert_eq!(rt.transcript, history);
        let card = if key == "guide" {
            assert_eq!(rt.visual_assets.characters["player"], original["player"]);
            let (_, body) = get(&state, "/debug").await;
            let debug: Value = serde_json::from_slice(&body).unwrap();
            debug["npcs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|npc| npc["id"] == key)
                .unwrap()
                .clone()
        } else {
            response["state"]["player_character"].clone()
        };
        assert_eq!(card["portrait_reference_url"], base.base);
        assert_eq!(card["portrait_url"], base.base);
        let log = image_log(&state, "/images/debug").await;
        let entry = &log["entries"][0];
        assert_eq!(entry["references"], 0);
        assert!(entry["prompt"]
            .as_str()
            .unwrap()
            .contains("pure white background"));

        redraw(&state, "portrait", key).await;
        let rt = state.store.load_chat("shared", &chat).unwrap();
        let scene = &rt.visual_assets.characters[key];
        assert!(scene.has_scene_portrait());
        assert_eq!(scene.base, base.url);
        assert_eq!(rt.transcript, history);
        let log = image_log(&state, "/images/debug").await;
        assert_eq!(log["entries"][0]["references"], 1);
    }

    let answer = redraw(&state, "illustration", "guide-picture").await;
    assert_ne!(
        answer["illustration"]["image_url"],
        "/image-files/old/guide-picture.png"
    );
    let log = image_log(&state, "/images/debug").await;
    assert_eq!(log["entries"][0]["references"], 2);

    let before = state
        .store
        .load_chat("shared", &chat)
        .unwrap()
        .visual_assets;
    state
        .settings
        .update(json!({"image_enabled": false}).as_object());
    let (status, _) = post(
        &state,
        "/visuals/regenerate",
        json!({"kind": "portrait_base", "key": "player"}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        state
            .store
            .load_chat("shared", &chat)
            .unwrap()
            .visual_assets,
        before
    );
}

#[tokio::test]
async fn competing_base_redraws_publish_only_one_reference() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.session.world.player_character.current_appearance = "indigo scarf".into();
    state.store.save_owned(rt).unwrap();

    let body = json!({"kind": "portrait_base", "key": "player"});
    let draw = || {
        let state = state.clone();
        let body = body.clone();
        tokio::spawn(async move { post(&state, "/visuals/regenerate", body).await.0 })
    };
    let first = draw();
    let second = draw();
    timeout(Duration::from_secs(8), images.started.acquire_many(2))
        .await
        .unwrap()
        .unwrap()
        .forget();
    images.release.add_permits(2);
    let mut results = [first.await.unwrap(), second.await.unwrap()];
    results.sort();
    assert_eq!(results, [StatusCode::OK, StatusCode::CONFLICT]);
    let rt = state.store.load_chat("shared", &chat).unwrap();
    let base = &rt.visual_assets.characters["player"];
    assert!(base.has_neutral_base());
    assert_eq!(base.url, base.base);
    assert!(base.previous.is_empty());
}

#[tokio::test]
async fn an_illustration_in_flight_restarts_from_the_replacement_base() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_debug": true}).as_object());
    redraw(&state, "portrait", "player").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    let old = &rt.visual_assets.characters["player"];
    rt.visual_assets.pending.insert("picture/wave".into(), json!({
        "request": "wave-request", "turn": 1, "task": {"Picture": {
            "id": "wave", "character": "player", "prompt": "The hero waves.", "source": "current",
            "portrait": old, "look": old.look
        }}
    }));
    rt.transcript.push(
        json!({"turn": 1, "event": {"kind": "illustration", "data": {
            "id": "wave", "character_id": "player", "status": "pending", "image_url": ""
        }}}),
    );
    state.store.save_owned(rt).unwrap();
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(visual_artist::profile("A paper menagerie on the sleeve."));
    get(&state, "/state").await;
    let duration = Duration::from_secs(8);
    timeout(duration, images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let answer = redraw(&state, "portrait_base", "player").await;
    let base = &answer["state"]["player_character"]["portrait_reference_url"];
    assert_eq!(answer["state"]["visuals"]["pending"], true);
    images.release.add_permits(1);
    timeout(duration, async {
        loop {
            let rt = state.store.load_chat("shared", &chat).unwrap();
            if rt.visual_assets.pending.is_empty() {
                assert_eq!(
                    rt.visual_assets.characters["player"].base,
                    base.as_str().unwrap()
                );
                assert!(rt.visual_assets.characters["player"].has_scene_portrait());
                assert_eq!(
                    rt.transcript.last().unwrap()["event"]["data"]["status"],
                    "ready"
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let log = image_log(&state, "/images/debug").await;
    let entries = log["entries"].as_array().unwrap();
    let rt = state.store.load_chat("shared", &chat).unwrap();
    let published = &rt.transcript.last().unwrap()["event"]["data"]["image_url"];
    assert_eq!(published, &entries[0]["image_urls"][0]);
    assert_eq!(entries[0]["references"], 2);
    let obsolete = entries
        .iter()
        .find(|e| e["prompt"].as_str().unwrap().contains("paper menagerie"))
        .unwrap();
    assert_ne!(published, &obsolete["image_urls"][0]);
}
