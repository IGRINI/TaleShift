use std::collections::{BTreeMap, BTreeSet};

use serde::{de::Error, Deserialize, Deserializer, Serialize};

use super::{Fact, NarrativeState, Outcome, Result};
use crate::{bestiary::CreatureTemplate, World};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Effect {
    Physical,
    Magic,
    Lift,
    Displacement,
    Suffocation,
    Air,
    Fire,
    Cold,
    Lightning,
    Vibration,
}

impl Effect {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "physical" => Self::Physical,
            "magic" => Self::Magic,
            "lift" => Self::Lift,
            "displacement" => Self::Displacement,
            "suffocation" => Self::Suffocation,
            "air" => Self::Air,
            "fire" => Self::Fire,
            "cold" => Self::Cold,
            "lightning" => Self::Lightning,
            "vibration" => Self::Vibration,
            _ => return None,
        })
    }
}

impl<'de> Deserialize<'de> for Effect {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)
            .ok()
            .and_then(|value| Self::parse(&value))
            .ok_or_else(|| D::Error::custom("effect must be a supported effect string"))
    }
}

pub(super) struct Check<'a> {
    pub actor: &'a str,
    pub opponent: Option<&'a str>,
    pub effect: Option<Effect>,
    pub magical: bool,
    pub combat: bool,
    pub stakes: &'a BTreeMap<Outcome, Vec<Fact>>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct Defense {
    pub bonus: i64,
    pub opening: bool,
    #[serde(skip)]
    pub private: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct Trait {
    capability: String,
    effects: Vec<Effect>,
    bonus: i64,
    immunity: bool,
    disabled_by: String,
    active: bool,
}

impl Trait {
    fn from_capability(key: &str, state: &NarrativeState, subject: &str) -> Option<Self> {
        use Effect::*;
        let suffix = key.strip_prefix("ability.")?;
        let (effects, bonus) = match suffix {
            "anchored" => (vec![Lift, Displacement], Some(6)),
            "layered_armor" => (vec![Physical, Air], Some(4)),
            "magic_resistance" => (vec![Magic], Some(4)),
            "spatial_ward" => (vec![Displacement], Some(6)),
            "air_control" => (vec![Air, Suffocation], Some(5)),
            "breathless" => (vec![Suffocation], None),
            _ => {
                let (kind, effect) = suffix.split_once('.')?;
                let bonus = match kind {
                    "resist" => Some(4),
                    "immune" => None,
                    "vulnerable" => Some(-4),
                    _ => return None,
                };
                (vec![Effect::parse(effect)?], bonus)
            }
        };
        let disabled_by = format!("restriction.{suffix}");
        let disabled = state.has_resolved_condition(subject, &disabled_by)
            && state
                .facts
                .contains_key(&format!("{subject}/{disabled_by}"));
        Some(Self {
            capability: key.into(),
            effects,
            bonus: bonus.unwrap_or_default(),
            immunity: bonus.is_none(),
            disabled_by,
            active: !disabled,
        })
    }
}

fn capabilities(card: &CreatureTemplate) -> BTreeSet<&str> {
    let mut keys: BTreeSet<_> = card.capabilities.iter().map(String::as_str).collect();
    let kind = card.creature_type.as_deref();
    if matches!(kind, Some("undead" | "construct")) {
        keys.insert("ability.breathless");
    }
    let golem = matches!(card.id.as_str(), "basalt_gatekeeper" | "stone_golem")
        && (kind == Some("construct") || kind.is_none() && keys.contains("ability.stone_body"));
    if golem {
        keys.extend(["ability.anchored", "ability.breathless"]);
    }
    let elder = kind == Some("dragon") && card.strength >= 10;
    let obsidian = elder && card.id == "obsidian_plate_archdragon";
    if obsidian || elder && card.id == "ancient_dragon" {
        keys.insert("ability.layered_armor");
        if !keys.contains("ability.resist.magic")
            && !keys.contains("ability.immune.magic")
            && !keys.contains("ability.vulnerable.magic")
        {
            keys.insert("ability.magic_resistance");
        }
    }
    if (golem || obsidian)
        && !keys.contains("ability.resist.vibration")
        && !keys.contains("ability.immune.vibration")
    {
        keys.insert("ability.vulnerable.vibration");
    }
    keys
}

