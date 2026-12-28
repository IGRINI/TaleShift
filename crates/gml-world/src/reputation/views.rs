use crate::atlas::AtlasFaction;
use crate::canon::ids::hash_parts;
use crate::{Faction, World, WorldCanon};
use serde_json::{json, Value};

use super::{contract_percent, tier, Change, Reaction};

fn guild_in_role(role: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    let mut words = name.split_whitespace().collect::<Vec<_>>();
    if words.len() < 2 {
        return false;
    }
    let role = role
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '\'' | '’'))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if words[0] == "гильдия" {
        words[0] = "гильдии";
    } else if !words.contains(&"guild") {
        return false;
    }
    role.windows(words.len()).any(|part| part == words)
}

impl Change {
    fn account(&self, local: bool) -> Value {
        let points = match (local, self.local_reaction) {
            (true, Reaction::Mixed) => 0,
            (true, Reaction::Opposite) => -self.points,
            _ => self.points,
        };
        let response = if points > 0 {
            "approval"
        } else if points < 0 {
            "disapproval"
        } else {
            "divided"
        };
        json!({"account":self.reason, "response":response})
    }

    pub(super) fn report(&self, canon: &WorldCanon) -> Value {
        let faction = self
            .faction_id
            .as_ref()
            .and_then(|id| canon.factions.get(id));
        let state = self
            .state_id
            .as_ref()
            .and_then(|id| canon.atlas.as_ref()?.factions.iter().find(|s| &s.id == id));
        json!({
            "change":self.view(), "faction":faction.map(Faction::standing_view),
            "state":state.map(|s| canon.state_view(s)),
        })
    }

    pub(super) fn view(&self) -> Value {
        json!({
            "reason":self.reason, "faction_id":self.faction_id, "delta":self.delta,
            "state_id":self.state_id, "state_delta":self.state_delta, "fame_delta":self.fame_delta
        })
    }
}

impl Faction {
    pub(super) fn standing_view(&self) -> Value {
        let standing = self.attitude_to_player.clamp(-100, 100);
        json!({
            "id":self.faction_id, "name":self.name, "standing":standing,
            "tier":tier(standing), "contract_percent":contract_percent(standing).unwrap_or(0),
        })
    }
}

impl WorldCanon {
    pub(crate) fn public_accounts(&self, state_id: &str) -> Vec<Value> {
        self.reputation
            .events
            .iter()
            .rev()
            .filter(|e| e.state_id.as_deref() == Some(state_id))
            .take(3)
            .map(|e| e.account(true))
            .collect()
    }

    fn state_view(&self, state: &AtlasFaction) -> Value {
        let scores = self.reputation.states.get(&state.id);
        let standing = scores.map_or(0, |row| row.standing);
        json!({
            "id":state.id, "name":state.name, "standing":standing,
            "fame":scores.map_or(0, |row| row.fame), "tier":tier(standing)
        })
    }

    fn member(&self, faction: &Faction, npc_id: &str) -> bool {
        faction.member_ids.iter().any(|id| id == npc_id)
            || self
                .actors
                .get(npc_id)
                .is_some_and(|a| a.faction_id == faction.faction_id)
    }
}

impl World {
    pub fn quest_reputation(&self, id: &str) -> Option<Value> {
        let key = format!("quest:{id}");
        let canon = &self.world_canon;
        let change = canon.reputation.events.iter().rev().find(|e| e.id == key)?;
        Some(change.report(canon))
    }

    pub fn local_standing(&self) -> Option<Value> {
        self.world_canon
            .current_state()
            .map(|state| self.world_canon.state_view(state))
    }

    pub fn player_reputation(&self) -> Option<Value> {
        let canon = &self.world_canon;
        let ledger = &canon.reputation;
        if canon.atlas.is_none() && ledger.is_empty() {
            return None;
        }
        let factions: Vec<_> = ledger
            .known_factions
            .iter()
            .filter_map(|id| canon.factions.get(id))
            .map(Faction::standing_view)
            .collect();
        let states: Vec<_> = canon
            .atlas
            .iter()
            .flat_map(|atlas| {
                atlas.factions.iter().filter(|state| {
                    canon.recognizes_government(&state.id)
                        || atlas.sites.iter().any(|site| {
                            site.faction_id.as_ref() == Some(&state.id)
                                && canon.atlas_discovery.known_sites.contains(&site.place_id)
                        })
                })
            })
            .map(|state| canon.state_view(state))
            .collect();
        let current = canon
            .current_state()
            .filter(|state| states.iter().any(|s| s["id"] == state.id));
        Some(json!({
            "current_state_id":current.map(|s| &s.id), "factions":factions, "states":states,
            "recent":ledger.events.iter().rev().take(12).map(Change::view).collect::<Vec<_>>(),
        }))
    }

