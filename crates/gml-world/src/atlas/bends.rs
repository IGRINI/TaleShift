use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{paths::Curve, AtlasGeography, AtlasHex, RiverSegment, RoadSegment};

const TRIM: f64 = 0.26;
const SCALE: f64 = 10_000.0;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasPathBends {
    pub roads: Vec<AtlasBend>,
    pub rivers: Vec<AtlasBend>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasBend {
    pub hex: AtlasHex,
    pub from: AtlasHex,
    pub to: AtlasHex,
    /// Cubic Bézier controls relative to the hex center, in ten-thousandths of its radius.
    pub controls: [[i16; 2]; 4],
}

impl AtlasBend {
    pub fn point(&self, t: f64) -> (f64, f64) {
        let s = 1.0 - t;
        let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
        let (cx, cy) = self.hex.center();
        let [dx, dy] = std::array::from_fn(|axis| {
            self.controls
                .iter()
                .zip(weights)
                .map(|(p, weight)| f64::from(p[axis]) * weight)
                .sum::<f64>()
                / SCALE
        });
        (cx + dx, cy + dy)
    }
}

struct Arm {
    neighbor: AtlasHex,
    curve: Curve,
    forward: bool,
}

impl Arm {
    fn controls(&self) -> [(f64, f64); 2] {
        let t = if self.forward { TRIM } else { 1.0 - TRIM };
        let sign = if self.forward { -1.0 } else { 1.0 };
        let (dx, dy) = self.curve.tangent(t);
        let (x, y) = self.curve.point(t);
        let handle = sign * 2.0 * TRIM / 3.0;
        [(x, y), (x + handle * dx, y + handle * dy)]
    }
}

fn network_bends(
    edges: impl Iterator<Item = (AtlasHex, AtlasHex, Curve)>,
    occupied: &BTreeSet<AtlasHex>,
    directed: bool,
) -> Vec<AtlasBend> {
    let mut arms = BTreeMap::<_, Vec<Arm>>::new();
    for (from, to, curve) in edges {
        for (hex, neighbor, forward) in [(from, to, true), (to, from, false)] {
            if !occupied.contains(&hex) {
                arms.entry(hex).or_default().push(Arm {
                    neighbor,
                    curve,
                    forward,
                });
            }
        }
    }
    arms.into_iter()
        .filter_map(|(hex, arms)| {
            let [first, second] = arms.as_slice() else {
                return None;
            };
            if directed && first.forward == second.forward {
                return None;
            }
            let (a, b) = if first.neighbor < second.neighbor {
                (first, second)
            } else {
                (second, first)
            };
            let [a0, a1] = a.controls();
            let [b0, b1] = b.controls();
            let (cx, cy) = hex.center();
            let controls = [a0, a1, b1, b0].map(|(x, y)| {
                [
                    ((x - cx) * SCALE).round() as i16,
                    ((y - cy) * SCALE).round() as i16,
                ]
            });
            Some(AtlasBend {
                hex,
                from: a.neighbor,
                to: b.neighbor,
                controls,
            })
        })
        .collect()
}

impl AtlasGeography {
    pub fn path_bends(&self) -> AtlasPathBends {
        let wet: BTreeSet<_> = self.rivers.iter().flat_map(|e| [e.from, e.to]).collect();
        let roads: BTreeSet<_> = self.roads.iter().flat_map(|e| [e.from, e.to]).collect();
        AtlasPathBends {
            roads: network_bends(
                self.roads.iter().map(|e| (e.from, e.to, e.curve())),
                &wet,
                false,
            ),
            rivers: network_bends(
                self.rivers.iter().map(|e| (e.from, e.to, e.curve())),
                &roads,
                true,
            ),
        }
    }
}

fn span(bends: &[AtlasBend], from: AtlasHex, to: AtlasHex) -> (f64, f64) {
    let trimmed = |hex: AtlasHex, neighbor: AtlasHex| {
        bends
            .binary_search_by_key(&hex, |b| b.hex)
            .is_ok_and(|index| {
                let bend = &bends[index];
                bend.from == neighbor || bend.to == neighbor
            })
    };
    (
        if trimmed(from, to) { TRIM } else { 0.0 },
        if trimmed(to, from) { 1.0 - TRIM } else { 1.0 },
    )
}

impl AtlasPathBends {
    pub fn is_empty(&self) -> bool {
        self.roads.is_empty() && self.rivers.is_empty()
    }

    pub fn road_span(&self, road: RoadSegment) -> (f64, f64) {
        span(&self.roads, road.from, road.to)
    }

    pub fn river_span(&self, river: RiverSegment) -> (f64, f64) {
        span(&self.rivers, river.from, river.to)
    }

    pub(super) fn retain_known(&mut self, known: impl Fn(AtlasHex) -> bool) {
        let visible = |b: &AtlasBend| known(b.hex) && known(b.from) && known(b.to);
        self.roads.retain(visible);
        self.rivers.retain(visible);
    }
}
