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

#[test]
fn ground_travel_reveals_only_the_completed_path_and_portals_skip_the_gap() {
    use gml_world::atlas::AtlasHex;
    use gml_world::canon::{apply, Action, PassageDirectionality, ProposedAction, Transition};
    use std::collections::BTreeSet;

    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = atlas.start_hex();
    let end = AtlasHex {
        x: start.x + 10,
        y: start.y,
    };
    for (kind, risk) in [("path", "none"), ("path", "certain"), ("portal", "none")] {
        let mut world = campaign();
        world.restore_legacy_atlas(atlas.clone());
        let canon = &mut world.world_canon;
        canon.insert_place(Place {
            place_id: "camp".into(),
            name: "Camp".into(),
            ..Default::default()
        });
        canon.locate_atlas_place("camp", end).unwrap();
        canon.insert_transition(Transition {
            transition_id: "journey".into(),
            passage_id: "journey".into(),
            from_place: canon.player_place_id.clone(),
            to_place: "camp".into(),
            label: "Camp".into(),
            directionality: PassageDirectionality::OneWay,
            visible: true,
            passable: true,
            kind: kind.into(),
            time_cost: 100,
            risk: risk.into(),
            ..Default::default()
        });
        let before = canon.clock_minutes;
        let action = Action::MovePlayer {
            transition_id: "journey".into(),
        };
        apply(canon, &ProposedAction::new(action, "gm", "Walk"), 1).unwrap();
        let elapsed = (canon.clock_minutes - before) as u16;
        assert_eq!(elapsed < 100, risk == "certain");
        let stop = AtlasHex {
            x: start.x + elapsed / 10,
            y: start.y,
        };
        assert_eq!(
            canon.atlas_hex_for_place(&canon.player_place_id),
            Some(stop)
        );
        let expected: BTreeSet<_> = atlas
            .tiles
            .iter()
            .map(|t| t.hex())
            .filter(|h| {
                (start.x..=stop.x).any(|x| {
                    (kind != "portal" || x == start.x || x == stop.x)
                        && h.distance(AtlasHex { x, y: start.y }) <= 1
                })
            })
            .collect();
        assert_eq!(canon.atlas_discovery.known_tiles, expected);
    }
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
    assert!(!events
        .iter()
        .any(|event| event.data.to_string().contains(&dungeon.place_id)));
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
    )
    .await;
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

#[tokio::test]
async fn both_game_masters_can_bind_quests_to_authored_map_sites_and_resume_the_changed_map() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let port = atlas
        .sites
        .iter()
        .find(|site| atlas.is_seaport(site))
        .unwrap();
    for narrative in [false, true] {
        let mut world = campaign();
        world.install_atlas(atlas.clone());
        if narrative {
            world
                .activate_narrative(&json!({"player_character":{"name":"Courier"}}))
                .unwrap();
        }
        let factory: ClientFactory = Arc::new(client);
        let mut session = Session::with_world(client(), world, factory.clone());
        let gm_messages = gml_agents::gm_request_messages(&session.world, &[], "");
        assert!(gm_messages.iter().any(|message| message["role"] == "system"
            && message["content"]
                .as_str()
                .unwrap()
                .contains("Never invent an off-map major location")));
        let (_, found) = run_tool_collect(&mut session, "world_atlas", &json!({
            "op":"search","kind":"city","query":"port","faction_id":port.faction_id,
            "center":port.hex(),"min_buildings":port.buildings.len(),"max_buildings":port.buildings.len()
        })).await;
        let found: Value = serde_json::from_str(&found.model).unwrap();
        assert_eq!(found["sites"][0]["place_id"], port.place_id);
        assert_eq!(found["sites"][0]["building_count"], port.buildings.len());

        let before = session.world.world_canon.atlas_discovery.clone();
        let mut request = json!({"op":"create_site","change":{
            "name":"Salt Vault","kind":"dungeon","near_place_id":port.place_id,
            "description":"White salt rims its doors.","add_note":"The smugglers keep their seal here."
        }});
        let (_, rejected) = run_tool_collect(&mut session, "world_atlas", &request).await;
        assert!(rejected.model.contains("invalid_atlas_action"));
        assert_eq!(session.world.world_canon.atlas.as_ref().unwrap(), &atlas);
        request["change"]["reason"] = json!("The missing shipment went underground near the port.");
        let (events, created) = run_tool_collect(&mut session, "world_atlas", &request).await;
        let created_site: Value = serde_json::from_str(&created.model).unwrap();
        let id = created_site["site"]["place_id"].as_str().unwrap();
        assert!(!created.full.contains("Salt Vault"));
        assert!(!events
            .iter()
            .any(|event| event.data.to_string().contains("smugglers")));
        let (_, offer) = run_tool_collect(&mut session, "quest", &json!({
            "op":"offer","id":"salt","title":"Missing shipment","description":"Inspect the vault.",
            "giver":"Dockmaster","reward":"8 silver coins","difficulty":"easy",
            "destination":"Salt Vault","destination_id":id,"objectives":["Find the shipment"]
        })).await;
        assert_eq!(
            serde_json::from_str::<Value>(&offer.model).unwrap()["status"],
            "offered"
        );
        assert!(session.world.world_canon.place(id).is_none());
        let (_, generated) = run_tool_collect(&mut session, "generate_location", &json!({
            "purpose":"dungeon_point","request":"Prepare the vault entrance.","target_place_id":id
        })).await;
        assert!(generated.model.contains("Salt Vault"));
        let (_, edited) = run_tool_collect(&mut session, "world_atlas", &json!({
            "op":"update_site","change":{"place_id":id,"name":"Broken Salt Vault","floors":2,
            "description":"A second stair descends from the broken salt doors.","add_note":"The watch has the seal.",
            "reason":"The collapse opened a second level and the watch seized the shipment."}
        })).await;
        assert!(
            edited.model.contains("Broken Salt Vault"),
            "{}",
            edited.model
        );
        let mut restored = Session::from_payload(&session.to_payload(), client(), factory).unwrap();
        let canon = &restored.world.world_canon;
        let site = canon.atlas.as_ref().unwrap().site(id).unwrap();
        assert_eq!(site.floors, Some(2));
        assert_eq!(site.notes.len(), 2);
        assert_eq!(canon.place(id).unwrap().name, site.name);
        assert_eq!(
            canon.place(id).unwrap().default_description,
            site.description
        );
        assert_eq!(canon.atlas_discovery, before);
        assert!(restored
            .location_generator_messages
            .iter()
            .any(|entry| entry.to_string().contains("Salt Vault")));
        run_tool_collect(&mut restored, "quest", &json!({"op":"accept","id":"salt"})).await;
        run_tool_collect(&mut restored, "generate_location", &json!({
            "purpose":"room","request":"Prepare the seal room.","parent_place_id":id,"target_place_id":"seal_room"
        })).await;
        run_tool_collect(&mut restored, "relocate_player", &json!({
            "destination_place_id":"seal_room","elapsed_minutes":1,"reason":"The tide portal opens inside the vault."
        })).await;
        assert!(restored.world.quests[0].arrived);
    }
}

