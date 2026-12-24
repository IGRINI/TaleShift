use gml_world::atlas::{AtlasHex, WorldAtlas};
use gml_world::bestiary::starter_pack;
use gml_world::encounters::CreatureInstance;
use gml_world::{NpcWhereabouts, Place, Transition, World};
use serde_json::json;
use std::sync::Arc;

fn campaign(rank: u8) -> (World, AtlasHex, AtlasHex) {
    let seed = json!({"id":"test","scene":{"id":"yard","location_id":"yard","title":"Yard",
        "description":"An open yard","items":[],"exits":[]},
        "npcs":[{"id":"local","name":"Local"},{"id":"remote","name":"Remote"}]});
    let mut world = World::from_seed_with_dice_seed(&seed, 43);
    world.activate_narrative(&json!({"player_character":{"name":"Courier","skills":{"riding":rank}},"scene":{"open_sky":true}})).unwrap();
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let from = atlas.start_hex();
    let to = atlas
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(from) == 1)
        .unwrap()
        .hex();
    world.restore_legacy_atlas(atlas);
    (world, from, to)
}

fn add(world: &mut World, species: &str) {
    let template = starter_pack()
        .creatures
        .into_iter()
        .find(|c| c.id == species)
        .unwrap();
    let c = CreatureInstance::from_template(
        species,
        species,
        &world.world_canon.player_place_id,
        Arc::new(template),
        true,
    )
    .unwrap();
    world.creatures.insert(species.into(), c);
}

fn fact(world: &mut World, key: &str) {
    world
        .narrative_action(
            "record_fact",
            key,
            &json!({"reason":"Established in play",
        "fact":{"subject":"player","key":key,"text":"Traveler","readers":["player"]}}),
            1,
        )
        .unwrap();
}

#[test]
fn teleport_is_instant_and_only_returns_to_an_established_gateway() {
    let (mut world, from, to) = campaign(0);
    fact(&mut world, "ability.teleport");
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "walk");
    let map = world.world_canon.atlas.as_ref().unwrap();
    let far = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(from) > 8)
        .unwrap()
        .hex();
    let mut room = Place {
        place_id: "vault".into(),
        name: "Vault".into(),
        kind: "room".into(),
        ..Default::default()
    };
    room.mark_visited();
    world.world_canon.insert_place(room);
    world.world_canon.locate_atlas_place("vault", far).unwrap();
    let origin = world.encounter_place_id().to_owned();
    let before = world.world_canon.clone();
    let trip = world.plan_atlas_trip(far).unwrap();
    assert_eq!((trip.mode.as_str(), trip.minutes), ("teleport", 0));
    assert_eq!(
        world
            .travel_atlas_checked(&origin, far, 1, Some("walk"))
            .unwrap_err(),
        "no_route"
    );
    assert_eq!(world.world_canon, before);
    world
        .travel_atlas_checked(&origin, far, 1, Some("teleport"))
        .unwrap();
    assert_eq!(world.scene.location_id, "vault");
    assert_eq!(world.world_canon.clock_minutes, before.clock_minutes);
    assert_eq!(world.world_canon.atlas_discovery, before.atlas_discovery);
    assert!(world
        .world_canon
        .event_log
        .events
        .last()
        .unwrap()
        .effects
        .contains(&"transport:teleport".into()));
    assert_eq!(world.plan_atlas_trip(from).unwrap().mode, "teleport");
    fact(&mut world, "restriction.teleport");
    assert_ne!(
        world
            .plan_atlas_trip(from)
            .ok()
            .map(|plan| plan.mode)
            .as_deref(),
        Some("teleport")
    );
    let before = world.world_canon.clone();
    assert!(world
        .travel_atlas_checked("vault", from, 2, Some("teleport"))
        .is_err());
    assert_eq!(world.world_canon, before);
}

#[test]
fn proposed_travel_requires_a_matching_selection_and_available_method() {
    let (mut world, from, to) = campaign(0);
    assert!(world.travel_planned(to, "walk", 1).is_err());
    world.world_canon.planned_destination = Some(to);
    let before = world.world_canon.clone();
    assert!(world.travel_planned(from, "walk", 1).is_err());
    assert!(world.travel_planned(to, "teleport", 1).is_err());
    assert!(world.travel_planned(to, "mount", 1).is_err());
    assert_eq!(world.world_canon, before);
    world.travel_planned(to, "walk", 1).unwrap();
    assert!(world.travel_planned(to, "walk", 2).is_err());
    fact(&mut world, "ability.teleport");
    assert_eq!(world.plan_atlas_trip(from).unwrap().mode, "teleport");
    world.world_canon.planned_destination = Some(from);
    assert!(world.travel_planned(from, "walk", 3).unwrap().minutes > 0);
}

