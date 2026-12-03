use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::canon::ids::{stable_id, DetRng};

use super::{
    AtlasBiome, AtlasGeography, AtlasHex, AtlasRegion, AtlasSettings, AtlasSite, AtlasTile, Biome,
    SiteKind, WorldAtlas,
};

const PORT_BUILDINGS: [&str; 3] = ["harbor", "shipyard", "warehouse"];

#[derive(Clone, Default, Serialize)]
pub struct LocalGeography {
    pub sea_coast: bool,
    pub lakeshore: bool,
    pub lake: bool,
    pub island: bool,
    pub river: bool,
    pub river_mouth: bool,
    pub incoming_channels: u8,
    pub road: bool,
    pub road_to: Vec<AtlasHex>,
    pub bridge: bool,
}

fn shores(
    hex: AtlasHex,
    settings: &AtlasSettings,
    tiles: &[AtlasTile],
    geography: &AtlasGeography,
) -> LocalGeography {
    let mut local = LocalGeography {
        lake: geography.is_lake(hex),
        island: geography.is_island(hex),
        ..Default::default()
    };
    if tiles[hex.index(settings.width)].biome.is_land() {
        for neighbor in hex.neighbors(settings.width, settings.height) {
            if !tiles[neighbor.index(settings.width)].biome.is_land() {
                if geography.is_lake(neighbor) {
                    local.lakeshore = true;
                } else {
                    local.sea_coast = true;
                }
            }
        }
    }
    local
}

impl WorldAtlas {
    pub fn local_geography(&self, hex: AtlasHex) -> Option<LocalGeography> {
        self.tile(hex)?;
        let mut local = shores(hex, &self.settings, &self.tiles, &self.geography);
        for edge in &self.geography.rivers {
            if edge.from == hex {
                local.river = true;
                local.river_mouth = self.tile(edge.to).is_some_and(|tile| !tile.biome.is_land());
            }
            if edge.to == hex {
                local.river = true;
                local.incoming_channels = local.incoming_channels.saturating_add(1);
            }
        }
        local.road_to = self
            .geography
            .roads
            .iter()
            .filter_map(|edge| {
                if edge.from == hex {
                    Some(edge.to)
                } else if edge.to == hex {
                    Some(edge.from)
                } else {
                    None
                }
            })
            .collect();
        local.road = !local.road_to.is_empty();
        local.bridge = self
            .geography
            .bridges
            .binary_search_by_key(&hex, |b| b.hex)
            .is_ok();
        Some(local)
    }

    pub fn is_seaport(&self, site: &AtlasSite) -> bool {
        site.kind == SiteKind::City
            && ["harbor", "shipyard"]
                .iter()
                .all(|id| site.buildings.iter().any(|b| b == id))
            && self.tile(site.hex()).is_some()
            && shores(site.hex(), &self.settings, &self.tiles, &self.geography).sea_coast
    }
}

const KINDS: [SiteKind; 14] = [
    SiteKind::City,
    SiteKind::Village,
    SiteKind::Dungeon,
    SiteKind::Forest,
    SiteKind::Ruin,
    SiteKind::Temple,
    SiteKind::Cave,
    SiteKind::Shrine,
    SiteKind::Landmark,
    SiteKind::Village,
    SiteKind::Cave,
    SiteKind::Forest,
    SiteKind::Ruin,
    SiteKind::Village,
];

fn landmark_name(rng: &mut DetRng, used: &mut BTreeSet<String>) -> String {
    let roots = [
        "Ald", "Bel", "Cor", "Del", "Eld", "Fael", "Gan", "Hal", "Is", "Jor", "Kel", "Lor", "Mer",
        "Nor", "Or", "Pel", "Ril", "Sol", "Tor", "Ul", "Val", "Wen", "Yl", "Zan",
    ];
    let middles = [
        "a", "ae", "an", "ar", "e", "en", "i", "in", "o", "or", "u", "un",
    ];
    let endings = [
        "dar", "den", "dor", "en", "eth", "fen", "gar", "hal", "in", "ir", "is", "kar", "las",
        "len", "mar", "min", "on", "or", "ran", "ren", "ris", "tan", "un", "ven",
    ];
    loop {
        let name = format!(
            "{}{}{}",
            rng.pick(&roots),
            rng.pick(&middles),
            rng.pick(&endings)
        );
        if used.insert(name.clone()) {
            return name;
        }
    }
}

