use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{AtlasBiome, AtlasFaction, AtlasGeography, AtlasSite, AtlasTile, WorldAtlas};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasEdits {
    pub tiles: Vec<AtlasTile>,
    pub sites: Vec<AtlasSite>,
    pub removed_sites: Vec<String>,
}

#[derive(PartialEq, Serialize)]
struct Cartography<'a> {
    width: u16,
    height: u16,
    tiles: &'a [AtlasTile],
    biomes: &'a [AtlasBiome],
    geography: &'a AtlasGeography,
    sites: &'a [AtlasSite],
    factions: &'a [AtlasFaction],
}

fn fingerprint(value: &impl Serialize) -> String {
    let json = serde_json::to_vec(value).expect("atlas fields are JSON-serializable");
    format!("{:x}", Sha256::digest(json))
}

impl WorldAtlas {
    pub fn revision(&self) -> String {
        fingerprint(self)
    }

    fn cartography(&self) -> Cartography<'_> {
        Cartography {
            width: self.settings.width,
            height: self.settings.height,
            tiles: &self.tiles,
            biomes: &self.biomes,
            geography: &self.geography,
            sites: &self.sites,
            factions: &self.factions,
        }
    }

    pub fn cartography_key(&self) -> String {
        fingerprint(&self.cartography())
    }

    pub fn same_cartography(&self, other: &Self) -> bool {
        self.cartography() == other.cartography()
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
