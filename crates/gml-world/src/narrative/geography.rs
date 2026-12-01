use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{Fact, NarrativeState};
use crate::World;

impl NarrativeState {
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
        for name in ["wings", "magic"] {
            if method.is_some_and(|choice| choice != name) {
                continue;
            }
            let allowed = format!("ability.flight.{name}");
            let blocked = format!("restriction.flight.{name}");
            if self.facts.values().any(|f| {
                f.subject == "player"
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

    pub(crate) fn show_air_edge(&self, row: &mut Value, id: &str) {
        if !self
            .facts
            .get(&format!("{id}/route.flight"))
            .is_some_and(|f| f.visible("player"))
        {
            return;
        }
        row["requires_flight"] = json!(true);
        row["transition_id"] = json!(id);
        if self.flight_source(None).is_err() {
            row["passable"] = json!(false);
        }
    }
}

impl World {
    pub(super) fn narrative_scopes(&self) -> Vec<&str> {
        let current = super::place(self);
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
        let Some(state) = &self.narrative else {
            return BTreeMap::new();
        };
        let mut result = BTreeMap::new();
        for scope in self.narrative_scopes() {
            for (key, value) in state.known_environment(scope) {
                result.entry(key).or_insert(value);
            }
        }
        result
    }
}
