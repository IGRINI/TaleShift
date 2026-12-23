use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    AtlasBiome, AtlasFaction, AtlasGeography, AtlasRegion, AtlasSite, AtlasTile, SiteKind,
    WorldAtlas,
};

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
    sites: Vec<CartographicSite<'a>>,
    factions: &'a [AtlasFaction],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    regions: Vec<&'a AtlasRegion>,
}

#[derive(PartialEq, Serialize)]
struct CartographicSite<'a> {
    place_id: &'a str,
    name: &'a str,
    kind: SiteKind,
    x: u16,
    y: u16,
    buildings: &'a [String],
    floors: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    faction_id: Option<&'a str>,
}

impl<'a> From<&'a AtlasSite> for CartographicSite<'a> {
    fn from(site: &'a AtlasSite) -> Self {
        Self {
            place_id: &site.place_id,
            name: &site.name,
            kind: site.kind,
            x: site.x,
            y: site.y,
            buildings: &site.buildings,
            floors: site.floors,
            faction_id: site.faction_id.as_deref(),
        }
    }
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
        let mut regions: Vec<_> = self.regions.iter().collect();
        regions.sort_by_key(|r| &r.id);
        Cartography {
            width: self.settings.width,
            height: self.settings.height,
            tiles: &self.tiles,
            biomes: &self.biomes,
            geography: &self.geography,
            sites: self.sites.iter().map(CartographicSite::from).collect(),
            factions: &self.factions,
            regions,
        }
    }

    pub fn cartography_key(&self) -> String {
        fingerprint(&self.cartography())
    }

    pub fn same_cartography(&self, other: &Self) -> bool {
        self.cartography() == other.cartography()
    }

    pub fn same_landscape(&self, other: &Self) -> bool {
        self.seed == other.seed
            && self.settings.width == other.settings.width
            && self.settings.height == other.settings.height
            && self.tiles == other.tiles
            && self.biomes == other.biomes
            && self.geography.lakes == other.geography.lakes
            && self.geography.rivers == other.geography.rivers
            && self.geography.islands == other.geography.islands
            && self.regions == other.regions
    }

    pub fn only_added_adventure_sites(&self, previous: &Self) -> bool {
        self.sites.len() > previous.sites.len()
            && self.sites.starts_with(&previous.sites)
            && self.sites[previous.sites.len()..]
                .iter()
                .all(|site| matches!(site.kind, SiteKind::Dungeon | SiteKind::Ruin))
            && self.same_landscape(previous)
            && self.geography.roads == previous.geography.roads
            && self.geography.bridges == previous.geography.bridges
            && self.factions == previous.factions
    }

    pub fn edited(&self, edits: AtlasEdits) -> Result<Self, String> {
        let mut next = self.clone();
        let mut painted = BTreeSet::new();
        for mut tile in edits.tiles {
            let hex = tile.hex();
            let Some(before) = self.tile(hex) else {
                return Err("painted hex is outside the world map".into());
            };
            if !painted.insert(hex) {
                return Err("duplicate painted hex".into());
            }
            if !tile.biome.is_land() {
                tile.region_id = None;
            } else if tile.region_id.is_none() {
                tile.region_id = before
                    .region_id
                    .clone()
                    .or_else(|| self.region_for_new_land(hex).map(|r| r.id.clone()));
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