pub(super) fn buildings(kind: SiteKind, local: &LocalGeography, rng: &mut DetRng) -> Vec<String> {
    let (mut roster, extra_count) = match kind {
        SiteKind::City => (vec!["market", "forge", "hall", "inn"], rng.range(2, 4)),
        SiteKind::Village => (vec!["granary"], rng.range(1, 3)),
        _ => return Vec::new(),
    };
    let mut pool = vec!["mill", "stable", "workshop", "watchtower", "temple"];
    if kind == SiteKind::City {
        pool.push("library");
    } else {
        pool.extend(["inn", "forge"]);
    }
    if local.sea_coast && kind == SiteKind::City {
        roster.extend(PORT_BUILDINGS);
        pool.push("lighthouse");
    } else if local.sea_coast {
        roster.push("fishing_pier");
    } else if local.lakeshore {
        roster.push("fishery");
    } else if local.river {
        roster.push("river_landing");
    }
    for _ in 0..extra_count {
        roster.push(pool.swap_remove(rng.below(pool.len())));
    }
    roster.into_iter().map(str::to_owned).collect()
}

fn suitability(kind: SiteKind, biome: Biome, local: &LocalGeography) -> i32 {
    match kind {
        SiteKind::City | SiteKind::Village => {
            let terrain = match biome {
                Biome::Plains => 75,
                Biome::Forest | Biome::Hills => 30,
                _ => 0,
            };
            let water = if local.river_mouth || local.incoming_channels > 1 {
                95
            } else if local.lakeshore || local.river {
                65
            } else if local.sea_coast {
                40
            } else {
                0
            };
            terrain + water - i32::from(local.island && kind == SiteKind::City) * 75
        }
        SiteKind::Forest => i32::from(biome == Biome::Forest) * 300,
        SiteKind::Cave | SiteKind::Dungeon => {
            i32::from(matches!(biome, Biome::Mountains | Biome::Hills)) * 80
        }
        SiteKind::Shrine | SiteKind::Temple => {
            i32::from(matches!(biome, Biome::Forest | Biome::Mountains)) * 35
                + i32::from(local.lakeshore || local.island) * 55
        }
        SiteKind::Ruin => i32::from(local.river || local.sea_coast) * 45,
        _ => 0,
    }
}

