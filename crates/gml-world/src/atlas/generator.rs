use std::collections::BinaryHeap;

use crate::canon::ids::DetRng;

use super::{AtlasHex, AtlasRegion, AtlasSettings, AtlasTile, Biome};

struct Continent {
    center: AtlasHex,
    stretch: f64,
    size: f64,
}

pub(super) fn lattice(seed: u32, x: i32, y: i32) -> f64 {
    let mut value =
        seed ^ (x as u32).wrapping_mul(0x9e37_79b9) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
    value ^= value >> 16;
    value = value.wrapping_mul(0x21f0_aaad);
    value ^= value >> 15;
    value = value.wrapping_mul(0x735a_2d97);
    f64::from(value ^ (value >> 15)) / f64::from(u32::MAX)
}

pub(super) fn noise(seed: u32, x: f64, y: f64, scale: f64) -> f64 {
    let x = x / scale;
    let y = y / scale;
    let (left, top) = (x.floor() as i32, y.floor() as i32);
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let lerp = |a, b, t| a + (b - a) * t;
    let blend_x = smooth(x.fract());
    let top_value = lerp(
        lattice(seed, left, top),
        lattice(seed, left + 1, top),
        blend_x,
    );
    let bottom_value = lerp(
        lattice(seed, left, top + 1),
        lattice(seed, left + 1, top + 1),
        blend_x,
    );
    lerp(top_value, bottom_value, smooth(y.fract()))
}

fn centers(settings: &AtlasSettings, rng: &mut DetRng) -> Vec<Continent> {
    let mut continents: Vec<Continent> = Vec::new();
    let margin_x = usize::from(settings.width / 6).max(2);
    let margin_y = usize::from(settings.height / 6).max(2);
    for _ in 0..settings.continents {
        let candidate = |rng: &mut DetRng| AtlasHex {
            x: rng.range(margin_x, usize::from(settings.width) - 1 - margin_x) as u16,
            y: rng.range(margin_y, usize::from(settings.height) - 1 - margin_y) as u16,
        };
        let mut center = candidate(rng);
        if !continents.is_empty() {
            let separation = |hex: AtlasHex| {
                continents
                    .iter()
                    .map(|continent| {
                        let dx = i32::from(hex.x) - i32::from(continent.center.x);
                        let dy = i32::from(hex.y) - i32::from(continent.center.y);
                        dx * dx + dy * dy
                    })
                    .min()
                    .unwrap_or_default()
            };
            for _ in 0..64 {
                let other = candidate(rng);
                if separation(other) > separation(center) {
                    center = other;
                }
            }
        }
        continents.push(Continent {
            center,
            stretch: 0.65 + rng.range(0, 85) as f64 / 100.0,
            size: 0.85 + rng.range(0, 45) as f64 / 100.0,
        });
    }
    continents
}

pub(super) fn hex_at(index: usize, width: u16) -> AtlasHex {
    AtlasHex {
        x: (index % usize::from(width)) as u16,
        y: (index / usize::from(width)) as u16,
    }
}

fn landmass(seed: u32, settings: &AtlasSettings, regions: &[&AtlasRegion]) -> Vec<Option<usize>> {
    let (width, height) = (settings.width, settings.height);
    let total = usize::from(width) * usize::from(height);
    let mut rng = DetRng::from_parts(&["atlas-continent-v1", &seed.to_string()]);
    let continents = if regions.is_empty() {
        centers(settings, &mut rng)
    } else {
        regions
            .iter()
            .map(|region| Continent {
                center: region.center.hex(settings),
                stretch: 0.8 + rng.range(0, 40) as f64 / 100.0,
                size: (f64::from(region.size) / 100.0).sqrt(),
            })
            .collect()
    };
    let radius = (total as f64 / continents.len() as f64).sqrt() * 0.42;
    let roughness: Vec<f64> = (0..total)
        .map(|index| {
            let hex = hex_at(index, width);
            let (x, y) = (f64::from(hex.x), f64::from(hex.y));
            noise(seed ^ 13, x, y, radius * 0.64) * radius * 1.1
                + noise(seed ^ 29, x, y, radius * 0.25) * radius * 0.41
        })
        .collect();
    let mut land = vec![None; total];
    let mut queued = vec![0_u8; total];
    let mut frontiers = vec![BinaryHeap::new(); continents.len()];
    let mut push_neighbors = |frontier: &mut BinaryHeap<_>, hex: AtlasHex, owner: usize| {
        let continent = &continents[owner];
        for candidate in hex.neighbors(width, height) {
            let index = candidate.index(width);
            let bit = 1 << owner;
            if queued[index] & bit != 0 {
                continue;
            }
            queued[index] |= bit;
            let dx = (f64::from(candidate.x) - f64::from(continent.center.x)) * continent.stretch;
            let dy = (f64::from(candidate.y) - f64::from(continent.center.y)) / continent.stretch;
            let edge = candidate
                .x
                .min(width - 1 - candidate.x)
                .min(candidate.y.min(height - 1 - candidate.y));
            let edge_cost = radius * 1.65 / (f64::from(edge) + 0.9);
            let cost = dx.hypot(dy) / continent.size + edge_cost + roughness[index];
            frontier.push((-(cost * 1000.0).round() as i32, index));
        }
    };
    for (owner, continent) in continents.iter().enumerate() {
        land[continent.center.index(width)] = Some(owner);
        push_neighbors(&mut frontiers[owner], continent.center, owner);
    }
    let target = total * usize::from(settings.land_percent) / 100;
    let mut count = continents.len();
    let mut owner_counts = vec![1; continents.len()];
    let anchors: Vec<_> = regions
        .iter()
        .map(|region| region.center.hex(settings).index(width))
        .collect();
    let island_budget = (target * usize::from(settings.island_density)).div_ceil(75);
    let mut lake_cells = vec![false; total];
    let mut channels =
        (settings.lake_density == 0).then(|| super::landforms::OpenChannels::new(total));
    for (stage, limit) in [target - island_budget, target].into_iter().enumerate() {
        while count < limit {
            let owner = frontiers
                .iter()
                .enumerate()
                .filter_map(|(i, heap)| {
                    let &(priority, _) = heap.peek()?;
                    let share = regions.get(i).map_or(0, |region| {
                        owner_counts[i] * 10000 / usize::from(region.size)
                    });
                    Some((std::cmp::Reverse(share), priority, i))
                })
                .max()
                .map(|(_, _, i)| i);
            let Some(owner) = owner else { break };
            let (_, index) = frontiers[owner].pop().unwrap();
            let hex = hex_at(index, width);
            if land[index].is_some()
                || lake_cells[index]
                || hex
                    .neighbors(width, height)
                    .filter_map(|neighbor| land[neighbor.index(width)])
                    .any(|other| other != owner)
                || channels
                    .as_mut()
                    .is_some_and(|guard| !guard.can_raise(hex, settings, &land))
            {
                continue;
            }
            land[index] = Some(owner);
            count += 1;
            owner_counts[owner] += 1;
            push_neighbors(&mut frontiers[owner], hex, owner);
        }
        if stage == 0 {
            super::landforms::sculpt(
                seed,
                settings,
                &mut land,
                island_budget,
                &mut lake_cells,
                &anchors,
            );
            count = land.iter().flatten().count();
            if !regions.is_empty() {
                owner_counts.fill(0);
                for &owner in land.iter().flatten() {
                    if let Some(size) = owner_counts.get_mut(owner) {
                        *size += 1;
                    }
                }
            }
        }
    }
    land
}

