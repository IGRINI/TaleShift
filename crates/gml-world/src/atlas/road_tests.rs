use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::*;

fn walk(start: AtlasHex, neighbors: impl Fn(AtlasHex) -> Vec<AtlasHex>) -> BTreeSet<AtlasHex> {
    let mut reached = BTreeSet::from([start]);
    let mut pending = VecDeque::from([start]);
    while let Some(at) = pending.pop_front() {
        for next in neighbors(at) {
            if reached.insert(next) {
                pending.push_back(next);
            }
        }
    }
    reached
}

fn assert_connected_towns(atlas: &WorldAtlas) {
    let mut roads = BTreeMap::<_, Vec<_>>::new();
    for edge in &atlas.geography.roads {
        assert_eq!(edge.from.distance(edge.to), 1);
        for (a, b) in [(edge.from, edge.to), (edge.to, edge.from)] {
            assert!(atlas.tile(a).unwrap().biome.is_land());
            roads.entry(a).or_default().push(b);
        }
    }
    let mut towns: BTreeSet<_> = atlas
        .sites
        .iter()
        .filter(|s| matches!(s.kind, SiteKind::City | SiteKind::Village))
        .map(AtlasSite::hex)
        .collect();
    for (hex, neighbors) in &roads {
        assert!(neighbors.len() >= 2 || towns.contains(hex));
    }
    while let Some(town) = towns.pop_first() {
        let reachable = walk(town, |hex| {
            hex.neighbors(atlas.settings.width, atlas.settings.height)
                .filter(|&n| atlas.tile(n).unwrap().biome.is_land())
                .collect()
        });
        let connected = walk(town, |hex| roads.get(&hex).cloned().unwrap_or_default());
        assert!(towns
            .intersection(&reachable)
            .all(|hex| connected.contains(hex)));
        towns.retain(|hex| !reachable.contains(hex));
    }
}

#[test]
fn roads_connect_settlements_on_each_landmass_and_detour_around_flooded_hexes() {
    for seed in [0, 7, 42, 312] {
        let atlas = WorldAtlas::generate(seed, Default::default()).unwrap();
        assert!(!atlas.geography.roads.is_empty());
        assert_connected_towns(&atlas);
        let site_cells: BTreeSet<_> = atlas.sites.iter().map(AtlasSite::hex).collect();
        let at = atlas
            .geography
            .roads
            .iter()
            .flat_map(|edge| [edge.from, edge.to])
            .find(|h| !site_cells.contains(h))
            .unwrap();
        let flooded = atlas
            .edited(AtlasEdits {
                tiles: vec![AtlasTile {
                    x: at.x,
                    y: at.y,
                    biome: Biome::Ocean,
                    biome_id: None,
                    region_id: None,
                }],
                ..Default::default()
            })
            .unwrap();
        assert!(!flooded.local_geography(at).unwrap().road);
        assert_connected_towns(&flooded);
        let empty = atlas
            .edited(AtlasEdits {
                removed_sites: atlas.sites.iter().map(|s| s.place_id.clone()).collect(),
                ..Default::default()
            })
            .unwrap();
        assert!(empty.geography.roads.is_empty() && empty.geography.bridges.is_empty());
    }
}

#[test]
fn a_bridge_sits_on_both_curves_and_a_road_on_the_same_bank_needs_none() {
    let origin = AtlasHex { x: 6, y: 6 };
    let road = RoadSegment {
        from: origin,
        to: AtlasHex { x: 7, y: 6 },
    };
    let across = RiverSegment {
        from: origin,
        to: AtlasHex { x: 6, y: 7 },
    };
    let away = RiverSegment {
        from: AtlasHex { x: 5, y: 5 },
        to: origin,
    };
    let bridges = paths::bridges(&[road], &[across, away]);
    assert_eq!(bridges.len(), 1);
    let bridge = bridges[0];
    assert_eq!(
        (bridge.hex, bridge.road, bridge.river),
        (origin, road, across)
    );
    let point = road.point(f64::from(bridge.road_t) / 1000.0);
    let start = across.from.center();
    let end = across.to.center();
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let river_t = ((point.0 - start.0) * dx + (point.1 - start.1) * dy) / (dx * dx + dy * dy);
    let river = across.point(river_t);
    assert!((river.0 - point.0).hypot(river.1 - point.1) < 0.002);
}