impl NarrativeState {
    pub(super) fn creature_defenses(&self, world: &World, subject: &str) -> Vec<Trait> {
        let Some(creature) = world
            .present_creature(subject)
            .filter(|_| !self.is_taken_out(subject))
        else {
            return Vec::new();
        };
        capabilities(&creature.template)
            .into_iter()
            .filter_map(|key| Trait::from_capability(key, self, subject))
            .collect()
    }

    pub(super) fn creature_defense(&self, world: &World, check: Check<'_>) -> Result<Defense> {
        let Some(subject) = check.opponent.filter(|id| {
            check.actor == "player"
                && world.present_creature(id).is_some()
                && !self.is_taken_out(id)
        }) else {
            return if check.effect.is_some() {
                Err("effect requires the player acting against a present creature".into())
            } else {
                Ok(Defense::default())
            };
        };
        let traits = self.creature_defenses(world, subject);
        let Some(effect) = check.effect else {
            if !traits.is_empty()
                && (check.combat
                    || check.magical
                    || check.stakes.values().flatten().any(|fact| {
                        fact.subject == subject
                            && !matches!(
                                fact.key.as_str(),
                                "condition.hidden" | "condition.withdrawal"
                            )
                    }))
            {
                return Err("specify the intended effect for this exchange".into());
            }
            return Ok(Defense::default());
        };
        let mut magic = 0;
        let mut specific = 0;
        let mut weakness = 0;
        let mut private = false;
        for rule in &traits {
            let general = rule.effects == [Effect::Magic] && rule.bonus >= 0;
            if !(rule.effects.contains(&effect) || general && check.magical) {
                continue;
            }
            private = true;
            if !rule.active {
                continue;
            }
            if rule.immunity {
                return Err("this effect cannot work now. Choose another approach or resolve a prerequisite first".into());
            }
            if general {
                magic = magic.max(rule.bonus);
            } else if rule.bonus < 0 {
                weakness = weakness.min(rule.bonus);
            } else {
                specific = specific.max(rule.bonus);
            }
        }
        Ok(Defense {
            bonus: magic + specific + weakness,
            opening: weakness < 0,
            private,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Effect::*, *};
    use crate::{bestiary::starter_pack, encounters::CreatureInstance, MersenneTwister};
    use serde_json::json;
    use std::sync::Arc;

    fn card(id: &str, kind: Option<&str>, keys: &[&str]) -> CreatureTemplate {
        let mut card = starter_pack().creatures.remove(0);
        card.id = id.into();
        card.name = "Страж".into();
        card.image.clear();
        card.creature_type = kind.map(str::to_owned);
        card.capabilities = keys.iter().map(|key| (*key).into()).collect();
        card
    }

    fn encounter(card: CreatureTemplate) -> World {
        card.validate().unwrap();
        let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(42));
        world.scene.location_id = "ford".into();
        world
            .activate_narrative(&json!({"player_character":{"name":"Scout"}}))
            .unwrap();
        let template = Arc::new(card);
        for id in ["guard", "other"] {
            let instance =
                CreatureInstance::from_template(id, id, "ford", template.clone(), true).unwrap();
            world.creatures.insert(id.into(), instance);
        }
        world
    }

    fn check(stakes: &BTreeMap<Outcome, Vec<Fact>>) -> Check<'_> {
        Check {
            actor: "player",
            opponent: Some("guard"),
            effect: None,
            magical: false,
            combat: false,
            stakes,
        }
    }