#[tokio::test]
async fn atlas_edits_update_the_mapped_settlement_even_when_the_story_starts_elsewhere() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let start = atlas
        .sites
        .iter()
        .find(|site| site.kind == SiteKind::Dungeon)
        .unwrap()
        .place_id
        .clone();
    let mut world = campaign();
    world.install_story_atlas(atlas, Some(&start)).unwrap();
    let canon = &world.world_canon;
    let town_id = canon.settlements.keys().next().unwrap().clone();
    assert_ne!(canon.atlas_origin.as_ref().unwrap().scope_id, town_id);
    let site = canon.atlas_site_for_place(&town_id).unwrap().clone();
    let mut session = Session::with_world(client(), world, Arc::new(client));
    let (_, edit) = run_tool_collect(&mut session, "world_atlas", &json!({
        "op":"update_site","change":{"place_id":site.place_id,"name":"Free Port",
        "kind":"village","faction_id":"","reason":"The occupying court withdrew after the evacuation."}
    })).await;
    assert!(edit.model.contains("Free Port"), "{}", edit.model);
    let canon = &session.world.world_canon;
    let town = canon.settlement(&town_id).unwrap();
    assert_eq!(town.name, "Free Port");
    assert_eq!(town.kind, "village");
    assert!(town.power.is_empty());
}

#[tokio::test]
async fn a_private_map_brief_is_not_published_by_offscreen_or_observed_location_generation() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let mut world = campaign();
    world.install_atlas(atlas);
    let mut session = Session::with_world(client(), world, Arc::new(client));
    let secret = "Private map note: the warden is a smuggler.";
    let (_, unregistered) = run_tool_collect(&mut session, "generate_location", &json!({
        "purpose":"dungeon_point","request":"Create a new, unrelated dungeon.","target_place_id":"unmapped_dungeon"
    })).await;
    assert!(unregistered.model.contains("atlas_site_required"));
    assert!(session
        .world
        .world_canon
        .place("unmapped_dungeon")
        .is_none());
    for observed in [false, true] {
        let (events, generated) = run_tool_collect(
            &mut session,
            "generate_location",
            &json!({
                "purpose":"room","request":secret,"target_place_id":"unmapped_gatehouse",
                "commit":false,"player_observed":observed
            }),
        )
        .await;
        assert!(generated.model.contains("Generator prepared"));
        assert!(!generated.full.contains(secret));
        assert!(!events.iter().any(|e| e.data.to_string().contains(secret)));
        if observed {
            let result: Value = serde_json::from_str(&generated.full).unwrap();
            assert!(result["generated"]["name"].is_string());
        } else {
            assert_eq!(generated.full, "World map");
        }
    }
}

#[tokio::test]
async fn a_village_cellar_is_local_and_dungeon_points_require_a_mapped_dungeon() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let village = atlas
        .sites
        .iter()
        .find(|site| site.kind == SiteKind::Village)
        .unwrap()
        .place_id
        .clone();
    let dungeon = atlas
        .sites
        .iter()
        .find(|site| site.kind == SiteKind::Dungeon)
        .unwrap()
        .place_id
        .clone();
    let mut world = campaign();
    world.install_atlas(atlas);
    let mut session = Session::with_world(client(), world, Arc::new(client));
    for (purpose, parent, target, accepted) in [
        ("dungeon_point", &village[..], "false_dungeon", false),
        ("room", &village, "cellar", true),
        ("dungeon_point", "cellar", "false_vault", false),
        ("dungeon_point", "", "cellar", false),
        ("dungeon_point", &dungeon, "vault_room", true),
    ] {
        let (_, reply) = run_tool_collect(&mut session, "generate_location", &json!({
            "purpose":purpose,"request":"Prepare the chamber.","parent_place_id":parent,"target_place_id":target
        })).await;
        assert_eq!(
            reply.model.contains("Generator prepared"),
            accepted,
            "{}",
            reply.model
        );
        assert_eq!(
            reply.model.contains("atlas_site_required"),
            !accepted,
            "{}",
            reply.model
        );
    }
    let canon = &session.world.world_canon;
    assert!(canon.place("false_dungeon").is_none() && canon.place("false_vault").is_none());
    assert_eq!(canon.place("cellar").unwrap().parent, village);
    assert_eq!(canon.place("vault_room").unwrap().parent, dungeon);
}
