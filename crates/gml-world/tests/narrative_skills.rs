use gml_world::{narrative::NarrativeState, World};
use serde_json::{json, Value};

fn game(hero: Value) -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    world
        .activate_narrative(&json!({"player_character": hero}))
        .unwrap();
    world
}

fn train(world: &mut World, turn: u64, skill: &str, focus: &str) -> Value {
    world
        .narrative_action(
            "practice",
            &format!("{turn}-{skill}-{focus}"),
            &json!({"skill":skill,"focus":focus,"reason":"Completed an exercise"}),
            turn,
        )
        .unwrap()
}

fn check(skill: &str) -> Value {
    json!({"skill":skill,"ability":"int","intent":"Control the current","approach":"Shape the flow",
        "difficulty":"routine","obstacle":"A light crosswind"})
}

#[test]
fn drills_and_checks_advance_one_school_from_zero_and_retries_do_not_repeat_credit() {
    let mut world = game(json!({"name":"Sky"}));
    let mut check_wind = check("Основы магии воздуха");
    let routine = world
        .narrative_action("resolve", "routine", &check_wind, 1)
        .unwrap();
    assert!(routine.get("practice").is_none());
    check_wind["focus"] = json!("Направление");
    let first = world
        .narrative_action("resolve", "start", &check_wind, 2)
        .unwrap();
    assert_eq!(first["practice"]["counted"], true);
    assert_eq!(
        train(&mut world, 2, "магия воздуха", "Точность")["practice"]["counted"],
        false
    );
    assert_eq!(
        train(&mut world, 3, "магия воздуха", " направление ")["practice"]["counted"],
        false
    );
    train(&mut world, 4, "Магия воздуха", "Точность");
    world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
    let gain = train(&mut world, 5, "Магия воздуха", "Дальность");
    assert_eq!(gain["skill_gain"]["rank"], 1);
    assert_eq!(gain["skill_gain"]["turn"], 5);
    assert_eq!(gain["skill_gain"]["day"], world.time_export()["day_number"]);
    assert_eq!(
        gain["skill_gain"]["time"],
        world.time_export()["time_of_day"]
    );
    assert_eq!(gain, train(&mut world, 5, "Магия воздуха", "Дальность"));
    assert_eq!(
        train(&mut world, 5, "магия воздуха", "Подъём")["practice"]["counted"],
        false
    );
    let sheet = world.narrative_character_export();
    assert_eq!(sheet["skills"], json!({"магия воздуха":1}));
    assert_eq!(
        sheet["skill_progress"]["магия воздуха"]["practice_turns"],
        0
    );
    assert_eq!(sheet["techniques"], json!([]));
    let next = world
        .narrative_action("resolve", "next", &check("магия воздуха"), 6)
        .unwrap();
    assert_eq!(next["assessment"]["actor"]["training"], 1);
}

#[test]
fn a_unique_effect_and_legacy_drills_share_the_rating_of_their_school() {
    let mut world = game(
        json!({"name":"Sky","skills":{"огненные чары":2,"фехтование":4},
        "specialties":{"фехтование":"Чувство дистанции"},
        "techniques":[
            {"name":"Яркая искра","school":"Стихийная магия огня","effect":"A flash"},
            {"name":"Выпад","school":"Фехтование","effect":"A lunge","aliases":["Укол"]}
        ]}),
    );
    for (name, key, rating) in [
        ("Яркая искра", "огненные чары", 2),
        ("Основы магии огня", "огненные чары", 2),
        ("Укол", "фехтование", 4),
        ("Чувство дистанции", "фехтование", 4),
    ] {
        let result = world
            .narrative_action("resolve", name, &check(name), 1)
            .unwrap();
        assert_eq!(result["assessment"]["actor"]["skill"], key);
        assert_eq!(result["assessment"]["actor"]["training"], rating);
    }
    let mut lesson = json!({"reason":"Learned a new effect",
        "technique":{"name":"Ember gate","effect":"Step through linked fires","school":"Магия огня"}});
    assert!(world
        .narrative_action("learn_technique", "gate", &lesson, 2)
        .is_err());
    lesson["technique"]["unique"] = json!(true);
    world
        .narrative_action("learn_technique", "gate", &lesson, 2)
        .unwrap();
    train(&mut world, 3, "Яркая искра", "control");
    train(&mut world, 4, "огненные чары", "range");
    train(&mut world, 5, "Ember gate", "precision");
    let mut gate = check("фехтование");
    gate["technique"] = json!("Ember gate");
    assert!(world
        .narrative_action("resolve", "gate-check", &gate, 6)
        .is_err());
    gate.as_object_mut().unwrap().remove("skill");
    let result = world
        .narrative_action("resolve", "gate-check", &gate, 6)
        .unwrap();
    assert_eq!(result["assessment"]["actor"]["training"], 3);
    assert_eq!(
        world.narrative_character_package()["skills"],
        json!({"огненные чары":3,"фехтование":4})
    );
}

