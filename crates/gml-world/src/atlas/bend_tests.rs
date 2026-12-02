use super::{paths::Curve, *};

fn verify_join(bend: &AtlasBend, segment: impl Fn(AtlasHex) -> (AtlasHex, Curve, (f64, f64))) {
    for (neighbor, entering) in [(bend.from, true), (bend.to, false)] {
        let (start, curve, (lo, hi)) = segment(neighbor);
        let t = if start == bend.hex { lo } else { hi };
        let p = curve.point(t);
        let q = bend.point(if entering { 0.0 } else { 1.0 });
        assert!((p.0 - q.0).hypot(p.1 - q.1) < 0.00008);
        let (dx, dy) = curve.tangent(t);
        let direction = if entering == (start == bend.hex) {
            -1.0
        } else {
            1.0
        };
        let inside = bend.point(if entering { 0.0001 } else { 0.9999 });
        let (ux, uy) = if entering {
            (inside.0 - q.0, inside.1 - q.1)
        } else {
            (q.0 - inside.0, q.1 - inside.1)
        };
        let cos = direction * (ux * dx + uy * dy) / (ux.hypot(uy) * dx.hypot(dy));
        assert!(cos > 0.99999, "corner at {q:?} on {bend:?}");
    }
    for [x, y] in bend.controls {
        let (dx, dy) = (f64::from(x.abs()) / 10_000.0, f64::from(y.abs()) / 10_000.0);
        assert!(dx < 3.0_f64.sqrt() / 2.0 && dy + dx / 3.0_f64.sqrt() < 1.0);
    }
}

#[test]
fn transit_fillets_have_continuous_tangents_and_preserve_every_bridge() {
    for seed in [0, 42, u32::MAX] {
        verify_bends_and_bridges(seed);
    }
}

fn verify_bends_and_bridges(seed: u32) {
    let atlas = WorldAtlas::generate(seed, Default::default()).unwrap();
    let bends = atlas.geography.path_bends();
    assert!(!bends.roads.is_empty() && !bends.rivers.is_empty());
    for bend in &bends.roads {
        verify_join(bend, |neighbor| {
            let edge = RoadSegment::between(bend.hex, neighbor);
            (edge.from, edge.curve(), bends.road_span(edge))
        });
    }
    for bend in &bends.rivers {
        verify_join(bend, |neighbor| {
            let edge = atlas
                .geography
                .rivers
                .iter()
                .find(|edge| {
                    (edge.from == bend.hex && edge.to == neighbor)
                        || (edge.to == bend.hex && edge.from == neighbor)
                })
                .unwrap();
            (edge.from, edge.curve(), bends.river_span(*edge))
        });
    }
    for bridge in &atlas.geography.bridges {
        let road_t = f64::from(bridge.road_t) / 1000.0;
        let (lo, hi) = bends.road_span(bridge.road);
        assert!((lo..=hi).contains(&road_t));
        let p = bridge.road.point(road_t);
        let start = bridge.river.from.center();
        let end = bridge.river.to.center();
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let river_t = ((p.0 - start.0) * dx + (p.1 - start.1) * dy) / (dx * dx + dy * dy);
        let (lo, hi) = bends.river_span(bridge.river);
        assert!((lo..=hi).contains(&river_t));
        let q = bridge.river.point(river_t);
        assert!((p.0 - q.0).hypot(p.1 - q.1) < 0.002);
    }
}

#[test]
fn discovering_a_single_branch_keeps_the_other_end_of_the_bend_hidden() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let bends = atlas.geography.path_bends();
    let mut discovery = AtlasDiscovery::default();
    let bend = &bends.roads[0];
    discovery.learn_tile(&atlas, bend.hex);
    discovery.learn_tile(&atlas, bend.from);
    let cut = atlas.view(&discovery, true, true);
    assert!(cut.path_bends.roads.is_empty());
    discovery.learn_tile(&atlas, bend.to);
    let joined = atlas.view(&discovery, true, true);
    assert_eq!(joined.path_bends.roads, [bend.clone()]);
}