    fn defense(world: &World, effect: Effect, magical: bool) -> Result<Defense> {
        let stakes = BTreeMap::new();
        let check = Check {
            effect: Some(effect),
            magical,
            combat: true,
            ..check(&stakes)
        };
        world
            .narrative
            .as_ref()
            .unwrap()
            .creature_defense(world, check)
    }

    fn fact(subject: &str, key: &str) -> Fact {
        serde_json::from_value(json!({"subject":subject,"key":key,"text":"Hidden detail"})).unwrap()
    }

    fn establish(world: &mut World, fact: Fact) {
        let state = world.narrative.as_mut().unwrap();
        state.resolved_facts.insert(fact.id());
        state.facts.insert(fact.id(), fact);
    }

    #[test]
    fn effect_is_a_closed_string_vocabulary_and_errors_do_not_echo_inputs() {
        for effect in [
            Physical,
            Magic,
            Lift,
            Displacement,
            Suffocation,
            Air,
            Fire,
            Cold,
            Lightning,
            Vibration,
        ] {
            let value = json!(effect);
            assert!(value.is_string());
            assert_eq!(serde_json::from_value::<Effect>(value).unwrap(), effect);
        }
        for value in [
            json!(""),
            json!("none"),
            json!("other"),
            json!("Lift"),
            json!(" lift"),
            json!("secret"),
            json!(null),
            json!({"lift":null}),
            json!(["fire"]),
            json!(false),
            json!(42),
        ] {
            let error = serde_json::from_value::<Effect>(value).unwrap_err();
            assert!(!error.to_string().contains("secret"));
        }
    }

    #[test]
    fn legacy_stone_body_works_without_type_and_archived_templates_stay_unchanged() {
        let original = card("basalt_gatekeeper", None, &["ability.stone_body"]);
        let mut world = encounter(original);
        let archive = world.saved_creatures();
        world.restore_creatures(&archive).unwrap();
        for effect in [Lift, Displacement] {
            assert_eq!(defense(&world, effect, true).unwrap().bonus, 6);
        }
        assert!(defense(&world, Suffocation, true).is_err());
        assert_eq!(defense(&world, Vibration, false).unwrap().bonus, -4);
        assert_eq!(world.saved_creatures(), archive);
        let golem = encounter(card(
            "stone_golem",
            Some("construct"),
            &["ability.anchored"],
        ));
        assert_eq!(defense(&golem, Lift, false).unwrap().bonus, 6);
    }

    #[test]
    fn archdragon_wards_stack_with_armor_but_vibration_is_a_distinct_opening() {
        let mut template = card(
            "obsidian_plate_archdragon",
            Some("dragon"),
            &["ability.magic_resistance"],
        );
        template.strength = 10;
        let world = encounter(template);
        for (effect, magical, expected) in [
            (Physical, false, 4),
            (Air, true, 8),
            (Lift, true, 4),
            (Magic, true, 4),
            (Magic, false, 4),
            (Fire, false, 0),
            (Cold, true, 4),
        ] {
            let result = defense(&world, effect, magical).unwrap();
            assert_eq!(result.bonus, expected);
            assert!(!result.opening);
        }
        let result = defense(&world, Vibration, true).unwrap();
        assert!(result.opening && result.private);
        assert_eq!(result.bonus, 0);
        assert_eq!(defense(&world, Vibration, false).unwrap().bonus, -4);
    }

    #[test]
    fn legacy_defaults_do_not_create_a_weakness_against_an_explicit_resistance() {
        let mut template = card(
            "obsidian_plate_archdragon",
            Some("dragon"),
            &["ability.resist.vibration", "ability.vulnerable.magic"],
        );
        template.strength = 10;
        let world = encounter(template);
        let result = defense(&world, Vibration, false).unwrap();
        assert_eq!(result.bonus, 4);
        assert!(!result.opening);
        assert_eq!(defense(&world, Magic, true).unwrap().bonus, -4);
    }

