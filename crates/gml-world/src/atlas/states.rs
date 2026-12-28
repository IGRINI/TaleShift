use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use super::{AtlasFaction, AtlasHex, AtlasSite, AtlasTile, WorldAtlas};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasState {
    pub id: String,
    pub name: String,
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

    fn territory_id<'a>(
        &'a self,
        hex: AtlasHex,
        sources: &[Option<&'a AtlasSite>],
    ) -> Option<&'a str> {
        match sources.get(hex.index(self.settings.width))? {
            Some(site) => site.faction_id.as_deref(),
            None => self.region_at(hex)?.faction_id.as_deref(),
        }
    }

    pub fn state_at(&self, hex: AtlasHex) -> Option<&AtlasFaction> {
        if self.factions.is_empty() || !self.territory_land(hex) {
            return None;
        }
        if let Some(site) = self
            .sites
            .iter()
            .find(|s| s.kind.is_settlement() && s.hex() == hex)
        {
            return self.faction_for(site);
        }
        let id = self.territory_id(hex, &self.territory_sources(Some(hex)))?;
        self.factions.iter().find(|f| f.id == id)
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
            if let Some(id) = self.territory_id(hex, &sources) {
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
