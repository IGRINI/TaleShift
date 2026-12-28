use gml_world::{narrative::NarrativeState, World};
use serde_json::{json, Value};

fn game(hero: Value) -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    world
        .activate_narrative(&json!({"player_character": hero}))
        .unwrap();
    world
}

fn mage(facts: Value) -> World {
    game(json!({"name":"Sky","skills":{"wind":4},"skill_types":{"wind":"magical"},"facts":facts}))
}

fn cast() -> Value {
    json!({"skill":"wind","reason":"Cast a storm","spell_power":"master"})
}

fn cast_minor(w: &mut World, casts: u64, turn: u64) -> Value {
    let args = json!({"skill":"wind","reason":"Move leaves","spell_power":"minor","casts":casts});
    w.narrative_action("use_skill", &format!("leaves-{turn}"), &args, turn)
        .unwrap()
}

#[test]
fn growth_requires_actual_spending_and_regeneration_uses_the_game_clock() {
    let mut w = mage(json!([]));
    let first = w
        .narrative_action("use_skill", "storm", &cast(), 1)
        .unwrap();
    assert_eq!(first["resources"]["mana"]["current"], 0);
    assert_eq!(first["resources"]["mana"]["maximum"], 101);
    assert_eq!(first["practice"]["xp_earned"], 10.0);
    assert_eq!(
        w.narrative_action("use_skill", "storm", &cast(), 1)
            .unwrap(),
        first
    );
    let before = json!(w.narrative);
    assert!(w
        .narrative_action("use_skill", "again", &cast(), 1)
        .is_err());
    assert_eq!(before, json!(w.narrative));
    w.advance_time(&json!(240), "Pause").unwrap();
    w.narrative = Some(NarrativeState::from_payload(before).unwrap());
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"]["current"],
        50
    );
    w.advance_time(&json!(1440), "Rest").unwrap();
    let full = w.narrative_character_export();
    assert_eq!(full["resources"]["mana"]["current"], 101);
    assert_eq!(full["resources"]["mana"]["maximum"], 101);
}

#[test]
fn mage_sees_effective_mana_without_the_hidden_gift_or_its_growth_modifiers() {
    let mut w = mage(json!([
        {"key":"study","text":"Double XP","xp_multiplier":2},
        {"key":"reserve","text":"Secret gift","readers":[],"mana":{"capacity_multiplier":100,"growth_multiplier":100}}
    ]));
    let result = w
        .narrative_action("use_skill", "storm", &cast(), 1)
        .unwrap();
    assert_eq!(result["resources"]["mana"]["current"], 9900);
    assert_eq!(result["resources"]["mana"]["maximum"], 10100);
    assert_eq!(result["practice"]["xp_earned"], 20.0);
    let sheet = w.player_state_export()["narrative"].clone();
    let mana = &sheet["player_character"]["resources"]["mana"];
    assert_eq!(
        mana,
        &json!({"current":9900,"maximum":10100,"recovery_per_hour":437.5})
    );
    assert_eq!(result["resources"]["mana"]["growth_multiplier"], 100);
    assert!(!sheet.to_string().contains("Secret gift"));
    assert_eq!(&w.narrative_character_export()["resources"]["mana"], mana);
    let spell = json!({"skill":"wind","focus":"control","training_minutes":50,"spell_power":"minor","casts":50,"reason":"Repeated practice"});
    let lesson = w.narrative_action("practice", "drill", &spell, 2).unwrap();
    assert_eq!(lesson["practice"]["xp_earned"], 110.0);
    assert_eq!(lesson["skill_gain"]["rank"], 8);
    assert_eq!(lesson["resources"]["mana"]["maximum"], 10125);
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"]["maximum"],
        10125
    );
}

