use gml_types::ContentLocale;
use gml_world::bestiary::{starter_pack, CreatureSize, LootQuality, LootType};
use gml_world::encounters::CreatureInstance;
use gml_world::{MersenneTwister, World};
use serde_json::{json, Value};
use std::sync::Arc;

fn world() -> World {
    let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(42));
    world.scene.location_id = "forest".into();
    world.world_canon.content_locale = ContentLocale::English;
    world
}

fn spawn(world: &mut World, id: &str, strength: u8, quality: LootQuality, kind: LootType) {
    let mut card = starter_pack().creatures.remove(0);
    card.image.clear();
    card.strength = strength;
    card.loot_quality = Some(quality);
    card.loot_type = Some(kind);
    let instance = CreatureInstance::from_template(id, id, "forest", Arc::new(card), true).unwrap();
    world.creatures.insert(id.into(), instance);
}

fn hide() -> Value {
    json!({"name":"Deer hide","details":"One intact pelt from a full-grown doe.","hide":true})
}

fn part(code: &str, quantity: u16) -> Value {
    json!({"material":code,"quantity":quantity,"name":format!("Intact {code}"),"details":"Recovered from the uninjured side."})
}

#[test]
fn legacy_empty_roll_allows_skinning_once_without_changing_the_defeat_or_dice() {
    let mut w = world();
    spawn(
        &mut w,
        "boar",
        10,
        LootQuality::Epic,
        LootType::NaturalTrophy,
    );
    let mut saved = w.saved_creatures();
    saved["templates"]["deer"]["size"] = json!("large");
    let boar = &mut saved["instances"][0];
    boar["active"] = json!(false);
    boar["loot"] = json!({"species_chance":83,"world_chance":0,"items":[]});
    let receipt = json!({"defeated":"boar","loot":boar["loot"]});
    w.restore_creatures(&saved).unwrap();
    assert!(w.local_creatures(true).is_empty());
    assert!(w.encounter_context().contains("boar"));
    let before = w.rng_state();
    let parts = json!([part("hide", 1)]);
    let got = w.harvest_creature("boar", &parts).unwrap();
    let good = &got["materials"][0];
    assert_eq!(good["quality"], "epic");
    assert_eq!(good["source"]["creature_id"], "boar");
    assert_eq!(good["source"]["size"], "large");
    assert_eq!(good["spec"]["quantity"], 1);
    assert_eq!(w.rng_state(), before);
    let id = good["id"].as_str().unwrap();
    w.take_item(id, "", "pack").unwrap();
    w.economy_action(&json!({"op":"sell","id":id,"request_id":"sale"}))
        .unwrap();
    w.restore_creatures(&w.saved_creatures()).unwrap();
    let retry = w.harvest_creature("boar", &parts).unwrap();
    assert_eq!(retry["items"], json!([]));
    assert_eq!(retry["already_recovered"][0]["item_id"], id);
    assert!(w.scene.items.is_empty());
    assert!(w.economy.items.is_empty());
    assert_eq!(w.defeat_creature("boar", &json!({})).unwrap(), receipt);
}

