use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::{atlas::WorldAtlas, World};
use serde_json::json;

#[tokio::test]
async fn an_authored_origin_survives_reload_and_only_the_character_and_gm_learn_its_name() {
    let mut atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    atlas.sites[0]
        .notes
        .push("The harbor archive conceals a vault.".into());
    let origin = atlas.sites[0].clone();
    let mut world = World::from_seed(&json!({
        "npcs":[{"id":"sailor","name":"Rin","origin_site_id":origin.place_id},{"id":"porter","name":"Ari"}],
        "scene":{"title":"Quay","present_npcs":["sailor","porter"]}
    }));
    world.install_atlas(atlas);
    let factory: ClientFactory = Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>);
    let session = Session::with_world(factory(), world, factory.clone());
    let snapshot = session.to_payload();
    assert_eq!(
        snapshot["world"]["npcs"]["sailor"]["origin_site_id"],
        origin.place_id
    );
    assert!(snapshot["world"]["npcs"]["porter"]
        .get("origin_site_id")
        .is_none());
    let mut session = Session::from_payload(&snapshot, factory(), factory).unwrap();
    let sailor = session.world.npc_scene_slice("sailor");
    assert!(sailor.contains(&origin.name));
    assert!(!sailor.contains(&origin.notes[0]));
    assert!(!session
        .world
        .npc_scene_slice("porter")
        .contains(&origin.name));
    let (events, profile) = run_tool_collect(
        &mut session,
        "get_npc_profile",
        &json!({"npc_id":"sailor","preset":"identity"}),
    )
    .await;
    assert!(profile.model.contains(&origin.name) && profile.model.contains(&origin.place_id));
    assert!(!profile.full.contains(&origin.place_id) && !profile.model.contains(&origin.notes[0]));
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains(&origin.place_id)));
    let (_, invalid) = run_tool_collect(
        &mut session,
        "generate_npc",
        &json!({
            "request":"A merchant seeks passage.","role":"merchant","origin_site_id":"atlas_missing"
        }),
    )
    .await;
    assert!(invalid.model.contains("origin_site_id"));
    assert!(session.character_generator_client.is_none());
}
