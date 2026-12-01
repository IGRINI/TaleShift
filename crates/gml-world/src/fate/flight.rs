use super::{Fact, FateState, PLAYER};
use crate::World;
use gml_types::ContentLocale;
use serde_json::{json, Value};

const ROUTE: &str = "route.flight";
const METHODS: [&str; 2] = ["wings", "magic"];

impl FateState {
    fn active_route(&self, id: &str) -> bool {
        self.facts
            .values()
            .any(|f| f.subject == id && f.key == ROUTE && f.until.is_none())
    }

    fn observed_air_route(&self, id: &str, at: u64) -> bool {
        self.facts.values().any(|f| {
            f.key == ROUTE
                && f.subject == id
                && f.since <= at
                && f.until.is_none_or(|end| end > at)
                && (f.readers.contains(PLAYER) || f.readers.contains("public"))
        })
    }

    fn actor_flight_facts(&self) -> impl Iterator<Item = (&str, &Fact)> {
        self.facts
            .iter()
            .filter(|(_, f)| f.subject == PLAYER && f.until.is_none())
            .map(|(id, f)| (id.as_str(), f))
    }

    fn flight_source(&self, method: &str) -> Option<&str> {
        let block = format!("restriction.flight.{method}");
        let block_prefix = format!("{block}.");
        if self
            .actor_flight_facts()
            .any(|(_, f)| f.key == block || f.key.starts_with(&block_prefix))
        {
            return None;
        }
        let key = format!("ability.flight.{method}");
        let prefix = format!("{key}.");
        self.actor_flight_facts()
            .find(|(_, f)| {
                (f.key == key || f.key.starts_with(&prefix))
                    && (f.readers.contains(PLAYER) || f.readers.contains("public"))
            })
            .map(|(id, _)| id)
    }
}

impl World {
    pub fn fate_air_route(&self, id: &str) -> bool {
        self.fate.as_ref().is_some_and(|f| f.active_route(id)) || self.narrative.as_ref().is_some_and(|n|n.air_route(id))
    }

    pub fn fate_flight_access(
        &self,
        id: &str,
        method: Option<&str>,
    ) -> Result<Option<(&'static str, &str)>, String> {
        if let Some(narrative)=&self.narrative {
            return if narrative.air_route(id) {narrative.flight_source(method).map(Some)} else {Ok(None)};
        }
        let Some(fate) = &self.fate else {
            return Ok(None);
        };
        if !fate.active_route(id) {
            return Ok(None);
        }
        for name in METHODS {
            if method.is_none_or(|selected| selected == name) {
                if let Some(source) = fate.flight_source(name) {
                    return Ok(Some((name, source)));
                }
            }
        }
        let russian = self.world_canon.content_locale == ContentLocale::Russian;
        Err(match (method,russian) {
            (Some("wings"),true) => "Для этого перехода нужен полёт. Сейчас герой не может воспользоваться крыльями.",
            (Some("magic"),true) => "Сейчас герою недоступен магический подъём. Проверьте другой способ добраться до цели.",
            (None,true) => "Путь проходит по воздуху. Сейчас герою недоступны крылья и магический подъём.",
            (Some("wings"),false) => "This passage requires flight. The hero cannot currently fly using wings.",
            (Some("magic"),false) => "The hero cannot currently use magical lift. Look for an alternative way to reach the destination.",
            (None,false) => "This passage crosses open air. The hero currently has neither usable wings nor magical lift.",
            _ => "flight_method must be wings or magic",
        }.into())
    }

    pub fn direct_fate_air_route(&self, destination: &str) -> bool {
        (self.fate.is_some() || self.narrative.is_some())
            && self
                .world_canon
                .exits_from(&self.world_canon.player_place_id)
                .into_iter()
                .any(|edge| {
                    edge.visible
                        && edge.to_place == destination
                        && self.fate_air_route(&edge.transition_id)
                })
    }

    pub fn fate_relocation_basis(&self, destination: &str, fact_id: &str) -> bool {
        if let Some(state)=&self.narrative {return state.relocation_basis(destination,fact_id);}
        self.fate
            .as_ref()
            .and_then(|state| state.facts.get(fact_id))
            .is_some_and(|fact| {
                fact.until.is_none()
                    && fact.subject == destination
                    && fact.key == "relocation.player"
            })
    }

    pub(crate) fn check_fate_route_facts(&self, op: &str, args: &Value) -> Result<(), String> {
        let check = |v: &Value| -> Result<(), String> {
            if v.get("key").and_then(Value::as_str) == Some(ROUTE) {
                let id = v.get("subject").and_then(Value::as_str).unwrap_or_default();
                if self.world_canon.transition(id).is_none() {
                    return Err(
                        "route.flight requires an existing directed transition_id as its subject"
                            .into(),
                    );
                }
            }
            Ok(())
        };
        if op == "record_fact" {
            check(args)?
        }
        if op == "record_fiction" {
            for step in args["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["op"] == "record_fact")
            {
                check(step)?;
            }
        }
        Ok(())
    }

    pub(crate) fn show_fate_air_edges(&self, graph: &mut Value) {
        for edge in graph["edges"].as_array_mut().into_iter().flatten() {
            if let Some(id) = edge["id"].as_str().map(str::to_owned) {
                self.show_fate_air_edge(edge, &id);
            }
        }
        for node in graph["nodes"].as_array_mut().into_iter().flatten() {
            if let Some(place) = node["id"].as_str().map(str::to_owned) {
                self.show_fate_air_exits(&mut node["scene"], &place, true);
            }
        }
    }

    pub(crate) fn show_fate_air_exits(&self, scene: &mut Value, place: &str, visible_only: bool) {
        for (row, edge) in scene["exits"].as_array_mut().into_iter().flatten().zip(
            self.world_canon
                .exits_from(place)
                .into_iter()
                .filter(|edge| edge.visible || !visible_only),
        ) {
            if edge.visible
                && (row["exit_id"].as_str() == Some(edge.source_exit_id.as_str())
                    || row["exit_id"].as_str() == Some(edge.transition_id.as_str()))
            {
                self.show_fate_air_edge(row, &edge.transition_id);
            }
        }
    }

    fn show_fate_air_edge(&self, row: &mut Value, id: &str) {
        if let Some(narrative)=&self.narrative {
            if self.world_canon.transition(id).is_some_and(|e|e.from_place==self.world_canon.player_place_id) {
                narrative.show_air_edge(row,id);
            }
            return;
        }
        let Some(fate) = &self.fate else { return };
        let Some(edge) = self.world_canon.transition(id) else {
            return;
        };
        let at = if edge.from_place == self.world_canon.player_place_id {
            fate.revision
        } else if let Some(seen) = fate.seen_places.get(&edge.from_place) {
            *seen
        } else {
            return;
        };
        if !fate.observed_air_route(id, at) {
            return;
        }
        row["requires_flight"] = json!(true);
        row["transition_id"] = json!(id);
        if row
            .get("blocked_by")
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
        {
            return;
        }
        if !METHODS
            .into_iter()
            .any(|method| fate.flight_source(method).is_some())
        {
            row["passable"] = json!(false);
            row["blocked_by"] = json!(
                if self.world_canon.content_locale == ContentLocale::Russian {
                    "Для этого перехода требуется полёт."
                } else {
                    "Flight is required for this passage."
                }
            );
        }
    }
}
