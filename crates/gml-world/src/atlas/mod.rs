mod bends;
mod biomes;
#[cfg(test)]
mod cartography_tests;
mod catalog;
mod edits;
mod factions;
mod generator;
mod geography;
mod labels;
mod landforms;
mod legacy;
mod paths;
mod regions;
mod rivers;
mod roads;
mod sites;
mod states;
mod survey;
mod visibility;

pub use bends::{AtlasBend, AtlasPathBends};
pub use biomes::{default_biomes, validate_biomes, AtlasBiome, AtlasGeneration};
pub use catalog::{AtlasSiteChange, AtlasSiteQuery};
pub use edits::AtlasEdits;
pub use factions::{factions_for_lore, AtlasFaction};
pub use geography::{AtlasGeography, RiverSegment};
pub use labels::AtlasMapLabel;
pub use paths::{AtlasBridge, RoadSegment};
pub use regions::{AtlasRegion, AtlasRegionCenter};
pub use states::{AtlasEstate, AtlasState};
pub use survey::SurveyedPaths;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasSettings {
    pub width: u16,
    pub height: u16,
    pub continents: u8,
    pub land_percent: u8,
    pub site_density: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settlement_density: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dungeon_density: Option<u8>,
    pub km_per_hex: u16,
    pub river_density: u8,
    pub lake_density: u8,
    pub island_density: u8,
}

impl Default for AtlasSettings {
    fn default() -> Self {
        Self {
            width: 48,
            height: 32,
            continents: 4,
            land_percent: 45,
            site_density: 10,
            settlement_density: None,
            dungeon_density: None,
            km_per_hex: 25,
            river_density: 2,
            lake_density: 2,
            island_density: 2,
        }
    }
}

impl AtlasSettings {
    fn site_rates(&self) -> Option<(u8, u8)> {
        if self.settlement_density.is_none() && self.dungeon_density.is_none() {
            return None;
        }
        Some((
            self.settlement_density.unwrap_or(8),
            self.dungeon_density.unwrap_or(15),
        ))
    }

    pub fn same_site_densities(&self, other: &Self) -> bool {
        self.site_density == other.site_density
            && self.settlement_density == other.settlement_density
            && self.dungeon_density == other.dungeon_density
    }

    pub fn validate(&self) -> Result<(), String> {
        for (name, value, min, max) in [
            ("width", self.width, 16, 160),
            ("height", self.height, 12, 120),
            ("km_per_hex", self.km_per_hex, 1, 10000),
            ("continents", self.continents.into(), 1, 8),
            ("land_percent", self.land_percent.into(), 20, 75),
            ("site_density", self.site_density.into(), 1, 30),
            (
                "settlement_density",
                self.settlement_density.unwrap_or(1).into(),
                1,
                80,
            ),
            (
                "dungeon_density",
                self.dungeon_density.unwrap_or(0).into(),
                0,
                100,
            ),
            ("river_density", self.river_density.into(), 0, 3),
            ("lake_density", self.lake_density.into(), 0, 3),
            ("island_density", self.island_density.into(), 0, 3),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("{name} must be between {min} and {max}"));
            }
        }
        Ok(())
    }
}

/// Pointy-top hex, with odd rows offset by one half-column to the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AtlasHex {
    pub x: u16,
    pub y: u16,
}

impl AtlasHex {
    pub fn distance(self, other: Self) -> u16 {
        let axial = |hex: Self| (i32::from(hex.x) - i32::from(hex.y / 2), i32::from(hex.y));
        let (q1, r1) = axial(self);
        let (q2, r2) = axial(other);
        let (dq, dr) = (q1 - q2, r1 - r2);
        dq.abs()
            .max(dr.abs())
            .max((dq + dr).abs())
            .min(i32::from(u16::MAX)) as u16
    }

    pub(crate) fn neighbors(self, width: u16, height: u16) -> impl Iterator<Item = Self> {
        let x = i32::from(self.x);
        let y = i32::from(self.y);
        let offset = y % 2;
        [
            (x + 1, y),
            (x - 1, y),
            (x + offset - 1, y - 1),
            (x + offset, y - 1),
            (x + offset - 1, y + 1),
            (x + offset, y + 1),
        ]
        .into_iter()
        .filter(move |&(x, y)| {
            (0..i32::from(width)).contains(&x) && (0..i32::from(height)).contains(&y)
        })
        .map(|(x, y)| Self {
            x: x as u16,
            y: y as u16,
        })
    }

    fn index(self, width: u16) -> usize {
        usize::from(self.y) * usize::from(width) + usize::from(self.x)
    }
}

