mod actions;
mod seed;
mod simulation;
mod views;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{atlas::WorldAtlas, World, WorldCanon};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Politics {
    governments: BTreeMap<String, Government>,
    houses: BTreeMap<String, House>,
    people: BTreeMap<String, Person>,
    estates: BTreeMap<String, Estate>,
    relations: Vec<Relation>,
    discovered: BTreeSet<String>,
    events: Vec<News>,
    orders: Vec<Order>,
    receipts: BTreeMap<String, Receipt>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    card_roles: BTreeMap<String, String>,
    day_minutes: i64,
    next_month: i64,
    month: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Government {
    id: String,
    name: String,
    form: Form,
    capital_id: Option<String>,
    ruler_id: Option<String>,
    heirs: Vec<String>,
    council: String,
    offices: Vec<Office>,
    laws: Vec<String>,
    army: i32,
    treasury: i32,
    succession: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Form {
    Monarchy,
    Council,
    Confederation,
    Dominion,
    Republic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Office {
    title: String,
    person_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct House {
    id: String,
    name: String,
    state_id: String,
    motto: String,
    arms: String,
    tradition: String,
    goal: String,
    head_id: Option<String>,
    overlord_id: Option<String>,
    seat_id: Option<String>,
    wealth: i32,
    army: i32,
    influence: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Person {
    id: String,
    name: String,
    house_id: Option<String>,
    title: String,
    parents: Vec<String>,
    spouse_id: Option<String>,
    alive: bool,
    npc_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Estate {
    id: String,
    state_id: String,
    house_id: Option<String>,
    holder_id: Option<String>,
    title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Alliance,
    Peace,
    Rivalry,
    War,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Relation {
    a: String,
    b: String,
    status: Status,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct News {
    day: i64,
    text: String,
    states: Vec<String>,
    #[serde(default)]
    sites: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Order {
    id: String,
    due: i64,
    action: actions::Action,
    reason: String,
    ruler: Option<String>,
    owner: Option<String>,
    relation: Option<Status>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Receipt {
    fingerprint: u64,
    result: Value,
}

fn local(ru: bool, russian: &str, english: &str) -> String {
    if ru { russian } else { english }.to_owned()
}

impl Politics {
    pub fn is_empty(&self) -> bool {
        self.governments.is_empty() && self.houses.is_empty() && self.receipts.is_empty()
    }

    fn day(&self, minutes: i64) -> i64 {
        minutes.max(0) / self.day_minutes.max(1) + 1
    }

    fn announce(&mut self, now: i64, states: Vec<String>, sites: Vec<String>, text: String) {
        self.events.push(News {
            day: self.day(now),
            text,
            states,
            sites,
        });
        if self.events.len() > 200 {
            self.events.remove(0);
        }
    }

    fn living(&self, id: &str) -> Result<&Person, String> {
        self.people
            .get(id)
            .filter(|p| p.alive)
            .ok_or_else(|| format!("Unknown or deceased person: {id}"))
    }

    fn government(&self, id: &str) -> Result<&Government, String> {
        self.governments
            .get(id)
            .ok_or_else(|| format!("Unknown government: {id}"))
    }

    fn house(&self, id: &str) -> Result<&House, String> {
        self.houses
            .get(id)
            .ok_or_else(|| format!("Unknown house: {id}"))
    }

    fn person_state(&self, id: &str) -> Option<String> {
        let person = self.people.get(id)?;
        person
            .house_id
            .as_ref()
            .and_then(|h| self.houses.get(h))
            .map(|h| h.state_id.clone())
            .or_else(|| {
                self.governments
                    .values()
                    .find(|g| {
                        g.ruler_id.as_deref() == Some(id)
                            || g.offices.iter().any(|o| o.person_id == id)
                    })
                    .map(|g| g.id.clone())
            })
    }

    fn relation(&self, a: &str, b: &str) -> Status {
        self.relations
            .iter()
            .find(|r| r.connects(a, b))
            .map_or(Status::Peace, |r| r.status)
    }

    fn set_relation(&mut self, a: &str, b: &str, status: Status) {
        self.relations.retain(|r| !r.connects(a, b));
        self.relations.push(Relation {
            a: a.into(),
            b: b.into(),
            status,
        });
    }
}

impl Relation {
    fn connects(&self, a: &str, b: &str) -> bool {
        (self.a == a && self.b == b) || (self.a == b && self.b == a)
    }
}

impl World {
    pub fn initialize_politics(&mut self) {
        let canon = &mut self.world_canon;
        if canon.atlas.is_some() && canon.politics.is_empty() {
            let day = self
                .time
                .minutes_per_hour
                .max(1)
                .saturating_mul(self.time.hours_per_day.max(1));
            canon.politics = Politics::seed(canon, day);
        }
    }
}
