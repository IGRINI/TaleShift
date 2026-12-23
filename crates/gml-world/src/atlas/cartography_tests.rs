use super::*;
use crate::WorldLore;
use gml_types::ContentLocale;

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
