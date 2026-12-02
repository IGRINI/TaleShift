use std::collections::BTreeSet;

use crate::canon::ids::{stable_id, DetRng};

use super::{AtlasBiome, AtlasSettings, AtlasSite, AtlasTile, Biome, SiteKind};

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

fn buildings(kind: SiteKind, coastal: bool, rng: &mut DetRng) -> Vec<String> {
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
    if coastal {
        pool.push("harbor");
    }
    for _ in 0..extra_count {
        roster.push(pool.swap_remove(rng.below(pool.len())));
    }
    roster.into_iter().map(str::to_owned).collect()
}

fn suitability(kind: SiteKind, biome: Biome, coastal: bool) -> i32 {
    match kind {
        SiteKind::City | SiteKind::Village => match biome {
            Biome::Plains => 90 + i32::from(coastal) * 20,
            Biome::Forest | Biome::Hills => 35,
            _ => 0,
        },
        SiteKind::Forest => i32::from(biome == Biome::Forest) * 300,
        SiteKind::Cave | SiteKind::Dungeon => {
            i32::from(matches!(biome, Biome::Mountains | Biome::Hills)) * 80
        }
        SiteKind::Shrine => i32::from(matches!(biome, Biome::Forest | Biome::Mountains)) * 35,
        _ => 0,
    }
}

pub(super) fn populate(
    seed: u32,
    settings: &AtlasSettings,
    tiles: &mut [AtlasTile],
    palette: &[AtlasBiome],
) -> Vec<AtlasSite> {
    let land: Vec<usize> = (0..tiles.len())
        .filter(|&i| tiles[i].biome.is_land())
        .collect();
    let coast: Vec<bool> = tiles
        .iter()
        .map(|tile| {
            tile.hex()
                .neighbors(settings.width, settings.height)
                .any(|hex| !tiles[hex.index(settings.width)].biome.is_land())
        })
        .collect();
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
    for ordinal in 0..count {
        let kind = KINDS[ordinal % KINDS.len()];
        let kind = if kind == SiteKind::Forest && forests.is_empty() {
            SiteKind::Landmark
        } else {
            kind
        };
        let index = land
            .iter()
            .copied()
            .filter(|&i| !occupied[i])
            .max_by_key(|&i| {
                suitability(kind, tiles[i].biome, coast[i]) + rng.below(120) as i32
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
            buildings: buildings(kind, coast[index], &mut rng),
            floors: (kind == SiteKind::Dungeon).then(|| rng.range(2, 9) as u8),
        });
    }
    sites
}