macro_rules! atlas_labels {
    ($name:ident { $($variant:ident => $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $label)] $variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }
    };
}

atlas_labels!(Biome {
    Ocean => "ocean", Coast => "coast", Plains => "plains", Forest => "forest",
    Desert => "desert", Wetlands => "wetlands", Hills => "hills", Mountains => "mountains",
    Tundra => "tundra",
});

impl Biome {
    pub fn is_land(self) -> bool {
        !matches!(self, Self::Ocean | Self::Coast)
    }
}

atlas_labels!(SiteKind {
    City => "city", Village => "village", Forest => "forest", Cave => "cave",
    Dungeon => "dungeon", Temple => "temple", Ruin => "ruin", Shrine => "shrine",
    Landmark => "landmark",
});

impl SiteKind {
    pub fn is_settlement(self) -> bool {
        matches!(self, Self::City | Self::Village)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasTile {
    pub x: u16,
    pub y: u16,
    pub biome: Biome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub biome_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<String>,
}

impl AtlasTile {
    pub fn biome_id(&self) -> &str {
        self.biome_id.as_deref().unwrap_or(self.biome.as_str())
    }

    pub fn hex(&self) -> AtlasHex {
        AtlasHex {
            x: self.x,
            y: self.y,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasSite {
    pub place_id: String,
    pub name: String,
    pub kind: SiteKind,
    pub x: u16,
    pub y: u16,
    pub buildings: Vec<String>,
    pub floors: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faction_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl AtlasSite {
    pub fn hex(&self) -> AtlasHex {
        AtlasHex {
            x: self.x,
            y: self.y,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "legacy::StoredAtlas")]
pub struct WorldAtlas {
    pub seed: u32,
    pub settings: AtlasSettings,
    pub tiles: Vec<AtlasTile>,
    pub sites: Vec<AtlasSite>,
    #[serde(default = "default_biomes")]
    pub biomes: Vec<AtlasBiome>,
    #[serde(default, skip_serializing_if = "AtlasGeography::is_empty")]
    pub geography: AtlasGeography,
    pub factions: Vec<AtlasFaction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<AtlasRegion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasView {
    pub width: u16,
    pub height: u16,
    pub tiles: Vec<AtlasTile>,
    pub sites: Vec<AtlasSite>,
    #[serde(default)]
    pub factions: Vec<AtlasFaction>,
    #[serde(default)]
    pub states: Vec<AtlasState>,
    #[serde(default)]
    pub labels: Vec<AtlasMapLabel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surveyed_paths: Vec<SurveyedPaths>,
    #[serde(default, skip_serializing_if = "AtlasPathBends::is_empty")]
    pub path_bends: AtlasPathBends,
    pub km_per_hex: u16,
    pub biomes: Vec<AtlasBiome>,
    #[serde(default)]
    pub geography: AtlasGeography,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river_color: Option<String>,
    #[serde(default)]
    pub port_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<AtlasRegion>,
}

impl AtlasGeneration {
    pub fn build(
        self,
        seed: u32,
        locale: gml_types::ContentLocale,
        previous: Option<&WorldAtlas>,
    ) -> Result<WorldAtlas, String> {
        let Self {
            settings,
            biomes,
            factions,
            regions,
            ..
        } = self;
        let factions = factions.unwrap_or_else(factions::default_factions);
        settings.validate()?;
        validate_biomes(&biomes)?;
        factions::validate_factions(&factions)?;
        regions::validate(&regions, &settings, &biomes, Some(&factions))?;
        let (mut tiles, islands) = generator::terrain(seed, &settings, &regions);
        biomes::paint(seed, &mut tiles, &biomes, false);
        for region in &regions {
            regions::paint(seed, &mut tiles, region, &biomes);
        }
        let geography = AtlasGeography::generate(seed, &settings, &tiles, islands);
        let sites = match previous {
            Some(map) => sites::relocate(map, &settings, &tiles, &geography, &regions)?,
            None => {
                let mut sites =
                    sites::populate(seed, &settings, &mut tiles, &biomes, &geography, &regions);
                if locale.is_russian() {
                    sites::russian_names(seed, &mut sites);
                }
                sites
            }
        };
        let mut atlas = WorldAtlas {
            seed,
            settings,
            tiles,
            sites,
            biomes,
            geography,
            factions: Vec::new(),
            regions: Vec::new(),
        };
        atlas.set_profiles(factions, regions);
        atlas.rebuild_roads();
        atlas.validate()?;
        Ok(atlas)
    }
}

impl WorldAtlas {
    pub fn river_color(&self) -> Option<&str> {
        self.biomes
            .iter()
            .find(|b| b.terrain == Biome::Coast)
            .or_else(|| self.biomes.iter().find(|b| !b.terrain.is_land()))
            .map(|b| b.color.as_str())
    }

    pub fn generate(seed: u32, settings: AtlasSettings) -> Result<Self, String> {
        Self::generate_with_biomes(seed, settings, default_biomes())
    }

    pub fn generate_with_biomes(
        seed: u32,
        settings: AtlasSettings,
        biomes: Vec<AtlasBiome>,
    ) -> Result<Self, String> {
        Self::generate_with_factions(seed, settings, biomes, factions::default_factions())
    }

    pub fn generate_with_factions(
        seed: u32,
        settings: AtlasSettings,
        biomes: Vec<AtlasBiome>,
        factions: Vec<AtlasFaction>,
    ) -> Result<Self, String> {
        Self::generate_with_regions(seed, settings, biomes, factions, Vec::new())
    }

    pub fn generate_with_regions(
        seed: u32,
        settings: AtlasSettings,
        biomes: Vec<AtlasBiome>,
        factions: Vec<AtlasFaction>,
        regions: Vec<AtlasRegion>,
    ) -> Result<Self, String> {
        AtlasGeneration {
            settings,
            biomes,
            factions: Some(factions),
            regions,
            ..Default::default()
        }
        .build(seed, gml_types::ContentLocale::English, None)
    }

    pub fn site(&self, place_id: &str) -> Option<&AtlasSite> {
        self.sites.iter().find(|site| site.place_id == place_id)
    }

    pub fn tile(&self, hex: AtlasHex) -> Option<&AtlasTile> {
        if hex.x >= self.settings.width || hex.y >= self.settings.height {
            return None;
        }
        self.tiles.get(hex.index(self.settings.width))
    }

    pub fn biome_at(&self, hex: AtlasHex) -> Option<&AtlasBiome> {
        let tile = self.tile(hex)?;
        self.biomes.iter().find(|b| b.id == tile.biome_id())
    }

    pub fn start_hex(&self) -> AtlasHex {
        let center = AtlasHex {
            x: self.settings.width / 2,
            y: self.settings.height / 2,
        };
        let occupied: BTreeSet<_> = self.sites.iter().map(AtlasSite::hex).collect();
        self.tiles
            .iter()
            .filter(|tile| tile.biome.is_land() && !occupied.contains(&tile.hex()))
            .map(AtlasTile::hex)
            .min_by_key(|hex| hex.distance(center))
            .unwrap_or(center)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        validate_biomes(&self.biomes)?;
        factions::validate_factions(&self.factions)?;
        regions::validate(
            &self.regions,
            &self.settings,
            &self.biomes,
            Some(&self.factions),
        )?;
        let catalog: std::collections::BTreeMap<_, _> = self
            .biomes
            .iter()
            .map(|b| (b.id.as_str(), b.terrain))
            .collect();
        let width = self.settings.width;
        let total = usize::from(width) * usize::from(self.settings.height);
        if self.tiles.len() != total
            || self
                .tiles
                .iter()
                .enumerate()
                .any(|(i, tile)| tile.x >= width || tile.hex().index(width) != i)
        {
            return Err("atlas tiles must cover the grid exactly once in row order".into());
        }
        if self
            .tiles
            .iter()
            .any(|t| catalog.get(t.biome_id()) != Some(&t.biome))
        {
            return Err(
                "a hex uses a biome outside the world's palette or with incompatible terrain"
                    .into(),
            );
        }
        let region_ids: BTreeSet<_> = self.regions.iter().map(|r| r.id.as_str()).collect();
        if self
            .tiles
            .iter()
            .any(|tile| match tile.region_id.as_deref() {
                Some(id) => !tile.biome.is_land() || !region_ids.contains(id),
                None => !region_ids.is_empty() && tile.biome.is_land(),
            })
        {
            return Err(
                "Each land hex on a regional map needs a known region ID; water has none".into(),
            );
        }
        let land_count = self
            .tiles
            .iter()
            .filter(|tile| tile.biome.is_land())
            .count();
        if self.sites.len() >= land_count {
            return Err("the world map needs at least one unoccupied land hex".into());
        }
        let mut ids = BTreeSet::new();
        let mut hexes = BTreeSet::new();
        for site in &self.sites {
            let valid_id = site.place_id.strip_prefix("atlas_").is_some_and(|id| {
                !id.is_empty()
                    && id.len() <= 64
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
            if !valid_id || !ids.insert(&site.place_id) {
                return Err("invalid or duplicate atlas site id".into());
            }
            if !hexes.insert(site.hex()) {
                return Err(format!(
                    "more than one place occupies hex ({}, {})",
                    site.x, site.y
                ));
            }
            self.validate_site(site)?;
        }
        self.geography.validate(self)
    }

    pub fn view(&self, discovery: &AtlasDiscovery, fog: bool, dungeon_fog: bool) -> AtlasView {
        let known_tile = |hex: AtlasHex| {
            discovery.known_tiles.contains(&hex) || discovery.visited_tiles.contains(&hex)
        };
        let sites: Vec<_> = self
            .sites
            .iter()
            .filter_map(|site| {
                let known = discovery.known_sites.contains(&site.place_id);
                let needs_discovery = if site.kind == SiteKind::Dungeon {
                    dungeon_fog
                } else {
                    fog
                };
                if (needs_discovery && !known) || (fog && !known_tile(site.hex())) {
                    return None;
                }
                let mut visible = site.clone();
                visible.notes.clear();
                if fog && !discovery.visited_tiles.contains(&site.hex()) {
                    visible.buildings.clear();
                    visible.floors = None;
                    visible.description.clear();
                }
                Some(visible)
            })
            .collect();
        let tiles: Vec<_> = self
            .tiles
            .iter()
            .filter(|t| !fog || known_tile(t.hex()))
            .cloned()
            .collect();
        let known_biomes: BTreeSet<_> = tiles.iter().map(AtlasTile::biome_id).collect();
        let geography = if fog {
            self.geography.visible(known_tile)
        } else {
            self.geography.clone()
        };
        let mut path_bends = self.geography.path_bends();
        if fog {
            path_bends.retain_known(known_tile);
        }
        let factions: Vec<_> = self
            .factions
            .iter()
            .filter(|f| !fog || sites.iter().any(|s| s.faction_id.as_ref() == Some(&f.id)))
            .cloned()
            .collect();
        AtlasView {
            regions: if fog {
                Vec::new()
            } else {
                self.regions.clone()
            },
            path_bends,
            surveyed_paths: if fog {
                self.geography.surveyed_paths(&discovery.visited_tiles)
            } else {
                Vec::new()
            },
            states: self.visible_states(&tiles, &factions),
            factions,
            labels: self.map_labels(&tiles, &sites),
            port_ids: sites
                .iter()
                .filter(|s| self.is_seaport(s))
                .map(|s| s.place_id.clone())
                .collect(),
            river_color: if geography.rivers.is_empty() {
                None
            } else {
                self.river_color().map(str::to_owned)
            },
            geography,
            km_per_hex: self.settings.km_per_hex,
            biomes: self
                .biomes
                .iter()
                .filter(|b| !fog || known_biomes.contains(b.id.as_str()))
                .cloned()
                .collect(),
            width: self.settings.width,
            height: self.settings.height,
            tiles,
            sites,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtlasDiscovery {
    pub known_tiles: BTreeSet<AtlasHex>,
    pub visited_tiles: BTreeSet<AtlasHex>,
    pub known_sites: BTreeSet<String>,
}

impl AtlasDiscovery {
    pub fn visit_tile(&mut self, atlas: &WorldAtlas, hex: AtlasHex) -> bool {
        if atlas.tile(hex).is_none() {
            return false;
        }
        let learned = self.reveal_neighborhood(atlas, hex);
        self.visited_tiles.insert(hex) || learned
    }

    pub fn learn_tile(&mut self, atlas: &WorldAtlas, hex: AtlasHex) -> bool {
        hex.x < atlas.settings.width
            && hex.y < atlas.settings.height
            && self.known_tiles.insert(hex)
    }

    pub fn learn_site(&mut self, atlas: &WorldAtlas, place_id: &str) -> bool {
        let Some(site) = atlas.site(place_id) else {
            return false;
        };
        let new_tile = self.known_tiles.insert(site.hex());
        self.known_sites.insert(site.place_id.clone()) || new_tile
    }

    pub fn visit_site(&mut self, atlas: &WorldAtlas, place_id: &str) -> bool {
        let Some(site) = atlas.site(place_id) else {
            return false;
        };
        let hex = site.hex();
        let changed = self.visit_tile(atlas, hex);
        self.known_sites.insert(place_id.to_owned()) || changed
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod region_tests;

#[cfg(test)]
mod geography_tests;

#[cfg(test)]
mod road_tests;

#[cfg(test)]
mod bend_tests;
