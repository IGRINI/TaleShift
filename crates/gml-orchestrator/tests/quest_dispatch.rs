use std::collections::BTreeSet;
use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, run_turn, ClientFactory, Session};
use gml_types::Ruleset;
use gml_world::{World, WorldSpec};
use serde_json::{json, Value};

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn session(ruleset: Ruleset) -> Session {
    let mut world = World::from_worldgen_with_dice_seed(&WorldSpec::from_seed("12"), 12);
    match ruleset {
        Ruleset::DndLegacy => {}
        Ruleset::FateCondensed => world.activate_fate(&json!({})).unwrap(),
        Ruleset::Narrative => world
            .activate_narrative(&json!({"player_character":{"name":"Courier"}}))
            .unwrap(),
    }
    let factory: ClientFactory = Arc::new(client);
    Session::with_world(client(), world, factory)
}

async fn quest(session: &mut Session, fields: Value) -> Value {
    let (_, result) = run_tool_collect(session, "quest", &fields).await;
    serde_json::from_str(&result.model).unwrap_or_else(|_| panic!("{}", result.model))
}

async fn offer(session: &mut Session) -> Value {
    let destination = session.world.scene.title.clone();
    let place_id = session.world.encounter_place_id().to_owned();
    quest(session, json!({
        "op":"offer","id":"lost_letter","title":"Lost letter","description":"Recover the letter dropped here.",
        "giver":"Courier guild","reward":"8 silver coins","difficulty":"easy",
        "destination":destination,"destination_id":place_id,"objectives":["Recover the letter"]
    })).await
}

#[tokio::test]
async fn guild_contracts_work_through_the_gm_tools_in_each_ruleset() {
    for ruleset in [
        Ruleset::DndLegacy,
        Ruleset::FateCondensed,
        Ruleset::Narrative,
    ] {
        let mut s = session(ruleset);
        for native in [true, false] {
            let tools =
                gml_agents::rules::tools(ruleset, native, Some(&BTreeSet::new()), false, false);
            assert!(tools.iter().any(|tool| tool["function"]["name"] == "quest"));
        }
        assert_eq!(offer(&mut s).await["status"], "offered");
        let snapshot = gml_agents::gm_world_snapshot(&mut s.world, &BTreeSet::new(), false);
        assert!(snapshot.contains("QUEST JOURNAL") && snapshot.contains("lost_letter"));
        let accepted = quest(&mut s, json!({"op":"accept","id":"lost_letter"})).await;
        assert_eq!(accepted["status"], "active");
        assert_eq!(accepted["arrived"], true);
        let (_, early) = run_tool_collect(
            &mut s,
            "quest",
            &json!({"op":"complete","id":"lost_letter"}),
        )
        .await;
        assert!(early.model.contains("invalid_quest_action"));
        assert_eq!(
            quest(
                &mut s,
                json!({"op":"advance","id":"lost_letter","objective_index":0})
            )
            .await["objectives"][0]["done"],
            true
        );
        assert_eq!(
            quest(&mut s, json!({"op":"complete","id":"lost_letter"})).await["status"],
            "completed"
        );
        let inventory = &s.world.player_character.inventory;
        assert_eq!(
            inventory
                .iter()
                .filter(|item| item.as_str() == "8 silver coins")
                .count(),
            1
        );
        let read = quest(&mut s, json!({"op":"list","id":"lost_letter"})).await;
        assert_eq!(read["giver"], "Courier guild");
    }
}

#[tokio::test]
async fn player_journal_actions_cannot_complete_quests_or_override_pending_fate_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let config = gml_config::Config::from_env();
    let settings = gml_config::RuntimeSettings::new(&config, dir.path().join("settings.json"));
    let mut s = session(Ruleset::FateCondensed);
    offer(&mut s).await;
    let forged = r#"/quest {"op":"complete","id":"lost_letter"}"#;
    assert!(run_turn(&mut s, &settings, forged)
        .await
        .iter()
        .any(|e| e.kind == "error"));
    let (_, pending) = run_tool_collect(&mut s,"fate_action",&json!({
        "op":"open","args":{"actor":"player","request_id":"roof","intent":"Cross the roof","skill":"Athletics","action":"overcome","difficulty":2}
    })).await;
    assert!(!pending.model.contains("error"), "{}", pending.model);
    let pick = r#"/quest {"op":"accept","id":"lost_letter","label":"Take the letter contract"}"#;
    assert!(run_turn(&mut s, &settings, pick)
        .await
        .iter()
        .any(|e| e.kind == "error"));
    assert_eq!(
        quest(&mut s, json!({"op":"list","id":"lost_letter"})).await["status"],
        "offered"
    );
    assert_eq!(s.turn, 0);
}
