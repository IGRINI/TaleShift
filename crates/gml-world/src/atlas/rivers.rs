use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use super::{
    generator::{hex_at, lattice, noise},
    AtlasHex, AtlasSettings, AtlasTile, Biome, RiverSegment,
};

fn relief(seed: u32, tile: &AtlasTile) -> u32 {
    let terrain = match tile.biome {
        Biome::Ocean | Biome::Coast => return 0,
        Biome::Wetlands => 5,
        Biome::Hills => 70,
        Biome::Mountains => 140,
        _ => 28,
    };
    terrain + (45.0 * noise(seed ^ 0x49a32, tile.x.into(), tile.y.into(), 4.3)) as u32
}

pub(super) fn generate(
    seed: u32,
    settings: &AtlasSettings,
    tiles: &[AtlasTile],
) -> Vec<RiverSegment> {
    if settings.river_density == 0 {
        return Vec::new();
    }
    let heights: Vec<_> = tiles.iter().map(|t| relief(seed, t)).collect();
    let mut distance = vec![u32::MAX; tiles.len()];
    let mut steps = vec![0u16; tiles.len()];
    let mut downstream = vec![None; tiles.len()];
    let mut frontier = BinaryHeap::new();
    for (i, tile) in tiles.iter().enumerate() {
        if !tile.biome.is_land() {
            distance[i] = 0;
            frontier.push(Reverse((0u32, i)));
        }
    }
    while let Some(Reverse((cost, i))) = frontier.pop() {
        if distance[i] != cost {
            continue;
        }
        for hex in tiles[i].hex().neighbors(settings.width, settings.height) {
            let j = hex.index(settings.width);
            if !tiles[j].biome.is_land() {
                continue;
            }
            let channel = (lattice(seed ^ 971, i as i32, j as i32) * 55.0) as u32;
            let climb = heights[i].saturating_sub(heights[j]);
            let next = cost + 28 + channel + climb * 3;
            if next < distance[j] {
                distance[j] = next;
                steps[j] = steps[i] + 1;
                downstream[j] = Some(i);
                frontier.push(Reverse((next, j)));
            }
        }
    }
    let mut sources: Vec<_> = tiles
        .iter()
        .enumerate()
        .filter(|(i, _)| steps[*i] >= 2)
        .map(|(i, tile)| {
            let rain = (lattice(seed ^ 513, tile.x.into(), tile.y.into()) * 220.0) as u32;
            (u32::from(steps[i]) * 45 + heights[i] + rain, i)
        })
        .collect();
    sources.sort_unstable_by(|a, b| b.cmp(a));
    let desired = (tiles.iter().filter(|t| t.biome.is_land()).count()
        * usize::from(settings.river_density))
    .div_ceil(135);
    let mut drawn = vec![false; tiles.len()];
    let mut headwaters = vec![false; tiles.len()];
    let mut streams = 0;
    for (_, source) in sources {
        if streams == desired {
            break;
        }
        if headwaters[source] || drawn[source] {
            continue;
        }
        let mut path = Vec::new();
        let mut at = source;
        while let Some(next) = downstream[at] {
            if drawn[at] {
                break;
            }
            path.push(at);
            at = next;
        }
        if path.len() < 2 {
            continue;
        }
        for i in path {
            drawn[i] = true;
        }
        let source = tiles[source].hex();
        for near in source.neighbors(settings.width, settings.height) {
            for other in near.neighbors(settings.width, settings.height) {
                headwaters[other.index(settings.width)] = true;
            }
        }
        streams += 1;
    }
    let mut segments: Vec<_> = downstream
        .into_iter()
        .enumerate()
        .filter(|(i, _)| drawn[*i])
        .filter_map(|(i, j)| {
            j.map(|to| RiverSegment {
                from: tiles[i].hex(),
                to: tiles[to].hex(),
            })
        })
        .collect();
    segments.sort_unstable();
    segments
}

pub(super) fn draining(
    settings: &AtlasSettings,
    tiles: &[AtlasTile],
    segments: &[RiverSegment],
    repair: bool,
) -> Vec<RiverSegment> {
    let mut next = vec![None; tiles.len()];
    let mut receives = vec![false; tiles.len()];
    let inside = |h: AtlasHex| h.x < settings.width && h.y < settings.height;
    for segment in segments {
        if !inside(segment.from) || !inside(segment.to) || segment.from.distance(segment.to) != 1 {
            continue;
        }
        let from = segment.from.index(settings.width);
        let to = segment.to.index(settings.width);
        if tiles[from].biome.is_land() {
            next[from] = Some(to);
            receives[to] = true;
        }
    }
    if repair {
        for (i, tile) in tiles.iter().enumerate() {
            if receives[i] && next[i].is_none() && tile.biome.is_land() {
                next[i] = tile
                    .hex()
                    .neighbors(settings.width, settings.height)
                    .map(|h| h.index(settings.width))
                    .find(|&j| !tiles[j].biome.is_land());
            }
        }
    }
    let mut upstream = vec![Vec::new(); tiles.len()];
    for (i, link) in next.iter().enumerate() {
        if let Some(to) = link {
            upstream[*to].push(i);
        }
    }
    let mut queue: VecDeque<_> = tiles
        .iter()
        .enumerate()
        .filter(|(i, t)| !t.biome.is_land() && !upstream[*i].is_empty())
        .map(|(i, _)| i)
        .collect();
    let mut valid = Vec::new();
    while let Some(out) = queue.pop_front() {
        for &i in &upstream[out] {
            valid.push(RiverSegment {
                from: hex_at(i, settings.width),
                to: hex_at(out, settings.width),
            });
            queue.push_back(i);
        }
    }
    valid.sort_unstable();
    valid
}
