use gml_agents::{gm_stream_request, GmRequestPolicy};
use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::{atlas::WorldAtlas, World};
use serde_json::{json, Value};
use std::sync::Arc;

fn clients() -> ClientFactory {
    Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>)
}

fn court(narrative: bool) -> Session {
    let seed =
        json!({"scene":{"title":"Court","location_id":"court"},"player_character":{"name":"Wren"}});
    let mut world = World::from_seed_with_dice_seed(&seed, 50);
    if narrative {
        world.activate_narrative(&seed).unwrap();
    }
    let mut atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    atlas.factions[0].name = "Kingdom of Eryn".into();
    let seat = atlas
        .sites
        .iter()
        .find(|s| s.faction_id.as_ref() == Some(&atlas.factions[0].id))
        .unwrap()
        .place_id
        .clone();
    world.install_story_atlas(atlas, Some(&seat)).unwrap();
    Session::with_world(clients()(), world, clients())
}

async fn political(s: &mut Session, input: Value) -> Value {
    let (_, response) = run_tool_collect(s, "politics", &input).await;
    assert_eq!(response.full, "Politics");
    serde_json::from_str(&response.model).unwrap_or_else(|_| panic!("{}", response.model))
}

#[tokio::test]
async fn political_tools_and_map_have_one_source_of_truth_through_save_and_rewind() {
    for narrative in [false, true] {
        let mut s = court(narrative);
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
            .find(|t| t["function"]["name"] == "politics")
            .unwrap();
        assert!(schema["function"]["parameters"]["properties"]["op"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("coup")));
        let state = s.world.world_canon.current_state().unwrap().id.clone();
        let view = political(&mut s, json!({"op":"inspect","args":{"state_id":state}})).await;
        let g = &view["governments"][0];
        let heir = g["heirs"][0].clone();
        assert_eq!(g["form"], "monarchy");
        let before = s.to_payload();
        let (_, reply) = run_tool_collect(
            &mut s,
            "generate_npc",
            &json!({
                "political_id":heir, "role":"heir","request":"Receive the heir"
            }),
        )
        .await;
        let card: Value = serde_json::from_str(&reply.full).unwrap();
        assert_eq!(card["committed"], true, "{card}");
        let heir_npc = card["npc"]["npc_id"].as_str().unwrap();
        let scheduled = json!({"op":"coup","request_id":"palace","delay_days":1,"reason":"Secret correspondence","args":{"state_id":state,"person_id":heir}});
        let (events, result) = run_tool_collect(&mut s, "politics", &scheduled).await;
        assert!(result.model.contains("scheduled") && !result.full.contains("correspondence"));
        assert!(!events
            .iter()
            .any(|e| e.data.to_string().contains("correspondence")));
        let saved = s.to_payload();
        let mut restored = Session::from_payload(&saved, clients()(), clients()).unwrap();
        let (events, _) = run_tool_collect(
            &mut restored,
            "advance_time",
            &json!({"minutes":1440,"reason":"Study"}),
        )
        .await;
        assert!(events.iter().any(|e| e.kind == "state_sync"
            && e.data["state"]["politics"]["governments"][0]["ruler_id"] == heir));
        let after = restored.world.player_politics().unwrap();
        assert_eq!(after["governments"][0]["ruler_id"], heir);
        let crown_title = if restored.world.world_canon.content_locale.is_russian() {
            "Монарх"
        } else {
            "Monarch"
        };
        assert_eq!(restored.world.npcs[heir_npc].role, crown_title);
        assert_eq!(restored.world.world_canon.actors[heir_npc].role, crown_title);
        assert!(!after.to_string().contains("correspondence"));
        let earlier = Session::from_payload(&before, clients()(), clients()).unwrap();
        assert_eq!(
            earlier.world.player_politics().unwrap()["governments"][0]["ruler_id"],
            g["ruler_id"]
        );
    }
}

#[tokio::test]
async fn a_ruler_can_be_played_once_through_the_npc_pipeline_and_their_death_reaches_the_throne() {
    let mut s = court(false);
    let known = s.world.player_politics().unwrap();
    let ruler = known["governments"][0]["ruler_id"].as_str().unwrap();
    let heir = known["governments"][0]["heirs"][0].clone();
    let identity = s.world.world_canon.political_identity(ruler).unwrap();
    let request =
        json!({"request":"An audience with the monarch","role":"monarch","political_id":ruler});
    let (_, response) = run_tool_collect(&mut s, "generate_npc", &request).await;
    let payload: Value = serde_json::from_str(&response.full).unwrap();
    assert_eq!(payload["committed"], true, "{payload}");
    assert_eq!(payload["npc"]["name"], identity["name"]);
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    let count = s.world.npcs.len();
    let (_, duplicate) = run_tool_collect(&mut s, "generate_npc", &request).await;
    assert!(duplicate.model.contains("invalid_political_identity"));
    assert_eq!(s.world.npcs.len(), count);
    let house = identity["house_id"].as_str().unwrap();
    let (_,deed)=run_tool_collect(&mut s,"reputation",&json!({
        "op":"deed","event_id":"aid","faction_id":house,"public":false,"impact":"feat","reason":"Saved the family seal"
    })).await;
    assert!(deed.model.contains("Saved the family seal"));
    run_tool_collect(
        &mut s,
        "ask_npc",
        &json!({"npc_id":id,"situation":"The visitor introduces herself."}),
    )
    .await;
    let input = s.pending[id].user_message.as_ref().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(
        input.contains(identity["house"].as_str().unwrap())
            && input.contains("Saved the family seal")
    );
    s.commit_turn();
    let snapshot = s.to_payload();
    let mut restored = Session::from_payload(&snapshot, clients()(), clients()).unwrap();
    assert!(restored
        .world
        .world_canon
        .political_identity(ruler)
        .is_err());
    restored
        .world
        .update_npc_character(id, &json!({"life_status":"dead"}), "Death witnessed")
        .unwrap();
    assert_eq!(
        restored.world.player_politics().unwrap()["governments"][0]["ruler_id"],
        heir
    );
}