#[test]
fn damaged_dragon_can_yield_separate_plates_after_a_claw_drop() {
    let mut w = world();
    spawn(
        &mut w,
        "dragon",
        10,
        LootQuality::Legendary,
        LootType::NaturalTrophy,
    );
    let c = w.creatures.get_mut("dragon").unwrap();
    let card = Arc::make_mut(&mut c.template);
    card.size = CreatureSize::Gargantuan;
    let receipt = w.defeat_creature("dragon", &json!({
        "lost_materials":["hide"],"items":[{"name":"Claws","details":"Intact.","material":"claw","hide":false,"quantity":4}],
        "world_drop":{"rule":"Always drops","species_chance_percent":100}
    })).unwrap();
    w.take_item("loot_dragon_1", "", "pack").unwrap();
    w.restore_creatures(&w.saved_creatures()).unwrap();
    let plates = part("scute", 36);
    let invalid = json!([plates, part("hide", 1)]);
    assert!(w.harvest_creature("dragon", &invalid).is_err());
    assert!(w.scene.items.is_empty());
    let got = w
        .harvest_creature(
            "dragon",
            &json!([part("claw", 4), plates, part("tooth", 2)]),
        )
        .unwrap();
    assert_eq!(got["already_recovered"][0]["item_id"], "loot_dragon_1");
    assert_eq!(got["materials"][0]["spec"]["quantity"], 36);
    assert_eq!(got["materials"][0]["quality"], "legendary");
    assert_eq!(got["materials"][1]["spec"]["material"], "tooth");
    assert_eq!(w.scene.items.len(), 2);
    assert_eq!(w.defeat_creature("dragon", &json!({})).unwrap(), receipt);
    assert_eq!(
        w.harvest_creature("dragon", &json!([part("scale", 80)]))
            .unwrap()["items"],
        json!([])
    );
    assert_eq!(w.economy.items.len(), 3);
}

#[test]
fn plates_in_the_trophy_roll_count_toward_the_total_harvest_across_reloads() {
    let mut w = world();
    spawn(
        &mut w,
        "dragon",
        10,
        LootQuality::Legendary,
        LootType::NaturalTrophy,
    );
    Arc::make_mut(&mut w.creatures.get_mut("dragon").unwrap().template).size =
        CreatureSize::Gargantuan;
    let mut rolled = part("scute", 4);
    rolled["hide"] = json!(false);
    w.defeat_creature(
        "dragon",
        &json!({
            "items":[rolled],"world_drop":{"rule":"Guaranteed","species_chance_percent":100}
        }),
    )
    .unwrap();
    let target = json!([part("scute", 36)]);
    let got = w.harvest_creature("dragon", &target).unwrap();
    assert_eq!(got["already_recovered"][0]["quantity"], 4);
    assert_eq!(got["materials"][0]["spec"]["quantity"], 32);
    w.restore_creatures(&w.saved_creatures()).unwrap();
    assert_eq!(
        w.harvest_creature("dragon", &target).unwrap()["items"],
        json!([])
    );
    assert_eq!(
        w.economy
            .items
            .values()
            .map(|good| good.spec.quantity)
            .sum::<u64>(),
        36
    );
}

