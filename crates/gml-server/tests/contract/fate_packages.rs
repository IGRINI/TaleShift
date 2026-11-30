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
