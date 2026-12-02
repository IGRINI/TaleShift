use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{regions, AtlasFaction, AtlasRegion, AtlasSettings, AtlasTile, Biome};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasBiome {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub color: String,
    pub terrain: Biome,
}

pub fn default_biomes() -> Vec<AtlasBiome> {
    use Biome::*;
    [
        (Ocean, "#355e72"),
        (Coast, "#56858a"),
        (Plains, "#a1af7b"),
        (Forest, "#557e65"),
        (Desert, "#d2b37a"),
        (Wetlands, "#77988b"),
        (Hills, "#aa9e75"),
        (Mountains, "#928d84"),
        (Tundra, "#b2c4be"),
    ]
    .into_iter()
    .map(|(terrain, color)| AtlasBiome {
        id: terrain.as_str().into(),
        name: String::new(),
        description: String::new(),
        color: color.into(),
        terrain,
    })
    .collect()
}

pub fn validate_biomes(biomes: &[AtlasBiome]) -> Result<(), String> {
    if biomes.len() > 64
        || ![false, true]
            .into_iter()
            .all(|land| biomes.iter().any(|b| b.terrain.is_land() == land))
    {
        return Err(
            "Choose up to 64 biomes including at least one land and one water terrain".into(),
        );
    }
    let mut ids = BTreeSet::new();
    for biome in biomes {
        if !super::valid_id(&biome.id) || !ids.insert(&biome.id) {
            return Err("Biome IDs must be unique lowercase identifiers".into());
        }
        if (biome.name.trim().is_empty() && biome.id != biome.terrain.as_str())
            || biome.name.chars().count() > 100
            || biome.description.chars().count() > 1000
        {
            return Err(format!(
                "Invalid biome name or description for {}",
                biome.id
            ));
        }
        if biome.color.len() != 7
            || !biome.color.starts_with('#')
            || !biome.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(format!("Invalid RGB color for biome {}", biome.id));
        }
    }
    Ok(())
}

fn variant(seed: u32, tile: &AtlasTile, count: usize) -> usize {
    if count == 1 {
        return 0;
    }
    let x = f64::from(tile.x) + 0.5 * f64::from(tile.y % 2);
    let y = f64::from(tile.y) * 0.8660254;
    let cell_x = (x / 5.0).floor() as i32;
    let cell_y = (y / 5.0).floor() as i32;
    let mut nearest = f64::MAX;
    let mut region = 0;
    for cy in cell_y - 1..=cell_y + 1 {
        for cx in cell_x - 1..=cell_x + 1 {
            let key =
                seed ^ (cx as u32).wrapping_mul(0x9e3779b9) ^ (cy as u32).wrapping_mul(0x85ebca6b);
            let hash = (key ^ (key >> 16)).wrapping_mul(0x21f0aaad);
            let dx = x - (f64::from(cx) + (f64::from(hash & 255) + 0.5) / 256.0) * 5.0;
            let dy = y - (f64::from(cy) + (f64::from((hash >> 8) & 255) + 0.5) / 256.0) * 5.0;
            let distance = dx * dx + dy * dy;
            if distance < nearest {
                nearest = distance;
                region = (hash >> 16) as usize % count;
            }
        }
    }
    region
}

