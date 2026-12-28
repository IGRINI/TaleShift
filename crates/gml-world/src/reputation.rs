mod views;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::atlas::{AtlasFaction, AtlasHex};
use crate::canon::ids::stable_id;
use crate::{Faction, Provenance, World, WorldCanon};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reputation {
    known_factions: BTreeSet<String>,
    states: BTreeMap<String, StateStanding>,
    events: Vec<Change>,
}

impl Reputation {
    pub fn is_empty(&self) -> bool {
        self.known_factions.is_empty() && self.states.is_empty() && self.events.is_empty()
    }

    pub fn knows_state(&self, id: &str) -> bool {
        self.states.contains_key(id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct StateStanding {
    standing: i32,
    fame: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Change {
    id: String,
    reason: String,
    faction_id: Option<String>,
    points: i32,
    public: bool,
    local_reaction: Reaction,
    delta: i32,
    state_id: Option<String>,
    state_delta: i32,
    fame_delta: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Impact {
    Favor,
    Service,
    Feat,
    Offense,
    Betrayal,
    Atrocity,
}

impl Impact {
    fn points(self) -> i32 {
        match self {
            Self::Favor => 4,
            Self::Service => 10,
            Self::Feat => 20,
            Self::Offense => -4,
            Self::Betrayal => -10,
            Self::Atrocity => -20,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reaction {
    #[default]
    Same,
    Opposite,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deed {
    event_id: String,
    reason: String,
    faction_id: Option<String>,
    impact: Impact,
    public: bool,
    #[serde(default)]
    local_reaction: Reaction,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Inspect,
    Register { name: String },
    Join { faction_id: String, npc_id: String },
    Leave { faction_id: String, npc_id: String },
    Deed(Deed),
}

fn tier(standing: i32) -> &'static str {
    match standing {
        ..=-60 => "hunted",
        -59..=-25 => "hostile",
        -24..=-10 => "wary",
        -9..=9 => "neutral",
        10..=24 => "friendly",
        25..=59 => "trusted",
        _ => "honored",
    }
}

pub(crate) fn contract_percent(standing: i32) -> Result<i32, String> {
    match standing {
        ..=-60 => Err("This faction is pursuing the hero. Resolve the grievance before offering new contracts.".into()),
        -59..=-25 => Ok(-10),
        -24..=24 => Ok(0),
        25..=59 => Ok(10),
        _ => Ok(20),
    }
}

fn shift(value: &mut i32, delta: i32) -> i32 {
    let old = (*value).clamp(-100, 100);
    *value = (old + delta).clamp(-100, 100);
    *value - old
}

impl WorldCanon {
    fn state_id_at(&self, hex: AtlasHex) -> Option<String> {
        self.atlas.as_ref()?.state_at(hex).map(|s| s.id.clone())
    }

    pub fn current_state(&self) -> Option<&AtlasFaction> {
        let hex = self.atlas_hex_for_place(&self.player_place_id)?;
        self.atlas.as_ref()?.state_at(hex)
    }

    pub(crate) fn faction_by_name(&self, name: &str) -> Option<&Faction> {
        let key = name.to_lowercase();
        self.factions
            .values()
            .find(|f| f.name.trim().to_lowercase() == key)
    }

    pub(crate) fn faction_identity(&self, name: &str) -> Result<(String, String), String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > 160 || name.chars().any(char::is_control) {
            return Err("Supply a public faction name of 1–160 characters".into());
        }
        if let Some(f) = self.faction_by_name(&name) {
            return Ok((f.faction_id.clone(), f.name.clone()));
        }
        if let Some(house) = self.political_house_named(&name) {
            return Ok(house);
        }
        let id = stable_id(
            &self.world_seed,
            "organization",
            "faction",
            &name.to_lowercase(),
        );
        if self.factions.contains_key(&id) {
            return Err("Faction ID conflict".into());
        }
        Ok((id, name))
    }

    pub(crate) fn register_faction(&mut self, id: String, name: String) {
        self.reputation.known_factions.insert(id.clone());
        self.factions.entry(id.clone()).or_insert_with(|| Faction {
            faction_id: id,
            name,
            provenance: Provenance::by("reputation", "established organization", 0),
            ..Default::default()
        });
    }

    pub(crate) fn record_contract(
        &mut self,
        quest_id: &str,
        title: &str,
        faction_id: &str,
        points: i32,
        public_hex: Option<AtlasHex>,
    ) {
        let id = format!("quest:{quest_id}");
        if self.reputation.events.iter().any(|e| e.id == id) {
            return;
        }
        let state_id = public_hex.and_then(|hex| self.state_id_at(hex));
        self.record_change(Change {
            id,
            reason: title.into(),
            faction_id: Some(faction_id.into()),
            points,
            public: public_hex.is_some(),
            local_reaction: Reaction::Same,
            state_id,
            delta: 0,
            state_delta: 0,
            fame_delta: 0,
        });
    }

    fn record_change(&mut self, mut change: Change) {
        let points = change.points;
        if let Some(f) = change
            .faction_id
            .as_ref()
            .and_then(|id| self.factions.get_mut(id))
        {
            self.reputation.known_factions.insert(f.faction_id.clone());
            change.delta = shift(&mut f.attitude_to_player, points);
        }
        if let Some(state_id) = &change.state_id {
            let state = self.reputation.states.entry(state_id.clone()).or_default();
            let spillover = if change.faction_id.is_some() {
                points.signum() * ((points.abs() + 1) / 2)
            } else {
                points
            };
            let opinion = match change.local_reaction {
                Reaction::Same => spillover,
                Reaction::Opposite => -spillover,
                Reaction::Mixed => 0,
            };
            change.state_delta = shift(&mut state.standing, opinion);
            change.fame_delta = shift(&mut state.fame, points.abs());
        }
        self.reputation.events.push(change);
    }

    fn record_deed(&mut self, deed: Deed) -> Result<Value, String> {
        if deed.event_id.is_empty()
            || deed.event_id.len() > 96
            || !deed
                .event_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || deed.reason.trim().is_empty()
            || deed.reason.chars().count() > 240
            || deed.reason.chars().any(char::is_control)
        {
            return Err("Use a stable event_id (1–96 letters, digits, _ or -) and a player-visible reason (1–240 characters)".into());
        }
        let id = format!("deed:{}", deed.event_id);
        if let Some(event) = self.reputation.events.iter().find(|e| e.id == id) {
            if event.reason != deed.reason
                || event.points != deed.impact.points()
                || event.faction_id != deed.faction_id
                || event.public != deed.public
                || event.local_reaction != deed.local_reaction
            {
                return Err("This event_id already identifies a different deed".into());
            }
            return Ok(event.report(self));
        }
        if deed
            .faction_id
            .as_ref()
            .is_some_and(|id| !self.factions.contains_key(id) && self.political_house(id).is_none())
        {
            return Err("Unknown faction_id. Use inspect or register first".into());
        }
        let state_id = if deed.public {
            self.current_state().map(|s| s.id.clone())
        } else {
            None
        };
        if state_id.is_none() && deed.faction_id.is_none() {
            return Err("A deed needs a faction or a public event in governed territory".into());
        }
        if deed.local_reaction != Reaction::Same
            && (deed.faction_id.is_none() || state_id.is_none())
        {
            return Err(
                "A different local reaction requires a public faction deed in a state".into(),
            );
        }
        if let Some(id) = &deed.faction_id {
            self.materialize_house(id);
        }
        self.record_change(Change {
            id,
            reason: deed.reason,
            faction_id: deed.faction_id,
            points: deed.impact.points(),
            public: deed.public,
            local_reaction: deed.local_reaction,
            state_id,
            delta: 0,
            state_delta: 0,
            fame_delta: 0,
        });
        Ok(self.reputation.events.last().unwrap().report(self))
    }
}

impl World {
    pub fn reputation_action(&mut self, args: &Value) -> Result<Value, String> {
        let action: Action = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        let canon = &mut self.world_canon;
        let joining = matches!(action, Action::Join { .. });
        match action {
            Action::Inspect => Ok(self.inspect_reputation()),
            Action::Register { name } => {
                let (id, name) = canon.faction_identity(&name)?;
                canon.register_faction(id.clone(), name);
                Ok(canon.factions[&id].standing_view())
            }
            Action::Join { faction_id, npc_id } | Action::Leave { faction_id, npc_id } => {
                if !self.npcs.contains_key(&npc_id) {
                    return Err("Use an existing NPC id".into());
                }
                if !joining && canon.is_dynast(&npc_id, &faction_id) {
                    return Err(
                        "A dynastic link cannot be removed through faction membership".into(),
                    );
                }
                canon.materialize_house(&faction_id);
                let faction = canon
                    .factions
                    .get_mut(&faction_id)
                    .ok_or("Unknown faction_id")?;
                if joining {
                    if !faction.member_ids.contains(&npc_id) {
                        faction.member_ids.push(npc_id.clone());
                    }
                } else {
                    faction.member_ids.retain(|member| member != &npc_id);
                    if let Some(actor) = canon.actors.get_mut(&npc_id) {
                        if actor.faction_id == faction_id {
                            actor.faction_id.clear();
                        }
                    }
                }
                Ok(json!({"npc_id":npc_id, "faction_id":faction_id, "member":joining}))
            }
            Action::Deed(deed) => {
                if self.quests.iter().any(|q| q.terms.id == deed.event_id) {
                    return Err("Quest reputation is handled by the journal".into());
                }
                canon.record_deed(deed)
            }
        }
    }
}
