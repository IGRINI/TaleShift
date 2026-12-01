use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{FateState, PLAYER};
use crate::World;

impl FateState {
    fn visible_details(&self, subject: &str, at: u64, keys: &[&str]) -> BTreeMap<String, String> {
        let mut latest = BTreeMap::new();
        for observation in self
            .observations
            .iter()
            .filter(|o| o.who == PLAYER && o.revision <= at && keys.contains(&o.key.as_str()))
        {
            if self.facts.get(&observation.fact_id).is_some_and(|fact| {
                let closure_known = fact.until.is_some_and(|end| end <= at)
                    && (fact.readers.contains(PLAYER) || fact.readers.contains("public"));
                fact.subject == subject && !closure_known
            }) {
                latest.insert(
                    observation.key.clone(),
                    (observation.revision, observation.text.clone()),
                );
            }
        }
        for fact in self.facts.values().filter(|f| {
            f.subject == subject
                && f.since <= at
                && keys.contains(&f.key.as_str())
                && (f.readers.contains(PLAYER) || f.readers.contains("public"))
        }) {
            if fact.until.is_some_and(|end| end <= at) {
                continue;
            }
            if latest
                .get(&fact.key)
                .is_none_or(|(since, _)| *since <= fact.since)
            {
                latest.insert(fact.key.clone(), (fact.since, fact.text.clone()));
            }
        }
        latest
            .into_iter()
            .map(|(key, (_, text))| (key, text))
            .collect()
    }
}

impl World {
    pub fn visual_appearance(&self, id: &str, baseline: &str) -> String {
        if let Some(narrative)=&self.narrative {
            return narrative.appearance(id).unwrap_or(baseline).to_owned();
        }
        self.fate
            .as_ref()
            .and_then(|fate| {
                fate.visible_details(id, fate.revision, &["appearance"])
                    .remove("appearance")
            })
            .unwrap_or_else(|| baseline.to_string())
    }

    pub fn fate_environment(&self, place: &str) -> BTreeMap<String, String> {
        self.fate_environment_sources(place)
            .into_iter()
            .map(|(key, (_, text))| (key, text))
            .collect()
    }

    pub(crate) fn fate_environment_sources(
        &self,
        place: &str,
    ) -> BTreeMap<String, (String, String)> {
        let Some(fate) = &self.fate else {
            return BTreeMap::new();
        };
        let at = if place == self.world_canon.player_place_id
            || (self.world_canon.player_place_id.is_empty() && place == self.scene.location_id)
        {
            fate.revision
        } else if let Some(revision) = fate.seen_places.get(place) {
            *revision
        } else {
            return BTreeMap::new();
        };
        let canon = &self.world_canon;
        let mut owners = vec![];
        let mut communities = vec![];
        let mut seen = BTreeSet::new();
        let mut next = place;
        while !next.is_empty() && seen.insert(next) {
            owners.push(next);
            let Some(node) = canon.place(next) else { break };
            if let Some(district) = canon.district_for_place(next) {
                communities.push(district.district_id.as_str());
            }
            if let Some(settlement) = canon.settlement_for_place(next) {
                communities.push(settlement.settlement_id.as_str());
            }
            next = &node.parent;
        }
        let mut result = BTreeMap::new();
        for owner in owners.into_iter().chain(communities) {
            let details =
                fate.visible_details(owner, at, &["biome", "description", "lighting", "water"]);
            for (key, text) in details {
                result
                    .entry(key)
                    .or_insert_with(|| (owner.to_string(), text));
            }
        }
        result
    }

