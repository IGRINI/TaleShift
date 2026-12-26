use super::*;
use gml_types::ParsedCall;

const MODE: &str = "narrative_v1";

#[tokio::test]
async fn retired_rules_are_unavailable_even_with_direct_ids_and_old_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    for path in ["/stories", "/characters", "/worlds", "/search"] {
        let url = format!("{path}?ruleset_id=dnd_legacy");
        assert_eq!(get(&state, &url).await.0, StatusCode::BAD_REQUEST, "{path}");
    }
    for path in [
        "/chats", "/cmd", "/turn", "/worlds", "/characters", "/stories",
        "/world-architect/chat", "/story-architect/chat", "/character-architect/chat",
    ] {
        let (status, body) = post(&state, path, json!({
            "ruleset_id":"dnd_legacy","cmd":"new","arg":"Port","message":"Port","text":"Wait"
        })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["code"], "ruleset_disabled", "{path}");
    }
    let world = state.world_store.create_world(json!({"title":"Legacyport"})).unwrap();
    let id = world["id"].as_str().unwrap();
    let (status, body) = post(&state, "/chats", json!({"world_id":id})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["code"], "ruleset_disabled");
    assert_eq!(get(&state, &format!("/worlds/{id}/atlas")).await.0, StatusCode::NOT_FOUND);
    let (_, body) = get(&state, "/search?scope=library&q=Legacyport").await;
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["total"], 0);
    for marker in [None, Some("dnd_legacy")] {
        let mut package = json!({"format":"gmlab.character/1","id":"old-pilot","title":"Old pilot",
            "payload":{"player_character":{"name":"Pilot"}}});
        if let Some(mode) = marker {
            package["ruleset_id"] = json!(mode);
        }
        let archive = build_character_zip(package);
        let (status, _) = post_bytes(&state, "/library/import", "application/zip", archive).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert!(state.character_store.lock().unwrap().get_character("old-pilot").is_err());
    assert!(state.store.list_chats("shared").unwrap().is_empty());
}

