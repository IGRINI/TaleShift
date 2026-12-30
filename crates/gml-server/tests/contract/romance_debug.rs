use super::*;

async fn read(state: &AppState, path: &str) -> Value {
    let response = build_router(state.clone())
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

fn scene(state: &AppState) -> String {
    let id = state.store.get_active("shared").unwrap();
    let mut rt = state.store.load_chat("shared", &id).unwrap();
    let seed = json!({
        "ruleset_id":"narrative_v1", "player_character":{"name":"Guest","age":"29"},
        "scene":{"title":"Terrace","items":[],"exits":[],"present_npcs":["ada"]},
        "npcs":[{"id":"ada","name":"Ada","age":"32","role":"painter","secret":"NOT_PART_OF_REQUEST"}]
    });
    let mut world =
        gml_world::World::from_seed_for_locale(&seed, gml_types::ContentLocale::English);
    world.activate_narrative(&seed).unwrap();
    assert!(world.romance_available());
    rt.session.romance_scene = Some(serde_json::from_value(json!({
        "scene_id":world.scene.scene_id, "location_id":world.scene.location_id, "actors":["ada"],
        "transition":"A quiet evening","recap":"PRIVATE_RECAP","exchanges":[],
        "outcomes":{"ada":{"agreements":[{"kind":"meet","by":"both","context":"by the river"}]}}
    })).unwrap());
    rt.session.world = world;
    state.store.save_owned(rt).unwrap();
    id
}

#[tokio::test]
async fn recording_is_opt_in_and_separates_the_request_from_the_public_handoff() {
    let tmp = tempfile::tempdir().unwrap();
    let state = connector_state(&tmp);
    state
        .store
        .connector_registry()
        .unwrap()
        .register(Arc::new(SlowMockConnector {
            id: "xai",
            model: "grok-4.7",
        }))
        .unwrap();
    state.settings.update(
        json!({"mode_21_plus":true, "gm_content_rating":"adult", "image_enabled":false})
            .as_object(),
    );
    let chat = scene(&state);
    let path = format!("/debug/romance?chat_id={chat}");
    let initial = read(&state, &path).await;
    assert_eq!(initial["enabled"], false);
    post_turn_text(&state, "UNRECORDED").await;
    assert_eq!(read(&state, &path).await["entries"], json!([]));
    let toggle = post(&state, "/settings", json!({"romance_debug":true})).await;
    assert_eq!(toggle.0, StatusCode::OK);
    let page = read(&state, &path).await;
    assert_eq!(page["enabled"], true);
    let (_, body) = post_turn_text(&state, "PRIVATE_INPUT").await;
    assert_eq!(sse_payloads(&body).last().unwrap()["ok"], false);
    assert!(!body.contains("PRIVATE_RECAP"));
    let next = format!("{path}&revision={}", page["revision"]);
    let page = tokio::time::timeout(std::time::Duration::from_secs(3), read(&state, &next))
        .await
        .unwrap();
    let header = &page["entries"][0];
    assert_eq!(header["kind"], "continue");
    assert_eq!(header["status"], "error");
    assert_eq!(header["problem"], "incomplete");
    assert!(!page.to_string().contains("PRIVATE_"));
    let detail = format!("/debug/romance/{}?chat_id={chat}", header["id"]);
    let entry = &read(&state, &detail).await["entry"];
    assert_eq!(entry["context"]["player_input"], "PRIVATE_INPUT");
    assert_eq!(entry["context"]["private_recap"], "PRIVATE_RECAP");
    assert!(entry["instructions"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    assert!(!entry.to_string().contains("NOT_PART_OF_REQUEST"));
    assert!(!entry.to_string().contains("UNRECORDED"));
    for url in ["/debug", "/state", "/export"] {
        let (status, data) = get(&state, url).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!String::from_utf8_lossy(&data).contains("PRIVATE_INPUT"));
    }

    let request =
        json!({"text":"/return","return_to_gm":true,"chat_id":chat,"request_id":"exit-scene"});
    for _ in 0..2 {
        let (_, body) = post(&state, "/turn", request.clone()).await;
        assert_eq!(
            sse_payloads(std::str::from_utf8(&body).unwrap())
                .last()
                .unwrap()["ok"],
            true
        );
    }
    let page = read(&state, &path).await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    let exit = &page["entries"][0];
    assert_eq!(exit["status"], "ok");
    assert_eq!(exit["kind"], "return");
    let detail = read(
        &state,
        &format!("/debug/romance/{}?chat_id={chat}", exit["id"]),
    )
    .await;
    let entry = &detail["entry"];
    let rt = state.store.load_chat("shared", &chat).unwrap();
    assert!(rt.session.romance_debug.is_none());
    assert!(rt
        .session
        .gm_messages
        .iter()
        .any(|m| m["content"] == entry["gm"]));
    assert!(entry["gm"].as_str().unwrap().contains("by the river"));
    assert_eq!(
        entry["npc_notes"][0]["text"],
        rt.session.npc_summaries["ada"]
    );
    assert!(!entry.to_string().contains("PRIVATE_"));
    assert_eq!(entry["request_id"], "exit-scene");
    assert!(!rt.payload_json().to_string().contains("PRIVATE_INPUT"));
    post(&state, "/settings", json!({"romance_debug":false})).await;
    assert_eq!(read(&state, &path).await["entries"], page["entries"]);
}

#[tokio::test]
async fn failed_return_is_distinguished_from_a_saved_return() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, _) = fail_first_turn_state(&tmp);
    state
        .settings
        .update(json!({"romance_debug":true, "image_enabled":false}).as_object());
    let chat = scene(&state);
    let request =
        json!({"text":"/return","return_to_gm":true,"chat_id":chat,"request_id":"exit-attempt"});
    for expected in ["error", "ok"] {
        post(&state, "/turn", request.clone()).await;
        let page = read(&state, &format!("/debug/romance?chat_id={chat}")).await;
        let header = &page["entries"][0];
        assert_eq!(header["status"], expected);
        assert_eq!(header["kind"], "return");
        let entry = &read(
            &state,
            &format!("/debug/romance/{}?chat_id={chat}", header["id"]),
        )
        .await["entry"];
        assert!(entry["gm"].is_string());
        let rt = state.store.load_chat("shared", &chat).unwrap();
        assert_eq!(rt.session.romance_scene.is_some(), expected == "error");
        assert_eq!(
            rt.session.npc_summaries.contains_key("ada"),
            expected == "ok"
        );
    }
}

