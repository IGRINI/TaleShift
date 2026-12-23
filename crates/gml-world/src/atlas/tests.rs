use std::collections::{BTreeSet, VecDeque};

use super::*;

#[test]
fn response_locale_only_changes_generated_names() {
    use gml_types::ContentLocale;
    let build = |locale| AtlasGeneration::default().build(92, locale, None).unwrap();
    let english = build(ContentLocale::English);
    let mut russian = build(ContentLocale::Russian);
    assert_eq!(russian, build(ContentLocale::Russian));
    let names = russian
        .sites
        .iter()
        .map(|s| &s.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(names.len(), russian.sites.len());
    for (en, ru) in english.sites.iter().zip(&mut russian.sites) {
        assert!(en.name.is_ascii());
        assert!(ru
            .name
            .chars()
            .all(|c| c == ' ' || ('А'..='я').contains(&c) || c == 'ё'));
        ru.name.clone_from(&en.name);
    }
    assert_eq!(english, russian);
}

#[test]
fn planet_atlas_uses_only_its_palette_and_keeps_unseen_biomes_out_of_player_view() {
    let make = |id: &str, terrain| AtlasBiome {
        id: id.into(),
        name: id.replace('_', " "),
        description: String::new(),
        color: "#57cad0".into(),
        terrain,
    };
    let palette = vec![
        make("void", Biome::Ocean),
        make("glass", Biome::Plains),
        make("ashen", Biome::Plains),
    ];
    let settings = AtlasSettings {
        width: 160,
        height: 120,
        km_per_hex: 250,
        site_density: 1,
        ..Default::default()
    };
    let atlas = WorldAtlas::generate_with_biomes(41, settings, palette.clone()).unwrap();
    atlas.validate().unwrap();
    assert_eq!(atlas.tiles.len(), 19_200);
    let seen: BTreeSet<_> = atlas.tiles.iter().map(AtlasTile::biome_id).collect();
    assert_eq!(seen, BTreeSet::from(["void", "glass", "ashen"]));
    assert!(!atlas.sites.iter().any(|site| site.kind == SiteKind::Forest));
    let hex = atlas.start_hex();
    let mut discovery = AtlasDiscovery::default();
    discovery.visit_tile(&atlas, hex);
    let partial = atlas.view(&discovery, true, true);
    assert_eq!(partial.km_per_hex, 250);
    let visible: BTreeSet<_> = atlas
        .tiles
        .iter()
        .filter(|t| t.hex().distance(hex) <= 1)
        .map(AtlasTile::biome_id)
        .collect();
    assert_eq!(
        partial
            .biomes
            .iter()
            .map(|b| b.id.as_str())
            .collect::<BTreeSet<_>>(),
        visible
    );
    let mut plan = AtlasGeneration {
        settings,
        seed: Some(41),
        biomes: palette,
        illustrate: false,
        factions: None,
        regions: Vec::new(),
    };
    plan.biomes[0].name = "The between".into();
    plan.settings.km_per_hex = 400;
    let revised = atlas.reconfigured(&plan).unwrap();
    assert_eq!(atlas.sites, revised.sites);
    assert_eq!(atlas.tiles, revised.tiles);
    assert_eq!(revised.settings.km_per_hex, 400);
    assert_eq!(revised.biomes[0].name, "The between");
    plan.biomes[1].terrain = Biome::Hills;
    let converted = atlas.reconfigured(&plan).unwrap();
    assert_eq!(converted.sites, atlas.sites);
    for (before, after) in atlas.tiles.iter().zip(converted.tiles.iter()) {
        assert_eq!(before.biome_id(), after.biome_id());
        if before.biome_id() == "glass" {
            assert_eq!(after.biome, Biome::Hills);
        }
    }
}

#[test]
fn old_tiles_and_settings_load_with_the_standard_biomes_and_scale() {
    let atlas = WorldAtlas::generate(7, Default::default()).unwrap();
    let mut legacy = serde_json::json!(atlas);
    legacy.as_object_mut().unwrap().remove("biomes");
    legacy["settings"]
        .as_object_mut()
        .unwrap()
        .remove("km_per_hex");
    let restored: WorldAtlas = serde_json::from_value(legacy).unwrap();
    assert_eq!(restored, atlas);
    restored.validate().unwrap();
}

fn continent_count(atlas: &WorldAtlas) -> usize {
    let mut land: BTreeSet<_> = atlas
        .tiles
        .iter()
        .filter(|tile| tile.biome.is_land() && !atlas.geography.is_island(tile.hex()))
        .map(AtlasTile::hex)
        .collect();
    let mut count = 0;
    while let Some(first) = land.pop_first() {
        count += 1;
        let mut pending = VecDeque::from([first]);
        while let Some(hex) = pending.pop_front() {
            for other in hex.neighbors(atlas.settings.width, atlas.settings.height) {
                assert_eq!(hex.distance(other), 1);
                if land.remove(&other) {
                    pending.push_back(other);
                }
            }
        }
    }
    count
}

#[test]
fn seeded_catalog_is_repeatable_and_contains_the_requested_landmarks() {
    let settings = AtlasSettings::default();
    let atlas = WorldAtlas::generate(312, settings).unwrap();
    assert_eq!(atlas, WorldAtlas::generate(312, settings).unwrap());
    assert_ne!(
        atlas.tiles,
        WorldAtlas::generate(313, settings).unwrap().tiles
    );
    assert_eq!(
        serde_json::from_slice::<WorldAtlas>(&serde_json::to_vec(&atlas).unwrap()).unwrap(),
        atlas
    );
    atlas.validate().unwrap();
    assert_eq!(continent_count(&atlas), usize::from(settings.continents));
    let land_count = atlas
        .tiles
        .iter()
        .filter(|tile| tile.biome.is_land())
        .count();
    assert_eq!(
        land_count,
        atlas.tiles.len() * usize::from(settings.land_percent) / 100
    );
    assert_eq!(
        atlas.sites.len(),
        (land_count * usize::from(settings.site_density)).div_ceil(100)
    );
    assert_eq!(
        atlas
            .sites
            .iter()
            .map(|s| s.kind.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
        9
    );
    assert_eq!(
        atlas
            .sites
            .iter()
            .map(|s| &s.name)
            .collect::<BTreeSet<_>>()
            .len(),
        atlas.sites.len()
    );
    let start = atlas.start_hex();
    assert!(atlas.tile(start).unwrap().biome.is_land());
    assert!(atlas.sites.iter().all(|s| s.hex() != start));
}

#[test]
fn sparse_world_still_has_a_city_with_the_procedural_starters_buildings() {
    let settings = AtlasSettings {
        width: 16,
        height: 12,
        land_percent: 20,
        site_density: 1,
        ..Default::default()
    };
    for seed in 0..16 {
        let atlas = WorldAtlas::generate(seed, settings).unwrap();
        assert_eq!(atlas.sites.len(), 1);
        let city = &atlas.sites[0];
        assert_eq!(city.kind, SiteKind::City);
        assert!(["market", "forge"]
            .iter()
            .all(|required| city.buildings.iter().any(|b| b == required)));
        assert_eq!(
            city.buildings.len(),
            city.buildings.iter().collect::<BTreeSet<_>>().len()
        );
    }
}

#[test]
fn known_terrain_cannot_disclose_the_unmarked_dungeon() {
    let atlas = WorldAtlas::generate(19, AtlasSettings::default()).unwrap();
    let dungeon = atlas
        .sites
        .iter()
        .find(|s| s.kind == SiteKind::Dungeon)
        .unwrap();
    let mut discovery = AtlasDiscovery::default();
    assert!(atlas.view(&discovery, true, true).tiles.is_empty());
    assert!(discovery.learn_tile(&atlas, dungeon.hex()));
    let view = atlas.view(&discovery, true, true);
    assert_eq!(view.tiles.len(), 1);
    assert!(view.sites.is_empty());
    let player_json = serde_json::to_string(&view).unwrap();
    assert!(!player_json.contains(&dungeon.place_id));
    assert!(!player_json.contains("seed"));
    assert!(atlas
        .view(&discovery, false, true)
        .sites
        .iter()
        .all(|s| s.kind != SiteKind::Dungeon));
    assert_eq!(atlas.view(&discovery, false, false).sites, atlas.sites);
    assert!(discovery.learn_site(&atlas, &dungeon.place_id));
    let known = atlas.view(&discovery, true, true);
    assert_eq!(known.sites.len(), 1);
    assert_eq!(known.sites[0].place_id, dungeon.place_id);
    assert_eq!(known.sites[0].floors, None);
    assert!(discovery.visit_site(&atlas, &dungeon.place_id));
    assert!(!discovery.visit_site(&atlas, &dungeon.place_id));
    assert_eq!(atlas.view(&discovery, true, true).sites[0], *dungeon);
    assert!(!discovery.learn_site(&atlas, "invented"));
    assert!(!discovery.learn_tile(&atlas, AtlasHex { x: 700, y: 1 }));
}

#[test]
fn supported_bounds_keep_bodies_of_land_separate() {
    let min = AtlasSettings {
        width: 16,
        height: 12,
        continents: 8,
        land_percent: 75,
        site_density: 30,
        ..Default::default()
    };
    for seed in [0, 1, 5, 50, u32::MAX] {
        let atlas = WorldAtlas::generate(seed, min).unwrap();
        atlas.validate().unwrap();
        assert_eq!(continent_count(&atlas), 8);
    }
    assert!(WorldAtlas::generate(0, AtlasSettings { width: 0, ..min }).is_err());
    assert!(WorldAtlas::generate(
        0,
        AtlasSettings {
            continents: 9,
            ..min
        }
    )
    .is_err());
    assert!(WorldAtlas::generate(
        0,
        AtlasSettings {
            site_density: 255,
            ..min
        }
    )
    .is_err());
}

#[test]
fn imports_reject_stale_coordinates_duplicate_ids_and_invalid_site_metadata() {
    let mut atlas = WorldAtlas::generate(31, AtlasSettings::default()).unwrap();
    atlas.tiles.swap(0, 1);
    assert!(atlas.validate().is_err());
    atlas.tiles.swap(0, 1);
    let city = atlas.sites[0].clone();
    atlas.sites[1].place_id.clone_from(&city.place_id);
    assert!(atlas.validate().is_err());
    atlas.sites[1].place_id = "atlas_other".into();
    atlas.sites[1].floors = Some(6);
    assert!(atlas.validate().is_err());
}

#[test]
fn manual_edits_validate_the_final_terrain_and_site_positions_as_one_change() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let mut city = atlas.sites[0].clone();
    let village = atlas.sites[1].clone();
    city.x = village.x;
    city.y = village.y;
    let old_city = atlas.sites[0].hex();
    let flooded = AtlasTile {
        x: old_city.x,
        y: old_city.y,
        biome: Biome::Ocean,
        biome_id: None,
        region_id: None,
    };
    let new = AtlasSite {
        place_id: "atlas_ca0d5e04895f4ea49eb1ed57c15fe3eb".into(),
        name: "Waystone".into(),
        kind: SiteKind::Shrine,
        x: atlas.start_hex().x,
        y: atlas.start_hex().y,
        buildings: Vec::new(),
        floors: None,
        faction_id: None,
        description: String::new(),
        notes: Vec::new(),
    };
    let edits = AtlasEdits {
        tiles: vec![flooded.clone()],
        sites: vec![city.clone(), new.clone()],
        removed_sites: vec![village.place_id.clone()],
    };
    let changed = atlas.edited(edits).unwrap();
    assert_eq!(changed.site(&city.place_id), Some(&city));
    assert_eq!(changed.site(&new.place_id), Some(&new));
    assert!(changed.site(&village.place_id).is_none());
    assert_eq!(changed.tile(old_city), Some(&flooded));
    assert_ne!(changed.revision(), atlas.revision());
    assert!(!changed.same_cartography(&atlas));

    let mut swap_city = city.clone();
    swap_city.name = "Coastal City".into();
    let mut swap_village = village;
    swap_village.x = old_city.x;
    swap_village.y = old_city.y;
    let swap = atlas
        .edited(AtlasEdits {
            sites: vec![swap_city.clone(), swap_village.clone()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(swap.sites[..2], [swap_city.clone(), swap_village]);
    assert!(!swap.same_cartography(&atlas));
    assert_ne!(atlas.revision(), swap.revision());
    assert_eq!(
        swap.edited(AtlasEdits {
            sites: vec![swap_city],
            ..Default::default()
        })
        .unwrap()
        .revision(),
        swap.revision()
    );
}

#[test]
fn manual_edits_reject_ambiguous_and_invalid_batches_but_allow_an_empty_catalog() {
    let atlas = WorldAtlas::generate(7, Default::default()).unwrap();
    let site = &atlas.sites[0];
    let water = AtlasTile {
        x: site.x,
        y: site.y,
        biome: Biome::Ocean,
        biome_id: None,
        region_id: None,
    };
    let id = site.place_id.clone();
    let mut invalid_site = site.clone();
    invalid_site.x = atlas.settings.width;
    for edits in [
        AtlasEdits {
            tiles: vec![water.clone(), water.clone()],
            ..Default::default()
        },
        AtlasEdits {
            tiles: vec![water.clone()],
            ..Default::default()
        },
        AtlasEdits {
            tiles: vec![AtlasTile {
                x: atlas.settings.width,
                ..water
            }],
            ..Default::default()
        },
        AtlasEdits {
            sites: vec![site.clone(), site.clone()],
            ..Default::default()
        },
        AtlasEdits {
            sites: vec![invalid_site],
            ..Default::default()
        },
        AtlasEdits {
            sites: vec![site.clone()],
            removed_sites: vec![id.clone()],
            ..Default::default()
        },
        AtlasEdits {
            removed_sites: vec![id.clone(), id],
            ..Default::default()
        },
        AtlasEdits {
            removed_sites: vec!["atlas_missing".into()],
            ..Default::default()
        },
    ] {
        assert!(atlas.edited(edits).is_err());
    }

    let empty = atlas
        .edited(AtlasEdits {
            removed_sites: atlas.sites.iter().map(|s| s.place_id.clone()).collect(),
            ..Default::default()
        })
        .unwrap();
    assert!(empty.sites.is_empty());
    assert!(empty.tile(empty.start_hex()).unwrap().biome.is_land());
}

#[test]
fn ruins_and_dungeons_do_not_displace_or_rename_settlements() {
    use gml_types::ContentLocale;
    let build = |towns, dungeons| {
        let settings = AtlasSettings {
            width: 120,
            height: 80,
            settlement_density: Some(towns),
            dungeon_density: Some(dungeons),
            ..Default::default()
        };
        AtlasGeneration {
            settings,
            ..Default::default()
        }
        .build(126, ContentLocale::Russian, None)
    };
    let sparse = build(3, 0).unwrap();
    let rich = build(3, 10).unwrap();
    let dense = build(8, 10).unwrap();
    let count =
        |map: &WorldAtlas, kind: SiteKind| map.sites.iter().filter(|s| s.kind == kind).count();
    let town_count = |map: &WorldAtlas| map.sites.iter().filter(|s| s.kind.is_settlement()).count();
    assert_eq!(town_count(&sparse), 13);
    assert_eq!(town_count(&rich), 13);
    assert_eq!(town_count(&dense), 35);
    assert_eq!(sparse.tiles, rich.tiles);
    assert_eq!(sparse.geography, rich.geography);
    assert!(rich.sites.starts_with(&sparse.sites));
    for kind in [SiteKind::Dungeon, SiteKind::Ruin] {
        assert_eq!(count(&sparse, kind), 0);
        assert_eq!(count(&rich, kind), 22);
        assert_eq!(count(&dense, kind), 22);
    }
    assert!(build(0, 10).is_err());
    assert!(build(81, 10).is_err());
    assert!(build(1, 101).is_err());
    let legacy: AtlasSettings = serde_json::from_str(r#"{"site_density":1}"#).unwrap();
    assert!(!serde_json::to_value(legacy)
        .unwrap()
        .as_object()
        .unwrap()
        .contains_key("dungeon_density"));
}