pub(super) fn paint(
    seed: u32,
    tiles: &mut [AtlasTile],
    catalog: &[AtlasBiome],
    keep_existing: bool,
) {
    let mut options = BTreeMap::new();
    let existing: BTreeMap<_, _> = catalog.iter().map(|b| (b.id.as_str(), b.terrain)).collect();
    for tile in tiles {
        if !keep_existing && tile.region_id.is_some() {
            continue;
        }
        if keep_existing {
            if let Some((&id, &terrain)) = existing.get_key_value(tile.biome_id()) {
                tile.biome = terrain;
                tile.biome_id = (id != terrain.as_str()).then(|| id.to_owned());
                continue;
            }
        }
        let matches = options.entry(tile.biome.as_str()).or_insert_with(|| {
            let exact = catalog
                .iter()
                .filter(|b| b.terrain == tile.biome)
                .collect::<Vec<_>>();
            if exact.is_empty() {
                catalog
                    .iter()
                    .filter(|b| b.terrain.is_land() == tile.biome.is_land())
                    .collect()
            } else {
                exact
            }
        });
        let chosen = matches[variant(seed, tile, matches.len())];
        tile.biome = chosen.terrain;
        tile.biome_id = (chosen.id != chosen.terrain.as_str()).then(|| chosen.id.clone());
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasGeneration {
    pub settings: AtlasSettings,
    pub seed: Option<u32>,
    pub biomes: Vec<AtlasBiome>,
    pub illustrate: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factions: Option<Vec<AtlasFaction>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<AtlasRegion>,
}

impl Default for AtlasGeneration {
    fn default() -> Self {
        Self {
            settings: AtlasSettings::default(),
            seed: None,
            biomes: default_biomes(),
            illustrate: true,
            factions: None,
            regions: Vec::new(),
        }
    }
}

impl AtlasGeneration {
    pub fn with_options(&self, options: &Map<String, Value>) -> Result<Self, String> {
        let mut recipe = json!(self);
        for (key, value) in options {
            if key == "settings" {
                let settings = value
                    .as_object()
                    .ok_or("Atlas settings must be an object")?;
                recipe["settings"]
                    .as_object_mut()
                    .unwrap()
                    .extend(settings.clone());
            } else {
                recipe[key] = value.clone();
            }
        }
        if options
            .get("settings")
            .and_then(|s| s.get("continents"))
            .is_none()
        {
            if let Some(regions) = options
                .get("regions")
                .and_then(Value::as_array)
                .filter(|r| !r.is_empty())
            {
                recipe["settings"]["continents"] = json!(regions.len());
            }
        }
        let updated: Self = serde_json::from_value(recipe).map_err(|why| why.to_string())?;
        updated.validate()?;
        Ok(updated)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        if let Some(factions) = &self.factions {
            super::factions::validate_factions(factions)?;
        }
        validate_biomes(&self.biomes)?;
        regions::validate(
            &self.regions,
            &self.settings,
            &self.biomes,
            self.factions.as_deref(),
        )
    }
}

impl super::WorldAtlas {
    pub fn reconfigured(&self, plan: &AtlasGeneration) -> Result<Self, String> {
        plan.validate()?;
        let seed = plan.seed.unwrap_or(self.seed);
        let mut layout = self.settings;
        layout.km_per_hex = plan.settings.km_per_hex;
        let factions = plan.factions.as_ref().unwrap_or(&self.factions);
        if seed != self.seed
            || layout != plan.settings
            || !AtlasRegion::same_layout(&self.regions, &plan.regions)
        {
            return Self::generate_with_regions(
                seed,
                plan.settings,
                plan.biomes.clone(),
                factions.clone(),
                plan.regions.clone(),
            );
        }
        let mut next = self.clone();
        if self.biomes != plan.biomes {
            paint(seed, &mut next.tiles, &plan.biomes, true);
            next.biomes.clone_from(&plan.biomes);
            if !self.regions.is_empty() {
                for tile in &mut next.tiles {
                    if !tile.biome.is_land() {
                        tile.region_id = None;
                    } else if tile.region_id.is_none() {
                        tile.region_id = self.region_for_new_land(tile.hex()).map(|r| r.id.clone());
                    }
                }
            }
        }
        for region in &plan.regions {
            if self
                .regions
                .iter()
                .any(|old| old.id == region.id && old.biome_weights != region.biome_weights)
            {
                regions::paint(seed, &mut next.tiles, region, &plan.biomes);
            }
        }
        next.settings = plan.settings;
        next.set_profiles(factions.clone(), plan.regions.clone());
        super::AtlasGeography::repair(self, &mut next);
        super::sites::adapt_ports(self, &mut next);
        next.validate()?;
        Ok(next)
    }
}
