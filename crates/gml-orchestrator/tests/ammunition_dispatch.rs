use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, Session};
use gml_types::event_kind;
use gml_world::World;
use serde_json::json;

#[tokio::test]
async fn ammunition_expenses_sync_inventory_without_a_character_update_card() {
    let mut world = World::from_seed(&json!({"player_character":{"inventory":["Arrows"]}}));
    let lot = world
        .economy_action(&json!({
            "op":"appraise", "request_id":"register", "name":"Arrows",
            "spec":{"kind":"arrow","material":"wood","quantity":2}
        }))
        .unwrap();
    let client = Arc::new(MockClient::new());
    let mut session = Session::with_world(
        client,
        world,
        Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>),
    );
    let shot = json!({"op":"consume","id":lot["item"]["id"],"request_id":"shot"});
    let (events, _) = run_tool_collect(&mut session, "economy", &shot).await;
    assert!(events
        .iter()
        .all(|event| event.kind != event_kind::PLAYER_CHARACTER_UPDATE));
    let sync = events
        .iter()
        .find(|event| event.kind == event_kind::STATE_SYNC)
        .unwrap();
    assert_eq!(
        sync.data
            .pointer("/state/player_character/goods/0/spec/quantity")
            .unwrap(),
        1
    );
    let (retry, _) = run_tool_collect(&mut session, "economy", &shot).await;
    assert!(retry
        .iter()
        .all(|event| event.kind != event_kind::STATE_SYNC));
}
