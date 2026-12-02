use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::{
    atlas::{default_biomes, Biome, WorldAtlas},
    World, WorldSpec,
};
use serde_json::json;

#[tokio::test]
async fn city_search_and_current_scene_expose_the_same_culture_to_the_gm() {
    let mut biomes = default_biomes();
    biomes
        .iter_mut()
        .find(|b| b.terrain == Biome::Forest)
        .unwrap()
        .name = "Леса эльфийской песни".into();
    let atlas = WorldAtlas::generate_with_biomes(42, Default::default(), biomes).unwrap();
    let mut world = World::from_worldgen(&WorldSpec::from_seed("map-factions"));
    world.install_atlas(atlas);
    let canon = &world.world_canon;
    let site = canon
        .atlas_site_for_place(&canon.player_place_id)
        .unwrap()
        .clone();
    let owner = canon
        .atlas
        .as_ref()
        .unwrap()
        .faction_for(&site)
        .unwrap()
        .clone();
    let snapshot = world.canon_world_context();
    assert!(snapshot.contains(&owner.name) && snapshot.contains(&owner.architecture));
    let factory: ClientFactory = Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>);
    let mut session = Session::with_world(factory(), world, factory);
    for args in [
        json!({"op":"search","query":owner.culture,"center":site.hex()}),
        json!({"op":"inspect","center":site.hex()}),
    ] {
        let (_, reply) = run_tool_collect(&mut session, "world_atlas", &args).await;
        assert!(reply.model.contains(&site.place_id) && reply.model.contains(&owner.architecture));
        assert!(!reply.full.contains(&owner.architecture));
    }
    let (_, woods) = run_tool_collect(
        &mut session,
        "world_atlas",
        &json!({"op":"search","query":"эльфийской"}),
    )
    .await;
    assert!(woods.model.contains("Леса эльфийской песни") && woods.model.contains("label_hex"));
}