#[test]
fn mastery_at_ten_keeps_the_key_and_training_across_saves_and_hero_transfer() {
    let mut world = game(json!({"name":"Sky","skills":{"fencing":9}}));
    for (i, focus) in ["distance", "parry"].iter().enumerate() {
        train(&mut world, i as u64 + 1, "fencing", focus);
    }
    let mut strike = check("fencing");
    strike["focus"] = json!("riposte");
    let result = world
        .narrative_action("resolve", "duel", &strike, 3)
        .unwrap();
    assert_eq!(result["assessment"]["actor"]["training"], 9);
    assert_eq!(result["skill_gain"]["evolved"], true);
    assert_eq!(result["skill_gain"]["rank"], 10);
    assert_eq!(
        train(&mut world, 4, "fencing", "footwork")["practice"]["counted"],
        false
    );
    assert_eq!(
        world.narrative_character_export()["skill_progress"]["fencing"]["last_gain"]["turn"],
        3
    );
    let mut resumed = game(world.narrative_character_package());
    let sheet = resumed.narrative_character_export();
    assert_eq!(sheet["skills"], json!({"fencing":10}));
    assert_eq!(sheet["skill_progress"]["fencing"]["stage"], "advanced");
    assert!(sheet["skill_progress"]["fencing"]
        .get("last_gain")
        .is_none());
    let next = resumed
        .narrative_action("resolve", "next", &check("advanced fencing"), 1)
        .unwrap();
    assert_eq!(next["assessment"]["actor"]["training"], 10);
}

#[test]
fn legacy_foundations_credit_is_preserved_once_and_other_edges_stay_situational() {
    let mut world = game(json!({"name":"Sky","techniques":[
        {"name":"Breeze","school":"Air magic","effect":"Move a leaf"}
    ]}));
    for turn in 1..=3 {
        world
            .narrative_action("resolve", &turn.to_string(), &check("air magic"), turn)
            .unwrap();
    }
    for key in ["wind_foundations", "wind_charm"] {
        world
            .narrative_action(
                "record_fact",
                &format!("gm:4:{key}"),
                &json!({"reason":"Earlier training",
            "fact":{"key":key,"subject":"player","text":key,"edge":1,
                "readers":["player"],"portable":true,"applies_to":["air magic"]}}),
                4,
            )
            .unwrap();
    }
    let mut old = json!(world.narrative);
    old["actors"]["player"]["skills"] = json!({});
    for _ in 0..2 {
        world.narrative = Some(NarrativeState::from_payload(old).unwrap());
        old = json!(world.narrative);
        assert_eq!(old["actors"]["player"]["skills"]["air magic"], 1);
        assert_eq!(old["practice"]["air magic"]["last_gain"]["turn"], 4);
        assert_eq!(old["facts"]["player/wind_foundations"]["edge"], 0);
        assert_eq!(old["facts"]["player/wind_charm"]["edge"], 1);
    }
    let next = world
        .narrative_action("resolve", "next", &check("Breeze"), 5)
        .unwrap();
    assert_eq!(next["assessment"]["actor"]["training"], 1);
    assert_eq!(next["assessment"]["actor"]["score"], 2);
}

#[test]
fn training_rejects_artificial_ranks_and_unearned_changes_atomically() {
    let mut world = game(json!({"name":"Sky"}));
    let before = json!(world.narrative);
    for args in [
        json!({"skill":"wind","reason":"study","focus":"aim","rank":9}),
        json!({"skill":"wind","reason":"study","focus":"aim","actor":"teacher"}),
        json!({"skill":"wind","reason":"study","focus":" "}),
        json!({"skill":"wind","reason":" ","focus":"aim"}),
    ] {
        assert!(world
            .narrative_action("practice", "rejected", &args, 1)
            .is_err());
    }
    assert_eq!(json!(world.narrative), before);
}

#[test]
fn ten_levels_of_check_based_learning_produce_one_evolution_and_no_extra_skills() {
    let mut world = game(json!({"name":"Sky"}));
    for turn in 1..=33 {
        let mut action = check("water magic");
        action["difficulty"] = json!(["tricky", "demanding", "formidable"][turn as usize % 3]);
        let result = world
            .narrative_action("resolve", &turn.to_string(), &action, turn)
            .unwrap();
        let rank = (turn / 3).min(10);
        assert_eq!(result["practice"]["progress"]["rank"], rank);
        if turn <= 30 && turn % 3 == 0 {
            assert_eq!(result["skill_gain"]["rank"], rank);
            assert_eq!(result["skill_gain"]["previous_rank"], rank - 1);
            assert_eq!(result["skill_gain"]["evolved"], rank == 10);
        } else {
            assert!(result.get("skill_gain").is_none());
        }
        world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
    }
    let sheet = world.narrative_character_export();
    assert_eq!(sheet["skills"], json!({"water magic":10}));
    assert_eq!(
        sheet["skill_progress"]["water magic"]["last_gain"]["turn"],
        30
    );
}
