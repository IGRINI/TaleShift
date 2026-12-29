use super::*;
use gml_persistence::DialogVisualAsset;
use image::{ImageFormat, Rgb, RgbImage};
use std::io::Cursor;

fn portrait_file(format: ImageFormat, color: [u8; 3]) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    RgbImage::from_pixel(8, 12, Rgb(color))
        .write_to(&mut buffer, format)
        .unwrap();
    buffer.into_inner()
}

async fn upload(state: &AppState, chat: &str, key: &str, bytes: Vec<u8>) -> (StatusCode, Value) {
    let response = build_router(state.clone())
        .oneshot(
            Request::put(format!("/chats/{chat}/visuals/portraits/{key}/base"))
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn portrait_previews_follow_edge_faces_and_leave_the_original_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let face = image::load_from_memory(include_bytes!("astronaut.jpg"))
        .unwrap()
        .into_rgb8();
    for left in [0, 800] {
        let mut frame = RgbImage::from_pixel(960, 720, Rgb([255; 3]));
        image::imageops::overlay(&mut frame, &face, left, 45);
        let mut png = Cursor::new(Vec::new());
        frame.write_to(&mut png, ImageFormat::Png).unwrap();
        let original = png.into_inner();
        let (status, data) = upload(&state, &chat, "player", original.clone()).await;
        assert_eq!(status, StatusCode::OK, "{data}");
        let url = data["state"]["player_character"]["portrait_reference_url"]
            .as_str()
            .unwrap();
        let preview = format!("{url}?portrait=1");
        let (status, bytes) = get(&state, &preview).await;
        assert_eq!(status, StatusCode::OK);
        let cropped = image::load_from_memory(&bytes).unwrap().into_rgb8();
        assert_eq!(cropped.dimensions(), (405, 720));
        let x = if left == 0 { 0 } else { 405 - face.width() };
        let tile =
            image::imageops::crop_imm(&cropped, x, 45, face.width(), face.height()).to_image();
        let diff: u64 = tile
            .iter()
            .zip(face.iter())
            .map(|(a, b)| a.abs_diff(*b) as u64)
            .sum();
        assert!(diff < 10 * face.len() as u64);
        assert_eq!(get(&state, &preview).await.1, bytes);
        assert_eq!(get(&state, url).await.1, original);
    }
}

#[tokio::test]
async fn uploaded_portraits_are_saved_verbatim_in_the_chosen_chat_and_used_by_scene_generation() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_enabled":false}).as_object());
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.session.world.npcs.insert(
        "guide".into(),
        serde_json::from_value(json!({
            "npc_id": "guide", "name": "Ada", "persona": "", "voice": "", "goals": "",
            "knowledge": "", "secret": ""
        }))
        .unwrap(),
    );
    state.store.save_owned(rt).unwrap();
    let other = state
        .store
        .create_chat("shared", None, None, 0, None, None, true)
        .unwrap();

    let mut first_player = String::new();
    let mut guide = Vec::new();
    for (key, format, color) in [
        ("player", ImageFormat::Png, [255, 0, 0]),
        ("guide", ImageFormat::WebP, [0, 255, 0]),
        ("player", ImageFormat::Jpeg, [0, 0, 255]),
    ] {
        let bytes = portrait_file(format, color);
        let (status, body) = upload(&state, &chat, key, bytes.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["state"]["visuals"]["chat_id"], chat);
        let stored = state.store.load_chat("shared", &chat).unwrap();
        let base = &stored.visual_assets.characters[key];
        assert_eq!(base.provider, "upload");
        assert!(base.has_neutral_base());
        assert_eq!(base.base, base.url);
        assert_eq!(
            get(&state, &base.url).await,
            (StatusCode::OK, bytes.clone())
        );
        if key == "guide" {
            guide = bytes;
            assert_eq!(body["state"]["npcs"][0]["portrait_reference_url"], base.url);
            assert_eq!(stored.visual_assets.characters["player"].base, first_player);
        } else {
            assert_eq!(
                body["state"]["player_character"]["portrait_reference_url"],
                base.url
            );
            if first_player.is_empty() {
                first_player = base.url.clone();
            } else {
                assert_ne!(base.url, first_player);
                assert!(base.previous.contains(&first_player));
            }
        }
    }
    assert!(images.prompts.lock().unwrap().is_empty());
    assert!(state
        .store
        .load_chat("shared", &other)
        .unwrap()
        .visual_assets
        .characters
        .is_empty());
    state.store.activate_chat("shared", &chat).unwrap();
    state
        .settings
        .update(json!({"image_enabled":true}).as_object());
    redraw(&state, "portrait", "guide").await;
    assert_eq!(
        *images.last_requested_size.lock().unwrap(),
        Some((1536, 1152))
    );
    let references = images.last_references.lock().unwrap();
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].bytes, guide);
    assert_eq!(references[0].media_type, "image/webp");
}

