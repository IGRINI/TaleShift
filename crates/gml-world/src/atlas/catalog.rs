use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::canon::ids::{stable_id, DetRng};

use super::{sites, AtlasEdits, AtlasHex, AtlasSite, SiteKind, WorldAtlas};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct AtlasSiteQuery {
    pub query: String,
    pub kind: Option<SiteKind>,
    pub faction_id: Option<String>,
    pub region_id: Option<String>,
    pub min_buildings: Option<usize>,
    pub max_buildings: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AtlasSiteChange {
    pub reason: String,
    pub place_id: Option<String>,
    pub name: Option<String>,
    pub kind: Option<SiteKind>,
    pub center: Option<AtlasHex>,
    pub near_place_id: Option<String>,
    pub faction_id: Option<String>,
    pub buildings: Option<Vec<String>>,
    pub floors: Option<u8>,
    pub description: Option<String>,
    pub add_note: Option<String>,
}

impl WorldAtlas {
    pub fn matching_sites(
        &self,
        filter: &AtlasSiteQuery,
        center: Option<AtlasHex>,
    ) -> Vec<&AtlasSite> {
        let query = filter.query.trim().to_lowercase();
        let matches = |s: &str| s.to_lowercase().contains(&query);
        let mut sites: Vec<_> = self
            .sites
            .iter()
            .filter(|s| filter.kind.is_none_or(|kind| s.kind == kind))
            .filter(|s| {
                filter.faction_id.as_ref().is_none_or(|id| {
                    s.kind.is_settlement() && s.faction_id.as_deref().unwrap_or("") == id
                })
            })
            .filter(|s| {
                filter.region_id.as_ref().is_none_or(|id| {
                    self.tile(s.hex()).and_then(|t| t.region_id.as_ref()) == Some(id)
                })
            })
            .filter(|s| {
                filter
                    .min_buildings
                    .is_none_or(|n| s.kind.is_settlement() && s.buildings.len() >= n)
                    && filter
                        .max_buildings
                        .is_none_or(|n| s.kind.is_settlement() && s.buildings.len() <= n)
            })
            .filter(|s| {
                query.is_empty()
                    || matches(&s.name)
                    || matches(&s.place_id)
                    || matches(s.kind.as_str())
                    || matches(&s.description)
                    || s.buildings.iter().any(|b| matches(b))
                    || self.faction_for(s).is_some_and(|f| {
                        [&f.id, &f.name, &f.culture].into_iter().any(|v| matches(v))
                    })
                    || self
                        .region_at(s.hex())
                        .is_some_and(|r| matches(&r.name) || matches(&r.id))
                    || (matches!(query.as_str(), "port" | "seaport" | "порт") && self.is_seaport(s))
            })
            .collect();
        if let Some(center) = center {
            sites.sort_by_key(|s| s.hex().distance(center));
        }
        sites
    }

    pub fn site_edits(
        &self,
        create: bool,
        change: AtlasSiteChange,
    ) -> Result<(AtlasEdits, String), String> {
        if change.reason.trim().is_empty() || change.reason.chars().count() > 1000 {
            return Err(
                "Supply a concrete reason for the creation or change (up to 1000 characters)"
                    .into(),
            );
        }
        let mut site = if create {
            self.new_site(&change)?
        } else {
            let id = change
                .place_id
                .as_deref()
                .ok_or("Specify the existing place_id")?;
            let existing = self
                .site(id)
                .ok_or("Unknown atlas place_id; search the map first")?;
            if change.center.is_some() || change.near_place_id.is_some() {
                return Err("An update keeps the existing site at its mapped position".into());
            }
            if change.kind.is_none()
                && change.name.is_none()
                && change.faction_id.is_none()
                && change.buildings.is_none()
                && change.floors.is_none()
                && change.description.is_none()
                && change.add_note.is_none()
            {
                return Err("Specify at least one property to update".into());
            }
            existing.clone()
        };
        if let Some(kind) = change.kind {
            self.apply_kind(&mut site, kind)?;
        }
        if let Some(name) = change.name {
            let name = name.trim();
            if site.name != name {
                self.check_name(name, Some(&site.place_id))?;
                site.name = name.into();
            }
        }
        if let Some(faction_id) = change.faction_id {
            site.faction_id = (!faction_id.is_empty()).then_some(faction_id);
        }
        if let Some(buildings) = change.buildings {
            site.buildings = buildings;
        }
        if let Some(floors) = change.floors {
            site.floors = Some(floors);
        }
        if let Some(description) = change.description {
            site.description = description.trim().into();
        }
        if let Some(note) = change.add_note {
            let note = note.trim().to_owned();
            if !site.notes.contains(&note) {
                site.notes.push(note);
            }
        }
        self.validate_site(&site)?;
        let id = site.place_id.clone();
        Ok((
            AtlasEdits {
                sites: vec![site],
                ..Default::default()
            },
            id,
        ))
    }

    fn check_name(&self, name: &str, except: Option<&str>) -> Result<(), String> {
        let normalized = name.to_lowercase();
        if let Some(existing) = self.sites.iter().find(|s| {
            Some(s.place_id.as_str()) != except && s.name.trim().to_lowercase() == normalized
        }) {
            return Err(format!(
                "This place name is already mapped as {}; inspect and reuse it",
                existing.place_id
            ));
        }
        Ok(())
    }

    fn new_site(&self, change: &AtlasSiteChange) -> Result<AtlasSite, String> {
        if change.place_id.is_some() {
            return Err("The map assigns a stable place_id when it creates a site".into());
        }
        let kind = change.kind.ok_or("Specify the kind of new map site")?;
        let name = change
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or("Specify the name of the new map site")?;
        self.check_name(name, None)?;
        let hex = match (change.center, &change.near_place_id) {
            (Some(_), Some(_)) => {
                return Err("Choose an exact center or a nearby mapped place_id".into())
            }
            (Some(hex), None) => {
                if self.sites.iter().any(|s| s.hex() == hex) {
                    return Err("The requested hex already contains a mapped site".into());
                }
                hex
            }
            (None, Some(id)) => {
                let anchor = self
                    .site(id)
                    .ok_or("Unknown near_place_id; search the map first")?;
                self.free_land_near(anchor.hex())
                    .ok_or("No unoccupied land is accessible from that site")?
            }
            (None, None) => self.start_hex(),
        };
        let salt = format!("{}-{}-{}", hex.x, hex.y, name.to_lowercase());
        let place_id = stable_id(&self.seed.to_string(), "authored-sites", "atlas", &salt);
        if self.site(&place_id).is_some() {
            return Err(format!(
                "A mapped site already uses {place_id}; inspect it before creating another"
            ));
        }
        Ok(AtlasSite {
            name: name.into(),
            place_id,
            kind,
            x: hex.x,
            y: hex.y,
            buildings: Vec::new(),
            floors: None,
            faction_id: None,
            description: String::new(),
            notes: Vec::new(),
        })
    }

    fn apply_kind(&self, site: &mut AtlasSite, kind: SiteKind) -> Result<(), String> {
        if kind.is_settlement() {
            if site.buildings.is_empty() {
                let local = self
                    .local_geography(site.hex())
                    .ok_or("The requested hex is outside the world map")?;
                let mut rng = DetRng::from_parts(&["atlas-site-buildings", &site.place_id]);
                site.buildings = sites::buildings(kind, &local, &mut rng);
                site.faction_id = self
                    .region_at(site.hex())
                    .and_then(|r| r.faction_id.clone());
            }
        } else {
            site.buildings.clear();
            site.faction_id = None;
        }
        site.floors = (kind == SiteKind::Dungeon).then(|| site.floors.unwrap_or(1));
        site.kind = kind;
        Ok(())
    }

    fn free_land_near(&self, anchor: AtlasHex) -> Option<AtlasHex> {
        let occupied: BTreeSet<_> = self.sites.iter().map(AtlasSite::hex).collect();
        self.nearest_land(anchor, |hex| !occupied.contains(&hex))
    }

    pub(crate) fn nearest_overland_site(
        &self,
        anchor: AtlasHex,
        kind: SiteKind,
    ) -> Option<&AtlasSite> {
        let sites: std::collections::BTreeMap<_, _> = self
            .sites
            .iter()
            .filter(|s| s.kind == kind)
            .map(|site| (site.hex(), site))
            .collect();
        if sites.is_empty() {
            return None;
        }
        let hex = self.nearest_land(anchor, |hex| sites.contains_key(&hex))?;
        sites.get(&hex).copied()
    }

    fn nearest_land(
        &self,
        anchor: AtlasHex,
        matches: impl Fn(AtlasHex) -> bool,
    ) -> Option<AtlasHex> {
        let mut queue = VecDeque::from([anchor]);
        let mut seen = BTreeSet::from([anchor]);
        while let Some(hex) = queue.pop_front() {
            if matches(hex) {
                return Some(hex);
            }
            for next in hex.neighbors(self.settings.width, self.settings.height) {
                if seen.insert(next) && self.tile(next).is_some_and(|t| t.biome.is_land()) {
                    queue.push_back(next);
                }
            }
        }
        None
    }

    pub(super) fn validate_site(&self, site: &AtlasSite) -> Result<(), String> {
        if !self.tile(site.hex()).is_some_and(|t| t.biome.is_land()) {
            return Err(format!("place {} must occupy a land hex", site.place_id));
        }
        if site.faction_id.is_some()
            && (!site.kind.is_settlement() || self.faction_for(site).is_none())
        {
            return Err(format!("invalid settlement faction for {}", site.place_id));
        }
        if site.name.trim().is_empty()
            || site.name.len() > 200
            || (site.kind == SiteKind::Dungeon) != site.floors.is_some()
            || site.floors == Some(0)
            || site.kind.is_settlement() == site.buildings.is_empty()
            || site.buildings.len() > 64
            || site
                .buildings
                .iter()
                .any(|b| b.trim().is_empty() || b.len() > 200)
        {
            return Err(format!(
                "invalid name, buildings or floor count for place {}",
                site.place_id
            ));
        }
        if site.description.chars().count() > 4000
            || site.notes.len() > 32
            || site
                .notes
                .iter()
                .any(|n| n.trim().is_empty() || n.chars().count() > 1000)
        {
            return Err(format!("place {} accepts a description up to 4000 characters and up to 32 non-empty notes of 1000 characters each", site.place_id));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
