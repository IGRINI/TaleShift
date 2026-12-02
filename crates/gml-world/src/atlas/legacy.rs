use serde::Deserialize;

use super::{
    default_biomes, AtlasBiome, AtlasFaction, AtlasGeography, AtlasRegion, AtlasSettings,
    AtlasSite, AtlasTile, WorldAtlas,
};

#[derive(Deserialize)]
pub(super) struct StoredAtlas {
    seed: u32,
    settings: AtlasSettings,
    tiles: Vec<AtlasTile>,
    sites: Vec<AtlasSite>,
    #[serde(default = "default_biomes")]
    biomes: Vec<AtlasBiome>,
    #[serde(default)]
    geography: AtlasGeography,
    factions: Option<Vec<AtlasFaction>>,
    #[serde(default)]
    regions: Vec<AtlasRegion>,
}

impl TryFrom<StoredAtlas> for WorldAtlas {
    type Error = String;

    fn try_from(raw: StoredAtlas) -> Result<Self, String> {
        let legacy = raw.factions.is_none();
        let mut atlas = Self {
            seed: raw.seed,
            settings: raw.settings,
            tiles: raw.tiles,
            sites: raw.sites,
            biomes: raw.biomes,
            geography: raw.geography,
            factions: raw.factions.unwrap_or_default(),
            regions: raw.regions,
        };
        atlas.validate()?;
        if legacy {
            atlas.rebuild_roads();
        }
        Ok(atlas)
    }
}