fn biome(seed: u32, hex: AtlasHex, settings: &AtlasSettings, coastal: bool) -> Biome {
    let (x, y) = (
        f64::from(hex.x) + 0.5 * f64::from(hex.y % 2),
        f64::from(hex.y),
    );
    let scale = (f64::from(settings.height) * 0.23).clamp(3.0, 10.0);
    let field = |key| {
        noise(seed ^ key, x, y, scale) * 0.72 + noise(seed ^ (key + 1), x, y, scale * 0.45) * 0.28
    };
    let elevation = field(37);
    let humidity = field(53);
    let latitude = (2.0 * y / f64::from(settings.height - 1) - 1.0).abs();
    let heat = 1.0 - latitude + (field(71) - 0.5) * 0.52;
    if elevation > 0.72 {
        Biome::Mountains
    } else if elevation > 0.6 {
        Biome::Hills
    } else if heat < 0.18 {
        Biome::Tundra
    } else if heat > 0.58 && humidity < 0.4 {
        Biome::Desert
    } else if coastal && humidity > 0.59 && elevation < 0.45 {
        Biome::Wetlands
    } else if humidity > 0.5 {
        Biome::Forest
    } else {
        Biome::Plains
    }
}

pub(super) fn terrain(
    seed: u32,
    settings: &AtlasSettings,
    regions: &[AtlasRegion],
) -> (Vec<AtlasTile>, Vec<AtlasHex>) {
    let mut regions: Vec<_> = regions.iter().collect();
    regions.sort_by_key(|r| &r.id);
    let mut land = landmass(seed, settings, &regions);
    let mut islands: Vec<_> = land
        .iter()
        .enumerate()
        .filter_map(|(i, &owner)| {
            (owner == Some(super::landforms::ISLAND)).then(|| hex_at(i, settings.width))
        })
        .collect();
    if !regions.is_empty() {
        for &first in &islands {
            if land[first.index(settings.width)] != Some(super::landforms::ISLAND) {
                continue;
            }
            let owner = regions
                .iter()
                .enumerate()
                .min_by_key(|(_, r)| first.distance(r.center.hex(settings)))
                .unwrap()
                .0;
            let mut pending = vec![first];
            land[first.index(settings.width)] = Some(owner);
            while let Some(h) = pending.pop() {
                for n in h.neighbors(settings.width, settings.height) {
                    let cell = &mut land[n.index(settings.width)];
                    if *cell == Some(super::landforms::ISLAND) {
                        *cell = Some(owner);
                        pending.push(n);
                    }
                }
            }
        }
    }
    let tiles = land
        .iter()
        .enumerate()
        .map(|(index, owner)| {
            let hex = hex_at(index, settings.width);
            let coastal = hex
                .neighbors(settings.width, settings.height)
                .any(|neighbor| land[neighbor.index(settings.width)].is_some() != owner.is_some());
            let biome = if owner.is_some() {
                biome(seed, hex, settings, coastal)
            } else if coastal {
                Biome::Coast
            } else {
                Biome::Ocean
            };
            AtlasTile {
                x: hex.x,
                y: hex.y,
                biome,
                biome_id: None,
                region_id: owner.and_then(|i| regions.get(i)).map(|r| r.id.clone()),
            }
        })
        .collect();
    islands.sort_unstable();
    (tiles, islands)
}