#[test]
fn mana_tiers_count_only_earned_capacity_and_carry_sub_hundredths_across_saves() {
    let mut w = mage(json!([{"key":"spring","text":"Spring",
        "mana":{"capacity_multiplier":100,"growth_multiplier":2}}]));
    for (i, (casts, hundredths, remainder)) in [
        (4_999, 9_998, 0),
        (1, 10_000, 0),
        (99, 10_099, 0),
        (1, 10_100, 0),
        (9_899, 19_999, 0),
        (1, 20_000, 0),
        (1, 20_000, 2),
        (148, 20_099, 1),
        (1, 20_100, 0),
    ]
    .into_iter()
    .enumerate()
    {
        w.advance_time(&json!(1440), "Rest").unwrap();
        let turn = i as u64 + 1;
        let result = cast_minor(&mut w, casts, turn);
        assert_eq!(result["mana_spent"], casts);
        assert_eq!(result["practice"]["xp_earned"], casts as f64 / 10.0);
        let mana = &result["resources"]["mana"];
        assert_eq!(mana["maximum"], 10_000 + hundredths / 100);
        assert_eq!(mana["growth_hundredths"], hundredths % 100);
        let saved = json!(w.narrative);
        let reserve = &saved["reserves"]["mana"];
        assert_eq!(reserve["growth_hundredths"], hundredths);
        assert_eq!(reserve["growth_remainder"].as_u64().unwrap_or(0), remainder);
        w.narrative = Some(NarrativeState::from_payload(saved.clone()).unwrap());
        assert_eq!(cast_minor(&mut w, casts, turn), result);
        assert_eq!(json!(w.narrative), saved);
    }
}

#[test]
fn growth_remainder_cannot_supply_unearned_capacity_on_reload() {
    let w = mage(json!([]));
    let mut saved = json!(w.narrative);
    saved["reserves"]["mana"]["growth_hundredths"] = json!(20_000);
    saved["reserves"]["mana"]["growth_remainder"] = json!(2);
    assert!(NarrativeState::from_payload(saved.clone()).is_ok());
    saved["reserves"]["mana"]["growth_remainder"] = json!(3);
    assert!(NarrativeState::from_payload(saved).is_err());
}

#[test]
fn legacy_mana_keeps_its_whole_and_fractional_bonus_and_prices_only_new_growth() {
    let mut w = mage(json!([{"key":"spring","text":"Hidden spring","readers":[],
        "mana":{"capacity_multiplier":100,"growth_multiplier":2}}]));
    let mut legacy = json!(w.narrative);
    let reserve = &mut legacy["reserves"]["mana"];
    assert!(reserve.get("growth_remainder").is_none());
    reserve["growth_hundredths"] = json!(15_124_499);
    reserve["ticks"] = json!(161_244 * 480);
    w.narrative = Some(NarrativeState::from_payload(legacy.clone()).unwrap());
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"],
        json!({"current":161244,"maximum":161244,"recovery_per_hour":6735.125})
    );
    assert_eq!(json!(w.narrative), legacy);

    let first = cast_minor(&mut w, 756, 1);
    assert_eq!(first["resources"]["mana"]["maximum"], 161_244);
    let saved = json!(w.narrative);
    assert_eq!(saved["reserves"]["mana"]["growth_remainder"], 1_512);
    assert_eq!(
        w.player_state_export()["narrative"]["player_character"]["resources"]["mana"],
        json!({"current":160488,"maximum":161244,"recovery_per_hour":6735.125})
    );
    w.narrative = Some(NarrativeState::from_payload(saved).unwrap());
    assert_eq!(
        cast_minor(&mut w, 1, 2)["resources"]["mana"]["maximum"],
        161_245
    );
    assert_eq!(
        json!(w.narrative)["reserves"]["mana"]["growth_remainder"],
        1
    );
}

