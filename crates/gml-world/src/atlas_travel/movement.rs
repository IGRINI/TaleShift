use super::{flight, required_rank, World};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct MovementMode {
    pub id: String,
    pub speed: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transport: String,
    #[serde(skip)]
    pub(crate) mount: Option<String>,
    #[serde(skip)]
    pub(crate) flight_checks: Vec<&'static str>,
}

impl MovementMode {
    pub fn airborne(&self) -> bool {
        !self.flight_checks.is_empty()
    }
}

impl World {
    pub fn movement_modes(&self) -> Vec<MovementMode> {
        let mut modes: Vec<MovementMode> = Vec::new();
        let mut add = |id: &str, speed, name: &str, mount: Option<&String>, flight_checks| {
            let item = MovementMode {
                id: id.into(),
                speed,
                transport: name.into(),
                mount: mount.cloned(),
                flight_checks,
            };
            if let Some(old) = modes.iter_mut().find(|m| m.id == id) {
                if old.speed < speed {
                    *old = item;
                }
            } else {
                modes.push(item);
            }
        };
        add("walk", 5, "", None, vec![]);
        add("run", 10, "", None, vec![]);
        let state = self.narrative.as_ref();
        if let Some(s) = state {
            for (method, speed) in [("wings", 35), ("magic", 45)] {
                if s.flight_source(Some(method)).is_ok() {
                    add(method, speed, "", None, vec![method]);
                }
            }
            if !s.restricted("player", "vehicle") {
                if let Some(name) = s.travel_fact("transport.vehicle") {
                    add("vehicle", 25, name, None, vec![]);
                }
                if let Some(name) = s.travel_fact("transport.airship") {
                    if !s.restricted("player", "flight")
                        && !s.restricted("player", "flight.vehicle")
                    {
                        add("airship", 65, name, None, vec!["vehicle"]);
                    }
                }
            }
            if s.travel_fact("ability.teleport").is_some()
                && s.effective_capability(self, "player", "ability.teleport")
            {
                add("teleport", 0, "", None, vec![]);
            }
            for fact in s.movement_facts() {
                let Some((slug, speed)) = fact
                    .key
                    .strip_prefix("movement.")
                    .and_then(|k| k.split_once('.'))
                else {
                    continue;
                };
                if !slug.is_empty()
                    && slug.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                    && !fact.text.trim().is_empty()
                {
                    if let Ok(speed @ 1..=200) = speed.parse::<u32>() {
                        add(&fact.key, speed, &fact.text, None, vec![]);
                    }
                }
            }
        }
        for c in self.creatures.values().filter(|c| {
            c.player_mount
                && c.active
                && c.visible
                && c.place_id == self.world_canon.player_place_id
        }) {
            if !self.healthy_mount(&c.id)
                || state.is_some_and(|s| s.restricted("player", "riding"))
                || required_rank(&c.template).is_none_or(|required| self.riding_rank() < required)
            {
                continue;
            }
            let skill = |key| u32::from(c.template.skills.get(key).copied().unwrap_or_default());
            if let Some(method) = flight(&c.template) {
                if state.is_none_or(|s| {
                    !s.restricted(&c.id, "flight")
                        && !s.restricted(&c.id, &format!("flight.{method}"))
                        && !s.restricted("player", "flight")
                        && !s.restricted("player", "flight.mount")
                        && !s.restricted("player", &format!("flight.{method}"))
                }) {
                    let source = if method == "magic" { "magic" } else { "wings" };
                    add(
                        "flying_mount",
                        32 + 3 * skill("flight"),
                        &c.name,
                        Some(&c.id),
                        vec![source, "mount"],
                    );
                }
                if !c.template.skills.contains_key("running") {
                    continue;
                }
            }
            add("mount", 10 + skill("running"), &c.name, Some(&c.id), vec![]);
        }
        modes
    }

    pub fn movement_mode(&self, id: &str) -> Option<MovementMode> {
        self.movement_modes().into_iter().find(|m| m.id == id)
    }

    pub fn move_ridden_mount(&mut self, mode: &MovementMode) {
        if let Some(mount) = mode
            .mount
            .as_ref()
            .and_then(|id| self.creatures.get_mut(id))
        {
            mount.place_id.clone_from(&self.world_canon.player_place_id);
        }
    }
}
