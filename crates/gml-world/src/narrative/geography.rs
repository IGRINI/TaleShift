use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{Fact, NarrativeState};
use crate::World;

impl NarrativeState {
    pub(crate) fn riding_rank(&self) -> u8 {
        self.actors.get("player").map_or(0, |hero| {
            hero.skills
                .iter()
                .filter(|(k, _)| crate::atlas_travel::riding_skill(k))
                .map(|(_, rank)| *rank)
                .max()
                .unwrap_or_default()
        })
    }

    pub(crate) fn movement_facts(&self) -> impl Iterator<Item = &Fact> {
        self.facts.values().filter(|f| {
            f.subject == "player" && f.key.starts_with("movement.") && f.visible("player")
        })
    }

    pub(crate) fn travel_fact(&self, key: &str) -> Option<&str> {
        self.facts
            .get(&format!("player/{key}"))
            .filter(|f| f.visible("player"))
            .map(|f| f.text.as_str())
    }

    pub(crate) fn restricted(&self, subject: &str, action: &str) -> bool {
        self.facts
            .contains_key(&format!("{subject}/restriction.{action}"))
    }

    pub fn record_air_routes(&mut self, forward: &str, reverse: &str, reason: &str) {
        for id in [forward, reverse].into_iter().filter(|id| !id.is_empty()) {
            let fact = Fact {
                subject: id.into(),
                key: "route.flight".into(),
                text: reason.into(),
                readers: BTreeSet::from(["player".into()]),
                applies_to: BTreeSet::new(),
                edge: 0,
                recovery: String::new(),
                portable: None,
                xp_multiplier: None,
                mana: None,
                stamina: None,
            };
            self.facts.insert(fact.id(), fact);
        }
    }

    pub(crate) fn air_route(&self, id: &str) -> bool {
        self.facts.contains_key(&format!("{id}/route.flight"))
    }

    pub(crate) fn flight_source(
        &self,
        method: Option<&str>,
    ) -> Result<(&'static str, &str), String> {
        self.flight_source_for(method, "gm")
    }

    fn flight_source_for(
        &self,
        method: Option<&str>,
        reader: &str,
    ) -> Result<(&'static str, &str), String> {
        if self
            .facts
            .get("player/restriction.flight")
            .is_some_and(|f| f.visible(reader))
        {
            return Err("flight is currently restricted".into());
        }
        for name in ["wings", "magic"] {
            if method.is_some_and(|choice| choice != name) {
                continue;
            }
            let allowed = format!("ability.flight.{name}");
            let blocked = format!("restriction.flight.{name}");
            if self.facts.values().any(|f| {
                f.subject == "player"
                    && f.visible(reader)
                    && (f.key == blocked || f.key.starts_with(&format!("{blocked}.")))
            }) {
                continue;
            }
            if let Some((id, _)) = self.facts.iter().find(|(_, f)| {
                f.subject == "player"
                    && f.visible("player")
                    && (f.key == allowed || f.key.starts_with(&format!("{allowed}.")))
            }) {
                return Ok((name, id));
            }
        }
        Err("passage requires an established and usable flight capability".into())
    }

    pub fn consume_relocation(&mut self, destination: &str, fact_id: &str) -> bool {
        if self.relocation_basis(destination, fact_id) {
            self.facts.remove(fact_id);
            return true;
        }
        false
    }

    pub(crate) fn relocation_basis(&self, destination: &str, fact_id: &str) -> bool {
        self.facts
            .get(fact_id)
            .is_some_and(|f| f.subject == destination && f.key == "relocation.player")
    }

    pub(crate) fn show_air_edge(&self, row: &mut Value, id: &str, can_fly: bool) {
        if !self
            .facts
            .get(&format!("{id}/route.flight"))
            .is_some_and(|f| f.visible("player"))
        {
            return;
        }
        row["requires_flight"] = json!(true);
        row["transition_id"] = json!(id);
        if !can_fly {
            row["passable"] = json!(false);
        }
    }
}

impl World {
    pub(super) fn narrative_scopes(&self) -> Vec<&str> {
        self.narrative_scopes_at(super::place(self))
    }

    fn narrative_scopes_at<'a>(&'a self, current: &'a str) -> Vec<&'a str> {
        let mut place = current;
        let mut walked = BTreeSet::new();
        let mut scopes = Vec::new();
        while !place.is_empty() && walked.insert(place) {
            scopes.push(place);
            let Some(node) = self.world_canon.place(place) else {
                break;
            };
            place = &node.parent;
        }
        let canon = &self.world_canon;
        if let Some(district) = canon.district_for_place(current) {
            scopes.push(&district.district_id);
        }
        if let Some(settlement) = canon.settlement_for_place(current) {
            scopes.push(&settlement.settlement_id);
        }
        if let Some(region) = canon.region_for_place(current) {
            scopes.push(&region.region_id);
        }
        scopes.push("world");
        scopes
    }

    pub fn narrative_environment(&self) -> BTreeMap<String, String> {
        self.narrative_environment_at(super::place(self))
    }

    pub fn narrative_environment_at(&self, place: &str) -> BTreeMap<String, String> {
        let Some(state) = &self.narrative else {
            return BTreeMap::new();
        };
        let mut result = BTreeMap::new();
        for scope in self.narrative_scopes_at(place) {
            for (key, value) in state.known_environment(scope) {
                result.entry(key).or_insert(value);
            }
        }
        result
    }

