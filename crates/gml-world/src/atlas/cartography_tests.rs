use super::*;
use crate::WorldLore;
use gml_types::ContentLocale;

fn strip(x: u16) -> AtlasHex {
    AtlasHex { x, y: 3 }
}

fn borderlands() -> WorldAtlas {
    let mut map = WorldAtlas::generate(
        42,
        AtlasSettings {
            width: 16,
            height: 12,
            ..Default::default()
        },
    )
    .unwrap();
    map.geography = AtlasGeography::default();
    for tile in &mut map.tiles {
        tile.biome = match (tile.x, tile.y) {
            (1..=9 | 11, 3) => Biome::Plains,
            (10, 3) => Biome::Coast,
            _ => Biome::Ocean,
        };
        tile.biome_id = None;
    }
    let town = |name: &str, x, faction: Option<usize>| AtlasSite {
        place_id: format!("atlas_{name}"),
        name: name.into(),
        kind: SiteKind::Village,
        x,
        y: 3,
        buildings: vec!["inn".into()],
        floors: None,
        faction_id: faction.map(|i| map.factions[i].id.clone()),
        description: String::new(),
        notes: Vec::new(),
    };
    map.sites = vec![
        town("west", 2, Some(0)),
        town("east", 8, Some(1)),
        town("free", 9, None),
    ];
    map.validate().unwrap();
    map
}

#[test]
fn borders_follow_land_ownership_without_crossing_water_or_claiming_free_towns() {
    let mut map = borderlands();
    let full = map.view(&AtlasDiscovery::default(), false, false);
    assert_eq!(full.states.len(), 2);
    assert_eq!(full.states[0].hexes, (1..=4).map(strip).collect::<Vec<_>>());
    assert_eq!(full.states[1].hexes, (5..=8).map(strip).collect::<Vec<_>>());
    assert!(map.state_at(AtlasHex { x: 16, y: 1 }).is_none());
    assert!(serde_json::json!(map).get("states").is_none());
    map.sites.reverse();
    assert_eq!(
        map.view(&AtlasDiscovery::default(), false, false).states,
        full.states
    );
    for tile in &map.tiles {
        let projected = full.states.iter().find(|s| s.hexes.contains(&tile.hex()));
        assert_eq!(
            map.state_at(tile.hex()).map(|f| (&f.id, &f.name)),
            projected.map(|s| (&s.id, &s.name))
        );
    }
    map.sites[1].faction_id = Some(map.factions[0].id.clone());
    assert_eq!(map.state_at(strip(6)), Some(&map.factions[0]));
}

#[test]
fn war_frontier_uses_touching_land_and_never_a_neutral_or_isolated_town() {
    let mut map = borderlands();
    let west = map.factions[0].id.clone();
    let east = map.factions[1].id.clone();
    assert_eq!(
        map.border_estates(&west, &east),
        BTreeSet::from(["atlas_west".to_owned()])
    );
    assert_eq!(
        map.border_estates(&east, &west),
        BTreeSet::from(["atlas_east".to_owned()])
    );
    map.tiles[strip(5).index(map.settings.width)].biome = Biome::Ocean;
    assert!(map.border_estates(&west, &east).is_empty());
}

#[test]
fn estates_keep_their_own_boundaries_under_one_crown_and_respect_fog() {
    let mut map = borderlands();
    let west = map.factions[0].id.clone();
    map.transfer_settlement("atlas_east", &west).unwrap();
    let estates = map.visible_estates(&map.tiles, &map.sites);
    assert_eq!(estates.len(), 2);
    assert_eq!(estates[0].hexes, (1..=4).map(strip).collect::<Vec<_>>());
    assert_eq!(estates[1].hexes, (5..=8).map(strip).collect::<Vec<_>>());
    assert!(map.estate_at(strip(9)).is_none());
    assert!(map.estate_at(strip(10)).is_none());
    assert!(map.estate_at(strip(11)).is_none());
    map.sites.reverse();
    for estate in estates {
        assert_eq!(estate.state_id, west);
        for hex in estate.hexes {
            let seat = map.estate_at(hex).unwrap();
            assert_eq!(seat.place_id, estate.id);
            assert_eq!(seat.name, estate.name);
            assert_eq!(seat.hex(), estate.hex);
            assert_eq!(map.state_at(hex), map.faction_for(seat));
        }
    }

    let mut known = AtlasDiscovery::default();
    known.learn_tile(&map, strip(4));
    known.learn_tile(&map, strip(5));
    let view = map.view(&known, true, true);
    assert!(map.visible_estates(&view.tiles, &map.sites).is_empty());
    known.learn_site(&map, "atlas_west");
    known.learn_tile(&map, strip(8));
    let view = map.view(&known, true, true);
    let visible = map.visible_estates(&view.tiles, &view.sites);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, "atlas_west");
    assert_eq!(visible[0].hexes, [strip(2), strip(4)]);
}

