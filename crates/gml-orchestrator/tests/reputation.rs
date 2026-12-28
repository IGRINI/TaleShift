use std::sync::Arc;

use gml_agents::{gm_stream_request, GmRequestPolicy};
use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::{atlas::WorldAtlas, World};
use serde_json::{json, Value};

fn factory() -> ClientFactory {
    Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>)
}

fn session(narrative: bool) -> Session {
    let seed = json!({
        "player_character":{"name":"Lark"},
        "scene":{"title":"Market","location_id":"market","present_npcs":["clerk","visitor"]},
        "npcs":[{"id":"clerk","name":"Bell","role":"clerk"},{"id":"visitor","name":"Lee","role":"guest"}]
    });
    let mut world = World::from_seed_with_dice_seed(&seed, 9);
    if narrative {
        world.activate_narrative(&seed).unwrap();
    }
    world.install_atlas(WorldAtlas::generate(42, Default::default()).unwrap());
    Session::with_world(factory()(), world, factory())
}

#[tokio::test]
async fn both_rulesets_expose_reputation_and_only_pass_faction_reports_to_their_members() {
    for narrative in [false, true] {
        let mut s = session(narrative);
        let (_, tools) = gm_stream_request(
            s.client.as_ref(),
            &s.world,
            &[],
            "",
            None,
            false,
            GmRequestPolicy::default(),
        );
        let schema = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == "reputation")
            .unwrap();
        assert!(schema["function"]["parameters"]["properties"]["op"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("deed")));
        let (events, result) = run_tool_collect(
            &mut s,
            "reputation",
            &json!({"op":"register","name":"Lantern Guild"}),
        )
        .await;
        let faction: Value = serde_json::from_str(&result.model).unwrap();
        assert_eq!(faction["name"], "Lantern Guild");
        assert!(events.iter().any(|e| e.kind == "state_sync"
            && e.data["state"]["reputation"]["factions"][0]["id"] == faction["id"]));
        run_tool_collect(
            &mut s,
            "reputation",
            &json!({"op":"join","npc_id":"clerk","faction_id":faction["id"]}),
        )
        .await;
        let act = json!({"op":"deed","event_id":"ledger","reason":"Returned the blue ledger","public":false,"impact":"feat","faction_id":faction["id"]});
        let (_, result) = run_tool_collect(&mut s, "reputation", &act).await;
        assert!(!result.full.contains("blue ledger") && result.model.contains("blue ledger"));
        let saved = s.to_payload();
        let mut s = Session::from_payload(&saved, factory()(), factory()).unwrap();
        let (retry, _) = run_tool_collect(&mut s, "reputation", &act).await;
        assert!(!retry.iter().any(|e| e.kind == "state_sync"));
        assert_eq!(
            s.to_payload()["world"]["world_canon"]["reputation"],
            saved["world"]["world_canon"]["reputation"]
        );
        for id in ["clerk", "visitor"] {
            let (_, reply) = run_tool_collect(
                &mut s,
                "ask_npc",
                &json!({"npc_id":id,"situation":"The visitor introduces herself as Lark."}),
            )
            .await;
            assert!(s.pending.contains_key(id), "{}", reply.model);
            let request = &s.pending[id].user_message.as_ref().unwrap()["content"]
                .as_str()
                .unwrap();
            assert_eq!(request.contains("blue ledger"), id == "clerk");
            assert_eq!(request.contains("second-hand accounts"), id == "clerk");
        }
        let (_, inspect) = run_tool_collect(&mut s, "reputation", &json!({"op":"inspect"})).await;
        assert!(!inspect.full.contains("clerk"));
        assert!(inspect.model.contains("clerk"));
        assert_eq!(
            s.world.player_reputation().unwrap()["factions"][0]["standing"],
            20
        );
    }
}

#[tokio::test]
async fn generated_npcs_require_an_existing_faction_before_spending_a_generation() {
    let mut s = session(false);
    let mut input =
        json!({"request":"An archivist of the order","role":"archivist","faction_id":"unknown"});
    let (_, reply) = run_tool_collect(&mut s, "generate_npc", &input).await;
    assert!(reply.model.contains("unknown_faction"));
    assert!(s.character_generator_client.is_none());
    let f = s
        .world
        .reputation_action(&json!({"op":"register","name":"Illuminators"}))
        .unwrap();
    input["faction_id"] = f["id"].clone();
    let (_, reply) = run_tool_collect(&mut s, "generate_npc", &input).await;
    let payload: Value = serde_json::from_str(&reply.full).unwrap();
    assert_eq!(payload["committed"], true, "{payload}");
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    assert_eq!(s.world.world_canon.actors[id].faction_id, f["id"]);
    assert_eq!(
        s.world.npc_reputation(id).unwrap()["your_factions"][0]["name"],
        "Illuminators"
    );
    assert!(!reply.full.contains(f["id"].as_str().unwrap()));
}

#[test]
fn old_save_loads_rebuild_the_same_standing_and_a_rewind_has_no_future_credit() {
    let mut snapshot = session(true).to_payload();
    let dest = snapshot["world"]["world_canon"]["atlas"]["sites"][0]["place_id"].clone();
    let contract = json!({
        "id":"old","title":"Sentinel","description":"Lift the siege","giver":"Lantern Guild, on behalf of the city",
        "difficulty":"hard","reward":"Rope","destination_id":dest,"destination":"Gate",
        "objectives":[{"text":"Lift the siege","done":true}],"status":"completed","arrived":true
    });
    snapshot["world"]["quests"] = json!([contract]);
    let first = Session::from_payload(&snapshot, factory()(), factory()).unwrap();
    let data = first.world.player_reputation().unwrap();
    assert_eq!(data["factions"][0]["standing"], 10);
    assert_eq!(data["recent"][0]["fame_delta"], 10);
    let next = Session::from_payload(&first.to_payload(), factory()(), factory()).unwrap();
    assert_eq!(next.world.player_reputation().unwrap(), data);
    snapshot["world"]["quests"][0]["status"] = json!("active");
    let earlier = Session::from_payload(&snapshot, factory()(), factory()).unwrap();
    assert_eq!(
        earlier.world.player_reputation().unwrap()["factions"][0]["standing"],
        0
    );
    assert_eq!(
        earlier.world.player_reputation().unwrap()["recent"],
        json!([])
    );
}
