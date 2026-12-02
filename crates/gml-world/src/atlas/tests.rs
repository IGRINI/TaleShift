use std::collections::{BTreeSet, VecDeque};

use super::*;

fn continent_count(atlas: &WorldAtlas) -> usize {
    let mut land: BTreeSet<_> = atlas
        .tiles
        .iter()
        .filter(|tile| tile.biome.is_land())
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