#[test]
fn one_cast_batch_split_training_and_downtime_earn_identical_mana_growth() {
    let new_mage = || {
        mage(json!([{"key":"spring","text":"Spring",
        "mana":{"capacity_multiplier":4,"growth_multiplier":301}}]))
    };
    let mut direct = new_mage();
    let result = cast_minor(&mut direct, 201, 1);
    assert_eq!(result["resources"]["mana"]["maximum"], 701);
    assert_eq!(result["resources"]["mana"]["current"], 199);
    let check_growth = |w: &World| {
        let mana = &json!(w.narrative)["reserves"]["mana"];
        assert_eq!(mana["growth_hundredths"], 30_125);
        assert_eq!(mana["growth_remainder"], 1);
    };
    check_growth(&direct);
    let train = |chunks: u64| {
        let mut w = new_mage();
        let minutes = 201 / chunks;
        for turn in 1..=chunks {
            w.advance_time(&json!(minutes), "Exercise").unwrap();
            let args = json!({"skill":"wind","reason":"Training","focus":"aim",
                "training_minutes":minutes,"spell_power":"minor","casts":minutes});
            w.narrative_action("practice", &turn.to_string(), &args, turn)
                .unwrap();
        }
        check_growth(&w);
        json!(w.narrative)["reserves"].clone()
    };
    assert_eq!(train(1), train(3));

    let mut routine = new_mage();
    let plan = json!({"days":3,"reason":"Training","training":[
        {"skill":"wind","minutes":67,"casts":67,"spell_power":"minor"}]});
    let report = routine.resolve_downtime(&plan, 1).unwrap();
    assert_eq!(report["training"][0]["mana_spent"], 201);
    assert_eq!(report["training"][0]["practice"]["xp_earned"], 221.1);
    assert_eq!(report["resources"]["mana"]["current"], 701);
    assert_eq!(
        routine.resolve_downtime(&plan, 1).unwrap()["replayed"],
        true
    );
    check_growth(&routine);
}

#[test]
fn mana_recovery_rounds_only_the_excess_before_multipliers_and_preserves_ticks() {
    for (maximum, effective) in [(199, 199), (200, 200), (201, 200), (202, 200), (203, 201)] {
        let mut w =
            mage(json!([{"key":"spring","text":"Spring","mana":{"recovery_multiplier":3}}]));
        let mut state = json!(w.narrative);
        state["reserves"]["mana"]["growth_hundredths"] = json!((maximum - 100) * 100);
        state["reserves"]["mana"]["ticks"] = json!(0);
        w.narrative = Some(NarrativeState::from_payload(state).unwrap());
        w.advance_time(&json!(60), "Rest").unwrap();
        let mana = &w.narrative_character_export()["resources"]["mana"];
        assert_eq!(mana["recovery_per_hour"], f64::from(effective * 3) / 8.0);
        assert_eq!(mana["current"], effective * 3 / 8);
        cast_minor(&mut w, 1, 1);
        assert_eq!(
            json!(w.narrative)["reserves"]["mana"]["ticks"],
            effective * 3 * 60 - 480
        );
    }
}

#[test]
fn mana_costs_use_wide_intermediates_and_saturate_at_the_snapshot_limit() {
    let mut w = mage(json!([
        {"key":"gift","text":"Gift","mana":{"growth_multiplier":u32::MAX}},
        {"key":"ring","text":"Ring","mana":{"growth_multiplier":u32::MAX}}
    ]));
    cast_minor(&mut w, 2, 1);
    let mut saved = json!(w.narrative);
    let mana = &mut saved["reserves"]["mana"];
    assert_eq!(mana["growth_hundredths"], 858_993_454_000_u64);
    assert_eq!(mana["growth_remainder"], 50);
    mana["growth_hundredths"] = json!(u64::MAX - 1);
    w.narrative = Some(NarrativeState::from_payload(saved).unwrap());
    cast_minor(&mut w, 1, 2);
    assert_eq!(
        json!(w.narrative)["reserves"]["mana"]["growth_hundredths"],
        u64::MAX
    );
}

