use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::atlas::{SiteKind, WorldAtlas};
use gml_world::{Place, World, WorldSpec};
use serde_json::{json, Value};

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn campaign() -> World {
    World::from_worldgen(&WorldSpec::from_seed("12345"))
}

#[tokio::test]
async fn atlas_learning_hidden_preparation_room_entry_and_restore() {
    let atlas = WorldAtlas::generate(3, Default::default()).unwrap();
    let dungeon = atlas
        .sites
        .iter()
        .find(|s| s.kind == SiteKind::Dungeon)
        .unwrap()
        .clone();
    let mut world = campaign();
    world.install_atlas(atlas.clone());
    let factory: ClientFactory = Arc::new(client);
    let mut session = Session::with_world(client(), world, factory.clone());
    let start = session.world.world_canon.player_place_id.clone();
    let starter = session
        .world
        .world_canon
        .atlas_site_for_place(&start)
        .unwrap();
    assert!(starter.buildings.iter().any(|b| b == "forge"));
    let original_routes = session.world.world_canon.exits_from(&start).len();
    let (_, lookup) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"inspect","place_id":dungeon.place_id}),
    )
    .await;
    assert!(lookup.model.contains(&dungeon.name));
    assert!(!lookup.full.contains(&dungeon.name));
    let known = session.world.world_canon.atlas_discovery.clone();
    run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"learn","source":"map","hexes":[dungeon.hex()],"site_ids":["bad_id"]}),
    )
    .await;
    assert_eq!(session.world.world_canon.atlas_discovery, known);
    run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"learn","source":"map","hexes":[dungeon.hex()]}),
    )
    .await;
    let seen = atlas.view(&session.world.world_canon.atlas_discovery, true, true);
    assert!(seen.tiles.iter().any(|t| t.hex() == dungeon.hex()));
    assert!(!seen.sites.iter().any(|s| s.place_id == dungeon.place_id));

    let room_request = json!({"purpose":"room","request":"Prepare the hidden landing.",
        "target_place_id":"landing","parent_place_id":dungeon.place_id});
    let (events, result) = run_tool_collect(&mut session, "generate_location", &room_request).await;
    assert!(
        result.model.contains("Generator prepared"),
        "{}",
        result.model
    );
    assert_eq!(result.full, "World map");
    for event in events {
        assert!(!event.data.to_string().contains(&dungeon.place_id));
    }
    let canon = &session.world.world_canon;
    assert_eq!(canon.player_place_id, start);
    assert_eq!(canon.exits_from(&start).len(), original_routes);
    assert_eq!(canon.place("landing").unwrap().parent, dungeon.place_id);
    assert!(canon
        .exits_from(&dungeon.place_id)
        .iter()
        .any(|t| t.to_place == "landing"));
    assert!(!canon
        .atlas_discovery
        .known_sites
        .contains(&dungeon.place_id));
    let (events, debug) = run_tool_collect(&mut session, "world_debug", &json!({})).await;
    assert!(!debug.full.contains(&dungeon.place_id));
    assert!(!events.iter().any(|event| event.data.to_string().contains(&dungeon.place_id)));
    let (_, result) = run_tool_collect(&mut session, "generate_location",
        &json!({"purpose":"dungeon_point","request":"Prepare the exterior.","target_place_id":dungeon.place_id})).await;
    assert!(result.model.contains(&dungeon.name));
    assert_eq!(
        session
            .world
            .world_canon
            .place(&dungeon.place_id)
            .unwrap()
            .name,
        dungeon.name
    );
    assert_eq!(
        session.world.world_canon.exits_from(&start).len(),
        original_routes
    );

    let (_, result) = run_tool_collect(&mut session, "relocate_player",
        &json!({"destination_place_id":"landing","elapsed_minutes":1,"reason":"The portal opens onto the landing."})).await;
    let returned: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(returned["ok"], true, "{returned}");
    let canon = &session.world.world_canon;
    assert!(canon
        .atlas_discovery
        .known_sites
        .contains(&dungeon.place_id));
    assert!(canon.atlas_discovery.visited_tiles.contains(&dungeon.hex()));
    assert_eq!(canon.atlas_hex_for_place("landing"), Some(dungeon.hex()));
    let restored = Session::from_payload(&session.to_payload(), client(), factory).unwrap();
    assert_eq!(
        restored.world.world_canon.atlas_discovery,
        canon.atlas_discovery
    );
    assert_eq!(restored.world.world_canon.atlas.as_ref(), Some(&atlas));
}

#[test]
fn legacy_atlas_preserves_town_and_repeated_install_preserves_discovery() {
    let atlas = WorldAtlas::generate(55, Default::default()).unwrap();
    let mut world = campaign();
    let towns = world.world_canon.settlements.clone();
    world.restore_legacy_atlas(atlas.clone());
    assert_eq!(towns, world.world_canon.settlements);
    assert!(world.world_canon.atlas_discovery.known_sites.is_empty());
    let id = &atlas.sites[0].place_id;
    world.world_canon.atlas_discovery.learn_site(&atlas, id);
    world.install_atlas(atlas.clone());
    assert!(world.world_canon.atlas_discovery.known_sites.contains(id));
}

#[tokio::test]
async fn locating_unmapped_camp_records_visited_terrain_without_revealing_dungeon() {
    let atlas = WorldAtlas::generate(11, Default::default()).unwrap();
    let dungeon = atlas
        .sites
        .iter()
        .find(|s| s.kind == SiteKind::Dungeon)
        .unwrap()
        .clone();
    let mut world = campaign();
    world.install_atlas(atlas.clone());
    let mut camp = Place {
        place_id: "camp".into(),
        name: "Camp".into(),
        ..Default::default()
    };
    camp.mark_visited();
    world.world_canon.insert_place(camp);
    let mut session = Session::with_world(client(), world, Arc::new(client));
    let inspect = json!({"op":"inspect","place_id":"camp"});
    let (_, reply) = run_tool_collect(&mut session, "world_atlas", &inspect).await;
    let unmapped: Value = serde_json::from_str(&reply.model).unwrap();
    assert_eq!(unmapped["place_id"], "camp");
    assert_eq!(unmapped["name"], "Camp");
    assert!(unmapped["hex"].is_null());
    let (_, unknown) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"inspect","place_id":"missing_place"}),
    ).await;
    assert!(unknown.model.contains("invalid_atlas_action"));
    let (_, reply) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"locate","place_id":"camp","center":dungeon.hex()}),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(&reply.model).unwrap()["ok"],
        true
    );
    let (_, reply) = run_tool_collect(&mut session, "world_atlas", &inspect).await;
    let located: Value = serde_json::from_str(&reply.model).unwrap();
    assert_eq!(located["hex"], json!(dungeon.hex()));
    assert!(located["geography"].is_object());
    assert!(located["site"].is_null());
    assert!(!reply.model.contains(&dungeon.place_id));
    let canon = &session.world.world_canon;
    assert_eq!(canon.atlas_hex_for_place("camp"), Some(dungeon.hex()));
    assert!(canon.atlas_discovery.visited_tiles.contains(&dungeon.hex()));
    assert!(!canon
        .atlas_discovery
        .known_sites
        .contains(&dungeon.place_id));
}