#[tokio::test]
async fn retired_chats_stay_intact_and_cannot_be_activated_searched_or_played() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let active = state.store.get_active("shared").unwrap();
    let mut legacy = state.store.load_chat("shared", &active).unwrap().session;
    legacy.world.narrative = None;
    let archived = state.store.create_chat(
        "shared", Some(legacy), None, 0, Some("Legacyport"), None, true,
    ).unwrap();
    let saved = || state.store.load_chat("shared", &archived).unwrap().payload_json();
    let before = saved();
    let (_, rows) = get(&state, "/chats").await;
    let rows: Value = serde_json::from_slice(&rows).unwrap();
    assert_eq!(rows["active_chat_id"], active);
    assert_eq!(rows["chats"].as_array().unwrap().len(), 1);
    let (_, body) = get(&state, "/search?scope=chats&q=Legacyport").await;
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["total"], 0);
    for action in ["activate", "chapter", "fork", "save-character", "delete"] {
        let url = format!("/chats/{archived}/{action}");
        assert_eq!(post(&state, &url, json!({})).await.0, StatusCode::NOT_FOUND, "{action}");
    }
    let (status, _) = post(&state, "/turn", json!({"chat_id":archived,"text":"Wait"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(state.store.get_active("shared").unwrap(), active);
    state.store.delete_chat("shared", &active).unwrap();
    let fresh = state.store.get_active("shared").unwrap();
    assert_ne!(fresh, archived);
    assert_eq!(state.store.load_chat("shared", &fresh).unwrap().session.world.ruleset_id(), MODE);
    assert_eq!(saved(), before);
}

#[tokio::test]
async fn character_architect_saves_a_latent_gift_without_publishing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let secret = json!({"key":"latent_gift","text":"The sealed gift awakens at dawn.","readers":[]});
    let patch = json!({"name":"Арон","facts":[{"key":"origin","text":"С Земли."},secret]});
    spy.lock().unwrap().scripted_calls.push_back(ParsedCall::new(
        "edit_narrative_draft", patch.as_object().unwrap().clone(), "create",
    ));
    let (_, bytes) = post(&state, "/character-architect/chat",
        json!({"ruleset_id":MODE,"message":"Имя: Арон. У героя есть неоткрытый дар."})).await;
    let done = architect_result(&bytes);
    assert_eq!(done["ok"], true, "{done}");
    let id = done["character_id"].as_str().unwrap();
    let (_, chat) = get(&state, &format!("/characters/{id}/architect")).await;
    let frames = sse_payloads(std::str::from_utf8(&bytes).unwrap());
    let bound = frames.iter().position(|e| e["kind"] == "architect_character").unwrap();
    assert!(bound < frames.iter().position(|e| e["kind"] == "architect_tool").unwrap());
    assert_eq!(frames[bound]["character_id"], id);
    let request_id = frames[0]["request_id"].as_str().unwrap();
    assert_eq!(frames[bound]["request_id"], request_id);
    let (status, recovered) = get(&state, &format!("/characters/{id}/architect/turns/{request_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let saved: Value = serde_json::from_slice(&recovered).unwrap();
    assert_eq!(saved["character"], done["character"]);
    assert_eq!(saved["messages"], serde_json::from_slice::<Value>(&chat).unwrap()["architect"]["messages"]);
    let other = uuid::Uuid::new_v4();
    assert_eq!(get(&state, &format!("/characters/{id}/architect/turns/{other}")).await.0, StatusCode::CONFLICT);
    for public in [&bytes, &chat, &recovered] {
        let public = String::from_utf8_lossy(public);
        assert!(public.contains("С Земли."));
        assert!(!public.contains("sealed gift"));
    }
    let raw = state.character_store.lock().unwrap().get_character(id).unwrap();
    assert_eq!(raw["title"], "Арон");
    assert_eq!(raw["payload"]["player_character"]["facts"][1], secret);
}

#[tokio::test]
async fn character_architect_reports_the_invalid_draft_field() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let (_, bytes) = post(&state, "/character-architect/chat",
        json!({"ruleset_id":MODE,"message":"Edit","draft":{"skills":{"archery":71}}})).await;
    let event = architect_result(&bytes);
    assert_eq!(event["code"], "architect_character_save_failed");
    assert_eq!(event["status"], 400);
    assert_eq!(event["reason"], "skills.archery = 71. Expected 0–70.");
}

#[tokio::test]
async fn character_architect_reports_an_uncorrected_model_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let invalid = json!({"name":"Aron","skills":{"archery":71}});
    spy.lock().unwrap().scripted_calls.push_back(ParsedCall::new(
        "edit_narrative_draft", invalid.as_object().unwrap().clone(), "invalid",
    ));
    let (_, bytes) = post(&state, "/character-architect/chat", json!({"ruleset_id":MODE,"message":"Create Aron"})).await;
    let event = architect_result(&bytes);
    assert_eq!(event["kind"], "architect_error");
    assert!(event["data"].as_str().unwrap().contains("skills.archery = 71"));
    assert_eq!(event["character"]["payload"]["player_character"], json!({}));
}

#[tokio::test]
async fn narrative_character_library_preserves_hidden_facts_across_public_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let known =
        json!({"key":"heritage","text":"I came by river.","readers":["player","river_keeper"]});
    let private = json!({"key":"lost_oath","text":"Sealed family oath.","readers":[]});
    let created=request(&state,"/characters",json!({"ruleset_id":MODE,"title":"Wren","payload":{
        "player_character":{"name":"Wren","facts":[known,private],"gm_notes":"Hidden river pact"}}})).await;
    let id = created["character"]["id"].as_str().unwrap();
    let (_, bytes) = get(&state, "/characters?ruleset_id=narrative_v1").await;
    for data in [
        &created.to_string(),
        &String::from_utf8_lossy(&bytes).into_owned(),
    ] {
        assert!(data.contains("I came by river."));
        for secret in ["Hidden river pact", "Sealed family oath.", "river_keeper"] {
            assert!(!data.contains(secret));
        }
    }
    request(
        &state,
        &format!("/characters/{id}/draft"),
        json!({"ruleset_id":MODE,"player_character":{
        "facts":[{"key":"heritage","text":"I crossed the river.","readers":["player"]}]}}),
    )
    .await;
    let store = state.character_store.lock().unwrap();
    let raw = store.get_character(id).unwrap();
    assert_eq!(
        raw["payload"]["player_character"]["facts"][0]["readers"],
        known["readers"]
    );
    assert_eq!(raw["payload"]["player_character"]["facts"][1], private);
}

