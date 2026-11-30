use super::{architect_result, get, install_identity_spy, mock_state, post, post_bytes};
use axum::http::StatusCode;
use serde_json::{json, Value};

const FATE: &str = "fate_condensed_v1";

#[tokio::test]
async fn fate_studio_drafts_share_the_native_catalog_and_survive_export() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let (ok, world) = post(&state,"/world-architect/chat",json!({
        "ruleset_id":FATE,"message":"Create a harbor",
        "draft":{"title":"Oriole Quay","world_lore":{"name":"Oriole Quay","public_premise":"A port between tides"}}
    })).await;
    assert_eq!(ok, StatusCode::OK);
    let world = architect_result(&world);
    let wid = world["world_id"].as_str().unwrap();
    let sheet = json!({"name":"Wren","aspects":["Courier of the Quay","Never on time"],
        "skills":{"Notice":1},"refresh":3});
    let (_,story) = post(&state,"/story-architect/chat",json!({
        "ruleset_id":FATE,"world_id":wid,"message":"A tidal gate",
        "draft":{"title":"Oriole Rising","story_brief":"Find the keeper","public_intro":"The gate shudders.","player_character":sheet,
            "fate":{"facts":[{"subject":"world","key":"tide","text":"The water is rising","readers":["public"]}]}}
    })).await;
    let sid = architect_result(&story)["story_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, character) = post(
        &state,
        "/character-architect/chat",
        json!({
            "ruleset_id":FATE,"world_id":wid,"story_id":sid,"message":"A courier","draft":sheet
        }),
    )
    .await;
    let cid = architect_result(&character)["character_id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let captured = spy.lock().unwrap();
        assert_eq!(captured.tools.len(), 3);
        for tools in &captured.tools {
            let schemas = tools.as_array().unwrap();
            assert!(schemas
                .iter()
                .any(|tool| tool["function"]["name"] == "edit_fate_draft"));
            assert!(!tools.to_string().contains("spell_slots"));
        }
    }
    let (ok, launch) = post(
        &state,
        "/chats",
        json!({"ruleset_id":FATE,"story_id":sid,"character_id":cid,"activate":true}),
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{}", String::from_utf8_lossy(&launch));
    let (ok, reset) = post(&state, "/cmd", json!({"cmd":"reset"})).await;
    assert_eq!(ok, StatusCode::OK, "{}", String::from_utf8_lossy(&reset));
    assert_eq!(
        body(&launch)["state"]["location_graph"],
        body(&reset)["state"]["location_graph"]
    );
    for response in [&launch, &reset] {
        let state = &body(response)["state"];
        assert_eq!(state["story_id"], sid);
        assert_eq!(state["world_ref"]["id"], wid);
        assert_eq!(state["char_ref"]["id"], cid);
        assert_eq!(state["fate"]["player_character"]["name"], "Wren");
        assert!(state["fate"]["facts"]
            .to_string()
            .contains("The water is rising"));
    }
    let (ok, zip) = get(&state, &format!("/characters/{cid}/export")).await;
    assert_eq!(ok, StatusCode::OK);
    let wrong = post_bytes(
        &state,
        "/library/import?ruleset_id=dnd_legacy&overwrite=1",
        "application/zip",
        zip.clone(),
    )
    .await;
    assert_eq!(wrong.0, StatusCode::BAD_REQUEST);
    let restored = post_bytes(
        &state,
        "/library/import?ruleset_id=fate_condensed_v1&overwrite=1",
        "application/zip",
        zip,
    )
    .await;
    assert_eq!(
        restored.0,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&restored.1)
    );
    let (ok, search) = get(
        &state,
        "/search?scope=library&q=Oriole&ruleset_id=fate_condensed_v1",
    )
    .await;
    assert_eq!(ok, StatusCode::OK);
    let result = body(&search);
    assert!(result["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == sid && item["ruleset_id"] == FATE));
    let (_, search) = get(
        &state,
        "/search?scope=library&q=Oriole&ruleset_id=dnd_legacy",
    )
    .await;
    assert_eq!(body(&search)["total"], 0);
}

fn body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test]
async fn fate_packages_separate_catalogs_and_launch_a_native_hero() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let (ok, fate) = get(&state, "/stories?ruleset_id=fate_condensed_v1").await;
    assert_eq!(ok, StatusCode::OK);
    let catalog = body(&fate);
    assert_eq!(catalog["default_story_id"], "fate-ash-harbor");
    assert!(catalog["stories"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["ruleset_id"] == FATE));
    let (_, dnd) = get(&state, "/stories").await;
    assert!(body(&dnd)["stories"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["id"] != "fate-ash-harbor"));
    for (mode, story) in [(FATE, "turnvale-murder"), ("dnd_legacy", "fate-ash-harbor")] {
        assert_eq!(
            post(
                &state,
                "/chats",
                json!({"ruleset_id":mode,"story_id":story})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let (ok, response) = post(
        &state,
        "/chats",
        json!({"ruleset_id":FATE,"story_id":"fate-ash-harbor"}),
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{}", String::from_utf8_lossy(&response));
    let launch = body(&response);
    let chat = launch["chat"]["id"].as_str().unwrap();
    let (ok, save) = post(&state, &format!("/chats/{chat}/save-character"), json!({})).await;
    assert_eq!(ok, StatusCode::OK, "{}", String::from_utf8_lossy(&save));
    let id = body(&save)["character"]["id"].clone();
    let (_, rows) = get(&state, "/characters?ruleset_id=fate_condensed_v1").await;
    let list = body(&rows);
    let saved = list["characters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap();
    assert!(
        saved
            .pointer("/payload/player_character/aspects")
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            >= 2
    );
    assert!(saved
        .pointer("/payload/player_character/spell_slots")
        .is_none());
    assert_eq!(
        post(
            &state,
            "/chats",
            json!({"ruleset_id":FATE,"story_id":"fate-ash-harbor","character_id":id})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(
            &state,
            "/chats",
            json!({"story_id":"turnvale-murder","character_id":id})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn fate_packages_check_references_before_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let (_, world) = post(
        &state,
        "/worlds",
        json!({"title":"Ash","status":"draft","ruleset_id":FATE}),
    )
    .await;
    let wid = body(&world)["world"]["id"].as_str().unwrap().to_owned();
    let (status, error) = post(
        &state,
        "/story-architect/chat",
        json!({
            "ruleset_id":FATE,"world_id":wid,"message":"Create a story"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body(&error)["code"], "world_lore_required");
    for path in [
        "/stories",
        "/characters",
        "/story-architect/chat",
        "/character-architect/chat",
    ] {
        let (code,_)=post(&state,path,json!({"ruleset_id":"dnd_legacy","world_id":wid,"title":"Wrong","message":"Start","payload":{"player_character":{"name":"Not a Fate hero"}}})).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{path}");
    }
    let (code,story)=post(&state,"/stories",json!({"ruleset_id":FATE,"world_id":wid,"title":"Fate story","plot":{"story_brief":"A quiet harbor."}})).await;
    assert_eq!(code, StatusCode::OK, "{}", String::from_utf8_lossy(&story));
    let sid = body(&story)["story"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        post(
            &state,
            &format!("/stories/{sid}"),
            json!({"seed":{"ruleset_id":"dnd_legacy"}})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, stories) = get(&state, "/stories?ruleset_id=fate_condensed_v1").await;
    assert!(body(&stories)["stories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == sid));
    let (_, worlds) = get(&state, "/worlds?ruleset_id=dnd_legacy").await;
    assert!(body(&worlds)["worlds"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["id"] != wid));
}

#[tokio::test]
async fn fate_legacy_story_zip_launches_its_native_roster_and_nested_hero() {
    use std::io::{Cursor, Write};
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = "legacy-gull-house";
    let manifest = json!({"id":id,"format":"gmlab.story/1","ruleset_id":FATE,"kind":"authored","title":"Gull House",
        "seed":{"scene":{"location_id":"belfry","title":"Belfry","present_npcs":["Bell Keeper"]},
            "fate":{"npcs":{"Bell Keeper":{"name":"Vera","skills":{"Lore":2}}},"player_character":{"name":"Ren","aspects":["Timekeeper"]},
                "facts":[{"subject":"Bell Keeper","key":"home","text":"She lives in the belfry.","readers":["public"]}]}}});
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("story.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let (status, result) = post_bytes(
        &state,
        "/library/import?ruleset_id=fate_condensed_v1",
        "application/zip",
        bytes,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&result)
    );
    let (_, catalog) = get(&state, "/stories?ruleset_id=fate_condensed_v1").await;
    let catalog = body(&catalog);
    let row = catalog["stories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap();
    assert_eq!(row["has_pc"], true);
    let (status, result) = post(&state, "/chats", json!({"ruleset_id":FATE,"story_id":id})).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&result)
    );
    let live = body(&result);
    assert_eq!(live["state"]["fate"]["player_character"]["name"], "Ren");
    assert_eq!(live["state"]["fate"]["facts"][0]["subject"], "bell_keeper");
}

#[tokio::test]
async fn fate_world_and_story_handoff_validate_only_the_content_being_used() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let (code, _) = post(
        &state,
        "/worlds",
        json!({"ruleset_id":FATE,"title":"Delta","status":"ready"}),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let (code, created) = post(&state,"/worlds",json!({"ruleset_id":FATE,"status":"ready","world_lore":{"name":"Delta","hidden_secrets":["The tide is artificial."],"public_premise":"The river flows backward."}})).await;
    assert_eq!(
        code,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&created)
    );
    let world = body(&created)["world"].clone();
    assert_eq!(world["title"], "Delta");
    assert_eq!(
        world["public_premise"],
        world["world_lore"]["public_premise"]
    );
    let wid = world["id"].as_str().unwrap();
    let (code, updated) = post(
        &state,
        &format!("/worlds/{wid}"),
        json!({"title":"Low Delta","status":"ready"}),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&updated)
    );
    let updated = body(&updated);
    assert_eq!(updated["world"]["world_lore"]["name"], "Low Delta");
    assert_eq!(
        updated["world"]["world_lore"]["hidden_secrets"],
        world["world_lore"]["hidden_secrets"]
    );
    let (code,bad)=post(&state,"/stories",json!({"ruleset_id":FATE,"world_id":wid,"title":"Bad hero","plot":{"player_character":{"name":"Only a name"}}})).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(body(&bad)["error"]
        .as_str()
        .unwrap()
        .contains("protagonist"));
    let (code,created)=post(&state,"/stories",json!({"ruleset_id":FATE,"world_id":wid,"title":"Delta, at dusk","plot":{"scene":{"location_id":"dock","title":"Docks","present_npcs":["Dock Watch"]},"fate":{"npcs":{"Dock Watch":{"name":"Rory","skills":{"Notice":2}}},"facts":[{"subject":"Dock Watch","key":"role","text":"Holds the signal lantern.","readers":["public"]}]}}})).await;
    assert_eq!(
        code,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&created)
    );
    let row = body(&created);
    let sid = row["story"]["id"].as_str().unwrap();
    assert_eq!(row["story"]["has_pc"], false);
    assert_eq!(
        post(&state, "/chats", json!({"ruleset_id":FATE,"story_id":sid}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, _) = post(
        &state,
        &format!("/stories/{sid}"),
        json!({"seed":{"player_character":{"name":"Invalid replacement"}}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, draft) = get(&state, &format!("/stories/{sid}/draft")).await;
    let seed = body(&draft)["story"]["seed"].clone();
    assert!(seed.get("player_character").is_none());
    assert_eq!(seed["npcs"][0]["id"], "dock_watch");
    assert_eq!(seed["scene"]["present_npcs"][0], "dock_watch");
    let (code,hero)=post(&state,"/characters",json!({"ruleset_id":FATE,"title":"Kit","payload":{"player_character":{"name":"Kit","aspects":["Ferry pilot"],"skills":{"Drive":1}}}})).await;
    assert_eq!(code, StatusCode::OK);
    let (code, launch) = post(
        &state,
        "/chats",
        json!({"ruleset_id":FATE,"story_id":sid,"character_id":body(&hero)["character"]["id"]}),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{}", String::from_utf8_lossy(&launch));
    let fate = body(&launch)["state"]["fate"].clone();
    assert_eq!(fate["player_character"]["name"], "Kit");
    assert_eq!(fate["facts"][0]["subject"], "dock_watch");
    let story_pc = json!({"name":"Rin","aspects":["Sounder"],"skills":{"Notice":1}});
    let url = format!("/stories/{sid}");
    for (sheet, present) in [
        (story_pc.clone(), true),
        (Value::Null, false),
        (story_pc, true),
    ] {
        let (status, response) =
            post(&state, &url, json!({"seed":{"player_character":sheet}})).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&response)
        );
        let (status, response) =
            post(&state, "/chats", json!({"ruleset_id":FATE,"story_id":sid})).await;
        if present {
            assert_eq!(
                status,
                StatusCode::OK,
                "{}",
                String::from_utf8_lossy(&response)
            );
            assert_eq!(
                body(&response)["state"]["fate"]["player_character"]["name"],
                "Rin"
            );
        } else {
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
    }
}
