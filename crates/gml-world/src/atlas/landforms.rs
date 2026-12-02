use std::collections::{BTreeSet, VecDeque};

use crate::canon::ids::DetRng;

use super::{generator::hex_at, geography::open_water, AtlasHex, AtlasSettings};

pub(super) const ISLAND: usize = usize::MAX;
pub(super) const SMALL_ISLAND_LIMIT: usize = 7;
const CLOCKWISE: [usize; 6] = [0, 5, 4, 1, 2, 3];

pub(super) struct OpenChannels {
    checked: Vec<usize>,
    query: usize,
    pending: Vec<usize>,
}

impl OpenChannels {
    pub(super) fn new(total: usize) -> Self {
        Self {
            checked: vec![0; total],
            query: 0,
            pending: Vec::new(),
        }
    }

    pub(super) fn can_raise(
        &mut self,
        hex: AtlasHex,
        settings: &AtlasSettings,
        land: &[Option<usize>],
    ) -> bool {
        let neighbors: Vec<_> = hex
            .neighbors(settings.width, settings.height)
            .map(|p| p.index(settings.width))
            .collect();
        if neighbors.len() == 6 {
            let runs = (0..6)
                .filter(|&i| {
                    land[neighbors[CLOCKWISE[i]]].is_none()
                        && land[neighbors[CLOCKWISE[(i + 1) % 6]]].is_some()
                })
                .count();
            if runs <= 1 {
                return true;
            }
        }
        let blocked = hex.index(settings.width);
        for &start in neighbors.iter().filter(|&&i| land[i].is_none()) {
            self.query += 1;
            self.pending.clear();
            self.pending.push(start);
            self.checked[start] = self.query;
            let mut open = false;
            while let Some(i) = self.pending.pop() {
                let here = hex_at(i, settings.width);
                if here.x == 0
                    || here.y == 0
                    || here.x + 1 == settings.width
                    || here.y + 1 == settings.height
                {
                    open = true;
                    break;
                }
                for n in here.neighbors(settings.width, settings.height) {
                    let j = n.index(settings.width);
                    if j != blocked && land[j].is_none() && self.checked[j] != self.query {
                        self.checked[j] = self.query;
                        self.pending.push(j);
                    }
                }
            }
            if !open {
                return false;
            }
        }
        true
    }
}

fn compact_patch(
    index: usize,
    settings: &AtlasSettings,
    rng: &mut DetRng,
    wanted: usize,
    mut surrounded: impl FnMut(usize) -> bool,
) -> Vec<usize> {
    if !surrounded(index) {
        return Vec::new();
    }
    let hex = hex_at(index, settings.width);
    let ring: Vec<_> = hex.neighbors(settings.width, settings.height).collect();
    let mut patch = vec![index];
    if ring.len() != 6 {
        return patch;
    }
    let rotation = rng.below(6);
    for offset in 0..wanted.saturating_sub(1) {
        let next = ring[CLOCKWISE[(rotation + offset) % 6]].index(settings.width);
        if !surrounded(next) {
            break;
        }
        patch.push(next);
    }
    patch
}

fn basin(
    index: usize,
    owner: usize,
    settings: &AtlasSettings,
    land: &[Option<usize>],
    rng: &mut DetRng,
) -> Vec<usize> {
    let root = hex_at(index, settings.width);
    let inland = |h: AtlasHex| interior_ring(h, settings, |n| land[n] == Some(owner));
    if !inland(root) {
        return Vec::new();
    }
    let max_size = (land.len() / (30 * usize::from(settings.continents))).clamp(4, 22);
    let length = rng.range(1, max_size);
    let angle = rng.range(0, 359) as f64 * std::f64::consts::PI / 180.0;
    let narrowness = rng.range(0, 30) as f64 / 10.0;
    let mut patch = BTreeSet::from([index]);
    while patch.len() < length {
        let rim: BTreeSet<_> = patch
            .iter()
            .flat_map(|&i| hex_at(i, settings.width).neighbors(settings.width, settings.height))
            .filter(|h| {
                land[h.index(settings.width)] == Some(owner)
                    && !patch.contains(&h.index(settings.width))
                    && inland(*h)
            })
            .collect();
        let candidate = rim
            .into_iter()
            .filter(|h| {
                let ring: Vec<_> = h
                    .neighbors(settings.width, settings.height)
                    .map(|p| patch.contains(&p.index(settings.width)))
                    .collect();
                (0..6)
                    .filter(|&j| ring[CLOCKWISE[j]] && !ring[CLOCKWISE[(j + 1) % 6]])
                    .count()
                    == 1
            })
            .min_by_key(|h| {
                let dx = f64::from(h.x) - f64::from(root.x)
                    + 0.5 * (f64::from(h.y % 2) - f64::from(root.y % 2));
                let dy = 0.8660254 * (f64::from(h.y) - f64::from(root.y));
                let across = dx * angle.sin() - dy * angle.cos();
                (dx.hypot(dy) * 12.0 + across.abs() * narrowness * 16.0) as i32
                    + rng.below(31) as i32
            });
        let Some(next) = candidate else { break };
        patch.insert(next.index(settings.width));
    }
    patch.into_iter().collect()
}