#[test]
fn founding_and_transfers_preserve_every_other_property_and_round_trip() {
    let mut map = borderlands();
    let mut expected = map.clone();
    map.found_state("atlas_free", "haven", " Haven ").unwrap();
    expected.factions.push(AtlasFaction {
        id: "haven".into(),
        name: "Haven".into(),
        culture: String::new(),
        architecture: String::new(),
    });
    expected.sites[2].faction_id = Some("haven".into());
    assert_eq!(map, expected);
    assert_eq!(map.estate_at(strip(9)), Some(&map.sites[2]));
    map.transfer_settlement("atlas_east", "haven").unwrap();
    expected.sites[1].faction_id = Some("haven".into());
    assert_eq!(map.state_at(strip(5)).unwrap().id, "haven");
    assert_eq!(map.state_at(strip(4)), Some(&map.factions[0]));
    assert_eq!(map, expected);
    let saved = serde_json::json!(map);
    assert!(saved.get("estates").is_none());
    assert_eq!(
        serde_json::from_value::<WorldAtlas>(saved).unwrap(),
        expected
    );
}

#[test]
fn invalid_estate_changes_are_atomic() {
    let mut map = borderlands();
    map.sites[2].kind = SiteKind::Ruin;
    map.sites[2].buildings.clear();
    let before = map.clone();
    let west = &before.factions[0];
    for (place, state) in [
        ("atlas_west", west.id.as_str()),
        ("atlas_east", ""),
        ("atlas_east", "unknown"),
        ("atlas_missing", &west.id),
        ("atlas_free", &west.id),
    ] {
        assert!(map.transfer_settlement(place, state).is_err());
        assert_eq!(map, before);
    }
    for (place, id, name) in [
        ("atlas_west", west.id.as_str(), "Other"),
        ("atlas_west", "invalid id", "Other"),
        ("atlas_west", "other", "   "),
        ("atlas_west", "other", &west.name.to_uppercase()),
        ("atlas_west", "other", &"я".repeat(101)),
        ("atlas_missing", "other", "Other"),
        ("atlas_free", "other", "Other"),
    ] {
        assert!(map.found_state(place, id, name).is_err());
        assert_eq!(map, before);
    }
    while map.factions.len() < 32 {
        let id = format!("state_{}", map.factions.len());
        map.found_state("atlas_east", &id, &id).unwrap();
    }
    let full = map.clone();
    assert!(map.found_state("atlas_west", "last", "Last").is_err());
    assert_eq!(map, full);
}

#[test]
fn malformed_grids_and_out_of_range_sites_do_not_create_false_claims() {
    let mut map = borderlands();
    let mut tiles = map.tiles.clone();
    let west = &map.factions[..1];
    let mut outside = tiles[0].clone();
    outside.x = map.settings.width + 3;
    outside.y = 2;
    outside.biome = Biome::Plains;
    assert!(map.visible_states(&[outside], west).is_empty());
    assert_eq!(map.visible_states(&tiles, west).len(), 1);
    map.sites[0].y = u16::MAX;
    assert_eq!(map.state_at(strip(3)), Some(&map.factions[1]));
    assert!(map.visible_states(&tiles, west).is_empty());
    map.tiles.truncate(3 * usize::from(map.settings.width) + 10);
    assert_eq!(map.state_at(strip(3)), None);
    assert_eq!(map.estate_at(strip(3)), None);
    assert!(map.visible_estates(&tiles, &map.sites).is_empty());
    tiles.push(AtlasTile {
        x: u16::MAX,
        y: u16::MAX,
        ..tiles[0].clone()
    });
    assert!(map.visible_states(&tiles, &map.factions).is_empty());
}

#[test]
fn gm_gets_the_current_state_outside_towns_and_no_claim_in_a_free_town() {
    let map = borderlands();
    let east = &map.factions[1];
    let identity = format!("{} (state_id: {})", east.name, east.id);
    let mut canon = crate::WorldCanon {
        player_place_id: "field".into(),
        atlas: Some(map),
        ..Default::default()
    };
    canon.atlas_place_hexes.insert("field".into(), strip(5));
    assert!(canon.current_atlas_context().unwrap().contains(&identity));
    canon.player_place_id = "atlas_free".into();
    assert!(!canon.current_atlas_context().unwrap().contains("state_id"));
}

#[test]
fn fog_requires_both_known_territory_and_a_known_ruler() {
    let map = borderlands();
    let mut known = AtlasDiscovery::default();
    known.learn_tile(&map, strip(4));
    known.learn_tile(&map, strip(5));
    assert!(map.view(&known, true, true).states.is_empty());
    known.learn_site(&map, "atlas_west");
    let view = map.view(&known, true, true);
    assert_eq!(view.states.len(), 1);
    assert_eq!(view.states[0].hexes, [strip(2), strip(4)]);
    assert_eq!(view.states[0].id, map.factions[0].id);
    known.learn_site(&map, "atlas_east");
    let updated = map.view(&known, true, true);
    assert_eq!(updated.states[1].hexes, [strip(5), strip(8)]);
}