    pub fn reputation_context(&self) -> Option<Value> {
        let canon = &self.world_canon;
        if canon.atlas.is_none() && canon.reputation.is_empty() && canon.factions.is_empty() {
            return None;
        }
        let factions = canon
            .factions
            .values()
            .map(Faction::standing_view)
            .collect::<Vec<_>>();
        Some(json!({"local_state":self.local_standing(), "factions":factions}))
    }

    pub(super) fn inspect_reputation(&self) -> Value {
        let canon = &self.world_canon;
        let mut result = self
            .reputation_context()
            .unwrap_or_else(|| json!({"local_state":null,"factions":[]}));
        result["members"] = json!(canon
            .factions
            .values()
            .map(|f| json!({
                "faction_id":f.faction_id,
                "npc_ids":self.npcs.keys().filter(|id|canon.member(f,id)).collect::<Vec<_>>()
            }))
            .collect::<Vec<_>>());
        result["states"] = json!(canon
            .atlas
            .iter()
            .flat_map(|a| &a.factions)
            .filter(|s| canon.reputation.knows_state(&s.id))
            .map(|s| canon.state_view(s))
            .collect::<Vec<_>>());
        result["recent"] = json!(canon
            .reputation
            .events
            .iter()
            .rev()
            .take(12)
            .map(|e| json!({"source":e.id, "change":e.view()}))
            .collect::<Vec<_>>());
        result
    }

    pub fn npc_reputation(&self, npc_id: &str) -> Option<Value> {
        let canon = &self.world_canon;
        let role = self.npcs.get(npc_id)?.role.to_lowercase();
        let mut influence = 0;
        let mut groups = Vec::new();
        let mut trade_news = Vec::new();
        for f in canon.factions.values() {
            let accounts = canon
                .reputation
                .events
                .iter()
                .rev()
                .filter(|e| e.faction_id.as_ref() == Some(&f.faction_id));
            if !canon.member(f, npc_id) {
                if guild_in_role(&role, &f.name) {
                    let public = accounts
                        .filter(|e| e.public && e.id.starts_with("quest:"))
                        .collect::<Vec<_>>();
                    if !public.is_empty() {
                        let credit = public
                            .iter()
                            .map(|e| e.points)
                            .sum::<i32>()
                            .clamp(-100, 100);
                        let reports: Vec<_> =
                            public.iter().take(2).map(|e| e.account(false)).collect();
                        trade_news.push(json!({"guild":f.name, "public_record":tier(credit), "reports":reports}));
                        influence += credit / 3;
                    }
                }
                continue;
            }
            let standing = f.attitude_to_player.clamp(-100, 100);
            let reports: Vec<_> = accounts.take(3).map(|e| e.account(false)).collect();
            groups.push(json!({"name":f.name, "standing":tier(standing), "reports":reports}));
            influence += standing / 2;
        }
        influence /= (groups.len() + trade_news.len()).max(1) as i32;
        let local = canon.current_state().and_then(|state| {
            let scores = canon.reputation.states.get(&state.id)?;
            let threshold =
                hash_parts(&[&canon.world_seed, &state.id, npc_id, "recognition"]) % 100;
            if scores.fame <= threshold as i32 && scores.standing > -60 {
                return None;
            }
            influence += scores.standing / 3;
            let reports: Vec<_> = canon
                .reputation
                .events
                .iter()
                .rev()
                .filter(|e| e.state_id.as_ref() == Some(&state.id))
                .take(2)
                .map(|e| e.account(true))
                .collect();
            Some(json!({"state":state.name, "standing":tier(scores.standing), "reports":reports}))
        });
        if groups.is_empty() && trade_news.is_empty() && local.is_none() {
            return None;
        }
        let personal = canon
            .actors
            .get(npc_id)
            .map_or(0, |a| a.attitude_to_player.clamp(-100, 100));
        Some(json!({
            "your_factions":groups, "trade_news":trade_news, "local_word":local,
            "impression":tier((personal + influence).clamp(-100,100)),
        }))
    }
}
