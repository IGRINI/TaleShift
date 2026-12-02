use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::canon::ids::hash_parts;

use super::{
    generator::noise, AtlasBiome, AtlasFaction, AtlasHex, AtlasSettings, AtlasTile, WorldAtlas,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtlasRegionCenter {
    pub x: u8,
    pub y: u8,
}

impl AtlasRegionCenter {
    pub fn hex(&self, settings: &AtlasSettings) -> AtlasHex {
        let project = |percent: u8, span: u16| (u16::from(percent) * (span - 1) + 50) / 100;
        AtlasHex {
            x: project(self.x, settings.width),
            y: project(self.y, settings.height),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtlasRegion {
    pub id: String,
    pub name: String,
    pub center: AtlasRegionCenter,
    #[serde(default = "standard_size")]
    pub size: u16,
    pub biome_weights: BTreeMap<String, u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faction_id: Option<String>,
    #[serde(default)]
    pub visual_style: String,
}

fn standard_size() -> u16 {
    100
}

impl AtlasRegion {
    pub fn same_layout(a: &[Self], b: &[Self]) -> bool {
        a.len() == b.len()
            && a.iter().all(|region| {
                b.iter().any(|other| {
                    other.id == region.id
                        && other.center == region.center
                        && other.size == region.size
                })
            })
    }
}

pub(super) fn validate(
    regions: &[AtlasRegion],
    settings: &AtlasSettings,
    biomes: &[AtlasBiome],
    factions: Option<&[AtlasFaction]>,
) -> Result<(), String> {
    if regions.is_empty() {
        return Ok(());
    }
    if regions.len() != usize::from(settings.continents) {
        return Err(
            "Supply one region per continent or an empty regions list for a random layout".into(),
        );
    }
    let mut ids = BTreeSet::new();
    let mut centers = Vec::new();
    for region in regions {
        if !super::valid_id(&region.id) || !ids.insert(&region.id) {
            return Err(format!(
                "Invalid or duplicate continent region ID: {}",
                region.id
            ));
        }
        if region.name.trim().is_empty()
            || region.name.chars().count() > 100
            || region.visual_style.chars().count() > 500
        {
            return Err(format!(
                "Invalid name or visual style for region {}",
                region.id
            ));
        }
        if !(50..=200).contains(&region.size) || region.center.x > 100 || region.center.y > 100 {
            return Err(format!(
                "Region {} needs a center within 0..100 percent and size within 50..200",
                region.id
            ));
        }
        let center = region.center.hex(settings);
        if centers.iter().any(|&other| center.distance(other) < 2) {
            return Err(format!(
                "Place the center of {} at least two hexes from every other continent",
                region.id
            ));
        }
        centers.push(center);
        if region.biome_weights.is_empty() {
            return Err(format!(
                "Choose at least one land biome for region {}",
                region.id
            ));
        }
        for (id, weight) in &region.biome_weights {
            if !(1..=100).contains(weight)
                || !biomes.iter().any(|b| b.id == *id && b.terrain.is_land())
            {
                return Err(format!(
                    "Region {} needs a land biome from the palette with weight 1..100 for {id}",
                    region.id
                ));
            }
        }
        if let Some(id) = &region.faction_id {
            if !super::valid_id(id)
                || factions.is_some_and(|known| !known.iter().any(|f| f.id == *id))
            {
                return Err(format!(
                    "Unknown settlement faction {id} for region {}",
                    region.id
                ));
            }
        }
    }
    Ok(())
}

fn biome_counts(count: usize, weights: &[usize]) -> Vec<usize> {
    let sum: usize = weights.iter().sum();
    let mut counts: Vec<_> = weights.iter().map(|w| count * w / sum).collect();
    let mut order: Vec<_> = (0..weights.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(count * weights[i] % sum));
    for &i in order.iter().take(count - counts.iter().sum::<usize>()) {
        counts[i] += 1;
    }
    if count >= counts.len() {
        for i in 0..counts.len() {
            if counts[i] == 0 {
                let donor = (0..counts.len()).max_by_key(|&j| counts[j]).unwrap();
                counts[donor] -= 1;
                counts[i] = 1;
            }
        }
    }
    counts
}

pub(super) fn paint(
    seed: u32,
    tiles: &mut [AtlasTile],
    region: &AtlasRegion,
    catalog: &[AtlasBiome],
) {
    let mut cells: Vec<_> = tiles
        .iter()
        .enumerate()
        .filter_map(|(i, tile)| (tile.region_id.as_ref() == Some(&region.id)).then_some(i))
        .collect();
    let palette: Vec<_> = region
        .biome_weights
        .iter()
        .map(|(id, weight)| {
            (
                catalog
                    .iter()
                    .find(|b| b.id == *id)
                    .expect("validated regional biome"),
                usize::from(*weight),
            )
        })
        .collect();
    if palette.len() > 1 {
        let seed = hash_parts(&["atlas-regional-biomes-v1", &seed.to_string(), &region.id]) as u32;
        let scale = ((cells.len() as f64).sqrt() * 0.55).max(2.0);
        cells.sort_by_cached_key(|&index| {
            let tile = &tiles[index];
            let x = f64::from(tile.x) + 0.5 * f64::from(tile.y % 2);
            let y = f64::from(tile.y) * 0.8660254;
            let field =
                0.75 * noise(seed, x, y, scale) + 0.25 * noise(seed ^ 13, x, y, scale / 3.0);
            (field * 1_000_000.0) as i32
        });
    }
    let counts = biome_counts(
        cells.len(),
        &palette.iter().map(|(_, w)| *w).collect::<Vec<_>>(),
    );
    let mut cells = cells.into_iter();
    for ((biome, _), n) in palette.into_iter().zip(counts) {
        for i in cells.by_ref().take(n) {
            tiles[i].biome = biome.terrain;
            tiles[i].biome_id = (biome.id != biome.terrain.as_str()).then(|| biome.id.clone());
        }
    }
}

impl WorldAtlas {
    pub fn region_at(&self, hex: AtlasHex) -> Option<&AtlasRegion> {
        let id = self.tile(hex)?.region_id.as_ref()?;
        self.regions.iter().find(|region| region.id == *id)
    }

    pub fn region_label_hex(&self, region: &AtlasRegion) -> Option<AtlasHex> {
        let anchor = region.center.hex(&self.settings);
        if self
            .tile(anchor)
            .is_some_and(|tile| tile.region_id.as_ref() == Some(&region.id))
        {
            return Some(anchor);
        }
        self.tiles
            .iter()
            .filter(|tile| tile.region_id.as_ref() == Some(&region.id))
            .map(AtlasTile::hex)
            .min_by_key(|hex| (hex.distance(anchor), *hex))
    }

    pub(super) fn region_for_new_land(&self, hex: AtlasHex) -> Option<&AtlasRegion> {
        self.regions.iter().min_by_key(|region| {
            let bordering = hex
                .neighbors(self.settings.width, self.settings.height)
                .any(|n| {
                    self.tile(n)
                        .is_some_and(|tile| tile.region_id.as_ref() == Some(&region.id))
                });
            (
                !bordering,
                hex.distance(region.center.hex(&self.settings)),
                &region.id,
            )
        })
    }
}
