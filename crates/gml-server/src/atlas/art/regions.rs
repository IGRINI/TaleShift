use std::collections::BTreeMap;

use gml_world::atlas::{AtlasRegion, WorldAtlas};
use serde::Serialize;

use super::super::reference::{map_bounds, percent_position};

#[derive(Serialize)]
pub(super) struct RegionGuide {
    id: String,
    pub(super) name: String,
    faction_id: Option<String>,
    anchor: [u8; 2],
    extent: [u8; 4],
    swatches: String,
    pub(super) visual_style: String,
}

pub(super) fn guides(map: &WorldAtlas) -> Vec<RegionGuide> {
    map.regions.iter().filter_map(|r| guide(map, r)).collect()
}

fn guide(map: &WorldAtlas, region: &AtlasRegion) -> Option<RegionGuide> {
    let anchor = percent_position(&map.settings, map.region_label_hex(region)?);
    let mut west = f64::INFINITY;
    let mut east = 0.0_f64;
    let mut north = f64::INFINITY;
    let mut south = 0.0_f64;
    let mut counts = BTreeMap::new();
    let mut total = 0_usize;
    for tile in &map.tiles {
        if tile.region_id.as_ref() == Some(&region.id) && tile.biome.is_land() {
            let (x, y) = tile.hex().center();
            west = west.min(x);
            east = east.max(x);
            north = north.min(y);
            south = south.max(y);
            *counts.entry(tile.biome_id()).or_insert(0_usize) += 1;
            total += 1;
        }
    }

    let mut coverage: Vec<_> = map
        .biomes
        .iter()
        .filter_map(|b| counts.get(b.id.as_str()).map(|&n| (n, b)))
        .collect();
    coverage.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let swatches = coverage
        .iter()
        .map(|(count, b)| {
            let share = match (100 * count + total / 2) / total {
                0 => "<1%".into(),
                100 if *count < total => ">99%".into(),
                n => format!("{n}%"),
            };
            format!("{} {share}", b.id)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let (width, height) = map_bounds(&map.settings);
    let half_width = 3.0_f64.sqrt() / 2.0;
    Some(RegionGuide {
        id: region.id.clone(),
        name: region.name.clone(),
        faction_id: region.faction_id.clone(),
        anchor: anchor.map(|v| v.round() as u8),
        extent: [
            (west - half_width) * 100.0 / width,
            (north - 1.0) * 100.0 / height,
            (east + half_width) * 100.0 / width,
            (south + 1.0) * 100.0 / height,
        ]
        .map(|v| v.round().clamp(0.0, 100.0) as u8),
        swatches,
        visual_style: region.visual_style.clone(),
    })
}
