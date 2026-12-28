use crate::{reputation::contract_percent, World, WorldCanon};

use super::{Quest, QuestDifficulty, QuestStatus, QuestTerms};

pub(super) fn no_adjustment(percent: &i32) -> bool {
    *percent == 0
}

fn guild_name(canon: &WorldCanon, giver: &str) -> Option<String> {
    let name = giver.split([',', ';', '—']).next()?.trim();
    let words: Vec<_> = name.split_whitespace().collect();
    let is_guild = |s: &str| s.eq_ignore_ascii_case("guild") || s.to_lowercase() == "гильдия";
    if words.len() < 2
        || !(is_guild(words[0]) || is_guild(words[words.len() - 1]))
        || name.chars().count() > 160
    {
        return None;
    }
    let shared = canon
        .world_lore
        .power_centers
        .iter()
        .map(|center| {
            center
                .split_whitespace()
                .zip(&words)
                .take_while(|(a, b)| a.to_lowercase() == b.to_lowercase())
                .count()
        })
        .max()
        .unwrap_or_default();
    if shared >= 2 && shared < words.len() && words[..shared].iter().any(|w| is_guild(w)) {
        return Some(words[..shared].join(" "));
    }
    Some(words.join(" "))
}

impl World {
    pub(super) fn contract_issuer(
        &self,
        terms: &QuestTerms,
    ) -> Result<Option<(String, String)>, String> {
        let canon = &self.world_canon;
        if let Some(id) = &terms.faction_id {
            if let Some(name) = canon.political_house(id) {
                return Ok(Some((id.clone(), name.into())));
            }
            let faction = canon
                .factions
                .get(id)
                .ok_or("Unknown faction_id. Register the commissioning faction first")?;
            return Ok(Some((id.clone(), faction.name.clone())));
        }
        if let Some(faction) = canon.faction_by_name(terms.giver.trim()) {
            return Ok(Some((faction.faction_id.clone(), faction.name.clone())));
        }
        if let Some(house) = canon.political_house_named(&terms.giver) {
            return Ok(Some(house));
        }
        guild_name(canon, &terms.giver)
            .map(|name| canon.faction_identity(&name))
            .transpose()
    }

    pub(super) fn contract_rate(&self, terms: &QuestTerms) -> Result<i32, String> {
        let issuer = terms
            .faction_id
            .as_ref()
            .and_then(|id| self.world_canon.factions.get(id));
        contract_percent(issuer.map_or(0, |f| f.attitude_to_player))
    }

    pub(super) fn restore_contract_factions(&mut self, quests: &mut [Quest]) {
        for quest in quests {
            if quest.terms.faction_id.is_some() {
                continue;
            }
            let Some(name) = guild_name(&self.world_canon, &quest.terms.giver) else {
                continue;
            };
            let Ok((id, name)) = self.world_canon.faction_identity(&name) else {
                continue;
            };
            self.world_canon.register_faction(id.clone(), name);
            quest.terms.faction_id = Some(id);
            quest.settle_standing(&mut self.world_canon);
        }
    }
}

impl Quest {
    pub(super) fn settle_standing(&self, canon: &mut WorldCanon) {
        let Some(faction) = &self.terms.faction_id else {
            return;
        };
        let reward = match self.terms.difficulty {
            QuestDifficulty::Easy => 3,
            QuestDifficulty::Moderate => 6,
            QuestDifficulty::Hard => 10,
            QuestDifficulty::Extreme => 15,
        };
        let points = match self.status {
            QuestStatus::Completed => reward,
            QuestStatus::Failed => -((reward + 1) / 2),
            _ => return,
        };
        let mut hex = None;
        if self.arrived && !self.terms.discreet {
            hex = self.terms.destination_hex.or_else(|| {
                let id = self
                    .terms
                    .destination_id
                    .as_deref()
                    .or(self.arrival_place_id.as_deref())?;
                canon.atlas_hex_for_place(id)
            });
        }
        canon.record_contract(&self.terms.id, &self.terms.title, faction, points, hex);
    }
}
