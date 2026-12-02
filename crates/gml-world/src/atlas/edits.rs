use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{AtlasSite, AtlasTile, WorldAtlas};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasEdits {
    pub tiles: Vec<AtlasTile>,
    pub sites: Vec<AtlasSite>,
    pub removed_sites: Vec<String>,
}

impl WorldAtlas {
    pub fn revision(&self) -> String {
        let json = serde_json::to_vec(self).expect("atlas fields are JSON-serializable");
        format!("{:x}", Sha256::digest(json))
    }

    pub fn same_terrain(&self, other: &Self) -> bool {
        self.settings.width == other.settings.width
            && self.settings.height == other.settings.height
            && self.tiles == other.tiles
            && self.biomes == other.biomes
            && self.geography == other.geography
    }

    pub fn edited(&self, edits: AtlasEdits) -> Result<Self, String> {
        let mut next = self.clone();
        let mut painted = BTreeSet::new();
        for tile in edits.tiles {
            let hex = tile.hex();
            if self.tile(hex).is_none() {
                return Err("painted hex is outside the world map".into());
            }
            if !painted.insert(hex) {
                return Err("duplicate painted hex".into());
            }
            next.tiles[hex.index(self.settings.width)] = tile;
        }

        let mut touched = BTreeSet::new();
        for removed in edits.removed_sites {
            if !touched.insert(removed) {
                return Err("duplicate removed site id".into());
            }
        }
        next.sites.retain(|site| !touched.contains(&site.place_id));
        if self.sites.len() - next.sites.len() != touched.len() {
            return Err("unknown removed site id".into());
        }
        let indices: BTreeMap<_, _> = next
            .sites
            .iter()
            .enumerate()
            .map(|(index, site)| (site.place_id.clone(), index))
            .collect();
        for site in edits.sites {
            if !touched.insert(site.place_id.clone()) {
                return Err("a site id occurs more than once in these edits".into());
            }
            if let Some(&index) = indices.get(&site.place_id) {
                next.sites[index] = site;
            } else {
                next.sites.push(site);
            }
        }
        super::AtlasGeography::repair(self, &mut next);
        super::sites::adapt_ports(self, &mut next);
        next.validate()?;
        Ok(next)
    }
}
