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
    let architecture = atlas.faction_for(&port).unwrap().architecture.clone();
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
    assert!(brief.contains(&architecture));
}

#[test]
fn the_route_author_receives_both_mapped_endpoints_and_the_actual_road_distance() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let (a, b, km) = atlas
        .sites
        .iter()
        .find_map(|start| {
            let distances = atlas.road_distances_from(start.hex());
            atlas.sites.iter().find_map(|end| {
                let km = *distances.get(&end.hex())?;
                let direct = u32::from(start.hex().distance(end.hex()))
                    * u32::from(atlas.settings.km_per_hex);
                (atlas.faction_for(end).is_some() && km > direct)
                    .then(|| (start.clone(), end.clone(), km))
            })
        })
        .unwrap();
    let faction = json!(atlas.faction_for(&b));
    let distances = atlas.road_distances_from(a.hex());
    let disconnected = atlas
        .sites
        .iter()
        .find(|s| !distances.contains_key(&s.hex()))
        .unwrap()
        .place_id
        .clone();
    let mut world = World::from_worldgen(&WorldSpec::from_seed("road"));
    world.install_atlas(atlas);
    let mut route = |request| {
        let messages = gml_agents::location_generator_messages(&mut world, &request, &[], &[]);
        let brief = messages.last().unwrap()["content"].as_str().unwrap();
        let (_, endpoints) = brief.split_once("\nMapped travel endpoints\n").unwrap();
        let (json, _) = endpoints.split_once("\n\n## Entity Refs").unwrap();
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    };
    for request in [
        json!({"purpose":"travel_route", "origin":{"place_id":a.place_id}, "destination":{"place_id":b.place_id}}),
        json!({"purpose":"passage", "entry_from_place_id":a.place_id, "target_place_id":b.place_id}),
    ] {
        let mapped = route(request);
        assert_eq!(mapped["origin"]["hex"], json!(a.hex()));
        assert_eq!(mapped["destination"]["hex"], json!(b.hex()));
        assert_eq!(mapped["destination"]["settlement_faction"], faction);
        assert_eq!(mapped["origin"]["geography"]["road"], true);
        assert_eq!(mapped["road_distance_km"], km);
        assert!(mapped["direct_hex_km"].as_u64().unwrap() < u64::from(km));
    }
    let off_network = route(json!({
        "purpose":"travel_route", "origin":{"place_id":a.place_id}, "destination":{"place_id":disconnected},
    }));
    assert!(off_network["road_distance_km"].is_null());
}
