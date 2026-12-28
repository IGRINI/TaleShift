use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::atlas::{AtlasDiscovery, AtlasHex, AtlasSite, WorldAtlas};
use crate::{World, WorldCanon};

mod start;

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
        self.attach_atlas(atlas, self.world_canon.atlas.is_none(), None);
    }

    pub fn install_story_atlas(
        &mut self,
        atlas: WorldAtlas,
        site_id: Option<&str>,
    ) -> Result<(), String> {
        let start = if let Some(id) = site_id {
            let site = atlas.site(id).ok_or_else(|| {
                format!("The story's starting place {id} is missing from the world map. Choose a starting place in the story architect.")
            })?;
            if atlas
                .site(&self.world_canon.player_place_id)
                .is_some_and(|scene| scene.place_id != id)
            {
                return Err("The opening scene and the story's starting place refer to different mapped places.".into());
            }
            Some((site.place_id.clone(), site.hex()))
        } else {
            None
        };
        let exits: Vec<_> = self
            .world_canon
            .transitions
            .values()
            .filter(|t| t.to_place.is_empty() && t.destination_hint.starts_with("atlas_"))
            .map(|t| {
                let id = &t.destination_hint;
                let site = atlas.site(id).ok_or_else(|| {
                    format!(
                        "Opening exit {} points to missing mapped place {id}.",
                        t.label
                    )
                })?;
                Ok::<_, String>((
                    t.transition_id.clone(),
                    site.place_id.clone(),
                    site.name.clone(),
                ))
            })
            .collect::<Result<_, _>>()?;
        let atlas = start::ensure_generated_settlement(&self.world_canon, atlas)?;
        self.attach_atlas(atlas, self.world_canon.atlas.is_none(), start);
        for (transition_id, site_id, name) in exits {
            self.world_canon.materialize_atlas_shell(&site_id);
            if let Some(route) = self.world_canon.transitions.get_mut(&transition_id) {
                route.to_place = site_id;
                route.destination_hint = name;
            }
        }
        Ok(())
    }

    pub fn restore_legacy_atlas(&mut self, atlas: WorldAtlas) {
        self.attach_atlas(atlas, false, None);
    }

    fn attach_atlas(
        &mut self,
        atlas: WorldAtlas,
        new_campaign: bool,
        story_start: Option<(String, AtlasHex)>,
    ) {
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
        if new_campaign {
            if let Some(site) = atlas.site(&canon.player_place_id) {
                if let Some(place) = canon.places.get_mut(&site.place_id) {
                    place.name.clone_from(&site.name);
                    place.kind = site.kind.as_str().into();
                }
                self.scene.title.clone_from(&site.name);
            }
        }
        let (site_id, start) = match story_start {
            Some((id, hex)) => (Some(id), hex),
            None => (None, atlas.start_hex()),
        };
        let current_town = canon
            .settlement_for_place(&canon.player_place_id)
            .map(|town| town.settlement_id.clone());
        let mut origin = AtlasOrigin {
            scope_id: canon.player_place_id.clone(),
            hex: start,
            site_id,
        };
        canon.atlas_place_hexes.clear();
        canon.atlas_gateways.clear();
        canon.planned_destination = None;
        if new_campaign {
            start::bind_generated_geography(canon, &atlas, &mut origin, current_town.as_deref());
        }
        canon.atlas_origin = Some(origin);
        canon.atlas_discovery = AtlasDiscovery::default();
        if canon
            .atlas
            .as_ref()
            .is_some_and(|prior| prior.seed != atlas.seed)
        {
            canon.politics = Default::default();
        }
        canon.atlas = Some(atlas);
        canon.record_atlas_visit();
        self.initialize_politics();
        self.world_canon.reconcile_political_map();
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
        if let Some(goal) = self.planned_destination {
            line.push_str(&format!(
                " Pending planned_destination ({}, {}).",
                goal.x, goal.y
            ));
        }
        if let Some(state) = atlas.state_at(hex) {
            line.push_str(&format!(" State: {} (state_id: {}).", state.name, state.id));
        }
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
            if !site.description.is_empty() {
                line.push(' ');
                line.push_str(&site.description);
            }
            if let Some(faction) = atlas.faction_for(site) {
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
            default_description: site.description.clone(),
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
                let site = self
                    .place(current)
                    .and_then(|p| atlas.site(&p.parent))
                    .filter(|s| s.hex() == *hex)
                    .or_else(|| {
                        self.settlement(current)
                            .and_then(|_| atlas.sites.iter().find(|s| s.hex() == *hex))
                    });
                return Some((*hex, site));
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

    pub fn atlas_gateway(&self, hex: AtlasHex) -> Option<&str> {
        self.atlas_gateways
            .iter()
            .find(|id| {
                self.place(id)
                    .is_some_and(|p| p.is_visited() || p.place_id == self.player_place_id)
                    && self.atlas_hex_for_place(id) == Some(hex)
            })
            .map(String::as_str)
    }

    pub(crate) fn local_exit(&self, edge: &super::Transition) -> bool {
        matches!(edge.kind.as_str(), "portal" | "teleport")
            || edge.to_place.is_empty()
            || self
                .atlas_hex_for_place(&edge.from_place)
                .zip(self.atlas_hex_for_place(&edge.to_place))
                .is_none_or(|(a, b)| a == b)
    }

    pub(super) fn inherit_hex(&mut self, from: &str, to: &str) {
        if self.atlas_hex_for_place(to).is_none() {
            if let Some(hex) = self.atlas_hex_for_place(from) {
                self.atlas_place_hexes.insert(to.to_owned(), hex);
            }
        }
    }

    pub fn locate_atlas_place(&mut self, place_id: &str, hex: AtlasHex) -> Result<(), String> {
        let place = self.place(place_id).ok_or("Unknown canonical place")?;
        let visited = place.is_visited() || place_id == self.player_place_id;
        let atlas = self.atlas.as_ref().ok_or("World map unavailable")?;
        if atlas.tile(hex).is_none() {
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
            self.atlas_discovery.visit_tile(atlas, hex);
            if self.atlas_gateway(hex).is_none()
                && self
                    .place(place_id)
                    .is_some_and(|p| !p.has_flag("temporary"))
            {
                self.atlas_gateways.insert(place_id.to_owned());
            }
        }
        Ok(())
    }

    fn restore_gateways(&mut self) {
        let moves: Vec<_> = self
            .event_log
            .events
            .iter()
            .filter(|e| e.effects.iter().any(|s| s.starts_with("player_at:")))
            .map(|event| {
                let via = event
                    .effects
                    .iter()
                    .find_map(|s| s.strip_prefix("via:"))
                    .and_then(|id| self.transition(id))
                    .map(|edge| edge.from_place.clone());
                let from = event
                    .effects
                    .iter()
                    .find_map(|s| s.strip_prefix("relocated_from:"))
                    .map(str::to_owned);
                (via, from, event.place_id.clone())
            })
            .collect();
        let mut candidates = Vec::new();
        candidates.extend(
            self.atlas_origin
                .iter()
                .map(|origin| origin.scope_id.clone()),
        );
        for (via, from, to) in moves {
            if let Some(start) = &via {
                self.inherit_hex(start, &to);
            }
            candidates.extend(via.or(from));
            candidates.push(to);
        }
        candidates.push(self.player_place_id.clone());
        candidates.extend(self.places.keys().cloned());
        let mut assigned = BTreeSet::new();
        for id in candidates {
            if self.place(&id).is_some_and(|p| {
                !p.has_flag("temporary") && (p.is_visited() || id == self.player_place_id)
            }) && self
                .atlas_hex_for_place(&id)
                .is_some_and(|hex| assigned.insert(hex))
            {
                self.atlas_gateways.insert(id);
            }
        }
    }

    pub fn restore_atlas_visibility(&mut self) {
        if self.atlas.is_some() && self.atlas_gateways.is_empty() {
            self.restore_gateways();
        }
        let Some(atlas) = &self.atlas else { return };
        let visited: Vec<_> = self.atlas_discovery.visited_tiles.iter().copied().collect();
        self.atlas_discovery.reveal_path(atlas, &visited);
        let flights: BTreeSet<_> = self
            .event_log
            .events
            .iter()
            .filter(|event| event.kind == "fly_player")
            .filter_map(|event| {
                let origin = event
                    .effects
                    .iter()
                    .find_map(|s| s.strip_prefix("relocated_from:"))?;
                let from = self.atlas_hex_for_place(origin)?;
                let to = self.atlas_hex_for_place(&event.place_id)?;
                Some((from, to))
            })
            .collect();
        for (from, to) in flights {
            self.atlas_discovery
                .reveal_path(atlas, &atlas.hex_path(from, to, false));
        }
    }

    pub(super) fn reveal_atlas_route(
        &mut self,
        from: &str,
        to: &str,
        transition: Option<&str>,
        stop: Option<&super::travel::TravelSituation>,
    ) {
        let Some(atlas) = &self.atlas else { return };
        let (Some(start), Some(end)) =
            (self.atlas_hex_for_place(from), self.atlas_hex_for_place(to))
        else {
            return;
        };
        let kind = transition
            .and_then(|id| self.transition(id))
            .map(|edge| edge.kind.as_str());
        if matches!(kind, Some("portal" | "teleport")) || start == end {
            return;
        }
        let mut path = atlas.hex_path(start, end, matches!(kind, Some("road" | "road_segment")));
        if let Some(stop) = stop {
            let duration = i128::from(stop.elapsed_minutes) + i128::from(stop.remaining_minutes);
            let covered = path.len().saturating_sub(1) as i128 * i128::from(stop.elapsed_minutes)
                / duration.max(1);
            path.truncate(covered as usize + 1);
            if let Some(&hex) = path.last() {
                self.atlas_place_hexes.insert(stop.site_id.clone(), hex);
            }
        }
        self.atlas_discovery.reveal_path(atlas, &path);
    }

    pub(super) fn record_atlas_visit(&mut self) {
        let Some((hex, site)) = self.atlas_position(&self.player_place_id) else {
            return;
        };
        if let Some(site) = site {
            let id = site.place_id.clone();
            self.atlas_discovery.known_sites.insert(id);
        }
        if self.planned_destination == Some(hex) {
            self.planned_destination = None;
        }
        if let Some(atlas) = &self.atlas {
            self.atlas_discovery.visit_tile(atlas, hex);
        }
        if self.atlas_gateway(hex).is_none()
            && self
                .place(&self.player_place_id)
                .is_some_and(|p| !p.has_flag("temporary"))
        {
            self.atlas_gateways.insert(self.player_place_id.clone());
        }
    }
}