    pub fn air_route(&self, id: &str) -> bool {
        self.narrative.as_ref().is_some_and(|s| s.air_route(id))
    }

    pub fn flight_access(
        &self,
        id: &str,
        method: Option<&str>,
    ) -> Result<Option<(&'static str, &str)>, String> {
        match self.narrative.as_ref().filter(|s| s.air_route(id)) {
            Some(state) => {
                let source = state.flight_source(method);
                if source.is_ok() || matches!(method, Some("wings" | "magic")) {
                    return source.map(Some);
                }
                for mode in self.movement_modes() {
                    if !mode.airborne() || method.is_some_and(|id| id != mode.id) {
                        continue;
                    }
                    if mode.id == "airship" {
                        return Ok(Some(("airship", "player/transport.airship")));
                    }
                    if let Some(mount) = mode.mount.and_then(|id| self.creatures.get(&id)) {
                        return Ok(Some(("flying_mount", &mount.id)));
                    }
                }
                source.map(Some)
            }
            None => Ok(None),
        }
    }

    pub fn direct_air_route(&self, destination: &str) -> bool {
        self.world_canon
            .exits_from(&self.world_canon.player_place_id)
            .into_iter()
            .any(|edge| {
                edge.visible && edge.to_place == destination && self.air_route(&edge.transition_id)
            })
    }

    pub fn check_direct_flight(&self, destination: &str, method: &str) -> Result<(), String> {
        let state = self
            .narrative
            .as_ref()
            .ok_or("Direct flight requires Narrative rules.")?;
        let mode = self
            .movement_mode(method)
            .filter(|m| m.airborne())
            .ok_or("Flight requires a usable flight capability or transport.")?;
        if state.is_taken_out("player") || state.restricted("player", "movement") {
            return Err("Movement is currently blocked.".into());
        }
        for id in [self.world_canon.player_place_id.as_str(), destination] {
            if !mode
                .flight_checks
                .iter()
                .all(|key| self.flight_endpoint_allowed(id, key))
            {
                return Err("Takeoff and landing require open sky and unrestricted flight.".into());
            }
        }
        Ok(())
    }

    pub(crate) fn can_teleport_to(&self, destination: &str) -> bool {
        let Some(state) = &self.narrative else {
            return false;
        };
        let canon = &self.world_canon;
        if canon.player_place_id == destination
            || canon.active_journey.is_some()
            || state.is_taken_out("player")
            || state.restricted("player", "movement")
            || !state.effective_capability(self, "player", "ability.teleport")
            || state.travel_fact("ability.teleport").is_none()
        {
            return false;
        }
        [canon.player_place_id.as_str(), destination]
            .into_iter()
            .all(|id| {
                canon.place(id).is_some_and(|p| {
                    (p.is_visited() || id == canon.player_place_id)
                        && !p.has_flag("shell")
                        && !p.has_flag("temporary")
                }) && self
                    .narrative_scopes_at(id)
                    .into_iter()
                    .all(|scope| !state.restricted(scope, "teleport"))
                    && canon
                        .atlas_hex_for_place(id)
                        .and_then(|hex| canon.entry_site(hex))
                        .is_none_or(|site| !state.restricted(&site.place_id, "teleport"))
            })
    }

    pub(crate) fn flight_endpoint_allowed(&self, id: &str, method: &str) -> bool {
        let Some(state) = &self.narrative else {
            return false;
        };
        self.world_canon
            .place(id)
            .is_some_and(|place| place.sky_access() != Some(false))
            && self.narrative_scopes_at(id).into_iter().all(|scope| {
                let key = format!("{scope}/restriction.flight");
                !state.facts.contains_key(&key)
                    && !state.facts.contains_key(&format!("{key}.{method}"))
            })
    }

    pub fn relocation_basis(&self, destination: &str, fact_id: &str) -> bool {
        self.narrative
            .as_ref()
            .is_some_and(|s| s.relocation_basis(destination, fact_id))
    }

    pub(crate) fn show_air_edges(&self, graph: &mut Value) {
        for edge in graph["edges"].as_array_mut().into_iter().flatten() {
            if let Some(id) = edge["id"].as_str().map(str::to_owned) {
                self.show_air_edge(edge, &id);
            }
        }
        for node in graph["nodes"].as_array_mut().into_iter().flatten() {
            if let Some(place) = node["id"].as_str().map(str::to_owned) {
                self.show_air_exits(&mut node["scene"], &place, true);
            }
        }
    }

    pub(crate) fn show_air_exits(&self, scene: &mut Value, place: &str, visible_only: bool) {
        for (row, edge) in scene["exits"].as_array_mut().into_iter().flatten().zip(
            self.world_canon
                .exits_from(place)
                .into_iter()
                .filter(|edge| {
                    !visible_only || (edge.visible && self.world_canon.local_exit(edge))
                }),
        ) {
            if edge.visible
                && (row["exit_id"] == edge.source_exit_id || row["exit_id"] == edge.transition_id)
            {
                self.show_air_edge(row, &edge.transition_id);
            }
        }
    }

    fn show_air_edge(&self, row: &mut Value, id: &str) {
        if self
            .world_canon
            .transition(id)
            .is_some_and(|edge| edge.from_place == self.world_canon.player_place_id)
        {
            if let Some(state) = &self.narrative {
                if state.air_route(id) {
                    state.show_air_edge(row, id, self.flight_access(id, None).is_ok());
                }
            }
        }
    }
}