#[test]
fn a_cross_hex_portal_is_a_visible_exit_without_expanding_the_local_map() {
    let (mut world, from, to) = campaign(0);
    let origin = world.encounter_place_id().to_owned();
    world.travel_atlas(&origin, to, 1).unwrap();
    let other = world.encounter_place_id().to_owned();
    world.travel_atlas(&other, from, 2).unwrap();
    world.world_canon.insert_transition(Transition {
        transition_id: "arch".into(),
        source_exit_id: "arch".into(),
        kind: "portal".into(),
        label: "Arch".into(),
        from_place: origin,
        to_place: other,
        visible: true,
        passable: true,
        ..Default::default()
    });
    world.refresh_scene_from_canon();
    let state = world.player_state_export();
    assert_eq!(state["scene"]["exits"][0]["exit_id"], "arch");
    assert_eq!(
        state["location_graph"]["nodes"].as_array().unwrap().len(),
        1
    );
    assert_eq!(state["location_graph"]["edges"][0]["id"], "arch");
}

#[test]
fn mount_ownership_is_local_persistent_and_checked_against_the_rider() {
    let (mut world, from, to) = campaign(0);
    for id in ["dragon", "riding_horse", "signal_raven"] {
        add(&mut world, id);
    }
    assert!(world.set_player_mount("dragon", true).is_err());
    assert!(world.set_player_mount("signal_raven", true).is_err());
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "walk");
    world.set_player_mount("riding_horse", true).unwrap();
    let saved = world.saved_creatures();
    world.creatures.clear();
    world.restore_creatures(&saved).unwrap();
    let origin = world.encounter_place_id().to_owned();
    let trip = world.travel_atlas(&origin, to, 1).unwrap();
    assert_eq!(trip.mode, "mount");
    assert!(world.present_creature("riding_horse").unwrap().player_mount);
    assert!(world.present_creature("dragon").is_none());
    world.set_player_mount("riding_horse", false).unwrap();
    assert_eq!(world.plan_atlas_trip(from).unwrap().mode, "walk");
}

#[test]
fn fastest_usable_method_respects_flight_restrictions_and_visibility() {
    let (mut world, _, to) = campaign(20);
    add(&mut world, "dragon");
    world.set_player_mount("dragon", true).unwrap();
    fact(&mut world, "ability.flight.wings");
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "flying_mount");
    world.creatures.get_mut("dragon").unwrap().active = false;
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "wings");
    fact(&mut world, "transport.airship");
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "airship");
    fact(&mut world, "restriction.flight");
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "walk");
    let before = world.world_canon.clone();
    let origin = world.encounter_place_id().to_owned();
    assert!(world
        .travel_atlas(&origin, AtlasHex { x: 65535, y: 1 }, 2)
        .is_err());
    assert!(world.travel_atlas("stale", to, 2).is_err());
    assert_eq!(world.world_canon, before);
}

