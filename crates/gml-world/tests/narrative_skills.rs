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
            &json!({"skill":skill,"focus":focus,"training_minutes":10,"reason":"Completed an exercise"}),
            turn,
        )
        .unwrap()
}

fn check(skill: &str) -> Value {
    json!({"skill":skill,"ability":"int","intent":"Control the current","approach":"Shape the flow",
        "difficulty":"routine","obstacle":"A light crosswind"})
}

#[test]
fn teacher_only_doubles_new_training_minutes_and_never_ordinary_checks() {
    let mut world = game(json!({"name":"Sky"}));
    let solo = train(&mut world, 1, "wind", "control");
    assert_eq!(solo["practice"]["xp_earned"], 10.0);

    let mut lesson = check("wind");
    lesson["difficulty"] = json!("tricky");
    lesson["with_teacher"] = json!(true);
    assert!(world
        .narrative_action("resolve", "check", &lesson, 1)
        .is_err());
    lesson["focus"] = json!("control");
    lesson["training_minutes"] = json!(20);
    let taught = world
        .narrative_action("resolve", "guided", &lesson, 1)
        .unwrap();
    assert_eq!(taught["practice"]["xp_earned"], 20.0);
    assert_eq!(taught["skill_gain"]["rank"], 1);
    assert_eq!(
        world
            .narrative_action("resolve", "guided", &lesson, 1)
            .unwrap(),
        taught
    );
    let mut challenge = check("wind");
    challenge["difficulty"] = json!("tricky");
    let result = world
        .narrative_action("resolve", "ordinary", &challenge, 2)
        .unwrap();
    assert_eq!(result["practice"]["xp_earned"], 10.0);
    assert_eq!(result["practice"]["progress"]["xp"], 10.0);
}