#[tokio::test]
async fn a_cancelled_return_updates_the_live_row_without_committing_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let (state, started, _) = pending_turn_state(&tmp);
    state
        .settings
        .update(json!({"romance_debug":true,"image_enabled":false}).as_object());
    let chat = scene(&state);
    let path = format!("/debug/romance?chat_id={chat}");
    let first = read(&state, &path).await;
    let game = state.clone();
    let input =
        json!({"text":"/return", "chat_id":chat, "request_id":"exit-pending", "return_to_gm":true});
    let task = tokio::spawn(async move { post(&game, "/turn", input).await });
    let limit = std::time::Duration::from_secs(4);
    tokio::time::timeout(limit, started.notified())
        .await
        .unwrap();
    let page = tokio::time::timeout(limit, async {
        let mut revision = first["revision"].clone();
        loop {
            let result = read(&state, &format!("{path}&revision={revision}")).await;
            if result["entries"][0].is_object() {
                break result;
            }
            revision = result["revision"].clone();
        }
    })
    .await
    .unwrap();
    assert_eq!(page["entries"][0]["status"], "running");
    let id = &page["entries"][0]["id"];
    let detail = read(&state, &format!("/debug/romance/{id}?chat_id={chat}")).await;
    assert!(detail["entry"]["gm"].is_string());
    let (status, _) = post(&state, "/turn/exit-pending/cancel", json!({"chat_id":chat})).await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::timeout(limit, task).await.unwrap().unwrap();
    let closed = read(&state, &path).await;
    assert_eq!(&closed["entries"][0]["id"], id);
    assert_eq!(closed["entries"][0]["status"], "interrupted");
    let rt = state.store.load_chat("shared", &chat).unwrap();
    assert!(rt.session.romance_scene.is_some());
    assert!(!rt.session.npc_summaries.contains_key("ada"));
}

#[tokio::test]
async fn history_pages_and_clearing_are_scoped_even_for_late_completions() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let db = &state.store;
    let chat = db.get_active("shared").unwrap();
    let other = db
        .create_chat("shared", None, None, 0, None, None, false)
        .unwrap();
    let insert = |key: &str, turn: i64| {
        db.write_romance_log(
            "shared",
            key,
            None,
            &json!({"turn":turn,"status":"running"}),
            &json!({"context":turn}),
        )
        .unwrap()
        .unwrap()
    };
    let separate = insert(&other, 1);
    for turn in 1..=151 {
        insert(&chat, turn);
    }
    assert_eq!(
        db.romance_log_page("shared", &chat, None, 200)
            .unwrap()
            .len(),
        150
    );
    let path = format!("/debug/romance?chat_id={chat}");
    let page = read(&state, &path).await;
    assert_eq!(page["entries"].as_array().unwrap().len(), 20);
    assert_eq!(page["entries"][0]["turn"], 151);
    assert_eq!(page["entries"][0]["status"], "interrupted");
    let next = read(&state, &format!("{path}&before={}", page["next_before"])).await;
    assert_eq!(next["entries"][0]["turn"], 131);
    let id = page["entries"][0]["id"].as_i64().unwrap();
    assert_eq!(
        get(&state, &format!("/debug/romance/{id}?chat_id={other}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&state, "/debug/romance?chat_id=missing").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&state, "/debug/romance").await.0,
        StatusCode::BAD_REQUEST
    );
    assert!(db
        .romance_log_detail("stranger", &chat, id)
        .unwrap()
        .is_none());
    assert_eq!(
        post(
            &state,
            &format!("/debug/romance/clear?chat_id={chat}"),
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    db.write_romance_log(
        "shared",
        &chat,
        Some(id),
        &json!({"status":"ok"}),
        &json!({}),
    )
    .unwrap();
    assert_eq!(read(&state, &path).await["entries"], json!([]));
    assert!(db
        .romance_log_detail("shared", &other, separate)
        .unwrap()
        .is_some());
    db.delete_chat("shared", &other).unwrap();
    assert!(db
        .romance_log_detail("shared", &other, separate)
        .unwrap()
        .is_none());
    insert(&chat, 1);
    db.commit_active_command(db.load_chat("shared", &chat).unwrap(), true)
        .unwrap();
    assert_eq!(read(&state, &path).await["entries"], json!([]));
}