async fn request(state: &AppState, path: &str, data: Value) -> Value {
    let (status, bytes) = post(state, path, data).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn narrative_training_announces_a_gain_once_and_saves_it_in_the_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let start = request(&state, "/chats", json!({"story_id":"narrative-ferry","activate":true})).await;
    let chat = start["chat"]["id"].as_str().unwrap();
    let classify = json!({"op":"classify_skill","args":{"skill":"air magic","skill_type":"magical","request_id":"school"}});
    spy.lock().unwrap().scripted_calls.push_back(ParsedCall::new(
        "narrative_action", classify.as_object().unwrap().clone(), "classify",
    ));
    for (i, minutes) in [5, 5, 50].into_iter().enumerate() {
        let focus = "balance";
        let time = json!({"minutes":minutes,"reason":"Training"});
        spy.lock().unwrap().scripted_calls.push_back(ParsedCall::new(
            "advance_time", time.as_object().unwrap().clone(), "clock",
        ));
        let args = json!({"op":"practice","args":{
            "request_id":"wind", "training_minutes":minutes, "spell_power":"minor", "casts":minutes, "skill":"air magic", "focus":focus, "reason":"GM-only training detail"
        }});
        let call = || ParsedCall::new("narrative_action", args.as_object().unwrap().clone(), "train");
        spy.lock().unwrap().scripted_calls.push_back(call());
        if i == 2 {
            spy.lock().unwrap().scripted_calls.push_back(call());
        }
        let (_, turn) = post_turn_request(&state, focus, Some(&format!("lesson-{i}"))).await;
        assert_successful_done(&turn);
        let events = sse_payloads(&turn);
        let awards: Vec<_> = events.iter().filter(|e| matches!(e["kind"].as_str(), Some("skill_xp" | "skill_gain"))).collect();
        assert_eq!(awards.len(), 1);
        let award = &awards[0]["data"];
        assert_eq!(award["skill"], "air magic");
        assert_eq!(award["turn"], i + 1);
        assert_eq!(award["xp_earned"], [5.5, 5.5, 55.0][i]);
        assert_eq!(award["xp"], [5.5, 11.0, 6.0][i]);
        assert_eq!(award["xp_per_level"], 30);
        assert_eq!(award["skill_type"], "magical");
        assert!(award["revision"].is_u64());
        assert!(award.get("xp_multiplier").is_none());
        assert!(!award.to_string().contains("GM-only"));
        let gains: Vec<_> = events.iter().filter(|e| e["kind"] == "skill_gain").collect();
        assert_eq!(gains.len(), usize::from(i == 2), "{events:?}");
        if let Some(event) = gains.first() {
            assert_eq!(event["data"]["previous_rank"], 0);
            assert_eq!(event["data"]["rank"], 2);
            assert_eq!(event["data"]["turn"], 3);
            assert!(!event.to_string().contains("GM-only"));
        }
    }
    let (_, turn) = post_turn_request(&state, "balance", Some("lesson-2")).await;
    assert_eq!(sse_payloads(&turn).last().unwrap()["replayed"], true);
    let restored = state.store.load_chat("shared", chat).unwrap();
    let sheet = restored.session.world.narrative_character_export();
    assert_eq!(sheet["skills"]["air magic"], 2);
    assert_eq!(sheet["skill_progress"]["air magic"]["xp"], 6.0);
    assert_eq!(sheet["skill_progress"]["air magic"]["last_gain"]["turn"], 3);
    let (_, bytes) = get(&state, "/transcript").await;
    let transcript = String::from_utf8(bytes).unwrap();
    assert_eq!(transcript.matches("\"skill_gain\"").count(), 1);
    assert_eq!(transcript.matches("\"skill_xp\"").count(), 2);
    assert!(!transcript.contains("GM-only"));
}