#[test]
fn drills_and_checks_advance_one_school_from_zero_and_retries_do_not_repeat_credit() {
    let mut world = game(json!({"name":"Sky"}));
    let mut check_wind = check("Основы магии воздуха");
    let routine = world
        .narrative_action("resolve", "routine", &check_wind, 1)
        .unwrap();
    assert!(routine.get("practice").is_none());
    check_wind["training_minutes"] = json!(10);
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
        true
    );
    world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
    let gain = train(&mut world, 4, "Магия воздуха", "Дальность");
    assert_eq!(gain["skill_gain"]["rank"], 1);
    assert_eq!(gain["skill_gain"]["turn"], 4);
    assert_eq!(gain["skill_gain"]["day"], world.time_export()["day_number"]);
    assert_eq!(
        gain["skill_gain"]["time"],
        world.time_export()["time_of_day"]
    );
    assert_eq!(gain, train(&mut world, 4, "Магия воздуха", "Дальность"));
    assert_eq!(
        train(&mut world, 4, "магия воздуха", "Подъём")["practice"]["counted"],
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
fn second_stage_at_ten_keeps_the_key_and_training_across_saves_and_hero_transfer() {
    let mut world = game(json!({"name":"Sky","skills":{"fencing":9}}));
    for (i, focus) in ["distance", "parry"].iter().enumerate() {
        train(&mut world, i as u64 + 1, "fencing", focus);
    }
    let mut strike = check("fencing");
    strike["training_minutes"] = json!(10);
    strike["focus"] = json!("riposte");
    let result = world
        .narrative_action("resolve", "duel", &strike, 3)
        .unwrap();
    assert_eq!(result["assessment"]["actor"]["training"], 10);
    assert_eq!(result["assessment"]["actor"]["stage"], "standard");
    assert_eq!(result["skill_gain"]["evolved"], true);
    assert_eq!(result["skill_gain"]["rank"], 10);
    assert_eq!(
        train(&mut world, 4, "fencing", "footwork")["practice"]["counted"],
        true
    );
    assert_eq!(
        world.narrative_character_export()["skill_progress"]["fencing"]["last_gain"]["turn"],
        3
    );
    let mut resumed = game(world.narrative_character_package());
    let sheet = resumed.narrative_character_export();
    assert_eq!(sheet["skills"], json!({"fencing":10}));
    assert_eq!(sheet["skill_progress"]["fencing"]["stage"], "standard");
    assert!(sheet["skill_progress"]["fencing"]
        .get("last_gain")
        .is_none());
    let next = resumed
        .narrative_action("resolve", "next", &check("advanced fencing"), 1)
        .unwrap();
    assert_eq!(next["assessment"]["actor"]["training"], 10);
}

#[test]
fn a_session_resolves_its_end_goal_at_the_final_rank_and_commits_only_that_branch() {
    let mut world = game(json!({"name":"Sky","skills":{"fencing":6}}));
    let mut session = check("fencing");
    session["difficulty"] = json!("demanding");
    session["focus"] = json!("Parry and riposte");
    session["training_minutes"] = json!(30);
    session["stakes"] = json!({
        "success":[{"subject":"player","key":"qualification","text":"Qualified","readers":["player"]}],
        "partial":[{"subject":"player","key":"retry","text":"Retry","readers":["player"]}]
    });
    let mut invalid = session.clone();
    invalid["stakes"]["success"][0]["subject"] = json!("absent");
    let before = json!(world.narrative);
    assert!(world
        .narrative_action("resolve", "lesson", &invalid, 1)
        .is_err());
    assert_eq!(json!(world.narrative), before);
    let result = world
        .narrative_action("resolve", "lesson", &session, 1)
        .unwrap();
    assert_eq!(result["outcome"], "success");
    assert_eq!(result["assessment"]["actor"]["training"], 7);
    assert_eq!(result["assessment"]["margin"], 3);
    assert_eq!(result["practice"]["xp_earned"], 30.0);
    assert_eq!(result["consequences"][0]["key"], "qualification");
    world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
    assert_eq!(
        world
            .narrative_action("resolve", "lesson", &session, 1)
            .unwrap(),
        result
    );
    let sheet = world.narrative_character_export();
    assert_eq!(sheet["facts"].as_array().unwrap().len(), 1);
    assert_eq!(sheet["facts"][0]["key"], "qualification");
    assert_eq!(sheet["skills"]["fencing"], 7);
}

#[test]
fn ordinary_checks_and_opposed_training_still_use_the_starting_rank() {
    let mut world = game(json!({"name":"Sky","skills":{"fencing":6}}));
    train(&mut world, 1, "fencing", "timing");
    train(&mut world, 2, "fencing", "guard");
    let mut attempt = check("fencing");
    attempt["difficulty"] = json!("demanding");
    let single = world
        .narrative_action("resolve", "single", &attempt, 3)
        .unwrap();
    assert_eq!(single["assessment"]["actor"]["training"], 6);
    assert_eq!(single["outcome"], "partial");
    assert_eq!(single["skill_gain"]["rank"], 7);

    world
        .narrative
        .as_mut()
        .unwrap()
        .add_npc("tutor", &json!({"name":"Tutor","skills":{"fencing":5}}))
        .unwrap();
    world.scene.present_npcs.insert("tutor".into());
    world.scene.presence.insert(
        "tutor".into(),
        serde_json::from_value(json!({"npc_id":"tutor","location":"courtyard"})).unwrap(),
    );
    let lesson = json!({"skill":"fencing","intent":"Disarm the tutor","approach":"Counterattack",
        "ability":"dex","opponent":"tutor","opposition_ability":"dex","opposition_skill":"fencing",
        "focus":"Sparring","training_minutes":15,"with_teacher":true});
    let duel = world
        .narrative_action("resolve", "duel", &lesson, 4)
        .unwrap();
    assert_eq!(duel["assessment"]["actor"]["training"], 7);
    assert_eq!(duel["outcome"], "partial");
    assert_eq!(duel["skill_gain"]["rank"], 8);
}

#[test]
fn past_observations_keep_the_rank_at_the_time_in_gm_context_only() {
    let mut world = game(json!({"name":"Sky","skills":{"water magic":3}}));
    let mut trial = check("water magic");
    let mut fact =
        json!({"subject":"player","key":"first_trial","text":"Lifted a drop","readers":["player"]});
    trial["stakes"] = json!({"success":[fact]});
    world
        .narrative_action("resolve", "trial", &trial, 1)
        .unwrap();
    world.narrative_action("practice","study",&json!({
        "skill":"water magic","focus":"Range","training_minutes":3810,"reason":"Extended training"
    }),3).unwrap();
    let saved = json!(world.narrative);
    world.narrative = Some(NarrativeState::from_payload(saved.clone()).unwrap());
    let inspect = world
        .narrative_action("inspect", "", &json!({"subject":"player"}), 4)
        .unwrap();
    assert_eq!(inspect["skill_progress"]["water magic"]["rank"], 30);
    assert_eq!(
        inspect["facts"][0]["skill_at_check"],
        json!({"water magic":3})
    );
    let state = world.narrative.as_ref().unwrap();
    assert_eq!(
        state.scene_facts(&world, "gm")[0]["skill_at_check"],
        json!({"water magic":3})
    );
    assert!(!state
        .player_view(&world)
        .to_string()
        .contains("skill_at_check"));
    assert_eq!(saved, json!(world.narrative));

    fact["text"] = json!("A new observation");
    world
        .narrative_action(
            "record_fact",
            "updated",
            &json!({
                "replaces":"Lifted a drop","fact":fact,"reason":"Updated observation"
            }),
            4,
        )
        .unwrap();
    let updated = world
        .narrative_action("inspect", "", &json!({"subject":"player"}), 4)
        .unwrap();
    assert!(updated["facts"][0].get("skill_at_check").is_none());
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
        json!({"skill":"wind","training_minutes":0,"reason":"study","focus":"aim"}),
        json!({"skill":"wind","training_minutes":-1,"reason":"study","focus":"aim"}),
        json!({"skill":"wind","training_minutes":10,"reason":"study","focus":"aim","rank":9}),
        json!({"skill":"wind","training_minutes":10,"reason":"study","focus":"aim","actor":"teacher"}),
        json!({"skill":"wind","training_minutes":10,"reason":"study","focus":" "}),
        json!({"skill":"wind","training_minutes":10,"reason":" ","focus":"aim"}),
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

fn drill(world: &mut World, turn: u64, minutes: u32) -> Value {
    world
        .narrative_action(
            "practice",
            &format!("lesson-{turn}-{minutes}"),
            &json!({"skill":"study","focus":"repeat","training_minutes":minutes,"reason":"Drill"}),
            turn,
        )
        .unwrap()
}

#[test]
fn minutes_accumulate_across_prompts_saves_and_changing_stage_costs() {
    let mut long = game(json!({"name":"A","skills":{"study":4}}));
    let mut split = game(json!({"name":"A","skills":{"study":4}}));
    let lesson = drill(&mut long, 1, 50);
    assert_eq!(lesson["skill_gain"]["rank"], 5);
    assert_eq!(lesson["practice"]["progress"]["practice_turns"], 2);
    for (i, time) in [3, 7, 10, 10, 10, 10].into_iter().enumerate() {
        drill(&mut split, i as u64 + 1, time);
        split.narrative = Some(NarrativeState::from_payload(json!(split.narrative)).unwrap());
    }
    assert_eq!(
        split.narrative_character_export()["skill_progress"]["study"]["xp"],
        20.0
    );
    assert_eq!(
        split.narrative_character_export()["skills"],
        long.narrative_character_export()["skills"]
    );
    assert_eq!(drill(&mut long, 1, 55)["practice"]["xp_earned"], 5.0);
    let mut legacy = json!(long.narrative);
    legacy["practice"]["study"] = json!({"turns":[2,3],"situations":["old","old2"]});
    long.narrative = Some(NarrativeState::from_payload(legacy).unwrap());
    assert_eq!(drill(&mut long, 4, 10)["skill_gain"]["rank"], 6);
    let mut gift = game(
        json!({"name":"B","skills":{"study":4},"facts":[{"key":"learn","text":"Quick learner","xp_multiplier":2}]}),
    );
    let result = drill(&mut gift, 1, 50);
    assert_eq!(result["skill_gain"]["previous_rank"], 4);
    assert_eq!(result["skill_gain"]["rank"], 7);
    assert_eq!(result["practice"]["progress"]["practice_turns"], 1);
    let mut stages = game(json!({"name":"C","skills":{"study":9}}));
    let result = drill(&mut stages, 1, 30 + 90 + 7);
    assert_eq!(result["skill_gain"]["rank"], 11);
    assert_eq!(result["practice"]["progress"]["xp"], 7.0);
    assert_eq!(result["practice"]["progress"]["xp_per_level"], 90);
    for i in 0..7 {
        let rank = i * 10;
        let mut world = game(json!({"name":"C","skills":{"study":rank}}));
        let cost = 30 * 3u32.pow(i);
        assert_eq!(
            drill(&mut world, 1, cost - 1)["practice"]["progress"]["rank"],
            rank
        );
        assert_eq!(drill(&mut world, 2, 1)["skill_gain"]["rank"], rank + 1);
    }
    assert_eq!(drill(&mut stages, 2, u32::MAX)["skill_gain"]["rank"], 70);
    assert_eq!(drill(&mut stages, 3, 50)["practice"]["counted"], false);
}