#[tokio::test]
async fn npc_card_edits_replace_the_portrait_in_the_same_turns_replies() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    state
        .settings
        .update(json!({"image_redraw_min_turns":0}).as_object());
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut runtime = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut runtime.session.world;
    world.narrative = None;
    world.activate_narrative(&json!({
        "player_character":{"name":"Courier"}, "npcs":{"borin":{"name":"Borin"}}
    })).unwrap();
    let borin = json!({"npc_id":"borin","name":"Borin","persona":"","voice":"","knowledge":"",
        "secret":"","goals":"","current_appearance":"In a wool coat"});
    world
        .npcs
        .insert("borin".into(), serde_json::from_value(borin).unwrap());
    world
        .set_npc_presence("borin", true, "", true, true, "", "")
        .unwrap();
    state.store.save_owned(runtime).unwrap();

    let base = portrait_file(ImageFormat::Png, [40, 50, 60]);
    assert_eq!(upload(&state, &chat, "borin", base).await.0, StatusCode::OK);
    redraw(&state, "portrait", "borin").await;
    images.artist.gm_calls.lock().unwrap().push_back(gml_types::ParsedCall::new(
        "ask_npc",
        json!({"npc_id":"borin","situation":"The player asks about the road."}).as_object().unwrap().clone(),
        "borin-road",
    ));
    let (_, first_turn) =
        post_turn_request(&state, "Ask Borin about the road.", Some("borin-first")).await;
    assert_successful_done(&first_turn);
    assert!(
        first_turn.contains(r#""kind":"npc_speech""#),
        "{first_turn}"
    );

    let duration = Duration::from_secs(8);
    let until_visuals_ready = || async {
        loop {
            let (_, body) = get(&state, "/state").await;
            let state: Value = serde_json::from_slice(&body).unwrap();
            if state["visuals"]["pending"] == false {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    };
    timeout(duration, until_visuals_ready()).await.unwrap();
    let runtime = state.store.load_chat("shared", &chat).unwrap();
    let previous = runtime.visual_assets.characters["borin"].clone();
    assert!(previous.has_scene_portrait());

    images.artist.gm_calls.lock().unwrap().extend([
        gml_types::ParsedCall::new("ask_npc", json!({
            "npc_id":"borin", "situation":"The player asks about Borin's coat."
        }).as_object().unwrap().clone(), "borin-talk"),
        gml_types::ParsedCall::new("update_character", json!({
            "target":"npc", "npc_id":"borin", "fields":{"current_appearance":"In a linen shirt"},
            "reason":"Borin removes the wool coat."
        }).as_object().unwrap().clone(), "borin-coat"),
    ]);
    images
        .artist
        .replies
        .lock()
        .unwrap()
        .push_back(visual_artist::profile(
            "A paper menagerie on a linen shirt.",
        ));
    let (_, turn) =
        post_turn_request(&state, "Ask Borin about the coat.", Some("borin-changed")).await;
    assert_successful_done(&turn);
    let speech = turn.find(r#""kind":"npc_speech""#).expect("Borin spoke");
    let appearance = turn
        .find(r#""kind":"character_update""#)
        .expect("Borin changed clothes");
    assert!(speech < appearance, "{turn}");

    timeout(duration, images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let (_, body) = get(&state, "/state").await;
    let pending: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(pending["visuals"]["pending"], true);
    assert_eq!(pending["visuals"]["portraits"], json!({}));
    images.release.add_permits(1);

    let current = timeout(duration, until_visuals_ready())
        .await
        .expect("the changed look should publish a new scene portrait");
    let runtime = state.store.load_chat("shared", &chat).unwrap();
    let portrait = &runtime.visual_assets.characters["borin"];
    assert_ne!(portrait.url, previous.url);
    assert!(portrait.look.contains("linen shirt"));
    assert_eq!(portrait.base, previous.base);
    let nearby = current["npcs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|npc| npc["id"] == "borin")
        .unwrap();
    assert_eq!(nearby["portrait_url"], portrait.url);

    let (_, body) = get(&state, "/transcript").await;
    let transcript: Value = serde_json::from_slice(&body).unwrap();
    for kind in ["npc_start", "npc_speech"] {
        for (turn, expected) in [(1, &previous.url), (2, &portrait.url)] {
            let mut rows = transcript["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|event| {
                    event["kind"] == kind
                        && event["turn"] == turn
                        && event["data"]["npc_id"] == "borin"
                })
                .peekable();
            assert!(rows.peek().is_some(), "{kind} on turn {turn}");
            for event in rows {
                assert_eq!(event["data"]["portrait_url"], *expected);
                let sid = event["sid"].as_str().unwrap();
                if turn == 2 {
                    assert_eq!(current["visuals"]["portraits"][sid], *expected);
                } else {
                    assert!(current["visuals"]["portraits"].get(sid).is_none());
                }
            }
        }
    }
}

#[tokio::test]
async fn rejected_uploads_preserve_the_existing_base() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let valid = portrait_file(ImageFormat::Png, [11, 22, 33]);
    assert_eq!(
        upload(&state, &chat, "player", valid.clone()).await.0,
        StatusCode::OK
    );
    let before = state
        .store
        .load_chat("shared", &chat)
        .unwrap()
        .visual_assets;
    for invalid in [Vec::new(), b"<svg/>".to_vec(), valid[..16].to_vec()] {
        let (status, body) = upload(&state, &chat, "player", invalid).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "invalid_portrait_file");
    }
    let (status, body) = upload(&state, &chat, "player", vec![0; 32 * 1024 * 1024 + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["code"], "portrait_file_too_large");
    assert_eq!(
        upload(&state, &chat, "missing", valid.clone()).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload(&state, "missing", "player", valid).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        state
            .store
            .load_chat("shared", &chat)
            .unwrap()
            .visual_assets,
        before
    );
    assert_eq!(
        std::fs::read_dir(&state.config.image_output_dir)
            .unwrap()
            .count(),
        1
    );
}

#[tokio::test]
async fn an_uploaded_base_wins_over_an_older_in_flight_redraw() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    rt.session.world.player_character.current_appearance = "indigo scarf".into();
    state.store.save_owned(rt).unwrap();

    let worker = state.clone();
    let rendering = tokio::spawn(async move {
        post(
            &worker,
            "/visuals/regenerate",
            json!({"kind":"portrait_base", "key":"player"}),
        )
        .await
        .0
    });
    timeout(Duration::from_secs(8), images.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let (status, result) = upload(
        &state,
        &chat,
        "player",
        portrait_file(ImageFormat::Png, [12, 34, 56]),
    )
    .await;
    images.release.add_permits(1);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rendering.await.unwrap(), StatusCode::CONFLICT);
    let rt = state.store.load_chat("shared", &chat).unwrap();
    assert_eq!(
        result["state"]["player_character"]["portrait_reference_url"],
        rt.visual_assets.characters["player"].base
    );
}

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
async fn mode_21_plus_reaches_both_prompt_stages_and_never_replaces_saved_traits() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, images) = image_state(&tmp);
    get(&state, "/state").await;
    let chat = state.store.active_chat_id("shared").unwrap().unwrap();
    let mut rt = state.store.load_chat("shared", &chat).unwrap();
    let world = &mut rt.session.world;
    world.player_character.age = "18 лет".into();
    for (id, age) in [
        ("guide", "На вид около тридцати лет."),
        ("young", "17"),
        ("unknown", ""),
    ] {
        world.npcs.insert(
            id.into(),
            serde_json::from_value(json!({
                "npc_id":id, "name":id, "pronouns":"F", "age":age, "persona":"",
                "voice":"", "goals":"", "knowledge":"", "secret":""
            }))
            .unwrap(),
        );
    }
    world.ensure_personality_tags();
    let saved = world.npcs["guide"].personality_tags.clone();
    state.store.save_owned(rt).unwrap();

    for enabled in [false, true, false] {
        let (status, body) = post(
            &state,
            "/settings",
            json!({"mode_21_plus":enabled,"lustful_cheat":true}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(result["settings"]["mode_21_plus"], enabled);
        let player = &result["state"]["player_character"];
        assert_eq!(player["personality_tags"][0]["id"] == "lustful", enabled);
        let debug = image_log(&state, "/debug").await;
        for npc in debug["npcs"].as_array().unwrap() {
            let tags = npc["personality_tags"].as_array().unwrap();
            let active = enabled && npc["id"] == "guide";
            assert_eq!(tags.iter().any(|t| t["id"] == "lustful"), active);
            if active {
                assert_eq!(tags.len(), saved.len() + 1);
                assert_eq!(tags.last().unwrap()["ru"], "развратная");
            }
        }
        if enabled {
            let mut inconsistent = visual_artist::profile("Incorrect age.");
            inconsistent["age"] = json!("15");
            images
                .artist
                .replies
                .lock()
                .unwrap()
                .push_back(inconsistent);
        }
        redraw(&state, "portrait_base", "player").await;
        let prompt = images.prompts.lock().unwrap().last().unwrap().clone();
        assert_eq!(prompt.contains("more revealing"), enabled);
        assert!(!prompt.contains("Incorrect age"));
        assert!(prompt.contains("general audience"));
    }
    let writes = images.artist.requests.lock().unwrap().clone();
    let bases: Vec<_> = writes
        .iter()
        .map(Value::to_string)
        .filter(|text| text.contains("One full-body character reference"))
        .collect();
    assert_eq!(bases.len(), 3);
    assert!(!bases[0].contains("more revealing"));
    assert!(bases[1].contains("more revealing"));
    assert!(bases[2].contains("apparent age must match"));
    let rt = state.store.load_chat("shared", &chat).unwrap();
    assert_eq!(rt.session.world.npcs["guide"].personality_tags, saved);
    assert!(!rt.session.to_payload().to_string().contains("lustful"));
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
