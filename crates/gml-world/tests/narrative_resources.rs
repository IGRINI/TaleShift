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
        &json!({"current":9900,"maximum":10100,"recovery_per_hour":1262.5})
    );
    assert_eq!(result["resources"]["mana"]["growth_multiplier"], 100);
    assert!(!sheet.to_string().contains("Secret gift"));
    assert_eq!(&w.narrative_character_export()["resources"]["mana"], mana);
    let spell = json!({"skill":"wind","focus":"control","training_minutes":50,"spell_power":"minor","casts":50,"reason":"Repeated practice"});
    let lesson = w.narrative_action("practice", "drill", &spell, 2).unwrap();
    assert_eq!(lesson["practice"]["xp_earned"], 110.0);
    assert_eq!(lesson["skill_gain"]["rank"], 8);
    assert_eq!(lesson["resources"]["mana"]["maximum"], 10150);
    assert_eq!(
        w.narrative_character_export()["resources"]["mana"]["maximum"],
        10150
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