fn shelf(settings: &AtlasSettings, sea: &[bool], land: &[Option<usize>]) -> Vec<bool> {
    let mut near = vec![false; land.len()];
    let mut queue = VecDeque::new();
    for (i, &is_sea) in sea.iter().enumerate() {
        let h = hex_at(i, settings.width);
        if is_sea
            && h.neighbors(settings.width, settings.height)
                .any(|p| land[p.index(settings.width)].is_some())
        {
            near[i] = true;
            queue.push_back((h, 1));
        }
    }
    while let Some((h, depth)) = queue.pop_front() {
        if depth == 5 {
            continue;
        }
        for p in h.neighbors(settings.width, settings.height) {
            let i = p.index(settings.width);
            if sea[i] && !near[i] {
                near[i] = true;
                queue.push_back((p, depth + 1));
            }
        }
    }
    near
}

fn place_island(
    index: usize,
    settings: &AtlasSettings,
    sea: &[bool],
    land: &mut [Option<usize>],
    budget: usize,
    rng: &mut DetRng,
) -> usize {
    let size = rng.range(1, SMALL_ISLAND_LIMIT.min(budget));
    let patch = compact_patch(index, settings, rng, size, |i| {
        sea[i]
            && land[i].is_none()
            && interior_ring(hex_at(i, settings.width), settings, |n| {
                sea[n] && land[n].is_none()
            })
    });
    for &i in &patch {
        land[i] = Some(ISLAND);
    }
    patch.len()
}

fn interior_ring(
    hex: AtlasHex,
    settings: &AtlasSettings,
    mut matches: impl FnMut(usize) -> bool,
) -> bool {
    hex.x > 0
        && hex.y > 0
        && hex.x + 1 < settings.width
        && hex.y + 1 < settings.height
        && hex
            .neighbors(settings.width, settings.height)
            .all(|n| matches(n.index(settings.width)))
}

pub(super) fn sculpt(
    seed: u32,
    settings: &AtlasSettings,
    land: &mut [Option<usize>],
    mut island_budget: usize,
    lake_cells: &mut [bool],
    anchors: &[usize],
) {
    if island_budget == 0 && settings.lake_density == 0 {
        return;
    }
    let mut rng = DetRng::from_parts(&["atlas-landforms-v1", &seed.to_string()]);
    let mut candidates: Vec<_> = (0..land.len()).collect();
    for i in (1..candidates.len()).rev() {
        candidates.swap(i, rng.below(i + 1));
    }
    let sea = open_water(settings, |i| land[i].is_none());
    let mut basins =
        (land.iter().flatten().count() * usize::from(settings.lake_density)).div_ceil(460);
    for &index in &candidates {
        if basins == 0 {
            break;
        }
        let Some(owner) = land[index] else { continue };
        let patch = basin(index, owner, settings, land, &mut rng);
        if patch.is_empty() || patch.iter().any(|i| anchors.contains(i)) {
            continue;
        }
        for i in patch {
            land[i] = None;
            lake_cells[i] = true;
        }
        basins -= 1;
    }
    if island_budget == 0 {
        return;
    }
    let near = shelf(settings, &sea, land);
    candidates.sort_by_key(|&i| !near[i] && i % 5 != 0);
    for index in candidates {
        if island_budget == 0 {
            break;
        }
        if !sea[index] || land[index].is_some() {
            continue;
        }
        let added = place_island(index, settings, &sea, land, island_budget, &mut rng);
        if added == 0 {
            continue;
        }
        island_budget -= added;
        let root = hex_at(index, settings.width);
        for _ in 0..rng.range(0, 6) {
            if island_budget == 0 {
                break;
            }
            let x = i32::from(root.x) + rng.range(0, 10) as i32 - 5;
            let y = i32::from(root.y) + rng.range(0, 10) as i32 - 5;
            if (0..i32::from(settings.width)).contains(&x)
                && (0..i32::from(settings.height)).contains(&y)
            {
                let i = AtlasHex {
                    x: x as u16,
                    y: y as u16,
                }
                .index(settings.width);
                island_budget -= place_island(i, settings, &sea, land, island_budget, &mut rng);
            }
        }
    }
}