pub(super) fn populate(
    seed: u32,
    settings: &AtlasSettings,
    tiles: &mut [AtlasTile],
    palette: &[AtlasBiome],
    geography: &AtlasGeography,
    regions: &[AtlasRegion],
) -> Vec<AtlasSite> {
    let land: Vec<usize> = (0..tiles.len())
        .filter(|&i| tiles[i].biome.is_land())
        .collect();
    let mut water: Vec<_> = tiles
        .iter()
        .map(|t| shores(t.hex(), settings, tiles, geography))
        .collect();
    for edge in &geography.rivers {
        let from = edge.from.index(settings.width);
        let to = edge.to.index(settings.width);
        water[from].river = true;
        water[from].river_mouth = !tiles[to].biome.is_land();
        water[to].river = true;
        water[to].incoming_channels += 1;
    }
    let has_marine_coast = water.iter().any(|r| r.sea_coast);
    let mut rng = DetRng::from_parts(&["atlas-sites-v1", &seed.to_string()]);
    let seed = seed.to_string();
    let catalogue = format!(
        "atlas-v1-{}-{}-{}-{}-{}",
        settings.width,
        settings.height,
        settings.continents,
        settings.land_percent,
        settings.site_density
    );
    let count = (land.len() * usize::from(settings.site_density)).div_ceil(100);
    let mut used_names = BTreeSet::new();
    let mut occupied = vec![false; tiles.len()];
    let mut crowding = vec![0_u16; tiles.len()];
    let mut sites = Vec::with_capacity(count);
    let forests: Vec<_> = palette
        .iter()
        .filter(|b| b.terrain == Biome::Forest)
        .collect();
    let mut capitals: Vec<_> = regions.iter().filter(|r| r.faction_id.is_some()).collect();
    capitals.sort_by_key(|r| &r.id);
    for ordinal in 0..count {
        let capital = capitals.get(ordinal);
        let kind = if capital.is_some() {
            SiteKind::City
        } else {
            let after_capitals = ordinal - capitals.len();
            let offset = usize::from(!capitals.is_empty());
            KINDS[(after_capitals + offset) % KINDS.len()]
        };
        let kind = if kind == SiteKind::Forest
            && (forests.is_empty()
                || (!regions.is_empty()
                    && !land
                        .iter()
                        .any(|&i| !occupied[i] && tiles[i].biome == Biome::Forest)))
        {
            SiteKind::Landmark
        } else {
            kind
        };
        let on_mainland = |i: usize| {
            capital.is_none_or(|r| tiles[i].region_id.as_ref() == Some(&r.id) && !water[i].island)
        };
        let needs_port = ordinal == 0
            && has_marine_coast
            && (capital.is_none() || land.iter().any(|&i| on_mainland(i) && water[i].sea_coast));
        let index = land
            .iter()
            .copied()
            .filter(|&i| {
                !occupied[i]
                    && on_mainland(i)
                    && (!needs_port || water[i].sea_coast)
                    && (regions.is_empty()
                        || kind != SiteKind::Forest
                        || tiles[i].biome == Biome::Forest)
            })
            .max_by_key(|&i| {
                suitability(kind, tiles[i].biome, &water[i]) + rng.below(120) as i32
                    - i32::from(crowding[i])
            })
            .expect("site count is bounded by the number of land tiles");
        occupied[index] = true;
        let hex = tiles[index].hex();
        if kind == SiteKind::Forest && tiles[index].biome != Biome::Forest {
            let id = &forests[ordinal % forests.len()].id;
            tiles[index].biome = Biome::Forest;
            tiles[index].biome_id = (id != "forest").then(|| id.clone());
        }
        for neighbor in hex.neighbors(settings.width, settings.height) {
            crowding[neighbor.index(settings.width)] += 70;
            for outer in neighbor.neighbors(settings.width, settings.height) {
                crowding[outer.index(settings.width)] += 8;
            }
        }
        let salt = format!("{}-{}-{}", hex.x, hex.y, kind.as_str());
        sites.push(AtlasSite {
            place_id: stable_id(&seed, &catalogue, "atlas", &salt),
            name: landmark_name(&mut rng, &mut used_names),
            kind,
            x: hex.x,
            y: hex.y,
            buildings: buildings(kind, &water[index], &mut rng),
            floors: (kind == SiteKind::Dungeon).then(|| rng.range(2, 9) as u8),
            faction_id: None,
            description: String::new(),
            notes: Vec::new(),
        });
    }
    sites
}

pub(super) fn adapt_ports(previous: &WorldAtlas, next: &mut WorldAtlas) {
    let originals: BTreeMap<_, _> = previous
        .sites
        .iter()
        .map(|site| (site.place_id.as_str(), site))
        .collect();
    for site in &mut next.sites {
        if site.kind != SiteKind::City
            || site.x >= next.settings.width
            || site.y >= next.settings.height
        {
            continue;
        }
        let original = originals
            .get(site.place_id.as_str())
            .copied()
            .filter(|s| s.kind == SiteKind::City);
        let was_coastal = original.is_some_and(|s| {
            shores(
                s.hex(),
                &previous.settings,
                &previous.tiles,
                &previous.geography,
            )
            .sea_coast
        });
        let coastal = shores(site.hex(), &next.settings, &next.tiles, &next.geography).sea_coast;
        if coastal && !was_coastal {
            for id in PORT_BUILDINGS {
                if !site.buildings.iter().any(|b| b == id) {
                    site.buildings.push(id.into());
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "site_tests.rs"]
mod tests;