#[test]
fn local_graph_and_whereabouts_return_with_the_hex() {
    let (mut world, from, to) = campaign(0);
    let origin = world.encounter_place_id().to_owned();
    let canon = &mut world.world_canon;
    for (id, hex) in [("near", from), ("far", to)] {
        let mut place = Place {
            place_id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        place.mark_visited();
        canon.insert_place(place);
        canon.locate_atlas_place(id, hex).unwrap();
        canon.insert_transition(Transition {
            transition_id: id.into(),
            from_place: origin.clone(),
            to_place: id.into(),
            visible: true,
            label: id.into(),
            source_exit_id: id.into(),
            ..Default::default()
        });
    }
    for (id, place) in [("local", "near"), ("remote", "far")] {
        canon.actors.get_mut(id).unwrap().location = gml_world::Containment::Place {
            place_id: place.into(),
        };
        world.npc_whereabouts.insert(
            id.into(),
            NpcWhereabouts {
                npc_id: id.into(),
                status: "known".into(),
                location_id: place.into(),
                ..NpcWhereabouts::new(id)
            },
        );
    }
    world.refresh_scene_from_canon();
    let initial = world.player_state_export();
    let graph = &initial["location_graph"];
    assert_eq!(graph["root"], origin);
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(graph["edges"].as_array().unwrap().len(), 1);
    assert_eq!(initial["scene"]["exits"].as_array().unwrap().len(), 1);
    assert!(initial["scene"]["npc_whereabouts"]["remote"].is_null());
    let groups = &initial["scene"]["npc_hex_groups"];
    assert_eq!(groups[0]["hex"], json!(from));
    assert_eq!(groups[0]["current"], true);
    assert_eq!(groups[0]["rows"]["local"]["location_name"], "near");
    assert_eq!(groups[1]["hex"], json!(to));
    assert_eq!(groups[1]["current"], false);
    assert_eq!(groups[1]["rows"]["remote"]["location_name"], "far");
    assert_eq!(
        initial["scene"]["npc_whereabouts"]["local"]["location_id"],
        "near"
    );
    world.travel_atlas(&origin, to, 1).unwrap();
    let away = world.player_state_export();
    assert!(away["location_graph"]["edges"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        away["scene"]["npc_whereabouts"]["remote"]["location_id"],
        "far"
    );
    assert!(away["scene"]["npc_whereabouts"]["local"].is_null());
    assert_eq!(away["scene"]["present_npcs"], json!(["remote"]));
    let remaining = away["scene"]["npc_hex_groups"].as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["hex"], json!(from));
    assert_eq!(remaining[0]["current"], false);
    assert!(remaining[0]["rows"]["remote"].is_null());
    let gate = world.encounter_place_id().to_owned();
    assert_eq!(gate, "far");
    world.world_canon.atlas_gateways.clear();
    world.world_canon.restore_atlas_visibility();
    world.travel_atlas(&gate, from, 2).unwrap();
    assert_eq!(world.encounter_place_id(), origin);
    assert_eq!(world.player_state_export()["location_graph"], *graph);
    world.travel_atlas(&origin, to, 3).unwrap();
    assert_eq!(world.encounter_place_id(), gate);
}

#[test]
fn npc_groups_use_last_reports_and_only_discovered_settlements() {
    let (mut world, from, _) = campaign(0);
    let canon = &mut world.world_canon;
    let atlas = canon.atlas.as_ref().unwrap();
    let mut towns = atlas
        .sites
        .iter()
        .filter(|s| s.kind.is_settlement() && s.hex() != from);
    let known = towns.next().unwrap().clone();
    let hidden = towns.next().unwrap().clone();
    canon.atlas_discovery.known_sites.clear();
    canon.atlas_discovery.learn_site(atlas, &known.place_id);
    for (id, name, hex) in [
        ("pier", "Pier", hidden.hex()),
        ("yard2", "Yard", known.hex()),
    ] {
        let mut p = Place {
            place_id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        p.mark_visited();
        canon.insert_place(p);
        canon.locate_atlas_place(id, hex).unwrap();
    }
    for (id, location) in [("local", "Pier"), ("remote", "Yard")] {
        canon.actors.get_mut(id).unwrap().location = gml_world::Containment::Place {
            place_id: "yard2".into(),
        };
        world.npc_whereabouts.insert(
            id.into(),
            NpcWhereabouts {
                npc_id: id.into(),
                status: "likely".into(),
                location_name: location.into(),
                ..NpcWhereabouts::new(id)
            },
        );
    }
    world.refresh_scene_from_canon();
    let groups = world.player_state_export()["scene"]["npc_hex_groups"].clone();
    assert_eq!(groups[0]["hex"], json!(hidden.hex()));
    assert_eq!(groups[0]["settlement"], known.name);
    assert_eq!(groups[0]["nearby"], true);
    assert_eq!(groups[0]["rows"]["local"]["status"], "likely");
    assert!(groups[1]["hex"].is_null());
    assert_eq!(groups[1]["rows"]["remote"]["location_name"], "Yard");
}

#[test]
fn newly_visited_local_place_inherits_the_hex_and_keeps_its_gateway() {
    use gml_world::canon::{apply, Action, PassageDirectionality, ProposedAction};
    let (mut world, from, to) = campaign(0);
    let canon = &mut world.world_canon;
    let origin = canon.player_place_id.clone();
    canon.insert_place(Place {
        place_id: "stable".into(),
        name: "Stable".into(),
        default_description: "Hay".into(),
        ..Default::default()
    });
    canon.insert_transition(Transition {
        transition_id: "walk".into(),
        passage_id: "walk".into(),
        from_place: origin.clone(),
        to_place: "stable".into(),
        visible: true,
        passable: true,
        label: "stable".into(),
        kind: "path".into(),
        time_cost: 3,
        risk: "none".into(),
        directionality: PassageDirectionality::OneWay,
        ..Default::default()
    });
    let action = ProposedAction::new(
        Action::MovePlayer {
            transition_id: "walk".into(),
        },
        "gm",
        "walk",
    );
    apply(canon, &action, 1).unwrap();
    canon.atlas_gateways.clear();
    canon.atlas_place_hexes.remove("stable");
    canon.restore_atlas_visibility();
    assert_eq!(canon.atlas_hex_for_place("stable"), Some(from));
    assert_eq!(canon.atlas_gateway(from), Some(origin.as_str()));
    assert_eq!(world.plan_atlas_trip(to).unwrap_err(), "gateway");
    fact(&mut world, "ability.flight.magic");
    assert_eq!(world.plan_atlas_trip(to).unwrap_err(), "gateway");
    world
        .world_canon
        .place_mut("stable")
        .unwrap()
        .set_open_sky(true);
    assert_eq!(world.plan_atlas_trip(to).unwrap().mode, "magic");
    assert_eq!(world.plan_atlas_mode(to, "walk").unwrap_err(), "gateway");
    fact(&mut world, "restriction.flight");
    assert_eq!(world.plan_atlas_trip(to).unwrap_err(), "gateway");
}

#[test]
fn flight_leaves_a_road_stop_and_lands_beyond_a_closed_gateway() {
    let (mut world, from, to) = campaign(0);
    fact(&mut world, "ability.flight.magic");
    let canon = &mut world.world_canon;
    for (id, hex, open, visited) in [
        ("stop", from, true, true),
        ("hall", to, false, true),
        ("market", to, true, true),
        ("hidden", to, true, false),
    ] {
        let mut place = Place {
            place_id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        place.set_open_sky(open);
        if visited {
            place.mark_visited();
        }
        canon.insert_place(place);
        canon.locate_atlas_place(id, hex).unwrap();
    }
    canon
        .place_mut("stop")
        .unwrap()
        .state_flags
        .insert("temporary".into());
    canon.player_place_id = "stop".into();
    canon.active_journey = Some(Default::default());
    canon.planned_destination = Some(to);
    let before = canon.clone();
    let sites = world.atlas_landings(to);
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0]["place_id"], "market");
    for (id, mode) in [
        ("hall", "magic"),
        ("hidden", "magic"),
        ("stop", "magic"),
        ("market", "walk"),
        ("market", "wings"),
        ("missing", "magic"),
    ] {
        assert!(world.travel_atlas_flight(None, to, id, mode, 1).is_err());
    }
    assert!(world
        .travel_atlas_flight(Some("old"), to, "market", "magic", 1)
        .is_err());
    assert_eq!(world.world_canon, before);
    let trip = world
        .travel_atlas_flight(None, to, "market", "magic", 1)
        .unwrap();
    assert_eq!(world.scene.location_id, "market");
    assert_eq!(world.world_canon.atlas_gateway(to), Some("hall"));
    assert_eq!(world.world_canon.active_journey, None);
    assert_eq!(world.world_canon.planned_destination, None);
    assert_eq!(
        world.world_canon.clock_minutes,
        before.clock_minutes + trip.minutes
    );
    assert_eq!(sites[0]["minutes"], trip.minutes);
}

#[test]
fn hidden_land_and_disconnected_routes_do_not_grant_free_ground_travel() {
    let (mut world, from, _) = campaign(0);
    let canon = &mut world.world_canon;
    let map = canon.atlas.as_ref().unwrap();
    let far = map
        .tiles
        .iter()
        .find(|t| t.biome.is_land() && t.hex().distance(from) > 5)
        .unwrap()
        .hex();
    let water = map.tiles.iter().find(|t| !t.biome.is_land()).unwrap().hex();
    assert_eq!(world.plan_atlas_trip(far).unwrap_err(), "unseen");
    world
        .world_canon
        .atlas_discovery
        .known_tiles
        .extend([far, water]);
    assert_eq!(world.plan_atlas_trip(water).unwrap_err(), "water");
    assert_eq!(world.plan_atlas_trip(far).unwrap_err(), "no_route");
    fact(&mut world, "ability.flight.magic");
    let origin = world.encounter_place_id().to_owned();
    let trip = world.travel_atlas(&origin, far, 1).unwrap();
    assert_eq!(trip.mode, "magic");
    assert_eq!(world.world_canon.atlas_discovery.visited_tiles.len(), 2);
}

#[test]
fn hex_contracts_track_actual_travel_and_keep_objectives_separate() {
    let (mut world, from, to) = campaign(0);
    let origin = world.encounter_place_id().to_owned();
    world.world_canon.atlas_discovery.known_tiles.remove(&to);
    let sites = world.world_canon.atlas_discovery.known_sites.clone();
    let mut offer = json!({"id":"survey","title":"Survey","giver":"Guild","description":"Scout the border",
        "destination":"Yard","destination_hex":to,"difficulty":"easy","reward":"Badge","objectives":["Survey the land"]});
    offer["destination_id"] = json!(origin);
    assert!(world.offer_quest(&offer).is_err());
    assert!(!world.world_canon.atlas_discovery.known_tiles.contains(&to));
    offer.as_object_mut().unwrap().remove("destination_id");
    offer["destination_hex"] = json!({"x":65535,"y":0});
    assert!(world.offer_quest(&offer).is_err());
    offer["destination_hex"] = json!(to);
    let view = world.offer_quest(&offer).unwrap();
    assert_eq!(view["travel_hex"], json!(to));
    assert_eq!(view["travel_origin"], origin);
    assert_eq!(sites, world.world_canon.atlas_discovery.known_sites);
    assert_eq!(world.accept_quest("survey").unwrap()["arrived"], false);
    assert!(world
        .update_quest(&json!({"action":"arrive","id":"survey","destination_id":origin}))
        .is_err());
    offer["id"] = json!("later");
    world.offer_quest(&offer).unwrap();
    world.restore_quests(&json!(world.quests)).unwrap();
    world.travel_atlas(&origin, to, 1).unwrap();
    let journal = world.player_quests();
    assert_eq!(journal[0]["arrived"], true);
    assert_eq!(journal[0]["map_hex"], json!(to));
    assert!(journal[0].get("travel_hex").is_none());
    assert_eq!(journal[1]["arrived"], false);
    assert_eq!(world.accept_quest("later").unwrap()["arrived"], true);
    let complete = json!({"action":"complete","id":"survey"});
    assert!(world.update_quest(&complete).is_err());
    let other = world.encounter_place_id().to_owned();
    world.travel_atlas(&other, from, 2).unwrap();
    world.restore_quests(&json!(world.quests)).unwrap();
    world
        .update_quest(&json!({"action":"advance","id":"survey","objective_index":0}))
        .unwrap();
    assert_eq!(
        world.update_quest(&complete).unwrap()["status"],
        "completed"
    );
}

#[test]
fn journal_routes_to_a_remote_site_only_after_its_location_is_public() {
    let (mut world, from, _) = campaign(0);
    let canon = &mut world.world_canon;
    let atlas = canon.atlas.as_ref().unwrap();
    let site = atlas
        .sites
        .iter()
        .find(|site| site.hex().distance(from) > 2)
        .unwrap();
    let id = site.place_id.clone();
    let hex = site.hex();
    canon.atlas_discovery.known_sites.remove(&id);
    let offer = json!({"id":"parcel","title":"Delivery","giver":"Guild","description":"Deliver the parcel",
        "destination":"Outpost","destination_id":id,"difficulty":"easy","reward":"Badge","objectives":["Deliver"]});
    let view = world.offer_quest(&offer).unwrap();
    assert!(view.get("travel_hex").is_none());
    assert!(view.get("map_hex").is_none());
    let canon = &mut world.world_canon;
    canon
        .atlas_discovery
        .learn_site(canon.atlas.as_ref().unwrap(), &id);
    let view = world.accept_quest("parcel").unwrap();
    assert_eq!(view["travel_hex"], json!(hex));
    assert_eq!(view["map_hex"], json!(hex));
    assert!(view.get("destination_id").is_none());
    assert_eq!(view["arrived"], false);
}

#[test]
fn local_quest_place_is_mapped_without_a_travel_route() {
    let (mut world, from, _) = campaign(0);
    let offer = json!({"id":"parcel","title":"Delivery","giver":"Guild","description":"Deliver the parcel",
        "destination":"Yard","destination_id":world.encounter_place_id(),"difficulty":"easy","reward":"Badge","objectives":["Deliver"]});
    world.offer_quest(&offer).unwrap();
    world.accept_quest("parcel").unwrap();
    let view = &world.player_quests()[0];
    assert_eq!(view["map_hex"], json!(from));
    assert_eq!(view["arrived"], true);
    assert!(view.get("travel_hex").is_none());
    assert!(view.get("travel_origin").is_none());
    assert!(json!(world.quests)[0].get("map_hex").is_none());
}

#[test]
fn travel_pay_is_fixed_at_offer_and_paid_once() {
    let (mut world, from, to) = campaign(0);
    world.player_character.wallet = Default::default();
    let origin = world.encounter_place_id().to_owned();
    let mut offer = json!({"id":"local","title":"Scout","giver":"Guild","description":"Scout the area",
        "destination":"Fields","destination_hex":from,"difficulty":"easy","reward_coins":{"silver":20},"objectives":["Report"]});
    let local = world.offer_quest(&offer).unwrap();
    assert_eq!(local["reward_coins"]["silver"], 20);
    assert!(local.get("travel_bonus").is_none());
    offer["id"] = json!("trip");
    offer["destination_hex"] = json!(to);
    let view = world.offer_quest(&offer).unwrap();
    assert_eq!(view["reward_coins"]["silver"], 25);
    assert_eq!(view["travel_bonus"]["silver"], 5);
    world.accept_quest("trip").unwrap();
    world.travel_atlas(&origin, to, 1).unwrap();
    world.restore_quests(&json!(world.quests)).unwrap();
    assert_eq!(
        world.offer_quest(&offer).unwrap()["reward_coins"],
        view["reward_coins"]
    );
    world
        .update_quest(&json!({"action":"advance","id":"trip","objective_index":0}))
        .unwrap();
    for _ in 0..2 {
        world
            .update_quest(&json!({"action":"complete","id":"trip"}))
            .unwrap();
        assert_eq!(json!(world.player_character.wallet), view["reward_coins"]);
    }
}

#[test]
fn remote_site_bonus_scales_with_distance_and_rounds_up_in_bronze() {
    let (mut world, from, _) = campaign(0);
    let atlas = world.world_canon.atlas.as_ref().unwrap();
    let site = atlas
        .sites
        .iter()
        .find(|site| site.hex().distance(from) > 2)
        .unwrap();
    let distance = u64::from(site.hex().distance(from));
    let mut offer = json!({"id":"parcel","title":"Delivery","giver":"Guild","description":"Deliver the parcel",
        "destination":"Outpost","destination_id":site.place_id,"difficulty":"easy","reward_coins":{"bronze":1},"objectives":["Deliver"]});
    let view = world.offer_quest(&offer).unwrap();
    assert_eq!(view["travel_bonus"]["bronze"], distance.div_ceil(4) % 20);
    offer["id"] = json!("overflow");
    offer["reward_coins"] = json!({"bronze":u64::MAX});
    assert!(world.offer_quest(&offer).is_err());
    assert_eq!(world.quests.len(), 1);
}

#[test]
fn movement_list_and_travel_use_the_same_visible_capabilities() {
    let (mut world, _, to) = campaign(0);
    let modes = |w: &World| {
        w.movement_modes()
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(modes(&world), ["walk", "run"]);
    fact(&mut world, "ability.flight.magic");
    fact(&mut world, "movement.skis.12");
    world
        .narrative_action(
            "record_fact",
            "secret",
            &json!({
                "reason":"Unknown to the player",
                "fact":{"subject":"player","key":"movement.hidden.20","text":"Secret","readers":[]}
            }),
            1,
        )
        .unwrap();
    assert_eq!(modes(&world), ["walk", "run", "magic", "movement.skis.12"]);
    let state = world.player_state_export();
    assert_eq!(
        state["player_character"]["movement_modes"][3]["transport"],
        "Traveler"
    );
    let walking = world.plan_atlas_mode(to, "walk").unwrap();
    let running = world.plan_atlas_mode(to, "run").unwrap();
    let skiing = world.plan_atlas_mode(to, "movement.skis.12").unwrap();
    assert_eq!(running.minutes * 2, walking.minutes);
    assert!(skiing.minutes < running.minutes);
    assert!(world.plan_atlas_mode(to, "movement.hidden.20").is_err());
    fact(&mut world, "restriction.flight");
    assert!(!modes(&world).iter().any(|m| m == "magic"));
    let before = world.world_canon.clone();
    assert!(world
        .travel_atlas_checked(&walking.origin, to, 1, Some("magic"))
        .is_err());
    assert_eq!(world.world_canon, before);
    let trip = world
        .travel_atlas_checked(&walking.origin, to, 1, Some("run"))
        .unwrap();
    assert_eq!(trip.mode, "run");
    assert_eq!(
        world.world_canon.clock_minutes,
        before.clock_minutes + running.minutes
    );
}