#[tokio::test]
async fn narrative_library_launches_comparative_encounters_and_restores_the_decision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let (_, bytes) = get(&state, "/stories").await;
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(catalog["default_story_id"], "narrative-ferry");
    let start = request(
        &state,
        "/chats",
        json!({"story_id":"narrative-ferry","activate":true}),
    )
    .await;
    assert_eq!(start["state"]["ruleset_id"], MODE);
    assert_eq!(
        start["state"]["scene"]["creatures"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let chat = start["chat"]["id"].as_str().unwrap();
    let args = json!({"op":"resolve","args":{"request_id":"hold_ground","intent":"Push the sentry back","approach":"Contest the shield directly","actor":"player","ability":"str","opponent":"sentry","opposition_ability":"str"}});
    spy.lock()
        .unwrap()
        .scripted_calls
        .push_back(ParsedCall::new(
            "narrative_action",
            args.as_object().unwrap().clone(),
            "hold",
        ));
    let (_, turn) = post_turn_request(&state, "Push him back", Some("narrative-push")).await;
    assert_successful_done(&turn);
    let (_, bytes) = get(&state, "/state").await;
    let public: Value = serde_json::from_slice(&bytes).unwrap();
    let decisions = public["narrative"]["history"].as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["outcome"], "failure");
    let (_, turn) = post_turn_request(&state, "Push him back", Some("narrative-push")).await;
    assert_eq!(sse_payloads(&turn).last().unwrap()["replayed"], true);
    let restored = state.store.load_chat("shared", chat).unwrap();
    assert_eq!(restored.session.world.ruleset_id(), MODE);
    let world = &restored.session.world;
    assert_eq!(
        world.narrative.as_ref().unwrap().player_view(world)["history"],
        public["narrative"]["history"]
    );
    assert!(world.present_creature("sentry").is_some());
    let saved = request(&state, &format!("/chats/{chat}/save-character"), json!({})).await;
    let cid = &saved["character"]["id"];
    let (_, bytes) = get(&state, "/characters?ruleset_id=narrative_v1").await;
    let library: Value = serde_json::from_slice(&bytes).unwrap();
    let row = library["characters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| &r["id"] == cid)
        .unwrap();
    assert_eq!(row["ruleset_id"], MODE);
    assert_eq!(
        row.pointer("/payload/player_character/skills/ferrying"),
        Some(&json!(6))
    );
    assert!(row
        .pointer("/payload/player_character/spell_slots")
        .is_none());
    let (code, _) = post(
        &state,
        "/chats",
        json!({"ruleset_id":"dnd_legacy","story_id":"turnvale-murder","character_id":cid}),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let reset = request(&state, "/cmd", json!({"cmd":"reset","chat_id":chat})).await;
    assert_eq!(reset["state"]["narrative"]["revision"], 0);
    assert_eq!(
        reset["state"]["scene"]["creatures"],
        start["state"]["scene"]["creatures"]
    );
}

#[tokio::test]
async fn narrative_studios_author_a_playable_world_story_and_hero() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let (_,body)=post(&state,"/world-architect/chat",json!({"ruleset_id":MODE,"message":"Create Lowlands","draft":{"title":"Lowlands","public_premise":"Old forests grow along the river."}})).await;
    let wid = architect_result(&body)["world_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ask = |args: Value| {
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(ParsedCall::new(
                "edit_narrative_draft",
                args.as_object().unwrap().clone(),
                "edit",
            ))
    };
    ask(
        json!({"title":"Lowlands crossing","public_intro":"The deer turn to look.","story_brief":"Find the herd","hidden_truth":"The keeper stole the bell","scene":{"title":"Quay","location_id":"quay","items":[],"exits":[],"creatures":[{"id":"doe","template_id":"deer"}]},"npcs":[]}),
    );
    let (_, body) = post(
        &state,
        "/story-architect/chat",
        json!({"ruleset_id":MODE,"world_id":wid,"message":"Create a story at the ferry"}),
    )
    .await;
    let sid = architect_result(&body)["story_id"]
        .as_str()
        .unwrap()
        .to_owned();
    ask(
        json!({"name":"Wren","skills":{"ferrying":5},"abilities":{"wis":14},"facts":[{"key":"ability.flight","text":"Can fly","readers":["player"]}]}),
    );
    let (_, body) = post(
        &state,
        "/character-architect/chat",
        json!({"ruleset_id":MODE,"world_id":wid,"story_id":sid,"message":"Create a ferrymaster"}),
    )
    .await;
    let cid = architect_result(&body)["character_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!spy
        .lock()
        .unwrap()
        .messages
        .last()
        .unwrap()
        .to_string()
        .contains("keeper stole the bell"));
    let start = request(
        &state,
        "/chats",
        json!({"ruleset_id":MODE,"story_id":sid,"character_id":cid,"activate":true}),
    )
    .await;
    assert_eq!(
        start["state"]["narrative"]["player_character"]["name"],
        "Wren"
    );
    assert_eq!(
        start["state"]["narrative"]["player_character"]["skills"]["ferrying"],
        5
    );
    assert_eq!(start["state"]["scene"]["creatures"][0]["id"], "doe");
}

#[tokio::test]
async fn omitted_ruleset_creates_narrative_and_retired_packages_import_into_it() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let character = request(&state, "/characters", json!({
        "title":"Scout","payload":{"player_character":{"name":"Scout"}}
    })).await;
    assert_eq!(character["character"]["ruleset_id"], MODE);
    assert_eq!(post(&state, "/chats", json!({"ruleset_id":"fate_condensed_v1"})).await.0,
        StatusCode::BAD_REQUEST);
    let archive = build_character_zip(json!({"format":"gmlab.character/1","id":"old-pilot","title":"Old pilot",
        "ruleset_id":"fate_condensed_v1","payload":{"player_character":{"name":"Pilot","aspects":["Ferry pilot"],"refresh":3}}}));
    let (status, body) = post_bytes(&state, "/library/import?ruleset_id=narrative_v1", "application/zip", archive).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let campaign = request(&state, "/chats", json!({"story_id":"narrative-ferry","character_id":"old-pilot"})).await;
    assert_eq!(campaign["state"]["ruleset_id"], MODE);
    assert_eq!(campaign["state"]["player_character"]["name"], "Pilot");
    let debug = request(&state, "/debug/player", json!({"fields":{"name":"Reed","gm_notes":"Quiet plan"}})).await;
    assert_eq!(debug["player_character"]["gm_notes"], "Quiet plan");
    assert_eq!(debug["narrative"]["player_character"]["name"], "Reed");
    assert_eq!(post(&state, "/debug/roll", json!({"next":20})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(post(&state, "/debug/player", json!({"fields":{"hp":{"current":10}}})).await.0, StatusCode::BAD_REQUEST);
    let (_, state_bytes) = get(&state,"/state").await;
    assert!(!String::from_utf8_lossy(&state_bytes).contains("Quiet plan"));
}

#[tokio::test]
async fn mock_backend_creates_playable_narrative_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let world = create_saved_world(&state,"River country").await;
    let (_,bytes) = post(&state,"/story-architect/chat",json!({"world_id":world,"message":"Create a scene."})).await;
    let story = architect_result(&bytes);
    assert_eq!(story["calls"][0]["name"],"edit_narrative_draft");
    let (_,bytes) = post(&state,"/character-architect/chat",json!({"world_id":world,"message":"Create a traveler."})).await;
    let character = architect_result(&bytes);
    assert_eq!(character["calls"][0]["name"],"edit_narrative_draft");
    let game = request(&state,"/chats",json!({"story_id":story["story_id"],"character_id":character["character_id"]})).await;
    assert_eq!(game["state"]["narrative"]["player_character"]["skills"]["rivercraft"],5);
    let (_,turn) = post_turn_request(&state,"Look around.",Some("observe")).await;
    assert_successful_done(&turn);
    assert!(!turn.contains("unknown_tool"));
    let seeded = request(&state,"/cmd",json!({"cmd":"new","arg":"Cross the river"})).await;
    assert_eq!(seeded["state"]["ruleset_id"],MODE);
}
