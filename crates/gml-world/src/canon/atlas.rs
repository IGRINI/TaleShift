use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::atlas::{AtlasDiscovery, AtlasHex, AtlasSite, SiteKind, WorldAtlas};
use crate::{World, WorldCanon};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasOrigin {
    pub scope_id: String,
    pub hex: AtlasHex,
    pub site_id: Option<String>,
}

pub(super) fn undiscovered(discovery: &AtlasDiscovery) -> bool {
    discovery.known_tiles.is_empty()
        && discovery.visited_tiles.is_empty()
        && discovery.known_sites.is_empty()
}

impl World {
    pub fn install_atlas(&mut self, atlas: WorldAtlas) {
        self.attach_atlas(atlas, self.world_canon.atlas.is_none());
    }

    pub fn restore_legacy_atlas(&mut self, atlas: WorldAtlas) {
        self.attach_atlas(atlas, false);
    }

    fn attach_atlas(&mut self, atlas: WorldAtlas, new_campaign: bool) {
        if self.world_canon.atlas.as_ref() == Some(&atlas) {
            return;
        }
        if self.world_canon.is_empty() && !self.scene.location_id.is_empty() {
            let locale = self.world_canon.content_locale;
            self.world_canon = WorldCanon::from_scene(&self.scene, &self.dice_seed.to_string());
            self.world_canon.content_locale = locale;
            self.world_canon.clock_minutes = self.time.absolute_minutes;
        }
        let canon = &mut self.world_canon;
        let start = atlas.start_hex();
        let starter_town = canon
            .settlement_for_place(&canon.player_place_id)
            .filter(|town| new_campaign && town.provenance.origin == "worldgen")
            .map(|town| town.settlement_id.clone());
        let mut origin = AtlasOrigin {
            scope_id: canon.player_place_id.clone(),
            hex: start,
            site_id: None,
        };
        if let Some((town, site)) = starter_town.and_then(|id| {
            let site = atlas
                .sites
                .iter()
                .filter(|site| {
                    site.kind == SiteKind::City
                        && ["forge", "market"]
                            .iter()
                            .all(|kind| site.buildings.iter().any(|b| b == kind))
                })
                .min_by_key(|site| site.hex().distance(start))?;
            Some((canon.settlements.get_mut(&id)?, site))
        }) {
            town.name.clone_from(&site.name);
            origin.scope_id.clone_from(&town.settlement_id);
            origin.hex = site.hex();
            origin.site_id = Some(site.place_id.clone());
        }
        canon.atlas_origin = Some(origin);
        canon.atlas_place_hexes.clear();
        canon.atlas_discovery = AtlasDiscovery::default();
        canon.atlas = Some(atlas);
        canon.record_atlas_visit();
    }
}

impl WorldCanon {
    pub(crate) fn current_atlas_context(&self) -> Option<String> {
        let atlas = self.atlas.as_ref()?;
        let (hex, site) = self.atlas_position(&self.player_place_id)?;
        let local = atlas.local_geography(hex)?;
        let mut line = format!(
            "World map hex ({}, {}), terrain {}.",
            hex.x,
            hex.y,
            atlas.tile(hex)?.biome_id()
        );
        if let Some(region) = atlas.region_at(hex) {
            line.push_str(&format!(" Continent {}.", region.name));
            if !region.visual_style.is_empty() {
                line.push(' ');
                line.push_str(&region.visual_style);
            }
        }
        if local.road {
            line.push_str(" A maintained road serves travelers and trade. Following it is normally quicker and safer than crossing the surrounding terrain.");
        }
        if local.river {
            line.push_str(" A river runs through this hex.");
        }
        if local.bridge {
            line.push_str(" A road crosses the river on a bridge.");
        }
        if let Some(site) = site {
            line.push_str(&format!(" Mapped {}: {}.", site.kind.as_str(), site.name));
            if let Some(faction) = atlas.faction_for(site) {
                line.push_str(&format!(" Ruling faction: {}.", faction.name));
                if !faction.culture.is_empty() {
                    line.push_str(&format!(" Culture: {}.", faction.culture));
                }
                if !faction.architecture.is_empty() {
                    line.push_str(&format!(" Architecture: {}.", faction.architecture));
                }
            }
        }
        Some(line)
    }

    pub fn materialize_atlas_shell(&mut self, place_id: &str) {
        if self.places.contains_key(place_id) {
            return;
        }
        let Some(site) = self.atlas.as_ref().and_then(|atlas| atlas.site(place_id)) else {
            return;
        };
        self.insert_place(super::Place {
            place_id: site.place_id.clone(),
            name: site.name.clone(),
            kind: site.kind.as_str().into(),
            state_flags: BTreeSet::from(["shell".into()]),
            provenance: super::Provenance::by("atlas", "procedural map site", 0),
            ..Default::default()
        });
    }

    fn atlas_position(&self, place_id: &str) -> Option<(AtlasHex, Option<&AtlasSite>)> {
        let atlas = self.atlas.as_ref()?;
        let mut current = place_id;
        let mut seen = BTreeSet::new();
        while !current.is_empty() && seen.insert(current) {
            if let Some(site) = atlas.site(current) {
                return Some((site.hex(), Some(site)));
            }
            if let Some(hex) = self.atlas_place_hexes.get(current) {
                return Some((*hex, None));
            }
            if let Some(origin) = self.atlas_origin.as_ref().filter(|o| o.scope_id == current) {
                return Some((
                    origin.hex,
                    origin.site_id.as_deref().and_then(|id| atlas.site(id)),
                ));
            }
            current = if let Some(place) = self.place(current) {
                &place.parent
            } else if let Some(district) = self.district(current) {
                &district.settlement_id
            } else {
                break;
            };
        }
        None
    }

    pub fn atlas_site_for_place(&self, place_id: &str) -> Option<&AtlasSite> {
        self.atlas_position(place_id)?.1
    }

    pub fn atlas_hex_for_place(&self, place_id: &str) -> Option<AtlasHex> {
        self.atlas_position(place_id).map(|(hex, _)| hex)
    }

    pub fn locate_atlas_place(&mut self, place_id: &str, hex: AtlasHex) -> Result<(), String> {
        let place = self.place(place_id).ok_or("Unknown canonical place")?;
        let visited = place.is_visited() || place_id == self.player_place_id;
        if self
            .atlas
            .as_ref()
            .and_then(|atlas| atlas.tile(hex))
            .is_none()
        {
            return Err("Hex lies outside the map".into());
        }
        if let Some(existing) = self.atlas_hex_for_place(place_id) {
            return if existing == hex {
                Ok(())
            } else {
                Err("Place already has established geography".into())
            };
        }
        self.atlas_place_hexes.insert(place_id.to_owned(), hex);
        if visited {
            self.atlas_discovery.known_tiles.insert(hex);
            self.atlas_discovery.visited_tiles.insert(hex);
        }
        Ok(())
    }

    pub(super) fn record_atlas_visit(&mut self) {
        let Some((hex, site)) = self.atlas_position(&self.player_place_id) else {
            return;
        };
        if let Some(site) = site {
            let id = site.place_id.clone();
            self.atlas_discovery.known_sites.insert(id);
        }
        self.atlas_discovery.known_tiles.insert(hex);
        self.atlas_discovery.visited_tiles.insert(hex);
    }
}
