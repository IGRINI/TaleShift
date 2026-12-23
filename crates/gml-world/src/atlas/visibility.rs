use super::{AtlasDiscovery, AtlasHex, WorldAtlas};

impl AtlasDiscovery {
    pub(super) fn reveal_neighborhood(&mut self, atlas: &WorldAtlas, center: AtlasHex) -> bool {
        let before = self.known_tiles.len();
        self.known_tiles.insert(center);
        self.known_tiles
            .extend(center.neighbors(atlas.settings.width, atlas.settings.height));
        self.known_tiles.len() != before
    }

    pub(crate) fn reveal_path(&mut self, atlas: &WorldAtlas, path: &[AtlasHex]) {
        for &hex in path.iter().filter(|&&hex| atlas.tile(hex).is_some()) {
            self.reveal_neighborhood(atlas, hex);
        }
    }
}

impl WorldAtlas {
    pub(crate) fn hex_path(&self, from: AtlasHex, to: AtlasHex, road: bool) -> Vec<AtlasHex> {
        if self.tile(from).is_none() || self.tile(to).is_none() {
            return Vec::new();
        }
        let (width, height) = (self.settings.width, self.settings.height);
        let steps = i64::from(from.distance(to));
        if steps == 0 {
            return vec![from];
        }
        if road {
            if let Some(path) = self.road_path(from, to) {
                return path;
            }
        }
        let cube = |hex: AtlasHex| {
            let r = i64::from(hex.y);
            let q = i64::from(hex.x) - r / 2;
            [q, r, -q - r]
        };
        let (start, end) = (cube(from), cube(to));
        (0..=steps)
            .map(|step| {
                let scaled = [0, 1, 2].map(|i| (steps - step) * start[i] + step * end[i]);
                let mut rounded = scaled.map(|n| (n + steps / 2).div_euclid(steps));
                let adjust = (0..3)
                    .max_by_key(|&i| (rounded[i] * steps - scaled[i]).abs())
                    .unwrap();
                rounded[adjust] -= rounded.iter().sum::<i64>();
                let y = rounded[1].clamp(0, i64::from(height) - 1);
                let x = (rounded[0] + y / 2).clamp(0, i64::from(width) - 1);
                AtlasHex {
                    x: x as u16,
                    y: y as u16,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::RoadSegment;
    use std::collections::BTreeSet;

    #[test]
    fn lines_are_connected_reversible_and_bounded_on_both_row_parities() {
        let map = WorldAtlas::generate(42, Default::default()).unwrap();
        for from in [
            AtlasHex { x: 0, y: 0 },
            AtlasHex { x: 47, y: 1 },
            AtlasHex { x: 9, y: 23 },
        ] {
            for to in map.tiles.iter().map(|t| t.hex()) {
                let path = map.hex_path(from, to, false);
                assert_eq!(path.len(), usize::from(from.distance(to)) + 1);
                assert_eq!(path.first(), Some(&from));
                assert_eq!(path.last(), Some(&to));
                assert!(path.iter().all(|&h| map.tile(h).is_some()));
                assert!(path.windows(2).all(|p| p[0].distance(p[1]) == 1));
                assert!(path
                    .into_iter()
                    .eq(map.hex_path(to, from, false).into_iter().rev()));
            }
        }
    }

    #[test]
    fn road_follows_a_bend_while_flight_goes_straight() {
        let mut map = WorldAtlas::generate(42, Default::default()).unwrap();
        let a = AtlasHex { x: 4, y: 4 };
        let b = AtlasHex { x: 4, y: 5 };
        let c = AtlasHex { x: 5, y: 5 };
        let d = AtlasHex { x: 6, y: 4 };
        map.geography.roads = vec![
            RoadSegment { from: a, to: b },
            RoadSegment { from: b, to: c },
            RoadSegment { from: c, to: d },
        ];
        assert_eq!(map.hex_path(a, d, true), [a, b, c, d]);
        assert_eq!(map.hex_path(a, d, false), [a, AtlasHex { x: 5, y: 4 }, d]);
    }

    #[test]
    fn visit_reveals_exactly_one_ring_but_learning_a_point_does_not() {
        let map = WorldAtlas::generate(42, Default::default()).unwrap();
        for center in [
            AtlasHex { x: 0, y: 0 },
            AtlasHex { x: 10, y: 11 },
            AtlasHex { x: 10, y: 12 },
        ] {
            let mut seen = AtlasDiscovery::default();
            seen.learn_tile(&map, center);
            assert_eq!(seen.known_tiles.len(), 1);
            assert!(seen.visit_tile(&map, center));
            assert!(!seen.visit_tile(&map, center));
            let ring: BTreeSet<_> = map
                .tiles
                .iter()
                .map(|t| t.hex())
                .filter(|h| h.distance(center) <= 1)
                .collect();
            assert_eq!(seen.known_tiles, ring);
            assert_eq!(seen.visited_tiles, BTreeSet::from([center]));
            assert!(seen.known_sites.is_empty());
        }
    }
}