    #[test]
    fn no_inference_from_names_skills_prose_or_id_alone() {
        for (id, kind, strength) in [
            ("custom_dragon", "dragon", 15),
            ("obsidian_plate_archdragon", "dragon", 2),
            ("ancient_dragon", "beast", 12),
            ("stone_golem", "beast", 8),
            ("basalt_gatekeeper", "beast", 7),
        ] {
            let mut template = card(
                id,
                Some(kind),
                &["ability.stone_body", "ability.vulnerable.vibration.extra"],
            );
            template.strength = strength;
            template.name = "Каменный голем".into();
            template.description = "ability.layered_armor ability.breathless".into();
            template
                .skills
                .insert("ability.magic_resistance".into(), 10);
            template.facts.push("ability.vulnerable.vibration".into());
            let world = encounter(template);
            let state = world.narrative.as_ref().unwrap();
            assert!(state.creature_defenses(&world, "guard").is_empty(), "{id}");
            assert_eq!(
                defense(&world, Vibration, true).unwrap(),
                Defense::default()
            );
        }
    }

    #[test]
    fn specific_resistances_take_the_strongest_and_spell_protection_counts_once() {
        let world = encounter(card(
            "watcher",
            None,
            &[
                "ability.anchored",
                "ability.spatial_ward",
                "ability.resist.displacement",
                "ability.layered_armor",
                "ability.air_control",
                "ability.magic_resistance",
                "ability.resist.magic",
                "ability.resist.lightning",
                "ability.vulnerable.cold",
            ],
        ));
        for (effect, expected) in [
            (Displacement, 6),
            (Lift, 6),
            (Physical, 4),
            (Air, 5),
            (Suffocation, 5),
            (Lightning, 4),
            (Cold, -4),
            (Fire, 0),
        ] {
            assert_eq!(defense(&world, effect, false).unwrap().bonus, expected);
            let result = defense(&world, effect, true).unwrap();
            assert_eq!(result.bonus, expected + 4);
            assert_eq!(result.opening, effect == Cold);
        }
        let ward = encounter(card("predator", None, &["ability.spatial_ward"]));
        assert_eq!(defense(&ward, Displacement, true).unwrap().bonus, 6);
        assert_eq!(defense(&ward, Lift, true).unwrap(), Defense::default());
    }

    #[test]
    fn immunity_wins_and_rejections_disclose_neither_secret_traits_nor_identity() {
        let mut errors = BTreeSet::new();
        for kind in ["construct", "undead"] {
            let world = encounter(card(
                "private_species",
                Some(kind),
                &["ability.vulnerable.suffocation"],
            ));
            errors.insert(defense(&world, Suffocation, false).unwrap_err());
            errors.insert(defense(&world, Suffocation, true).unwrap_err());
            assert_eq!(defense(&world, Air, true).unwrap(), Defense::default());
        }
        let mut world = encounter(card(
            "secret",
            None,
            &["ability.immune.magic", "ability.vulnerable.fire"],
        ));
        world.creatures.get_mut("guard").unwrap().visible = false;
        errors.insert(defense(&world, Fire, true).unwrap_err());
        errors.insert(defense(&world, Magic, false).unwrap_err());
        assert_eq!(errors.len(), 1);
        let message = errors.first().unwrap();
        for forbidden in [
            "secret",
            "private_species",
            "guard",
            "ability.",
            "restriction.",
            "suffocation",
            "magic",
            "fire",
        ] {
            assert!(!message.contains(forbidden));
        }
    }

