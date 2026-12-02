use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{AtlasHex, RiverSegment};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RoadSegment {
    pub from: AtlasHex,
    pub to: AtlasHex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AtlasBridge {
    pub hex: AtlasHex,
    pub road: RoadSegment,
    pub river: RiverSegment,
    /// Bézier parameter at the river crossing, in thousandths.
    pub road_t: u16,
}

type Point = (f64, f64);

impl AtlasHex {
    /// Pointy-top map coordinates, in units of one hex radius.
    pub fn center(self) -> (f64, f64) {
        let col = f64::from(self.x) + 0.5 * f64::from(self.y % 2) + 0.5;
        (col * 3.0_f64.sqrt(), 1.5 * f64::from(self.y) + 1.0)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Curve {
    start: Point,
    delta: Point,
    bend: f64,
}

impl Curve {
    fn new(from: AtlasHex, to: AtlasHex, bend: f64, offset: f64) -> Self {
        let (x, y) = from.center();
        let end = to.center();
        Self {
            start: (x, y + offset),
            delta: (end.0 - x, end.1 - y),
            bend,
        }
    }

    pub(super) fn point(&self, t: f64) -> Point {
        let offset = 2.0 * t * (1.0 - t) * self.bend;
        let (dx, dy) = self.delta;
        (
            self.start.0 + dx * t - dy * offset,
            self.start.1 + dy * t + dx * offset,
        )
    }

    pub(super) fn tangent(&self, t: f64) -> Point {
        let slope = 2.0 * (1.0 - 2.0 * t) * self.bend;
        let (dx, dy) = self.delta;
        (dx - dy * slope, dy + dx * slope)
    }

    fn project(&self, (x, y): Point) -> (f64, f64) {
        let (dx, dy) = self.delta;
        let squared = dx * dx + dy * dy;
        ((x * dx + y * dy) / squared, (dx * y - dy * x) / squared)
    }

    fn crossings(&self, river: &Self) -> Vec<f64> {
        let (dx, dy) = self.delta;
        let offset = 2.0 * self.bend;
        let projections = [
            river.project((self.start.0 - river.start.0, self.start.1 - river.start.1)),
            river.project((dx - dy * offset, dy + dx * offset)),
            river.project((dy * offset, -dx * offset)),
        ];
        let mut equation = [0.0; 5];
        let water_bend = 2.0 * river.bend;
        for (i, (along, across)) in projections.iter().enumerate() {
            equation[i] += across - water_bend * along;
            for (j, (other, _)) in projections.iter().enumerate() {
                equation[i + j] += water_bend * along * other;
            }
        }
        crossing_roots(&equation)
            .into_iter()
            .filter(|&t| {
                let along = projections[0].0 + t * (projections[1].0 + t * projections[2].0);
                (0.0..=1.0).contains(&along)
            })
            .collect()
    }
}

fn crossing_roots(coefficients: &[f64]) -> Vec<f64> {
    let Some(degree) = coefficients.iter().rposition(|c| c.abs() > 1e-12) else {
        return Vec::new();
    };
    if degree == 0 {
        return Vec::new();
    }
    if degree == 1 {
        let root = -coefficients[0] / coefficients[1];
        return (0.0..=1.0)
            .contains(&root)
            .then_some(root)
            .into_iter()
            .collect();
    }
    let derivative: Vec<_> = (1..=degree).map(|i| coefficients[i] * i as f64).collect();
    let value = |t: f64| {
        coefficients[..=degree]
            .iter()
            .rev()
            .fold(0.0, |sum, c| sum * t + c)
    };
    let mut lower = 0.0;
    let mut roots = Vec::new();
    for upper in crossing_roots(&derivative).into_iter().chain([1.0]) {
        let mut left = lower;
        let mut right = upper;
        let left_value = value(left);
        if left_value * value(right) < 0.0 {
            for _ in 0..32 {
                let mid = (left + right) * 0.5;
                if left_value * value(mid) > 0.0 {
                    left = mid;
                } else {
                    right = mid;
                }
            }
            roots.push((left + right) * 0.5);
        }
        lower = upper;
    }
    roots
}

impl RoadSegment {
    pub(super) fn between(a: AtlasHex, b: AtlasHex) -> Self {
        Self {
            from: a.min(b),
            to: a.max(b),
        }
    }

    pub(super) fn curve(self) -> Curve {
        let (ax, ay) = (u32::from(self.from.x), u32::from(self.from.y));
        let (bx, by) = (u32::from(self.to.x), u32::from(self.to.y));
        let side = if (ax + 3 * ay + bx + by) % 2 == 0 {
            -1.0
        } else {
            1.0
        };
        let bend = side * (0.075 + 0.02 * f64::from((ax + ay + 3 * bx + by) % 3));
        Curve::new(self.from, self.to, bend, 0.32)
    }

    pub fn point(self, t: f64) -> (f64, f64) {
        self.curve().point(t)
    }
}

impl RiverSegment {
    pub(super) fn curve(self) -> Curve {
        let (ax, ay) = (u32::from(self.from.x), u32::from(self.from.y));
        let (bx, by) = (u32::from(self.to.x), u32::from(self.to.y));
        let side = if (ax + ay + 2 * bx + 3 * by) % 2 == 0 {
            -1.0
        } else {
            1.0
        };
        let bend = side * (0.18 + 0.035 * f64::from((3 * ax + 7 * ay + bx + by) % 4));
        Curve::new(self.from, self.to, bend, 0.0)
    }

    pub fn point(self, t: f64) -> (f64, f64) {
        self.curve().point(t)
    }
}

pub(super) fn bridges(roads: &[RoadSegment], rivers: &[RiverSegment]) -> Vec<AtlasBridge> {
    if roads.is_empty() || rivers.is_empty() {
        return Vec::new();
    }
    let mut by_hex = BTreeMap::<_, Vec<_>>::new();
    for &river in rivers {
        by_hex.entry(river.from).or_default().push(river);
        by_hex.entry(river.to).or_default().push(river);
    }
    let mut crossings = Vec::new();
    for &road in roads {
        let water: BTreeSet<_> = [road.from, road.to]
            .iter()
            .filter_map(|hex| by_hex.get(hex))
            .flatten()
            .copied()
            .collect();
        let route = road.curve();
        for river in water {
            for t in route.crossings(&river.curve()) {
                let (x, y) = route.point(t);
                let distance = |hex: AtlasHex| {
                    let (cx, cy) = hex.center();
                    (cx - x).powi(2) + (cy - y).powi(2)
                };
                let hex = if distance(road.from) <= distance(road.to) {
                    road.from
                } else {
                    road.to
                };
                crossings.push(AtlasBridge {
                    hex,
                    road,
                    river,
                    road_t: (t * 1000.0).round() as u16,
                });
            }
        }
    }
    crossings.sort_unstable();
    crossings.dedup();
    crossings
}