#[test]
fn a_shared_people_and_its_material_culture_apply_to_named_powers() {
    let lore = WorldLore {
        power_centers: vec!["Совет крон".into(), "Гильдия садовников".into()],
        inhabitants: vec!["Эльфы".into()],
        cultures: vec!["Эльфы выращивают башни из живых деревьев".into()],
        ..Default::default()
    };
    for faction in factions_for_lore(&lore, ContentLocale::Russian) {
        assert_eq!(faction.culture, lore.cultures[0]);
    }
}

#[test]
fn faction_capitals_manual_allegiances_and_known_map_labels_agree() {
    let mut palette = default_biomes();
    palette
        .iter_mut()
        .find(|b| b.terrain == Biome::Forest)
        .unwrap()
        .name = "Леса эльфийской песни".into();
    let map = WorldAtlas::generate_with_biomes(42, Default::default(), palette).unwrap();
    let full = map.view(&AtlasDiscovery::default(), false, false);
    for faction in &map.factions {
        assert!(map
            .sites
            .iter()
            .any(|s| s.kind == SiteKind::City && map.faction_for(s) == Some(faction)));
    }
    let area = full
        .labels
        .iter()
        .find(|l| l.kind == "region" && l.text == "Леса эльфийской песни")
        .unwrap();
    assert_eq!(map.biome_at(area.hex).unwrap().name, area.text);
    let mut city = map.sites[0].clone();
    let mut known = AtlasDiscovery::default();
    known.learn_tile(&map, city.hex());
    let partial = map.view(&known, true, true);
    assert!(partial.labels.iter().all(|l| l.text != city.name) && partial.factions.is_empty());
    known.learn_site(&map, &city.place_id);
    known.learn_tile(&map, area.hex);
    let partial = map.view(&known, true, true);
    assert!(partial.labels.contains(area));
    assert!(partial
        .labels
        .iter()
        .any(|l| l.text == city.name && l.hex == city.hex()));
    assert_eq!(
        partial.factions,
        vec![map.faction_for(&city).unwrap().clone()]
    );

    city.faction_id = Some(map.factions[1].id.clone());
    let edited = map
        .edited(AtlasEdits {
            sites: vec![city.clone()],
            ..Default::default()
        })
        .unwrap();
    let mut profiles = edited.factions.clone();
    profiles[1].architecture = "Каменные террасы".into();
    let next = edited
        .reconfigured(&AtlasGeneration {
            factions: Some(profiles),
            biomes: edited.biomes.clone(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(next.site(&city.place_id), Some(&city));
    assert_eq!(
        next.faction_for(&city).unwrap().architecture,
        "Каменные террасы"
    );
    assert!(!map.same_cartography(&edited));
    assert!(!next.same_cartography(&edited));
    city.faction_id = Some("missing".into());
    assert!(map
        .edited(AtlasEdits {
            sites: vec![city],
            ..Default::default()
        })
        .is_err());
}

#[test]
fn old_maps_gain_the_same_roads_without_moving_known_places_or_inventing_ownership() {
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let mut old = serde_json::json!(map);
    old.as_object_mut().unwrap().remove("factions");
    for key in ["roads", "bridges"] {
        old["geography"].as_object_mut().unwrap().remove(key);
    }
    for site in old["sites"].as_array_mut().unwrap() {
        site.as_object_mut().unwrap().remove("faction_id");
    }
    let mut restored: WorldAtlas = serde_json::from_value(old).unwrap();
    assert_eq!(restored.geography, map.geography);
    assert_eq!(restored.tiles, map.tiles);
    assert!(restored.factions.is_empty());
    let lore = WorldLore {
        cultures: vec!["Жители Лагун".into(), "Народ Теплиц".into()],
        ..Default::default()
    };
    restored.assign_lore_factions(&lore, ContentLocale::Russian);
    assert_eq!(restored.factions[0].culture, "Жители Лагун");
    assert_eq!(restored.factions.len(), 2);
    for (before, after) in map.sites.iter().zip(&restored.sites) {
        assert_eq!(
            (&before.place_id, before.hex(), &before.name),
            (&after.place_id, after.hex(), &after.name)
        );
    }
    let crossing = map.geography.bridges.first().unwrap().hex;
    let mut known = AtlasDiscovery::default();
    known.visit_tile(&map, crossing);
    let view = map.view(&known, true, true);
    assert!(view.geography.bridges.iter().any(|b| b.hex == crossing));
    for road in &view.geography.roads {
        assert!(road.from.distance(crossing) <= 1 && road.to.distance(crossing) <= 1);
    }
    for river in &view.geography.rivers {
        assert!(river.from.distance(crossing) <= 1 && river.to.distance(crossing) <= 1);
    }
    assert_eq!(
        view.surveyed_paths,
        vec![SurveyedPaths {
            hex: crossing,
            road: true,
            river: true,
            bridge: true
        }]
    );
}
