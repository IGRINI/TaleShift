use super::*;
use gml_types::ParsedCall;

async fn create(state: &AppState) -> String {
    let (_, response) = post(
        state,
        "/chats",
        json!({"ruleset_id":"narrative_v1","story_id":"narrative-ferry","activate":true}),
    )
    .await;
    serde_json::from_slice::<Value>(&response).unwrap()["chat"]["id"]
        .as_str()
        .unwrap()
        .into()
}

#[tokio::test]
async fn separate_planner_gets_one_species_not_history_and_caches_a_valid_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let id = bestiary_encounters::hunting_campaign(&state).await;
    let (status, _) = post(
        &state,
        "/settings",
        json!({"loot_enabled":true,"loot_reasoning_effort":"low"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let name = gml_world::bestiary::starter_pack().creatures.remove(0).name;
    spy.lock().unwrap().loot_reply=Some(json!({"options":[{"material":"hide","name":"Deer hide","details":"One pelt","quantity":1,"evidence":name}]}).as_object().unwrap().clone());
    let mut rt = state.store.load_chat("shared", &id).unwrap();
    let law = "Guaranteed trophies";
    rt.session
        .world
        .world_canon
        .world_lore
        .world_laws
        .push(law.into());
    state.store.save_owned(rt).unwrap();
    let calls = [
        (
            "bestiary",
            json!({"op":"spawn","instances":[{"id":"doe1","template_id":"deer"},{"id":"doe2","template_id":"deer"}]}),
        ),
        (
            "bestiary",
            json!({"op":"defeat","id":"doe1","loot":{"world_drop":{"rule":law,"species_chance_percent":100}}}),
        ),
        (
            "bestiary",
            json!({"op":"defeat","id":"doe2","loot":{"world_drop":{"rule":law,"species_chance_percent":100}}}),
        ),
        ("take_item", json!({"item_id":"loot_doe1_1"})),
        (
            "economy",
            json!({"op":"sell","id":"loot_doe1_1","request_id":"sell-once"}),
        ),
    ];
    for (i, (tool, args)) in calls.into_iter().enumerate() {
        spy.lock()
            .unwrap()
            .scripted_calls
            .push_back(ParsedCall::new(
                tool,
                args.as_object().unwrap().clone(),
                format!("economy-{i}"),
            ));
        let (_, events) =
            post_turn_request(&state, "private test action", Some(&format!("t{i}"))).await;
        assert_successful_done(&events);
        if i == 0 {
            bestiary_encounters::take_out(&state, &id, &["doe1", "doe2"]);
        }
        if i == 3 {
            let rt = state.store.load_chat("shared", &id).unwrap();
            assert_eq!(
                rt.session.world.goods_view()[0]["source"]["creature_id"],
                "doe1"
            );
        }
    }
    let rt = state.store.load_chat("shared", &id).unwrap();
    let w = &rt.session.world;
    assert_eq!(w.economy.plans.len(), 1);
    assert_eq!(w.economy.items.len(), 1);
    assert_eq!(
        w.economy.items["loot_doe2_1"]
            .source
            .as_ref()
            .unwrap()
            .creature_id,
        "doe2"
    );
    assert!(w.goods_view().as_array().unwrap().is_empty());
    let data = spy.lock().unwrap();
    assert_eq!(data.loot_requests.len(), 1);
    assert_eq!(data.effort, "low");
    assert!(!data.loot_requests[0]
        .to_string()
        .contains("private test action"));
    assert!(data.tools.iter().any(|t| t.to_string().contains("economy")));
}

async fn register(state: &AppState, path: &str, request: Value) -> (StatusCode, Value) {
    let response = build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("host", "127.0.0.1:8001")
                .header("content-type", "application/json")
                .extension(axum::extract::ConnectInfo(
                    "127.0.0.1:8090".parse::<std::net::SocketAddr>().unwrap(),
                ))
                .body(Body::from(serde_json::to_vec(&request).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let data = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&data).unwrap())
}

#[tokio::test]
async fn preview_and_partial_registration_leave_ammunition_names_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create(&state).await;
    let mut rt = state.store.load_chat("shared", &id).unwrap();
    let inventory = vec!["Bolts × 3".to_owned()];
    rt.session.world.player_character.inventory = inventory.clone();
    state.store.save_owned(rt).unwrap();
    let path = format!("/chats/{id}/economy/register");
    let item = json!({"name":"Bolts × 3","spec":{"kind":"bolt","material":"wood","quantity":3}});
    for (body, status) in [
        (
            json!({"turn_count":0,"items":[item],"preview":true}),
            StatusCode::OK,
        ),
        (
            json!({"turn_count":0,"items":[item,item]}),
            StatusCode::CONFLICT,
        ),
    ] {
        assert_eq!(register(&state, &path, body).await.0, status);
        let cached = state
            .store
            .with_runtime("shared", &id, |rt| {
                rt.session.world.player_character.inventory.clone()
            })
            .unwrap()
            .unwrap();
        assert_eq!(cached, inventory);
    }
    let body = json!({"turn_count":0,"items":[item]});
    assert_eq!(register(&state, &path, body).await.0, StatusCode::OK);
}

#[tokio::test]
async fn registering_existing_goods_preserves_the_saved_game_and_rejects_stale_or_partial_batches()
{
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let id = create(&state).await;
    let mut rt = state.store.load_chat("shared", &id).unwrap();
    let turn = rt.turn_count;
    let original = vec!["Sword — from home".to_string(), "Key".to_string()];
    rt.session.world.player_character.inventory = original.clone();
    let purse = rt.session.world.player_character.wallet;
    state.store.save_owned(rt).unwrap();
    let path = format!("/chats/{id}/economy/register");
    let row =
        json!({"name":"Sword","spec":{"kind":"short_sword","material":"steel","wear":"worn"}});
    let body = json!({"turn_count":turn,"items":[row]});
    assert_eq!(
        post(&state, &path, body.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    for invalid in [
        json!({"turn_count":turn+1,"items":[row]}),
        json!({"turn_count":turn,"items":[row,row]}),
    ] {
        assert_eq!(
            register(&state, &path, invalid).await.0,
            StatusCode::CONFLICT
        );
    }
    let mut preview = body.clone();
    preview["preview"] = json!(true);
    let (code, quote) = register(&state, &path, preview).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(quote["items"][0]["estimate"]["buy_bronze"], 40);
    assert!(state
        .store
        .load_chat("shared", &id)
        .unwrap()
        .session
        .world
        .economy
        .is_empty());
    assert_eq!(
        register(&state, &path, body.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(register(&state, &path, body).await.0, StatusCode::CONFLICT);
    let restored = state.store.load_chat("shared", &id).unwrap();
    assert_eq!(restored.turn_count, turn);
    assert_eq!(restored.session.world.player_character.inventory, original);
    assert_eq!(restored.session.world.player_character.wallet, purse);
    assert_eq!(restored.session.world.goods_view()[0]["id"], "good_1");
    let (_, catalog) = get(&state, "/economy/catalog").await;
    assert_eq!(
        serde_json::from_slice::<Value>(&catalog).unwrap()["materials"]
            .as_array()
            .unwrap()
            .len(),
        100
    );
    let (code, price) = post(&state, "/economy/quote", row["spec"].clone()).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&price).unwrap()["estimate"]["buy_bronze"],
        40
    );
}