#[test]
fn large_stamina_bonuses_keep_linear_growth_full_recovery_and_actual_spend_xp() {
    let mut w = game(json!({
        "name":"Sky","skills":{"fencing":1},"skill_types":{"fencing":"physical"},
        "facts":[{"key":"vigor","text":"Vigor","stamina":{"capacity_multiplier":4,"growth_multiplier":301}}]
    }));
    let args = json!({"skill":"fencing","exertion":"minor","repetitions":201,"reason":"Lunges"});
    let result = w
        .narrative_action("use_skill", "exercise", &args, 1)
        .unwrap();
    assert_eq!(result["practice"]["xp_earned"], 20.1);
    let stamina = &result["resources"]["stamina"];
    assert_eq!(stamina["current"], 199);
    assert_eq!(stamina["maximum"], 1005);
    assert_eq!(stamina["growth_hundredths"], 1);
    assert_eq!(stamina["recovery_per_hour"], 1005.0);
    w.advance_time(&json!(20), "Rest").unwrap();
    assert_eq!(
        w.narrative_character_export()["resources"]["stamina"]["current"],
        534
    );
}

#[test]
fn taught_practice_stacks_with_gifts_without_changing_resource_costs() {
    let mut w = mage(json!([{"key":"study","text":"Double XP","xp_multiplier":2}]));
    let mut spell = json!({"skill":"wind","focus":"aim","training_minutes":5,"spell_power":"minor",
        "casts":3,"reason":"Guided practice","with_teacher":true});
    let taught = w.narrative_action("practice", "guided", &spell, 1).unwrap();
    assert_eq!(taught["mana_spent"], 3);
    assert_eq!(taught["practice"]["xp_earned"], 21.2);
    assert_eq!(taught["practice"]["progress"]["xp_multiplier"], 2);

    spell["with_teacher"] = json!(false);
    spell["training_minutes"] = json!(10);
    spell["reason"] = json!("Solo practice");
    let solo = w.narrative_action("practice", "solo", &spell, 1).unwrap();
    assert_eq!(solo["mana_spent"], 3);
    assert_eq!(solo["practice"]["xp_earned"], 10.6);
    assert_eq!(solo["practice"]["progress"]["xp"], 1.8);
}

#[test]
fn undiscovered_gift_alone_does_not_reveal_mana() {
    let w = game(json!({
        "name":"Sky","skills":{"run":1},"skill_types":{"run":"physical"},
        "facts":[{"key":"reserve","text":"Secret gift","readers":[],"mana":{"capacity_multiplier":2}}]
    }));
    let hero = w.narrative_character_export();
    assert!(hero["resources"].get("mana").is_none());
    assert_eq!(hero["resources"]["stamina"]["current"], 100);
    assert!(!hero.to_string().contains("Secret gift"));
}

#[test]
fn costs_are_atomic_and_fractional_growth_survives_repeated_casts() {
    let mut w = mage(json!([]));
    let args = json!({"skill":"wind","focus":"aim","training_minutes":5,"reason":"Work"});
    for extra in [
        json!({}),
        json!({"spell_power":"minor"}),
        json!({"casts":0,"spell_power":"minor"}),
        json!({"casts":1,"spell_power":"minor","rank":9}),
    ] {
        let mut a = args.clone();
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let before = json!(w.narrative);
        assert!(w.narrative_action("practice", "bad", &a, 1).is_err());
        assert_eq!(json!(w.narrative), before);
    }
    for i in 1..=100 {
        let r = w
            .narrative_action(
                "use_skill",
                &format!("cast-{i}"),
                &json!({"skill":"wind","reason":"Move a leaf","spell_power":"minor"}),
                1,
            )
            .unwrap();
        assert_eq!(r["resources"]["mana"]["maximum"], 100 + i / 100);
    }
    assert_eq!(
        w.narrative_character_export()["skill_progress"]["wind"]["xp"],
        10.0
    );
}

