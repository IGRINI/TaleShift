use std::collections::BTreeMap;

use gml_world::atlas::{AtlasRegion, WorldAtlas};
use serde::Serialize;

use super::super::reference::{map_bounds, percent_position};

#[derive(Serialize)]
pub(super) struct RegionGuide<'a> {
    id: &'a str,
    name: &'a str,
    faction_id: Option<&'a str>,
    anchor: [u8; 2],
    extent: [u8; 4],
    swatches: String,
    pub(super) appearance: String,
}

pub(super) fn guides(map: &WorldAtlas) -> Vec<RegionGuide<'_>> {
    map.regions.iter().filter_map(|r| guide(map, r)).collect()
}

fn guide<'a>(map: &'a WorldAtlas, region: &'a AtlasRegion) -> Option<RegionGuide<'a>> {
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
            format!("{} {} ({share})", b.color, b.terrain.as_str())
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut appearance = vec![format!("This is {}.", region.name.trim())];
    if !region.visual_style.trim().is_empty() {
        appearance.push(region.visual_style.trim().to_owned());
    }
    if let Some(faction) = map
        .factions
        .iter()
        .find(|f| region.faction_id.as_ref() == Some(&f.id))
    {
        appearance.push(format!("{} governs it.", faction.name.trim()));
        if !faction.culture.trim().is_empty() {
            appearance.push(format!("The local culture is {}.", faction.culture.trim()));
        }
        if !faction.architecture.trim().is_empty() {
            appearance.push(format!(
                "Buildings feature {}.",
                faction.architecture.trim()
            ));
        }
    }
    for (_, biome) in coverage {
        if !biome.name.trim().is_empty() {
            appearance.push(format!("{} marks {}.", biome.color, biome.name.trim()));
        }
    }
    let (width, height) = map_bounds(&map.settings);
    let half_width = 3.0_f64.sqrt() / 2.0;
    Some(RegionGuide {
        id: &region.id,
        name: &region.name,
        faction_id: region.faction_id.as_deref(),
        anchor: anchor.map(|v| v.round() as u8),
        extent: [
            (west - half_width) * 100.0 / width,
            (north - 1.0) * 100.0 / height,
            (east + half_width) * 100.0 / width,
            (south + 1.0) * 100.0 / height,
        ]
        .map(|v| v.round().clamp(0.0, 100.0) as u8),
        swatches,
        appearance: appearance.join(" ").trim().to_owned(),
    })
}
