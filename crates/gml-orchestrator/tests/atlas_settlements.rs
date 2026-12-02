use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::atlas::WorldAtlas;
use gml_world::{World, WorldSpec};
use serde_json::json;

#[tokio::test]
async fn the_gm_can_find_a_port_and_send_its_canonical_shipyard_to_the_location_author() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let port = atlas
        .sites
        .iter()
        .find(|s| atlas.is_seaport(s))
        .unwrap()
        .clone();
    let mut world = World::from_worldgen(&WorldSpec::from_seed("port"));
    world.install_atlas(atlas);
    let factory: ClientFactory = Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>);
    let mut session = Session::with_world(factory(), world, factory);
    let (_, found) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({
            "op":"search", "query":"port", "center":port.hex()
        }),
    )
    .await;
    assert!(found.model.contains(&port.place_id));
    assert!(!found.full.contains(&port.place_id));
    let (_, details) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({
            "op":"inspect", "place_id":port.place_id
        }),
    )
    .await;
    assert!(details.model.contains("shipyard") && details.model.contains("\"sea_coast\":true"));
    let messages = gml_agents::location_generator_messages(
        &mut session.world,
        &json!({
            "purpose":"room", "request":"Author the shipwright's office.", "parent_place_id": port.place_id
        }),
        &[],
        &[],
    );
    let brief = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(
        brief.contains(&port.name) && brief.contains("shipyard") && brief.contains("Seaport: true")
    );
}