    pub fn observed_place_description(&self, place: &str, baseline: &str) -> String {
        let mut features = self.fate_environment(place);
        let description = features
            .remove("description")
            .unwrap_or_else(|| baseline.to_owned());
        std::iter::once(description)
            .chain(features.into_values())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn apply_fate_map(&self, graph: &mut Value) {
        self.show_fate_air_edges(graph);
        let Some(nodes) = graph.get_mut("nodes").and_then(Value::as_array_mut) else {
            return;
        };
        for node in nodes {
            let Some(place) = node["id"].as_str() else {
                continue;
            };
            let features = self.fate_environment(place);
            if features.is_empty() {
                continue;
            }
            let baseline = self
                .world_canon
                .place(place)
                .map(|p| p.default_description.as_str())
                .unwrap_or_default();
            if place != self.world_canon.player_place_id {
                let description = self.observed_place_description(place, baseline);
                node["description"] = json!(description);
                node["scene"]["description"] = json!(description);
            }
            node["scene"]["fate_environment"] = json!(features);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canon::{Place, Settlement};
    use crate::WorldSpec;
    use gml_types::ContentLocale;

    #[test]
    fn settlement_changes_and_local_exceptions_only_reach_places_the_player_has_seen() {
        let mut world =
            World::from_worldgen_for_locale(&WorldSpec::default(), ContentLocale::English);
        for id in ["ivy", "springs"] {
            world.world_canon.settlements.insert(
                id.into(),
                Settlement {
                    settlement_id: id.into(),
                    ..Default::default()
                },
            );
        }
        for (id, parent) in [("well", "ivy"), ("chapel", "ivy"), ("square", "springs")] {
            world.world_canon.places.insert(
                id.into(),
                Place {
                    place_id: id.into(),
                    name: id.into(),
                    parent: parent.into(),
                    default_description: format!("A {id}"),
                    ..Default::default()
                },
            );
        }
        world.activate_fate(&json!({})).unwrap();
        let visit = |w: &mut World, place: &str| {
            w.world_canon.player_place_id = place.into();
            w.world_canon.places.get_mut(place).unwrap().mark_visited();
            w.refresh_scene_from_canon();
        };
        let fact =
            |w: &mut World, id: &str, subject: &str, key: &str, text: &str, readers: Value| {
                w.fate_action(
                false,
                "record_fact",
                &json!({"request_id":id,"subject":subject,"key":key,"text":text,"readers":readers}),
            )
            .unwrap();
            };
        visit(&mut world, "well");
        visit(&mut world, "square");
        fact(
            &mut world,
            "curse",
            "ivy",
            "biome",
            "black moss",
            json!(["public"]),
        );
        fact(
            &mut world,
            "tainted",
            "ivy",
            "water",
            "bitter water",
            json!(["public"]),
        );
        fact(
            &mut world,
            "blessed",
            "chapel",
            "water",
            "clean spring",
            json!(["public"]),
        );
        fact(
            &mut world,
            "culprit",
            "ivy",
            "source",
            "a hidden sorcerer",
            json!([]),
        );
        assert!(world.fate_environment("square").is_empty());
        let state = world.player_state_export();
        let old_well = state["location_graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "well")
            .unwrap();
        assert!(!old_well.to_string().contains("black moss"));
        visit(&mut world, "chapel");
        let desc = world.scene_export()["description"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(desc.contains("black moss") && desc.contains("clean spring"));
        assert!(!desc.contains("bitter") && !desc.contains("sorcerer"));
        visit(&mut world, "well");
        assert!(world.scene_export()["description"]
            .as_str()
            .unwrap()
            .contains("bitter water"));
        visit(&mut world, "square");
        let restored: FateState =
            serde_json::from_value(serde_json::to_value(&world.fate).unwrap()).unwrap();
        world.fate = Some(restored);
        assert!(world
            .observed_place_description("well", "")
            .contains("black moss"));
        fact(
            &mut world,
            "secret",
            "player",
            "species",
            "vampire",
            json!(["player"]),
        );
        assert_eq!(world.visual_appearance("player", "freckles"), "freckles");
        fact(
            &mut world,
            "seen",
            "player",
            "appearance",
            "visible wings",
            json!(["player"]),
        );
        assert_eq!(
            world.visual_appearance("player", "freckles"),
            "visible wings"
        );
    }
}
