use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[test]
fn seeded_water_and_islands_match_topology_across_seeds() {
    let mut confluences = 0;
    let mut feeds_lake = false;
    let mut large_lake = false;
    for seed in [0, 1, 7, 17, 42, 49, 312, u32::MAX] {
        let map = WorldAtlas::generate(seed, Default::default()).unwrap();
        map.validate().unwrap();
        assert!(!map.geography.islands.is_empty());
        assert!(!map.geography.lakes.is_empty());
        let edges = &map.geography.rivers;
        assert!(!edges.is_empty());
        let flow: BTreeMap<_, _> = edges.iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(flow.len(), edges.len());
        let mut inflow = BTreeMap::new();
        for edge in edges {
            assert_eq!(edge.from.distance(edge.to), 1);
            assert!(map.tile(edge.from).unwrap().biome.is_land());
            *inflow.entry(edge.to).or_insert(0_u8) += 1;
            let mut end = edge.to;
            let mut seen = BTreeSet::new();
            while let Some(&next) = flow.get(&end) {
                assert!(seen.insert(end), "cycle at {end:?}");
                end = next;
            }
            assert!(!map.tile(end).unwrap().biome.is_land());
            feeds_lake |= map.geography.is_lake(end);
        }
        confluences += inflow
            .iter()
            .filter(|(h, n)| map.tile(**h).unwrap().biome.is_land() && **n >= 2)
            .count();
        for &origin in &map.geography.lakes {
            let mut basin = BTreeSet::from([origin]);
            let mut stack = vec![origin];
            while let Some(hex) = stack.pop() {
                assert!(
                    hex.x > 0
                        && hex.y > 0
                        && hex.x + 1 < map.settings.width
                        && hex.y + 1 < map.settings.height
                );
                for n in hex.neighbors(map.settings.width, map.settings.height) {
                    if !map.tile(n).unwrap().biome.is_land() && basin.insert(n) {
                        stack.push(n);
                    }
                }
            }
            large_lake |= basin.len() > 7;
        }
    }
    assert!(confluences > 0 && feeds_lake && large_lake);
}

#[test]
fn density_settings_and_fog_control_features_independently() {
    let sparse = AtlasSettings {
        river_density: 0,
        lake_density: 0,
        island_density: 0,
        ..Default::default()
    };
    let bare = WorldAtlas::generate(42, sparse).unwrap();
    let dry = |map: &WorldAtlas| {
        map.geography.lakes.is_empty()
            && map.geography.islands.is_empty()
            && map.geography.rivers.is_empty()
            && map.geography.bridges.is_empty()
    };
    assert!(dry(&bare));
    for seed in [0, 1, 7, 312, u32::MAX] {
        let map = WorldAtlas::generate(seed, sparse).unwrap();
        assert!(dry(&map), "unexpected water feature at seed {seed}");
        assert_eq!(
            map.tiles.iter().filter(|t| t.biome.is_land()).count(),
            map.tiles.len() * usize::from(sparse.land_percent) / 100
        );
    }
    let mut previous = 0;
    for density in 1..=3 {
        let map = WorldAtlas::generate(
            42,
            AtlasSettings {
                river_density: density,
                ..sparse
            },
        )
        .unwrap();
        assert!(map
            .tiles
            .iter()
            .zip(&bare.tiles)
            .all(|(a, b)| a.biome.is_land() == b.biome.is_land()));
        assert!(map.geography.rivers.len() > previous);
        previous = map.geography.rivers.len();
    }
    let map = WorldAtlas::generate(42, Default::default()).unwrap();
    let mut known = AtlasDiscovery::default();
    let edge = map.geography.rivers[0];
    known.learn_tile(&map, edge.from);
    let view = map.view(&known, true, true);
    assert!(view.geography.is_empty() && view.river_color.is_none());
    known.learn_tile(&map, edge.to);
    let view = map.view(&known, true, true);
    assert_eq!(view.geography.rivers, vec![edge]);
    assert_eq!(view.river_color.as_deref(), map.river_color());
    assert!(view
        .geography
        .lakes
        .iter()
        .chain(&view.geography.islands)
        .all(|hex| known.known_tiles.contains(hex)));
}

#[test]
fn edits_repair_only_water_boundaries_and_preexisting_channels() {
    let mut map = WorldAtlas::generate(42, Default::default()).unwrap();
    map.sites.clear();
    let paint = |hex: AtlasHex, biome| AtlasTile {
        x: hex.x,
        y: hex.y,
        biome,
        biome_id: None,
        region_id: None,
    };
    let junction = map
        .geography
        .rivers
        .iter()
        .find(|e| map.tile(e.to).unwrap().biome.is_land())
        .unwrap();
    let after = map
        .edited(AtlasEdits {
            tiles: vec![paint(junction.to, Biome::Coast)],
            ..Default::default()
        })
        .unwrap();
    assert!(after.geography.rivers.contains(junction));
    assert!(!after.geography.rivers.iter().any(|e| e.from == junction.to));
    assert!(after
        .geography
        .rivers
        .iter()
        .all(|e| map.geography.rivers.contains(e)));
    let distant = map
        .tiles
        .iter()
        .find(|t| {
            let h = t.hex();
            h.x > 1
                && h.y > 1
                && h.x + 2 < map.settings.width
                && h.y + 2 < map.settings.height
                && !t.biome.is_land()
                && h.neighbors(map.settings.width, map.settings.height)
                    .all(|n| !map.tile(n).unwrap().biome.is_land())
        })
        .unwrap()
        .hex();
    let raised = map
        .edited(AtlasEdits {
            tiles: vec![paint(distant, Biome::Plains)],
            ..Default::default()
        })
        .unwrap();
    assert!(raised.geography.is_island(distant));
    let filled = map
        .edited(AtlasEdits {
            tiles: map
                .geography
                .lakes
                .iter()
                .map(|&h| paint(h, Biome::Plains))
                .collect(),
            ..Default::default()
        })
        .unwrap();
    assert!(filled.geography.lakes.is_empty());
    filled.validate().unwrap();
    let mut invalid = map.clone();
    invalid.geography.rivers = vec![
        RiverSegment {
            from: junction.from,
            to: junction.to,
        },
        RiverSegment {
            from: junction.to,
            to: junction.from,
        },
    ];
    assert!(invalid.validate().is_err());
    let mut old = serde_json::json!(map);
    old.as_object_mut().unwrap().remove("geography");
    for key in ["river_density", "lake_density", "island_density"] {
        old["settings"].as_object_mut().unwrap().remove(key);
    }
    let old: WorldAtlas = serde_json::from_value(old).unwrap();
    assert!(old.geography.is_empty());
    assert_eq!(old.tiles, map.tiles);
    old.validate().unwrap();
}
