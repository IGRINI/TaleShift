use super::*;

fn workshop(replies: Vec<Value>) -> (Session, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut generator = IdentityBackend::with_capture("npc-generator", seen.clone());
    generator.scripted_json = replies
        .into_iter()
        .map(|v| v.as_object().unwrap().clone())
        .collect();
    let seed = json!({"ruleset_id":"narrative_v1","scene":{"title":"Workshop"},"player_character":{"name":"Visitor"}});
    let mut world = World::from_seed(&seed);
    world.activate_narrative(&seed).unwrap();
    let mut session = Session::with_world(client(), world, factory());
    session.character_generator_client = Some(Arc::new(generator));
    (session, seen)
}

fn request() -> Value {
    json!({"request":"A smith greets the visitor","role":"smith","present":true})
}

#[tokio::test]
async fn generate_npc_flattens_ratings_and_allows_immediate_conversation() {
    let (mut session, seen) = workshop(vec![json!({
        "name":"Ari","role":"smith","narrative":{
            "abilities":{"int":{"score":16},"str":10},
            "skills":{"craft":{"rank":28,"stage":"expert","skill_type":"physical"},"trade":{"training":7}}
        }
    })]);
    session.last_player_action = "Enter the workshop and ask the smith about a commission.".into();
    let (_, location) = run_tool_collect(&mut session, "generate_location", &json!({
        "purpose":"room","request":"The smith's workroom","commit":true,"enter_after_commit":true
    })).await;
    let place: Value = serde_json::from_str(&location.full).unwrap();
    assert_eq!(place["applied"]["entered"], true, "{place}");
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(payload["committed"], true, "{payload}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(events.iter().all(|e| e.kind != "error"));
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    let snapshot = session.to_payload();
    let sheet = &snapshot["world"]["narrative"]["actors"][id];
    assert_eq!(sheet["abilities"]["int"], 16);
    assert_eq!(sheet["skills"], json!({"craft":28,"trade":7}));
    assert_eq!(sheet["skill_types"]["craft"], "physical");
    let (events, response) = run_tool_collect(
        &mut session,
        "ask_npc",
        &json!({"npc_id":id,"situation":"The visitor asks about a commission."}),
    )
    .await;
    assert!(
        events.iter().any(|e| e.kind == "npc_speech"),
        "{}",
        response.full
    );
}

#[tokio::test]
async fn generate_npc_repairs_only_the_rejected_sheet_once() {
    let (mut session, seen) = workshop(vec![
        json!({"name":"Ari","secret":"private draft","narrative":{"skills":{"craft":{"rank":5,"value":6}}}}),
        json!({"name":"Replacement","narrative":{"skills":{"craft":5}}}),
    ]);
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(payload["npc"]["name"], "Ari", "{payload}");
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    assert_eq!(session.world.npcs[id].secret, "private draft");
    assert_eq!(session.world.npcs.len(), 1);
    assert_eq!(session.character_generator_messages.len(), 2);
    assert!(events
        .iter()
        .all(|e| e.kind != "error" && !e.data.to_string().contains("private draft")));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let repair = seen[1].as_array().unwrap();
    assert!(repair.last().unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("narrative.skills.craft"));
    assert!(repair[repair.len() - 2]["content"]
        .as_str()
        .unwrap()
        .contains("Ari"));
}

#[tokio::test]
async fn generate_npc_bad_repair_leaves_the_roster_and_history_unchanged() {
    let (mut session, seen) = workshop(vec![
        json!({"name":"Ari","narrative":{"skills":{"craft":{"rank":71}}}}),
        json!({"narrative":{"skills":{"craft":{"stage":"expert"}}}}),
    ]);
    let before = session.to_payload();
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    assert!(
        result.model.contains("narrative.skills.craft"),
        "{}",
        result.model
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(events.iter().filter(|e| e.kind == "error").count(), 1);
    assert!(session.character_generator_messages.is_empty());
    let after = session.to_payload();
    for key in ["narrative", "npcs", "world_canon", "scene"] {
        assert_eq!(before["world"][key], after["world"][key]);
    }
}