    #[test]
    fn only_a_current_prior_opposed_condition_on_the_target_suppresses_a_trait() {
        let mut world = encounter(card(
            "sentinel",
            None,
            &["ability.immune.fire", "ability.magic_resistance"],
        ));
        let disable = fact("guard", "restriction.immune.fire");
        let stakes = BTreeMap::from([(Outcome::Success, vec![disable.clone()])]);
        let input = Check {
            effect: Some(Fire),
            ..check(&stakes)
        };
        assert!(world
            .narrative
            .as_ref()
            .unwrap()
            .creature_defense(&world, input)
            .is_err());
        establish(&mut world, fact("other", "restriction.immune.fire"));
        establish(&mut world, fact("guard", "restriction.immune"));
        world
            .narrative_action(
                "record_fact",
                "unearned",
                &json!({"fact":disable,"reason":"Rumor"}),
                1,
            )
            .unwrap();
        assert!(defense(&world, Fire, true).is_err());
        let counter = json!({
            "intent":"Break the fire seal", "approach":"Turn the locking ring", "ability":"int",
            "opponent":"guard", "opposition_ability":"int", "effect":"physical",
            "stakes":{"success":[disable]}
        });
        let reply = world
            .narrative_action("resolve", "unseal", &counter, 1)
            .unwrap();
        assert_eq!(reply["outcome"], "success");
        assert_eq!(
            world
                .narrative_action("resolve", "unseal", &counter, 1)
                .unwrap(),
            reply
        );
        let saved = json!(world.narrative);
        world.narrative = Some(NarrativeState::from_payload(saved).unwrap());
        let suppressed = defense(&world, Fire, false).unwrap();
        assert!(suppressed.private && !suppressed.opening);
        assert_eq!(suppressed.bonus, 0);
        assert_eq!(defense(&world, Fire, true).unwrap().bonus, 4);
        let state = world.narrative.as_ref().unwrap();
        let view = json!(state.creature_defenses(&world, "guard"));
        let immunity = &view[0];
        assert_eq!(immunity["capability"], "ability.immune.fire");
        assert_eq!(immunity["disabled_by"], "restriction.immune.fire");
        assert_eq!(immunity["effects"], json!(["fire"]));
        assert_eq!(immunity["immunity"], true);
        assert_eq!(immunity["active"], false);
        for public in [
            state.player_view(&world),
            state.npc_context(&world, "bystander"),
            json!(world.local_creatures(true)),
        ] {
            let text = public.to_string();
            for forbidden in [
                "Hidden detail",
                "ability.immune.fire",
                "restriction.immune.fire",
            ] {
                assert!(!text.contains(forbidden));
            }
        }
        world
            .narrative_action(
                "close_fact",
                "restore",
                &json!({"subject":"guard","key":"restriction.immune.fire","reason":"Recovered"}),
                2,
            )
            .unwrap();
        assert!(defense(&world, Fire, false).is_err());
    }

    #[test]
    fn opening_uses_only_an_active_matching_template_weakness_on_this_creature() {
        let mut world = encounter(card("sentinel", None, &["ability.vulnerable.fire"]));
        establish(&mut world, fact("guard", "ability.vulnerable.cold"));
        establish(&mut world, fact("other", "restriction.vulnerable.fire"));
        assert_eq!(defense(&world, Cold, false).unwrap(), Defense::default());
        assert!(defense(&world, Fire, false).unwrap().opening);
        establish(&mut world, fact("guard", "restriction.vulnerable.fire"));
        let suppressed = defense(&world, Fire, false).unwrap();
        assert!(!suppressed.opening);
        assert_eq!(suppressed.bonus, 0);
    }