#[test]
fn harvest_requires_local_remains_and_valid_raw_parts_and_is_atomic() {
    let mut w = world();
    let parts = json!([part("hide", 1)]);
    for id in ["doe", "gone", "ash"] {
        spawn(&mut w, id, 2, LootQuality::Common, LootType::NaturalTrophy);
    }
    assert!(w.harvest_creature("doe", &parts).is_err());
    w.change_creatures(&json!([{"id":"gone","active":false}]))
        .unwrap();
    assert!(w.harvest_creature("gone", &parts).is_err());
    w.defeat_creature("ash", &json!({"unavailable_reason":"Disintegrated"}))
        .unwrap();
    assert!(w.harvest_creature("ash", &parts).is_err());
    assert!(w
        .defeat_creature("doe", &json!({"lost_materials":["hide"],"items":[hide()]}))
        .is_err());
    w.defeat_creature("doe", &json!({"items":[]})).unwrap();
    w.scene.location_id = "city".into();
    assert!(w.local_remains().is_empty());
    assert!(w.harvest_creature("doe", &parts).is_err());
    w.scene.location_id = "forest".into();
    for invalid in [
        json!([]),
        json!([hide()]),
        json!([part("hide", 2)]),
        json!([part("hide", 1), part("hide", 1)]),
        json!([part("hide", 1), part("magic_core", 1)]),
        json!([part("gold", 1)]),
        json!([part("leather", 1)]),
        json!([part("scute", 36)]),
        json!([part("eye", 3)]),
        json!([{"material":"hide","quality":"divine","name":"Hide","details":"Skin"}]),
    ] {
        assert!(w.harvest_creature("doe", &invalid).is_err(), "{invalid}");
    }
    assert!(w.scene.items.is_empty());
    assert!(w.economy.items.is_empty());
    assert_eq!(
        w.harvest_creature("doe", &parts).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn both_legacy_material_drops_and_explicit_world_hides_block_a_second_pelt() {
    let mut w = world();
    for id in ["legacy", "silver"] {
        spawn(&mut w, id, 4, LootQuality::Rare, LootType::NaturalTrophy);
    }
    w.defeat_creature(
        "legacy",
        &json!({
            "items":[{"material":"hide","hide":true,"name":"Pelt","details":"Intact"}],
            "world_drop":{"rule":"Guaranteed","species_chance_percent":100}
        }),
    )
    .unwrap();
    w.defeat_creature("silver", &json!({"world_drop":{
        "rule":"The hide turns silver","replaces_species":true,"chance_percent":100,"items":[hide()]
    }})).unwrap();
    let mut saved = w.saved_creatures();
    saved["instances"][0]
        .as_object_mut()
        .unwrap()
        .remove("remains");
    w.restore_creatures(&saved).unwrap();
    for id in ["legacy", "silver"] {
        let result = w.harvest_creature(id, &json!([part("hide", 1)])).unwrap();
        assert_eq!(result["items"], json!([]));
        assert_eq!(
            result["already_recovered"][0]["item_id"],
            format!("loot_{id}_1")
        );
    }
    assert_eq!(w.scene.items.len(), 2);
}

#[test]
fn drop_rates_increase_with_strength_and_quality_without_advancing_combat_dice() {
    let mut world = world();
    let rng = world.rng_state();
    let proposal = json!({"items":[hide()]});
    let mut stronger = 0;
    let mut successful_drops = 0;
    for strength in 1..=15 {
        for quality in LootQuality::ALL {
            let id = format!("doe_{strength}_{}", quality.rank());
            spawn(&mut world, &id, strength, quality, LootType::NaturalTrophy);
            let result = world.defeat_creature(&id, &proposal).unwrap();
            successful_drops += result["loot"]["items"].as_array().unwrap().len();
            let chance = result["loot"]["species_chance"].as_u64().unwrap();
            assert!(
                chance
                    == (10 + 5 * u64::from(strength - 1) + 7 * u64::from(quality.rank())).min(100)
            );
            if quality == LootQuality::Junk {
                if strength == 1 {
                    assert_eq!(chance, 10);
                }
                assert!(chance > stronger);
                stronger = chance;
            }
        }
    }
    assert!((1..105).contains(&successful_drops));
    assert_eq!(world.rng_state(), rng);
}

#[test]
fn no_species_loot_and_world_law_are_independent_and_replay_safe() {
    let mut world = world();
    let rule = "Every slain creature leaves a mana crystal of equal power.";
    world.world_canon.world_lore.world_laws.push(rule.into());
    let proposal = json!({"items":[hide()],"world_drop":{"rule":rule,"chance_percent":100,
        "items":[{"name":"Mana crystal","details":"Power of the defeated creature."}]}});
    for id in ["first", "second"] {
        spawn(&mut world, id, 7, LootQuality::Epic, LootType::None);
        let receipt = world.defeat_creature(id, &proposal).unwrap();
        assert_eq!(receipt["loot"]["species_chance"], 0);
        assert_eq!(receipt["loot"]["world_chance"], 100);
        assert_eq!(world.scene.items.len(), 1);
        let item = world.scene.items[0].clone();
        assert!(item.details.contains("epic") && item.details.contains("7/15"));
        assert!(item.name.contains("Mana crystal"));
        assert!(world.present_creature(id).is_none());
        world.take_item(&item.item_id, "", "collect").unwrap();
        let saved = world.saved_creatures();
        world.restore_creatures(&saved).unwrap();
        assert_eq!(world.defeat_creature(id, &json!({})).unwrap(), receipt);
        assert!(world.scene.items.is_empty());
    }
    assert_eq!(
        world
            .player_character
            .inventory
            .iter()
            .filter(|entry| entry.starts_with("Mana crystal"))
            .count(),
        2
    );
    spawn(&mut world, "empty", 1, LootQuality::Junk, LootType::None);
    let no_loot = world.defeat_creature("empty", &json!({})).unwrap();
    assert_eq!(no_loot["loot"]["items"], json!([]));
}

#[test]
fn invalid_hides_and_unresolved_narrative_defeats_leave_the_encounter_intact() {
    let mut world = world();
    spawn(
        &mut world,
        "doe",
        4,
        LootQuality::Rare,
        LootType::NaturalTrophy,
    );
    let mut second = hide();
    second["name"] = json!("Another hide");
    for items in [
        json!([hide(), second]),
        json!([{"quantity":2,"name":"Pelt","details":"Coat","hide":true}]),
    ] {
        assert!(world
            .defeat_creature("doe", &json!({"items":items}))
            .is_err());
        assert!(world.present_creature("doe").is_some());
        assert!(world.scene.items.is_empty());
    }
    world
        .activate_narrative(&json!({"player_character":{"name":"Scout"}}))
        .unwrap();
    assert!(world
        .defeat_creature("doe", &json!({"items":[hide()]}))
        .is_err());
    assert!(world.present_creature("doe").is_some());
}

#[test]
fn world_chance_can_change_the_species_yield_and_never_duplicates_the_same_hide() {
    let mut world = world();
    spawn(
        &mut world,
        "first",
        3,
        LootQuality::Rare,
        LootType::NaturalTrophy,
    );
    let law = "All animal trophies survive the hunt.";
    let settled = world
        .defeat_creature(
            "first",
            &json!({"items":[hide()],
        "world_drop":{"rule":law, "species_chance_percent":100}}),
        )
        .unwrap();
    assert_eq!(settled["loot"]["species_chance"], 100);
    assert_eq!(settled["loot"]["items"][0]["name"], "Deer hide");
    let details = settled["loot"]["items"][0]["details"].as_str().unwrap();
    assert!(details.contains("rare") && details.contains("medium") && details.contains("3/15"));
    spawn(
        &mut world,
        "second",
        3,
        LootQuality::Rare,
        LootType::NaturalTrophy,
    );
    let settled = world
        .defeat_creature(
            "second",
            &json!({"items":[hide()],
        "world_drop":{"rule":"Hides from this forest are always silver.",
            "species_chance_percent":100,"chance_percent":100,
            "items":[{"name":"Silver hide","details":"One complete silver pelt.","hide":true}]}}),
        )
        .unwrap();
    assert_eq!(settled["loot"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(settled["loot"]["items"][0]["name"], "Silver hide");
    world
        .change_creatures(&json!([{"id":"second","active":true}]))
        .unwrap();
    let second_defeat = world.defeat_creature("second", &json!({})).unwrap();
    assert!(world.present_creature("second").is_none());
    assert_eq!(second_defeat["loot"]["items"], json!([]));
    assert_eq!(world.scene.items.len(), 2);
}

#[test]
fn high_strength_boosts_only_trained_creature_defenses() {
    for (strength, skill, expected) in [
        (10, "guard", 3),
        (11, "guard", 4),
        (15, "guard", 8),
        (15, "dodge", 0),
    ] {
        let mut world = world();
        let mut card = starter_pack().creatures.remove(0);
        card.strength = strength;
        card.abilities.insert("str".into(), 10);
        card.skills.insert("guard".into(), 3);
        card.validate().unwrap();
        let guard =
            CreatureInstance::from_template("guard", "Guard", "forest", Arc::new(card), true)
                .unwrap();
        world.creatures.insert("guard".into(), guard);
        world.activate_narrative(&json!({"player_character":{"name":"Scout","abilities":{"str":18},"skills":{"push":2}}})).unwrap();
        let check = json!({"intent":"Break through","approach":"Push past","ability":"str","skill":"push",
            "opponent":"guard","opposition_ability":"str","opposition_skill":skill,
            "stakes":{"success":[{"subject":"guard","key":"off_balance","text":"Stumbles"}]}});
        let result = world
            .narrative_action("resolve", "shove", &check, 1)
            .unwrap();
        assert_eq!(result["assessment"]["resistance"], expected, "{result}");
    }
}

#[test]
fn defeat_alias_requires_a_decisive_exchange_and_restores_verified_legacy_victories() {
    let mut world = world();
    spawn(
        &mut world,
        "doe",
        4,
        LootQuality::Rare,
        LootType::NaturalTrophy,
    );
    world.activate_narrative(&json!({"player_character":{"name":"Scout","abilities":{"str":30},"skills":{"push":10}}})).unwrap();
    let fact = json!({"subject":"doe","key":"condition.taken_out","text":"Defeated"});
    let check = json!({"intent":"Defeat the doe","approach":"Cast a net","ability":"str","skill":"push",
        "opponent":"doe","opposition_ability":"str","stakes":{"success":[fact]}});
    assert!(world
        .narrative_action(
            "record_fact",
            "free",
            &json!({"fact":fact,"reason":"Automatic"}),
            1
        )
        .is_err());
    let mut invalid = check.clone();
    invalid["stakes"] = json!({"partial":[fact]});
    assert!(world
        .narrative_action("resolve", "partial", &invalid, 1)
        .is_err());
    invalid["stakes"] =
        json!({"success":[{"subject":"player","key":"condition.taken_out","text":"Lost"}]});
    assert!(world
        .narrative_action("resolve", "winner", &invalid, 1)
        .is_err());
    let result = world.narrative_action("resolve", "net", &check, 1).unwrap();
    assert_eq!(result["consequences"][0]["key"], "taken_out");
    assert_eq!(
        world.narrative_action("resolve", "net", &check, 1).unwrap(),
        result
    );
    assert!(world.trophy_context("doe").is_some());
    let mut saved = json!(world.narrative);
    let mut old = saved["facts"]
        .as_object_mut()
        .unwrap()
        .remove("doe/taken_out")
        .unwrap();
    old["key"] = json!("condition.taken_out");
    saved["facts"]["doe/condition.taken_out"] = old.clone();
    saved["resolved_facts"] = json!(["doe/condition.taken_out"]);
    saved["history"][0]["consequences"][0] = old;
    let restore = gml_world::narrative::NarrativeState::from_payload;
    let mut partial = saved.clone();
    partial["history"][0]["outcome"] = json!("partial");
    assert!(!restore(partial).unwrap().is_taken_out("doe"));
    world.narrative = Some(restore(saved).unwrap());
    assert!(world.trophy_context("doe").is_some());
    world
        .defeat_creature("doe", &json!({"items":[hide()]}))
        .unwrap();
}

#[test]
fn unsettled_loot_uses_the_branch_but_is_stable_within_it() {
    let rolls = |branch: Option<&str>| {
        let mut world = world();
        world.loot_branch = branch.map(str::to_owned);
        let proposal = json!({"items":[hide()]});
        (0..16)
            .map(|n| {
                let id = format!("doe_{n}");
                spawn(
                    &mut world,
                    &id,
                    6,
                    LootQuality::Rare,
                    LootType::NaturalTrophy,
                );
                let result = world.defeat_creature(&id, &proposal).unwrap();
                !result["loot"]["items"].as_array().unwrap().is_empty()
            })
            .collect::<Vec<_>>()
    };
    let fork = rolls(Some("branch"));
    assert_eq!(fork, rolls(Some("branch")));
    assert_ne!(fork, rolls(None));
    assert_ne!(fork, rolls(Some("sibling")));
}
