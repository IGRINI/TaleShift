use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{sheet::SkillType, NarrativeState, Result};
use crate::World;

const BASE_CAPACITY: u64 = 100;
const TICKS: u64 = 480;
const MANA_BLOCK_HUNDREDTHS: u128 = 100 * 100;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Resource {
    Mana,
    Stamina,
}

const RESOURCES: [Resource; 2] = [Resource::Mana, Resource::Stamina];

impl Resource {
    fn name(self) -> &'static str {
        match self {
            Self::Mana => "mana",
            Self::Stamina => "stamina",
        }
    }

    fn uses(self, kind: SkillType) -> bool {
        matches!(
            (self, kind),
            (_, SkillType::Hybrid)
                | (Self::Mana, SkillType::Magical)
                | (Self::Stamina, SkillType::Physical)
        )
    }

    fn fields(self) -> (&'static str, &'static str) {
        match self {
            Self::Mana => ("spell_power", "casts"),
            Self::Stamina => ("exertion", "repetitions"),
        }
    }

    fn power(self, t: &super::Technique) -> Option<Power> {
        match self {
            Self::Mana => t.spell_power,
            Self::Stamina => t.exertion,
        }
    }

    fn recovery_base(self, maximum: u64) -> u64 {
        match self {
            Self::Mana => maximum.min(200) + maximum.saturating_sub(200) / 3,
            Self::Stamina => maximum,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    Minor,
    Simple,
    Standard,
    Major,
    Master,
    Archmage,
    Divine,
}

impl Power {
    pub fn cost(self) -> u64 {
        match self {
            Self::Minor => 1,
            Self::Simple => 3,
            Self::Standard => 10,
            Self::Major => 30,
            Self::Master => 100,
            Self::Archmage => 300,
            Self::Divine => 1000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceGift {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_multiplier: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub growth_multiplier: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_multiplier: Option<NonZeroU32>,
}

impl ResourceGift {
    pub(super) fn validate(&self) -> Result<()> {
        if self.capacity_multiplier.is_none()
            && self.growth_multiplier.is_none()
            && self.recovery_multiplier.is_none()
        {
            return Err(
                "a resource gift requires a capacity, growth or recovery multiplier".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Reserve {
    updated: u64,
    ticks: u64,
    growth_hundredths: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    growth_remainder: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn mana_growth_cost(hundredths: u64) -> u128 {
    let hundredths = u128::from(hundredths);
    let blocks = hundredths / MANA_BLOCK_HUNDREDTHS;
    let partial = hundredths % MANA_BLOCK_HUNDREDTHS;
    MANA_BLOCK_HUNDREDTHS * blocks * (blocks + 1) / 2 + partial * (blocks + 1)
}

impl Reserve {
    pub(super) fn validate(&self, resource: Resource) -> Result<()> {
        let allowed = match resource {
            Resource::Mana => u128::from(self.growth_hundredths) / MANA_BLOCK_HUNDREDTHS,
            Resource::Stamina => 0,
        };
        if u128::from(self.growth_remainder) > allowed {
            return Err("invalid resource growth remainder".into());
        }
        Ok(())
    }

    fn grow(&mut self, resource: Resource, spent: u64, multiplier: u64) {
        if resource == Resource::Stamina {
            self.growth_hundredths = self
                .growth_hundredths
                .saturating_add(spent.saturating_mul(multiplier));
            return;
        }

        let prior = mana_growth_cost(self.growth_hundredths) + u128::from(self.growth_remainder);
        let points = prior
            .saturating_add(u128::from(spent) * u128::from(multiplier))
            .min(mana_growth_cost(u64::MAX));
        let blocks = ((8 * (points / MANA_BLOCK_HUNDREDTHS) + 1).isqrt() - 1) / 2;
        let start = (blocks * MANA_BLOCK_HUNDREDTHS) as u64;
        let partial = points - mana_growth_cost(start);
        self.growth_hundredths = start + (partial / (blocks + 1)) as u64;
        self.growth_remainder = (partial % (blocks + 1)) as u64;
    }
}

struct Rates {
    base: u64,
    growth: u64,
    recovery: u64,
    hidden_gift: bool,
}

impl Rates {
    fn maximum(&self, reserve: &Reserve) -> u64 {
        self.base.saturating_add(reserve.growth_hundredths / 100)
    }

    fn settle(&self, resource: Resource, now: u64, saved: Option<&Reserve>) -> Reserve {
        let mut reserve = saved.cloned().unwrap_or_else(|| Reserve {
            ticks: self.base.saturating_mul(TICKS),
            updated: now,
            growth_hundredths: 0,
            growth_remainder: 0,
        });
        self.recover(resource, &mut reserve, now);
        reserve
    }

    fn recover(&self, resource: Resource, reserve: &mut Reserve, now: u64) {
        let maximum = self.maximum(reserve);
        let elapsed = now.saturating_sub(reserve.updated);
        let recovered = elapsed
            .saturating_mul(resource.recovery_base(maximum))
            .saturating_mul(self.recovery);
        reserve.ticks = reserve
            .ticks
            .saturating_add(recovered)
            .min(maximum.saturating_mul(TICKS));
        reserve.updated = now;
    }

    fn spend(
        &self,
        end: u64,
        saved: Option<&Reserve>,
        resource: Resource,
        cost: u64,
        count: u64,
        minutes: u64,
    ) -> Result<Reserve> {
        let start = end
            .saturating_sub(minutes)
            .max(saved.map_or(0, |r| r.updated));
        let duration = end.saturating_sub(start);
        let mut reserve = saved
            .cloned()
            .unwrap_or_else(|| self.settle(resource, end, None));
        let batches = duration.min(count).clamp(1, 86_400);
        let mut previous = 0;
        for i in 1..=batches {
            let when =
                start + (u128::from(duration) * u128::from(i)).div_ceil(u128::from(batches)) as u64;
            self.recover(resource, &mut reserve, when);
            let uses = (u128::from(count) * u128::from(i) / u128::from(batches)) as u64;
            let spent = cost * (uses - previous);
            if spent > reserve.ticks / TICKS {
                return Err(format!("insufficient {}: {} available, {spent} required in this interval. No costs applied.", resource.name(), reserve.ticks / TICKS));
            }
            reserve.ticks -= spent * TICKS;
            reserve.grow(resource, spent, self.growth);
            previous = uses;
        }
        Ok(reserve)
    }
}

#[derive(Default)]
pub(super) struct Charges {
    entries: Vec<(Resource, Reserve, u64)>,
    pub(super) mana_cast: Option<(String, u64)>,
}

impl Charges {
    pub(super) fn spent(&self) -> u64 {
        self.entries.iter().map(|(_, _, amount)| amount).sum()
    }
}

impl NarrativeState {
    fn rates(&self, resource: Resource, reader: &str) -> Option<Rates> {
        let player = &self.actors["player"];
        let mut enabled = player.skill_types.values().any(|kind| resource.uses(*kind))
            || player
                .techniques
                .iter()
                .any(|t| resource.power(t).is_some());
        let mut rates = Rates {
            base: BASE_CAPACITY,
            growth: 1,
            hidden_gift: false,
            recovery: match resource {
                Resource::Mana => 1,
                Resource::Stamina => 8,
            },
        };
        for fact in self.facts.values() {
            let gift = match resource {
                Resource::Mana => &fact.mana,
                Resource::Stamina => &fact.stamina,
            };
            let Some(gift) = gift else { continue };
            if fact.visible(reader) {
                enabled = true;
            } else if reader == "player" && resource == Resource::Mana {
                rates.hidden_gift = true;
            } else {
                return None;
            }
            let factor = |v: Option<NonZeroU32>| v.map_or(1, |n| u64::from(n.get()));
            rates.base = rates.base.saturating_mul(factor(gift.capacity_multiplier));
            rates.growth = rates.growth.saturating_mul(factor(gift.growth_multiplier));
            rates.recovery = rates
                .recovery
                .saturating_mul(factor(gift.recovery_multiplier));
        }
        enabled.then_some(rates)
    }

    pub fn resource_view(&self, world: &World, reader: &str) -> Value {
        let mut view = json!({});
        for resource in RESOURCES {
            let Some(rates) = self.rates(resource, reader) else {
                continue;
            };
            let reserve = rates.settle(
                resource,
                world.time.absolute_minutes.max(0) as u64,
                self.reserves.get(&resource),
            );
            let maximum = rates.maximum(&reserve);
            let mut pool = json!({
                "current":reserve.ticks / TICKS, "maximum":maximum,
                "recovery_per_hour":resource.recovery_base(maximum) as f64 * rates.recovery as f64
                    * world.time.minutes_per_hour.max(1) as f64 / TICKS as f64
            });
            if !rates.hidden_gift {
                pool["growth_hundredths"] = json!(reserve.growth_hundredths % 100);
                pool["growth_multiplier"] = json!(rates.growth);
            }
            view[resource.name()] = pool;
        }
        view
    }

    pub(super) fn show_resources(&self, world: &World, reader: &str, sheet: &mut Value) {
        let view = self.resource_view(world, reader);
        if view.as_object().is_some_and(|p| !p.is_empty()) {
            sheet["resources"] = view;
        }
    }

    pub(super) fn sync_resources(&mut self, world: &World) {
        for resource in RESOURCES {
            if let Some(rates) = self.rates(resource, "gm") {
                self.reserves.insert(
                    resource,
                    rates.settle(
                        resource,
                        world.time.absolute_minutes.max(0) as u64,
                        self.reserves.get(&resource),
                    ),
                );
            }
        }
    }

    pub(super) fn prepare_costs(
        &self,
        end: u64,
        op: &str,
        args: &mut Value,
        turn: u64,
    ) -> Result<Charges> {
        let mut charges = Charges::default();
        let direct = op == "use_skill";
        let requested = RESOURCES.iter().any(|r| {
            let (power, count) = r.fields();
            args.get(power).is_some() || args.get(count).is_some()
        });
        if args.get("actor").is_some_and(|a| a != "player")
            || !matches!(op, "resolve" | "practice" | "use_skill")
        {
            if requested || direct {
                return Err("only player skill actions can spend resources".into());
            }
            return Ok(charges);
        }
        let hero = &self.actors["player"];
        let technique = args["technique"]
            .as_str()
            .or_else(|| args["skill"].as_str())
            .and_then(|name| hero.techniques.iter().find(|t| t.has_name(name)));
        if args.get("technique").is_some() && technique.is_none() {
            return Err("unknown technique".into());
        }
        let Some(name) = args["skill"]
            .as_str()
            .or_else(|| technique.map(|t| t.school.as_str()))
        else {
            if requested || direct {
                return Err("a resource cost requires a skill".into());
            }
            return Ok(charges);
        };
        let key = hero.skill_key(name);
        if technique.is_some_and(|t| hero.school_key(&t.school) != key) {
            return Err("technique must use its recorded school".into());
        }
        let kind = hero.skill_types.get(&key);
        hero.check_school(&key, kind.copied(), None)?;
        let minutes = args["training_minutes"].as_u64().map(|total| {
            let prior = self.training_minutes(&key, turn);
            total.saturating_sub(u64::from(prior))
        });
        let fields = args.as_object_mut().unwrap();
        if direct {
            fields.insert("skill".into(), json!(key));
        }
        for resource in RESOURCES {
            let (power_key, count_key) = resource.fields();
            let fixed = technique.and_then(|t| resource.power(t));
            if fixed.is_none() && !kind.is_some_and(|k| resource.uses(*k)) {
                if fields.contains_key(power_key) || fields.contains_key(count_key) {
                    return Err(format!(
                        "classify the skill for {} before use",
                        resource.name()
                    ));
                }
                continue;
            }
            let supplied = fields
                .remove(power_key)
                .map(serde_json::from_value::<Power>)
                .transpose()
                .map_err(|e| e.to_string())?;
            if fixed.is_some() && supplied.is_some() && fixed != supplied {
                return Err(format!("use the technique's recorded {power_key}"));
            }
            let power = fixed.or(supplied).ok_or_else(|| {
                format!("supply {power_key} per use and {count_key} for repetitions")
            })?;
            if resource == Resource::Mana {
                hero.check_school(&key, None, Some(power))?;
            }
            let price = power.cost();
            if fields.contains_key("training_minutes") && !fields.contains_key(count_key) {
                return Err(format!(
                    "supply {count_key} for the training session, including repeated attempts"
                ));
            }
            let count = fields
                .remove(count_key)
                .unwrap_or(json!(1))
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("{count_key} must be positive"))?;
            let spent = price.checked_mul(count).ok_or("resource cost overflow")?;
            let rates = self.rates(resource, "gm").ok_or("resource unavailable")?;
            if minutes == Some(0) {
                return Err("this training interval is already credited".into());
            }
            let reserve = rates.spend(
                end,
                self.reserves.get(&resource),
                resource,
                price,
                count,
                minutes.unwrap_or(0),
            )?;
            if resource == Resource::Mana {
                charges.mana_cast = Some((key.clone(), count));
            }
            charges.entries.push((resource, reserve, spent));
        }
        if direct && charges.entries.is_empty() {
            return Err("use_skill requires an action with a resource cost".into());
        }
        Ok(charges)
    }

    pub(super) fn commit_charges(&mut self, charges: Charges, result: &mut Value) {
        for (resource, reserve, spent) in charges.entries {
            self.reserves.insert(resource, reserve);
            let field = format!("{}_spent", resource.name());
            result[&field] = json!(result[&field].as_u64().unwrap_or(0).saturating_add(spent));
        }
    }

    pub(super) fn apply_costs(&mut self, world: &World, charges: Charges, result: &mut Value) {
        let charged = !charges.entries.is_empty();
        self.commit_charges(charges, result);
        self.sync_resources(world);
        if charged {
            self.show_resources(world, "gm", result);
        }
    }
}