    #[test]
    fn omission_depends_on_actual_threat_and_includes_unselected_stakes() {
        let protected = encounter(card("guard", None, &["ability.anchored"]));
        let ordinary = encounter(card("ordinary", None, &["ability.flight.wings"]));
        let protected_state = protected.narrative.as_ref().unwrap();
        let empty = BTreeMap::new();
        let stakes = BTreeMap::from([(Outcome::Failure, vec![fact("guard", "condition.slipped")])]);
        let neutral = BTreeMap::from([(Outcome::Success, vec![fact("player", "discovery")])]);
        let truce = BTreeMap::from([(
            Outcome::Success,
            vec![fact("guard", "condition.withdrawal")],
        )]);
        for input in [
            check(&empty),
            check(&neutral),
            check(&truce),
            Check {
                actor: "guard",
                opponent: Some("player"),
                combat: true,
                ..check(&empty)
            },
        ] {
            assert_eq!(
                protected_state.creature_defense(&protected, input).unwrap(),
                Defense::default()
            );
        }
        for input in [
            check(&stakes),
            Check {
                combat: true,
                ..check(&empty)
            },
            Check {
                magical: true,
                ..check(&empty)
            },
        ] {
            let error = protected_state
                .creature_defense(&protected, input)
                .unwrap_err();
            assert!(error.contains("effect") && !error.contains("anchored"));
        }
        assert_eq!(
            ordinary
                .narrative
                .as_ref()
                .unwrap()
                .creature_defense(
                    &ordinary,
                    Check {
                        magical: true,
                        combat: true,
                        ..check(&stakes)
                    }
                )
                .unwrap(),
            Defense::default()
        );
    }

    #[test]
    fn prohibited_effects_are_atomic_and_matching_rules_stay_out_of_player_history() {
        let mut world = encounter(card("sentinel", Some("construct"), &["ability.anchored"]));
        world
            .activate_narrative(&json!({"player_character":{
                "name":"Scout", "skills":{"wind":4}, "skill_types":{"wind":"magical"}
            }}))
            .unwrap();
        let mut args = json!({
            "intent":"Exploit the hidden seal", "approach":"Counter ability.anchored",
            "ability":"int", "skill":"wind", "spell_power":"simple", "exchange":"attack",
            "opponent":"guard", "opposition_ability":"str"
        });
        let before = json!(world.narrative);
        for effect in [
            None,
            Some(json!(null)),
            Some(json!("other")),
            Some(json!("suffocation")),
        ] {
            if let Some(value) = effect {
                args["effect"] = value;
            }
            let error = world
                .narrative_action("resolve", "wind", &args, 1)
                .unwrap_err();
            assert!(error.contains("effect") && !error.contains("breathless"));
            assert_eq!(json!(world.narrative), before);
        }
        args["effect"] = json!("lift");
        let reply = world.narrative_action("resolve", "wind", &args, 1).unwrap();
        assert_eq!(reply["assessment"]["defense"]["bonus"], 6);
        assert_eq!(reply["mana_spent"], 3);
        let history = &world.narrative.as_ref().unwrap().player_view(&world)["history"][0];
        assert!(history["intent"].is_null() && history["approach"].is_null());
        assert!(history["assessment"].get("defense").is_none());
        assert!(!history.to_string().contains("ability.anchored"));
    }

    #[test]
    fn effect_needs_a_player_and_present_active_opponent() {
        let mut world = encounter(card("guard", None, &["ability.air_control"]));
        let empty = BTreeMap::new();
        for (actor, opponent) in [
            ("other", Some("guard")),
            ("player", None),
            ("player", Some("missing")),
        ] {
            let input = Check {
                actor,
                opponent,
                effect: Some(Air),
                ..check(&empty)
            };
            assert!(world
                .narrative
                .as_ref()
                .unwrap()
                .creature_defense(&world, input)
                .is_err());
        }
        world.creatures.get_mut("guard").unwrap().active = false;
        assert!(defense(&world, Air, true).is_err());
        world.creatures.get_mut("guard").unwrap().active = true;
        world.creatures.get_mut("guard").unwrap().place_id = "elsewhere".into();
        assert!(defense(&world, Air, true).is_err());
        world.creatures.get_mut("guard").unwrap().place_id = "ford".into();
        establish(&mut world, fact("guard", "taken_out"));
        assert!(defense(&world, Air, true).is_err());
        assert!(world
            .narrative
            .as_ref()
            .unwrap()
            .creature_defenses(&world, "guard")
            .is_empty());
    }
}