#[test]
fn hybrid_uses_both_reserves_and_each_matching_modifier_once() {
    let mut w = game(
        json!({"name":"Sky","skills":{"ward":4},"skill_types":{"ward":"hybrid"},
        "techniques":[{"name":"Shield","effect":"Ward","school":"ward","unique":true,"spell_power":"standard","exertion":"simple"}],
        "facts":[
            {"key":"injury.arm","text":"Missing hand","applies_to":["ward"],"edge":-5,"portable":true},
            {"key":"fever","text":"Illness","applies_to":["type:physical","str"],"edge":-2,"recovery":"Rest"},
            {"key":"aura","text":"Blessing","applies_to":["type:magical"],"edge":1}
        ]}),
    );
    let mut action = json!({"technique":"Shield","ability":"str","intent":"Hold","approach":"Block","difficulty":"tricky","obstacle":"Stones",
        "training_minutes":10,"focus":"brace","casts":2,"repetitions":40});
    let before = json!(w.narrative);
    assert!(w.narrative_action("resolve", "block", &action, 1).is_err());
    assert_eq!(before, json!(w.narrative));
    action["repetitions"] = json!(2);
    let result = w.narrative_action("resolve", "block", &action, 1).unwrap();
    assert_eq!(result["assessment"]["actor"]["score"], -2);
    assert_eq!(result["mana_spent"], 20);
    assert_eq!(result["stamina_spent"], 6);
    assert_eq!(result["practice"]["xp_earned"], 12.6);
    w.narrative_action(
        "close_fact",
        "cure",
        &json!({"subject":"player","key":"fever","reason":"Recovered"}),
        2,
    )
    .unwrap();
    let r = w.narrative_action("resolve", "next", &action, 2).unwrap();
    assert_eq!(r["assessment"]["actor"]["score"], 0);
    assert_eq!(r["assessment"]["actor"]["training"], 4);
    let stored = w.narrative_character_package();
    assert_eq!(stored["skill_types"]["ward"], "hybrid");
    assert!(stored["facts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["key"] == "injury.arm"));
}

#[test]
fn temporary_item_rates_do_not_reprice_previous_time_or_growth() {
    let mut w = mage(json!([]));
    w.narrative_action("use_skill", "storm", &cast(), 1)
        .unwrap();
    w.advance_time(&json!(120), "Rest").unwrap();
    w.narrative_action("record_fact","ring",&json!({"reason":"Put on ring","fact":{"subject":"player","key":"ring","readers":["player"],"text":"Ring",
        "mana":{"recovery_multiplier":2,"growth_multiplier":5}}}),2).unwrap();
    w.advance_time(&json!(120), "Rest").unwrap();
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"]["current"],
        75
    );
    let r = w
        .narrative_action(
            "use_skill",
            "small",
            &json!({"skill":"wind","spell_power":"standard","casts":2,"reason":"Lift"}),
            3,
        )
        .unwrap();
    assert_eq!(r["resources"]["mana"]["maximum"], 102);
    w.narrative_action(
        "close_fact",
        "remove",
        &json!({"subject":"player","key":"ring","reason":"Unequipped"}),
        4,
    )
    .unwrap();
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"]["maximum"],
        102
    );
}

#[test]
fn a_long_workout_regenerates_between_repetitions_like_short_ones() {
    let run = |chunks: u64| {
        let mut w =
            game(json!({"name":"Sky","skills":{"fencing":1},"skill_types":{"fencing":"physical"}}));
        for turn in 1..=chunks {
            let minutes = 50 / chunks;
            w.advance_time(&json!(minutes), "Exercise").unwrap();
            let args = json!({"skill":"fencing","focus":"lunge","reason":"Training","training_minutes":minutes,"exertion":"simple","repetitions":minutes});
            w.narrative_action("practice", &turn.to_string(), &args, turn)
                .unwrap();
            assert!(w
                .narrative_action("practice", &format!("duplicate-{turn}"), &args, turn)
                .is_err());
        }
        let sheet = w.narrative_character_export();
        assert_eq!(sheet["resources"]["stamina"]["maximum"], 101);
        assert_eq!(sheet["skills"]["fencing"], 3);
        assert_eq!(sheet["skill_progress"]["fencing"]["xp"], 5.0);
        sheet["resources"].clone()
    };
    assert_eq!(run(1), run(5));
}