#[test]
fn roads_follow_the_bank_and_a_relocated_town_joins_the_network() {
    let mut atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let (width, height) = (atlas.settings.width, atlas.settings.height);
    let land = |hex| atlas.tile(hex).unwrap().biome.is_land();
    let river = *atlas
        .geography
        .rivers
        .iter()
        .find(|edge| {
            land(edge.to)
                && edge
                    .from
                    .neighbors(width, height)
                    .any(|hex| land(hex) && hex.distance(edge.to) == 1)
        })
        .unwrap();
    atlas
        .sites
        .retain(|s| matches!(s.kind, SiteKind::City | SiteKind::Village));
    atlas.sites.truncate(2);
    for (site, hex) in atlas.sites.iter_mut().zip([river.from, river.to]) {
        site.x = hex.x;
        site.y = hex.y;
    }
    atlas.rebuild_roads();
    atlas.validate().unwrap();
    assert_connected_towns(&atlas);
    assert!(!atlas
        .geography
        .roads
        .contains(&RoadSegment::between(river.from, river.to)));
    let new_hex = river
        .to
        .neighbors(width, height)
        .find(|&hex| {
            atlas.tile(hex).unwrap().biome.is_land() && !atlas.local_geography(hex).unwrap().road
        })
        .unwrap();
    let mut town = atlas.sites[0].clone();
    town.x = new_hex.x;
    town.y = new_hex.y;
    let moved = atlas
        .edited(AtlasEdits {
            sites: vec![town.clone()],
            ..Default::default()
        })
        .unwrap();
    assert!(moved.local_geography(new_hex).unwrap().road);
    assert_connected_towns(&moved);
    town.name = "New name".into();
    let renamed = moved
        .edited(AtlasEdits {
            sites: vec![town],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(renamed.geography, moved.geography);
}

#[test]
fn crossing_disclosure_requires_both_routes_and_gives_the_gm_road_directions() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let bridge = atlas
        .geography
        .bridges
        .iter()
        .find(|b| RoadSegment::between(b.river.from, b.river.to) != b.road)
        .unwrap();
    let local = atlas.local_geography(bridge.hex).unwrap();
    assert!(local.road && local.river && local.bridge);
    assert!(local.road_to.contains(&if bridge.hex == bridge.road.from {
        bridge.road.to
    } else {
        bridge.road.from
    }));
    let mut known = AtlasDiscovery::default();
    known.learn_tile(&atlas, bridge.road.from);
    assert!(!atlas
        .view(&known, true, true)
        .geography
        .roads
        .contains(&bridge.road));
    known.learn_tile(&atlas, bridge.road.to);
    let road_only = atlas.view(&known, true, true);
    assert!(road_only.geography.roads.contains(&bridge.road));
    assert!(!road_only.geography.bridges.contains(bridge));
    for hex in [bridge.river.from, bridge.river.to] {
        known.learn_tile(&atlas, hex);
    }
    assert!(atlas
        .view(&known, true, true)
        .geography
        .bridges
        .contains(bridge));
    let mut invalid = atlas.clone();
    invalid.geography.bridges.clear();
    assert!(invalid.validate().is_err());
    let mut invalid = atlas;
    invalid.geography.roads.push(invalid.geography.roads[0]);
    assert!(invalid.validate().is_err());
}

#[test]
fn regional_travel_distance_counts_only_connected_road_steps() {
    let mut atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let cell = |x, y| AtlasHex { x, y };
    let start = cell(4, 4);
    let end = cell(4, 5);
    let chain = [start, cell(5, 4), cell(5, 5), end];
    let detached = cell(3, 7);
    atlas.geography.roads = chain
        .windows(2)
        .map(|pair| RoadSegment::between(pair[0], pair[1]))
        .chain([RoadSegment::between(detached, cell(3, 8))])
        .collect();
    let km = u32::from(atlas.settings.km_per_hex);
    let reachable = atlas.road_distances_from(start);
    assert_eq!(start.distance(end), 1);
    assert_eq!(reachable.len(), 4);
    assert_eq!(reachable[&end], 3 * km);
    assert_eq!(reachable[&start], 0);
    assert!(!reachable.contains_key(&detached));
    assert!(atlas.road_distances_from(cell(0, 0)).is_empty());
}
