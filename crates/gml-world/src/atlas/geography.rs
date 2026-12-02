use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{
    generator::hex_at, landforms::SMALL_ISLAND_LIMIT, rivers, roads, AtlasBridge, AtlasHex,
    AtlasSettings, AtlasTile, RoadSegment, WorldAtlas,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RiverSegment {
    pub from: AtlasHex,
    pub to: AtlasHex,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtlasGeography {
    pub lakes: Vec<AtlasHex>,
    pub islands: Vec<AtlasHex>,
    pub rivers: Vec<RiverSegment>,
    pub roads: Vec<RoadSegment>,
    pub bridges: Vec<AtlasBridge>,
}

pub(super) fn open_water(settings: &AtlasSettings, water: impl Fn(usize) -> bool) -> Vec<bool> {
    let width = usize::from(settings.width);
    let height = usize::from(settings.height);
    let mut open = vec![false; width * height];
    let mut queue = VecDeque::new();
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            if (x == 0 || y == 0 || x + 1 == width || y + 1 == height) && water(i) {
                open[i] = true;
                queue.push_back(hex_at(i, settings.width));
            }
        }
    }
    while let Some(hex) = queue.pop_front() {
        for next in hex.neighbors(settings.width, settings.height) {
            let i = next.index(settings.width);
            if !open[i] && water(i) {
                open[i] = true;
                queue.push_back(next);
            }
        }
    }
    open
}

fn lake_cells(settings: &AtlasSettings, tiles: &[AtlasTile]) -> Vec<AtlasHex> {
    let sea = open_water(settings, |i| !tiles[i].biome.is_land());
    let mut lakes: Vec<_> = tiles
        .iter()
        .enumerate()
        .filter(|(i, t)| !t.biome.is_land() && !sea[*i])
        .map(|(_, t)| t.hex())
        .collect();
    lakes.sort_unstable();
    lakes
}

fn small_components(settings: &AtlasSettings, tiles: &[AtlasTile]) -> Vec<Vec<AtlasHex>> {
    let mut seen = vec![false; tiles.len()];
    let mut small = Vec::new();
    let mut queue = VecDeque::new();
    let mut group = Vec::new();
    for (i, tile) in tiles.iter().enumerate() {
        if seen[i] || !tile.biome.is_land() {
            continue;
        }
        group.clear();
        seen[i] = true;
        queue.push_back(tile.hex());
        while let Some(hex) = queue.pop_front() {
            group.push(hex);
            for other in hex.neighbors(settings.width, settings.height) {
                let i = other.index(settings.width);
                if !seen[i] && tiles[i].biome.is_land() {
                    seen[i] = true;
                    queue.push_back(other);
                }
            }
        }
        if group.len() <= SMALL_ISLAND_LIMIT {
            small.push(group.clone());
        }
    }
    small
}

impl AtlasGeography {
    pub fn is_empty(&self) -> bool {
        self.lakes.is_empty()
            && self.islands.is_empty()
            && self.rivers.is_empty()
            && self.roads.is_empty()
            && self.bridges.is_empty()
    }

    pub fn is_lake(&self, hex: AtlasHex) -> bool {
        self.lakes.binary_search(&hex).is_ok()
    }

    pub fn is_island(&self, hex: AtlasHex) -> bool {
        self.islands.binary_search(&hex).is_ok()
    }

    pub(super) fn generate(
        seed: u32,
        settings: &AtlasSettings,
        tiles: &[AtlasTile],
        islands: Vec<AtlasHex>,
    ) -> Self {
        Self {
            lakes: lake_cells(settings, tiles),
            islands,
            rivers: rivers::generate(seed, settings, tiles),
            ..Default::default()
        }
    }

    pub(super) fn visible(&self, known: impl Fn(AtlasHex) -> bool) -> Self {
        Self {
            lakes: self.lakes.iter().copied().filter(|h| known(*h)).collect(),
            islands: self.islands.iter().copied().filter(|h| known(*h)).collect(),
            rivers: self
                .rivers
                .iter()
                .copied()
                .filter(|s| known(s.from) && known(s.to))
                .collect(),
            roads: self
                .roads
                .iter()
                .copied()
                .filter(|s| known(s.from) && known(s.to))
                .collect(),
            bridges: self
                .bridges
                .iter()
                .copied()
                .filter(|b| {
                    known(b.road.from)
                        && known(b.road.to)
                        && known(b.river.from)
                        && known(b.river.to)
                })
                .collect(),
        }
    }

    pub(super) fn validate(&self, atlas: &WorldAtlas) -> Result<(), String> {
        if self.lakes.is_empty() && self.islands.is_empty() && self.rivers.is_empty() {
            return roads::validate(atlas);
        }
        if self.lakes != lake_cells(&atlas.settings, &atlas.tiles) {
            return Err("Lake hexes must match the enclosed bodies of water".into());
        }
        let declared: BTreeSet<_> = self.islands.iter().copied().collect();
        let mut complete = Vec::new();
        for group in small_components(&atlas.settings, &atlas.tiles) {
            if group.iter().any(|h| declared.contains(h)) {
                complete.extend(group);
            }
        }
        complete.sort_unstable();
        if complete != self.islands {
            return Err("Island hexes must cover complete detached small landmasses".into());
        }
        let retained = rivers::draining(&atlas.settings, &atlas.tiles, &self.rivers, false);
        if retained != self.rivers {
            return Err(
                "River segments must form connected, downhill drainage paths ending in water"
                    .into(),
            );
        }
        roads::validate(atlas)
    }

    pub(super) fn repair(previous: &WorldAtlas, next: &mut WorldAtlas) {
        Self::repair_water(previous, next);
        roads::repair(previous, next);
    }

    fn repair_water(previous: &WorldAtlas, next: &mut WorldAtlas) {
        if !previous
            .tiles
            .iter()
            .zip(&next.tiles)
            .any(|(a, b)| a.biome.is_land() != b.biome.is_land())
        {
            return;
        }
        let old_small = small_components(&previous.settings, &previous.tiles);
        let old_minor_mainland: BTreeSet<_> = old_small
            .into_iter()
            .flatten()
            .filter(|h| !previous.geography.is_island(*h))
            .collect();
        let mut islands = Vec::new();
        for group in small_components(&next.settings, &next.tiles) {
            if group.iter().any(|h| !old_minor_mainland.contains(h)) {
                islands.extend(group);
            }
        }
        islands.sort_unstable();
        next.geography.lakes = lake_cells(&next.settings, &next.tiles);
        next.geography.islands = islands;
        next.geography.rivers = rivers::draining(
            &next.settings,
            &next.tiles,
            &previous.geography.rivers,
            true,
        );
    }
}
