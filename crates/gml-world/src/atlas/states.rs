use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{AtlasFaction, AtlasHex, AtlasSite, AtlasTile, WorldAtlas};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasState {
    pub id: String,
    pub name: String,
    pub hexes: Vec<AtlasHex>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasEstate {
    pub id: String,
    pub name: String,
    pub state_id: String,
    pub hex: AtlasHex,
    pub hexes: Vec<AtlasHex>,
}

impl WorldAtlas {
    fn territory_land(&self, hex: AtlasHex) -> bool {
        self.tile(hex)
            .is_some_and(|t| t.hex() == hex && t.biome.is_land())
    }

    fn territory_sources(&self, target: Option<AtlasHex>) -> Vec<Option<&AtlasSite>> {
        let (width, height) = (self.settings.width, self.settings.height);
        if self.tiles.len() != usize::from(width) * usize::from(height) {
            return Vec::new();
        }
        let mut sources = vec![None; self.tiles.len()];
        let mut settlements: Vec<_> = self
            .sites
            .iter()
            .filter(|s| s.kind.is_settlement() && self.territory_land(s.hex()))
            .collect();
        settlements.sort_unstable_by_key(|s| &s.place_id);
        let mut queue = VecDeque::new();
        for site in settlements {
            let hex = site.hex();
            sources[hex.index(width)] = Some(site);
            if site.faction_id.is_some() {
                queue.push_back(hex);
            }
        }
        while let Some(hex) = queue.pop_front() {
            let index = hex.index(width);
            for next in hex.neighbors(width, height) {
                let i = next.index(width);
                if sources[i].is_some()
                    || !self.territory_land(next)
                    || self.tiles[i].region_id != self.tiles[index].region_id
                {
                    continue;
                }
                sources[i] = sources[index];
                if Some(next) == target {
                    return sources;
                }
                queue.push_back(next);
            }
        }
        sources
    }

    fn territory_id<'a>(&'a self, hex: AtlasHex, source: Option<&'a AtlasSite>) -> Option<&'a str> {
        match source {
            Some(site) => site.faction_id.as_deref(),
            None => self.region_at(hex)?.faction_id.as_deref(),
        }
    }

    fn territory_source_at(&self, hex: AtlasHex) -> Option<&AtlasSite> {
        self.sites
            .iter()
            .find(|s| s.kind.is_settlement() && s.hex() == hex)
            .or_else(|| {
                self.territory_sources(Some(hex))
                    .get(hex.index(self.settings.width))
                    .copied()
                    .flatten()
            })
    }

    pub fn estate_at(&self, hex: AtlasHex) -> Option<&AtlasSite> {
        if self.factions.is_empty() || !self.territory_land(hex) {
            return None;
        }
        self.territory_source_at(hex)
            .filter(|s| self.faction_for(s).is_some())
    }

    pub(crate) fn border_estates(
        &self,
        owner: &str,
        neighbor: &str,
    ) -> std::collections::BTreeSet<String> {
        let mut ids = std::collections::BTreeSet::new();
        let (width, height) = (self.settings.width, self.settings.height);
        let sources = self.territory_sources(None);
        for (tile, source) in self.tiles.iter().zip(&sources) {
            let Some(site) = source.filter(|s| s.faction_id.as_deref() == Some(owner)) else {
                continue;
            };
            if tile.hex().neighbors(width, height).any(|h| {
                sources
                    .get(h.index(width))
                    .and_then(|s| *s)
                    .and_then(|s| s.faction_id.as_deref())
                    == Some(neighbor)
            }) {
                ids.insert(site.place_id.clone());
            }
        }
        ids
    }

    pub fn state_at(&self, hex: AtlasHex) -> Option<&AtlasFaction> {
        if self.factions.is_empty() || !self.territory_land(hex) {
            return None;
        }
        let id = self.territory_id(hex, self.territory_source_at(hex))?;
        self.factions.iter().find(|f| f.id == id)
    }

    pub fn visible_estates(&self, tiles: &[AtlasTile], sites: &[AtlasSite]) -> Vec<AtlasEstate> {
        if sites.is_empty() || self.factions.is_empty() {
            return Vec::new();
        }
        let sources = self.territory_sources(None);
        let mut estates = BTreeMap::new();
        for tile in tiles.iter().filter(|t| self.territory_land(t.hex())) {
            let hex = tile.hex();
            if let Some(Some(site)) = sources.get(hex.index(self.settings.width)) {
                let (_, hexes) = estates
                    .entry(site.place_id.as_str())
                    .or_insert_with(|| (*site, Vec::new()));
                hexes.push(hex);
            }
        }
        sites
            .iter()
            .filter(|s| s.kind.is_settlement())
            .filter_map(|known| {
                let (site, hexes) = estates.remove(known.place_id.as_str())?;
                if site.hex() != known.hex() || !hexes.contains(&site.hex()) {
                    return None;
                }
                Some(AtlasEstate {
                    id: site.place_id.clone(),
                    name: site.name.clone(),
                    state_id: self.faction_for(site)?.id.clone(),
                    hex: site.hex(),
                    hexes,
                })
            })
            .collect()
    }

    fn claim_settlement(&mut self, place_id: &str, state_id: &str) -> Result<(), String> {
        self.validate()?;
        let site = self
            .sites
            .iter_mut()
            .find(|s| s.place_id == place_id && s.kind.is_settlement())
            .ok_or_else(|| format!("Unknown settlement: {place_id}"))?;
        if site.faction_id.as_deref() == Some(state_id) {
            return Err(format!(
                "Settlement {place_id} already belongs to {state_id}"
            ));
        }
        site.faction_id = Some(state_id.to_owned());
        Ok(())
    }

    pub fn transfer_settlement(&mut self, place_id: &str, state_id: &str) -> Result<(), String> {
        if !self.factions.iter().any(|f| f.id == state_id) {
            return Err(format!("Unknown state: {state_id}"));
        }
        self.claim_settlement(place_id, state_id)
    }

    pub fn found_state(&mut self, seat_id: &str, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        let key = name.to_lowercase();
        if self
            .factions
            .iter()
            .any(|f| f.name.trim().to_lowercase() == key)
        {
            return Err(format!("A state named {name} already exists"));
        }
        let mut factions = self.factions.clone();
        factions.push(AtlasFaction {
            id: id.to_owned(),
            name: name.to_owned(),
            culture: String::new(),
            architecture: String::new(),
        });
        super::factions::validate_factions(&factions)?;
        self.claim_settlement(seat_id, id)?;
        self.factions = factions;
        Ok(())
    }

    pub fn visible_states(
        &self,
        tiles: &[AtlasTile],
        factions: &[AtlasFaction],
    ) -> Vec<AtlasState> {
        if factions.is_empty() {
            return Vec::new();
        }
        let sources = self.territory_sources(None);
        let mut territories = BTreeMap::<_, Vec<_>>::new();
        for tile in tiles.iter().filter(|t| self.territory_land(t.hex())) {
            let hex = tile.hex();
            let Some(&source) = sources.get(hex.index(self.settings.width)) else {
                continue;
            };
            if let Some(id) = self.territory_id(hex, source) {
                territories.entry(id).or_default().push(hex);
            }
        }
        factions
            .iter()
            .filter_map(|f| {
                Some(AtlasState {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    hexes: territories.remove(f.id.as_str())?,
                })
            })
            .collect()
    }
}
