use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{atlas::AtlasHex, wallet::Wallet, World};

mod standing;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestDifficulty {
    Easy,
    Moderate,
    Hard,
    Extreme,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestStatus {
    Offered,
    Active,
    Abandoned,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct QuestTerms {
    pub id: String,
    pub title: String,
    pub description: String,
    pub giver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faction_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub discreet: bool,
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_hex: Option<AtlasHex>,
    pub difficulty: QuestDifficulty,
    #[serde(default)]
    pub reward: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_coins: Option<Wallet>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    #[serde(flatten)]
    terms: QuestTerms,
    objectives: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QuestObjective {
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Quest {
    #[serde(flatten)]
    pub terms: QuestTerms,
    pub objectives: Vec<QuestObjective>,
    pub status: QuestStatus,
    pub arrived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    travel_bonus: Option<Wallet>,
    #[serde(default, skip_serializing_if = "standing::no_adjustment")]
    contract_percent: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance_place_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arrival_place_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Update {
    Accept { id: String },
    Abandon { id: String },
    Arrive { id: String, destination_id: String },
    Advance { id: String, objective_index: usize },
    Complete { id: String },
    Fail { id: String, reason: String },
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && !value.contains('\0') && value.chars().count() <= max
}

impl QuestTerms {
    fn normalize_reward(&mut self, locale: gml_types::ContentLocale) -> Result<(), String> {
        if let Some(amount) = self.reward_coins.or_else(|| Wallet::parse(&self.reward)) {
            if amount.is_empty() {
                if self.reward_coins.is_none() {
                    return Ok(());
                }
                return Err("A monetary reward must be positive".into());
            }
            self.reward_coins = Some(amount);
            self.reward = amount.label(locale);
        }
        Ok(())
    }
}

impl Quest {
    fn validate(&self) -> Result<(), String> {
        let terms = &self.terms;
        if terms.id.is_empty()
            || terms.id.len() > 96
            || !terms
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("Quest id must be 1–96 letters, digits, underscores or hyphens".into());
        }
        for (name, value, max) in [
            ("title", &terms.title, 240),
            ("description", &terms.description, 4000),
            ("giver", &terms.giver, 240),
            ("destination", &terms.destination, 500),
            ("reward", &terms.reward, 500),
        ] {
            if !valid_text(value, max) {
                return Err(format!("Quest {name} must be 1–{max} characters"));
            }
        }
        if terms
            .destination_id
            .as_deref()
            .is_some_and(|id| !valid_text(id, 240))
        {
            return Err("Invalid quest destination_id".into());
        }
        if terms.destination_id.is_some() && terms.destination_hex.is_some() {
            return Err("Choose either destination_id or destination_hex".into());
        }
        if let Some(bonus) = self.travel_bonus {
            let total = terms
                .reward_coins
                .ok_or("Travel bonus requires a monetary reward")?;
            if bonus.is_empty() || total.spend(bonus)?.is_empty() {
                return Err("Invalid travel bonus".into());
            }
        }
        if self.contract_percent != 0
            && (!matches!(self.contract_percent, -10 | 10 | 20)
                || terms.faction_id.is_none()
                || terms.reward_coins.is_none())
        {
            return Err("Invalid quest reputation adjustment".into());
        }
        let mut texts = BTreeSet::new();
        if self.objectives.is_empty()
            || self.objectives.len() > 24
            || self
                .objectives
                .iter()
                .any(|o| !valid_text(&o.text, 500) || !texts.insert(o.text.trim()))
        {
            return Err(
                "Quest needs 1–24 distinct, nonempty objectives (up to 500 characters each)".into(),
            );
        }
        let valid_status = match self.status {
            QuestStatus::Offered => !self.arrived && self.objectives.iter().all(|o| !o.done),
            QuestStatus::Active | QuestStatus::Abandoned | QuestStatus::Failed => true,
            QuestStatus::Completed => self.arrived && self.objectives.iter().all(|o| o.done),
        };
        let valid_reason = match &self.reason {
            Some(reason) => self.status == QuestStatus::Failed && valid_text(reason, 1200),
            None => self.status != QuestStatus::Failed,
        };
        let bound = terms.destination_id.is_some() || terms.destination_hex.is_some();
        let valid_origin = self
            .acceptance_place_id
            .as_deref()
            .is_none_or(|id| valid_text(id, 240) && self.status != QuestStatus::Offered && !bound);
        let valid_arrival = match &self.arrival_place_id {
            Some(id) => !bound && self.arrived && valid_text(id, 240),
            None => bound || !self.arrived,
        };
        if !(valid_status && valid_reason && valid_origin && valid_arrival) {
            return Err("Inconsistent quest progress".into());
        }
        Ok(())
    }

    fn require_active(&self) -> Result<(), String> {
        if self.status == QuestStatus::Active {
            Ok(())
        } else {
            Err("Quest must be active".into())
        }
    }

    fn accept(
        &mut self,
        current: &str,
        current_hex: Option<AtlasHex>,
        scene_title: &str,
        place_name: Option<&str>,
    ) -> Result<(), String> {
        match self.status {
            QuestStatus::Offered => self.status = QuestStatus::Active,
            QuestStatus::Active => return Ok(()),
            _ => return Err("Quest is already closed".into()),
        }
        if let Some(hex) = self.terms.destination_hex {
            self.arrived = current_hex == Some(hex);
        } else if let Some(destination) = &self.terms.destination_id {
            self.arrived = destination == current;
        } else if !current.is_empty() {
            let label = self.terms.destination.trim().to_lowercase();
            let here = [Some(current), Some(scene_title), place_name]
                .into_iter()
                .flatten()
                .any(|s| s.trim().to_lowercase() == label);
            if here {
                self.arrived = true;
                self.arrival_place_id = Some(current.into());
            } else {
                self.acceptance_place_id = Some(current.into());
            }
        }
        Ok(())
    }

    fn arrive(&mut self, current: &str, destination: &str) -> Result<(), String> {
        self.require_active()?;
        if self.terms.destination_hex.is_some() {
            return Err("Hex arrival is recorded automatically during travel".into());
        }
        let known = self
            .terms
            .destination_id
            .as_deref()
            .or(self.arrival_place_id.as_deref());
        if known.is_some_and(|id| id != destination) {
            return Err("Place does not match the quest destination".into());
        }
        if !self.arrived {
            if current != destination || !valid_text(destination, 240) {
                return Err(
                    "Player must reach the quest destination before recording arrival".into(),
                );
            }
            if self.terms.destination_id.is_none() {
                if self.acceptance_place_id.as_deref() == Some(destination) {
                    return Err("The quest's uncharted destination cannot be the place where it was accepted".into());
                }
                self.arrival_place_id = Some(destination.into());
            }
            self.arrived = true;
        }
        Ok(())
    }
}

impl World {
    fn validate_quest(&self, quest: &Quest) -> Result<(), String> {
        quest.validate()?;
        if let Some(hex) = quest.terms.destination_hex {
            if !self
                .world_canon
                .atlas
                .as_ref()
                .and_then(|map| map.tile(hex))
                .is_some_and(|tile| tile.biome.is_land())
            {
                return Err("destination_hex must be a land hex on the campaign atlas".into());
            }
        }
        Ok(())
    }

    pub fn restore_quests(&mut self, snapshot: &Value) -> Result<(), String> {
        let mut quests: Vec<Quest> =
            serde_json::from_value(snapshot.clone()).map_err(|e| format!("Invalid quests: {e}"))?;
        let mut ids = BTreeSet::new();
        for quest in &mut quests {
            quest
                .terms
                .normalize_reward(self.world_canon.content_locale)?;
            self.validate_quest(quest)?;
            if quest
                .terms
                .faction_id
                .as_ref()
                .is_some_and(|id| !self.world_canon.factions.contains_key(id))
            {
                return Err("Unknown contract faction in snapshot".into());
            }
            if !ids.insert(&quest.terms.id) {
                return Err("Duplicate quest id in snapshot".into());
            }
        }
        self.restore_contract_factions(&mut quests);
        self.quests = quests;
        Ok(())
    }

    fn player_quest(&self, quest: &Quest) -> Value {
        let mut view = json!(quest);
        let fields = view.as_object_mut().unwrap();
        fields.remove("acceptance_place_id");
        fields.remove("arrival_place_id");
        let id = quest
            .terms
            .destination_id
            .as_deref()
            .or(quest.arrival_place_id.as_deref());
        if let Some(id) = id.filter(|id| {
            *id == self.encounter_place_id()
                || self.world_canon.place(id).is_some_and(|p| p.is_visited())
        }) {
            fields.insert("destination_id".into(), json!(id));
        } else {
            fields.remove("destination_id");
        }
        let canon = &self.world_canon;
        let target = quest.terms.destination_hex.or_else(|| {
            let id = id?;
            if !canon.atlas_discovery.known_sites.contains(id)
                && !fields.contains_key("destination_id")
            {
                return None;
            }
            canon.atlas_hex_for_place(id)
        });
        if let Some(hex) = target {
            fields.insert("map_hex".into(), json!(hex));
            if canon
                .atlas_hex_for_place(&canon.player_place_id)
                .is_some_and(|here| here != hex)
            {
                fields.insert("travel_hex".into(), json!(hex));
                fields.insert("travel_origin".into(), json!(canon.player_place_id));
            }
        }
        view
    }

    pub fn player_quests(&self) -> Value {
        Value::Array(self.quests.iter().map(|q| self.player_quest(q)).collect())
    }

    pub fn offer_quest(&mut self, args: &Value) -> Result<Value, String> {
        let mut offer: Offer = serde_json::from_value(args.clone())
            .map_err(|e| format!("Invalid quest offer: {e}"))?;
        if offer.terms.reward_coins.is_some() && !offer.terms.reward.is_empty() {
            return Err("Use either reward_coins or an item reward".into());
        }
        offer
            .terms
            .normalize_reward(self.world_canon.content_locale)?;
        let existing = self.quests.iter().find(|q| q.terms.id == offer.terms.id);
        let issuer = self.contract_issuer(&offer.terms)?;
        offer.terms.faction_id = issuer.as_ref().map(|(id, _)| id.clone());
        let percent = match existing {
            Some(q) => q.contract_percent,
            None => self.contract_rate(&offer.terms)?,
        };
        let mut contract_percent = 0;
        let mut travel_bonus = None;
        if let Some(base) = offer.terms.reward_coins {
            travel_bonus = match existing {
                Some(quest) => quest.travel_bonus,
                None => {
                    let canon = &self.world_canon;
                    let origin = canon.atlas_hex_for_place(self.encounter_place_id());
                    let target = offer.terms.destination_hex.or_else(|| {
                        canon.atlas_hex_for_place(offer.terms.destination_id.as_deref()?)
                    });
                    origin
                        .zip(target)
                        .map(|(from, to)| from.distance(to))
                        .filter(|distance| *distance > 0)
                        .map(|distance| base.percentage_rounded_up(25 * u64::from(distance)))
                        .transpose()?
                }
            };
            if travel_bonus.is_some() || percent != 0 {
                contract_percent = percent;
                let total = base
                    .percentage_rounded_up((100 + percent) as u64)?
                    .receive(travel_bonus.unwrap_or_default())?;
                offer.terms.reward_coins = Some(total);
                offer.terms.reward = total.label(self.world_canon.content_locale);
            }
        }
        let quest = Quest {
            travel_bonus,
            contract_percent,
            terms: offer.terms,
            objectives: offer
                .objectives
                .into_iter()
                .map(|text| QuestObjective { text, done: false })
                .collect(),
            status: QuestStatus::Offered,
            arrived: false,
            acceptance_place_id: None,
            arrival_place_id: None,
            reason: None,
        };
        self.validate_quest(&quest)?;
        if let Some(existing) = existing {
            if existing.terms == quest.terms
                && existing
                    .objectives
                    .iter()
                    .map(|o| &o.text)
                    .eq(quest.objectives.iter().map(|o| &o.text))
            {
                return Ok(self.player_quest(existing));
            }
            return Err("Quest id already used for a different offer".into());
        }
        if let Some(id) = &quest.terms.destination_id {
            if id != self.encounter_place_id()
                && self.world_canon.place(id).is_none()
                && self
                    .world_canon
                    .atlas
                    .as_ref()
                    .and_then(|map| map.site(id))
                    .is_none()
            {
                return Err(
                    "Unknown destination_id; omit it for a place yet to be generated".into(),
                );
            }
        }
        if let Some(hex) = quest.terms.destination_hex {
            let canon = &mut self.world_canon;
            canon
                .atlas_discovery
                .learn_tile(canon.atlas.as_ref().unwrap(), hex);
        }
        if let Some((id, name)) = issuer {
            self.world_canon.register_faction(id, name);
        }
        let view = self.player_quest(&quest);
        self.quests.push(quest);
        Ok(view)
    }

    pub(crate) fn record_quest_arrivals(&mut self, place_id: &str) {
        let current_hex = self.world_canon.atlas_hex_for_place(place_id);
        let site_id = self
            .world_canon
            .atlas_site_for_place(place_id)
            .map(|site| site.place_id.as_str());
        for quest in &mut self.quests {
            if quest.status == QuestStatus::Active
                && (current_hex.is_some() && current_hex == quest.terms.destination_hex
                    || quest
                        .terms
                        .destination_id
                        .as_deref()
                        .is_some_and(|id| id == place_id || Some(id) == site_id))
            {
                quest.arrived = true;
            }
        }
    }

    pub fn accept_quest(&mut self, id: &str) -> Result<Value, String> {
        self.apply_quest_update(Update::Accept { id: id.into() })
    }

    pub fn abandon_quest(&mut self, id: &str) -> Result<Value, String> {
        self.apply_quest_update(Update::Abandon { id: id.into() })
    }

    pub fn update_quest(&mut self, args: &Value) -> Result<Value, String> {
        let update = serde_json::from_value(args.clone())
            .map_err(|e| format!("Invalid quest update: {e}"))?;
        self.apply_quest_update(update)
    }

    fn apply_quest_update(&mut self, update: Update) -> Result<Value, String> {
        let id = match &update {
            Update::Accept { id }
            | Update::Abandon { id }
            | Update::Arrive { id, .. }
            | Update::Advance { id, .. }
            | Update::Complete { id }
            | Update::Fail { id, .. } => id,
        };
        let index = self
            .quests
            .iter()
            .position(|q| q.terms.id == *id)
            .ok_or("Unknown quest id")?;
        let current = self.encounter_place_id();
        let current = self
            .world_canon
            .atlas_site_for_place(current)
            .filter(|site| Some(&site.place_id) == self.quests[index].terms.destination_id.as_ref())
            .map_or(current, |site| site.place_id.as_str())
            .to_owned();
        let quest = &mut self.quests[index];
        match update {
            Update::Accept { .. } => quest.accept(
                &current,
                self.world_canon.atlas_hex_for_place(&current),
                &self.scene.title,
                self.world_canon.place(&current).map(|p| p.name.as_str()),
            )?,
            Update::Abandon { .. } => match quest.status {
                QuestStatus::Offered | QuestStatus::Active => quest.status = QuestStatus::Abandoned,
                QuestStatus::Abandoned => {}
                _ => return Err("Quest is already closed".into()),
            },
            Update::Arrive { destination_id, .. } => quest.arrive(&current, &destination_id)?,
            Update::Advance {
                objective_index, ..
            } => {
                quest.require_active()?;
                let objective = quest
                    .objectives
                    .get_mut(objective_index)
                    .ok_or("Unknown objective_index")?;
                objective.done = true;
            }
            Update::Complete { .. } => {
                if quest.status != QuestStatus::Completed {
                    quest.require_active()?;
                    if !quest.arrived || quest.objectives.iter().any(|o| !o.done) {
                        return Err("Reach the destination and finish every objective before completing the quest".into());
                    }
                    if let Some(amount) = quest.terms.reward_coins {
                        self.player_character.wallet =
                            self.player_character.wallet.receive(amount)?;
                    } else {
                        self.player_character
                            .inventory
                            .push(quest.terms.reward.clone());
                    }
                    self.player_character.card_revision += 1;
                    quest.status = QuestStatus::Completed;
                }
            }
            Update::Fail { reason, .. } => {
                if !(quest.status == QuestStatus::Failed && quest.reason.as_ref() == Some(&reason))
                {
                    quest.require_active()?;
                    if !valid_text(&reason, 1200) {
                        return Err("Quest failure needs a reason of 1–1200 characters".into());
                    }
                    quest.status = QuestStatus::Failed;
                    quest.reason = Some(reason);
                }
            }
        }
        quest.settle_standing(&mut self.world_canon);
        Ok(self.player_quest(&self.quests[index]))
    }
}
