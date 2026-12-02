use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_types::Ruleset;
use gml_world::{MersenneTwister, World};
use serde_json::json;

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn factory() -> ClientFactory {
    Arc::new(client)
}

#[tokio::test]
async fn fate_dispatch_preserves_a_player_owned_roll_across_save_and_rejects_legacy_tools() {
    let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(42));
    world.activate_fate(&json!({})).unwrap();
    let mut session = Session::with_world(client(), world, factory());
    let (_, result) = run_tool_collect(
        &mut session,
        "fate_action",
        &json!({
            "op":"open","args":{"actor":"player","request_id":"roof","intent":"Cross the roof",
                "skill":"Athletics","action":"overcome","difficulty":2}
        }),
    )
    .await;
    assert!(!result.model.contains("error"), "{}", result.model);
    let visible = session.world.player_state_export();
    let id = visible["fate"]["pending"]["id"].as_str().unwrap();
    assert_eq!(
        visible["fate"]["pending"]["dice"].as_array().unwrap().len(),
        4
    );
    let payload = session.to_payload();
    let mut loaded = Session::from_payload(&payload, client(), factory()).unwrap();
    assert_eq!(loaded.world.ruleset(), Ruleset::FateCondensed);
    assert_eq!(visible["fate"], loaded.world.player_state_export()["fate"]);
    for (name, args) in [
        ("cast_spell", json!({"name":"Fire"})),
        (
            "invoke_loaded_tool",
            json!({"name":"roll_dice","arguments":{}}),
        ),
    ] {
        let (_, reject) = run_tool_collect(&mut loaded, name, &args).await;
        assert!(reject.model.contains("wrong_ruleset"), "{}", reject.model);
    }
    let (events, dialogue) = run_tool_collect(
        &mut loaded,
        "ask_npc",
        &json!({"npc_id":"guide","situation":"Explain the outcome"}),
    ).await;
    assert!(dialogue.model.contains("pending_decision"));
    assert!(dialogue.model.contains("fate_action inspect"));
    assert!(!events.iter().any(|event| event.kind == "npc_start"));
    let (_, premature) = run_tool_collect(&mut loaded, "fate_action", &json!({
        "op":"record_fact","args":{"subject":"player","key":"jump","text":"Crossed the roof","request_id":"early"}
    })).await;
    assert!(premature.model.contains("pending_decision"));
    let (_, reject) = run_tool_collect(
        &mut loaded,
        "fate_action",
        &json!({
            "op":"conclude","args":{"check_id":id,"request_id":"bypass"}
        }),
    )
    .await;
    assert!(reject.full.contains("player_decision_required"));
    let tools = gml_agents::rules::tools(Ruleset::FateCondensed, true, None, true, false);
    assert!(tools.iter().any(|t| t["function"]["name"] == "fate_action"));
    assert!(!tools.iter().any(|t| t["function"]["name"] == "cast_spell"));
    let mut malformed = payload;
    malformed["world"]["ruleset_id"] = json!("future");
    assert!(Session::from_payload(&malformed, client(), factory()).is_err());
}

#[tokio::test]
async fn ask_npc_during_a_mechanical_decision_only_records_the_npc_speech() {
    let dir = tempfile::tempdir().unwrap();
    let stories = gml_stories::StoryStore::new(dir.path().join("library")).unwrap();
    let mut world = World::from_seed_with_dice_seed(&stories.default_seed(), 42);
    world.activate_fate(&json!({})).unwrap();
    let mut session = Session::with_world(client(), world, factory());
    let config = gml_config::Config::from_env();
    let settings = gml_config::RuntimeSettings::new(&config, dir.path().join("settings.json"));
    let label = "Review the Fate sheet";
    let text = format!("/fate {}", json!({"op":"inspect","args":{},"label":label}));
    let events = gml_orchestrator::run_turn(&mut session, &settings, &text).await;
    assert!(
        events.iter().any(|e| e.kind == "npc_start"),
        "the GM must actually speak to an NPC"
    );
    assert!(
        session.events.iter().any(|e| e.actor == "borin"),
        "the NPC should still have witnesses and a response"
    );
    assert!(session.events.iter().all(|e| e.speech != label));
    assert!(!session.npc_history_text("borin", 20).contains(label));
}
