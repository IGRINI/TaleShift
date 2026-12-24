use gml_world::{
    narrative::{validate_sheet, NarrativeState},
    World,
};
use serde_json::{json, Value};

fn mage(skills: Value) -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    let kinds: Value = skills
        .as_object()
        .unwrap()
        .keys()
        .map(|k| (k.clone(), json!("magical")))
        .collect();
    world
        .activate_narrative(
            &json!({"player_character":{"name":"Mage","skills":skills,"skill_types":kinds}}),
        )
        .unwrap();
    world
}

fn cast(first: &str, rest: &[&str]) -> Value {
    json!({"skill":first,"combine_with":rest,"spell_power":"minor","reason":"Fuse spells"})
}

fn lightning() -> Value {
    cast("air magic", &["earth magic"])
}

#[test]
fn each_elemental_pair_has_a_distinct_result_in_either_order() {
    let mut world = mage(json!({"earth magic":2,"air magic":3,"water magic":4,"fire magic":5}));
    for (a, b, school) in [
        ("water", "air", "ice magic"),
        ("earth", "fire", "lava magic"),
        ("fire", "water", "steam magic"),
        ("water", "earth", "plant magic"),
        ("air", "fire", "plasma magic"),
        ("air", "earth", "lightning magic"),
    ] {
        for (first, second) in [(a, b), (b, a)] {
            let result = world
                .narrative_action(
                    "use_skill",
                    &format!("{first}-{second}"),
                    &cast(first, &[second]),
                    1,
                )
                .unwrap();
            assert_eq!(result["practice"]["skill"], school);
        }
    }
}

#[test]
fn light_is_an_independent_parent_and_each_fusion_requires_a_trained_partner() {
    let mut world = mage(json!({"light magic":1}));
    let shine = json!({"skill":"свет","spell_power":"minor","reason":"Light the room"});
    let result = world
        .narrative_action("use_skill", "lamp", &shine, 1)
        .unwrap();
    assert_eq!(result["practice"]["skill"], "light magic");
    assert!(result["practice"]["progress"].get("parents").is_none());
    let eclipse = cast("light", &["dark magic"]);
    assert!(world
        .narrative_action("use_skill", "early", &eclipse, 1)
        .is_err());
    let mut world = mage(json!({"магия света":1,"магия воды":30,"магия воздуха":53,
        "огненные чары":44,"магия земли":29,"пространственная магия":24}));
    assert!(world
        .narrative_action("use_skill", "early", &eclipse, 1)
        .is_err());
    let dark = json!({"skill":"огненные чары","combine_with":["air","water","earth"],
        "focus":"Shadow","reason":"Combine the elements","training_minutes":30,"casts":1,"spell_power":"minor"});
    world
        .narrative_action("practice", "dark", &dark, 2)
        .unwrap();
    for (other, school) in [
        ("space", "магия иллюзий"),
        ("water", "магия исцеления"),
        ("fire", "магия солнца"),
        ("earth", "магия кристаллов"),
        ("air", "магия преломления"),
        ("dark magic", "магия затмения"),
    ] {
        let direct = json!({"skill":school,"skill_type":"magical"});
        assert!(world
            .narrative_action("classify_skill", "blocked", &direct, 3)
            .is_err());
        let first = world
            .narrative_action("use_skill", school, &cast("light", &[other]), 3)
            .unwrap();
        assert_eq!(first["practice"]["skill"], school);
        assert_eq!(first["practice"]["discovered"], true);
        assert_eq!(first["practice"]["progress"]["effective_rank"], 2);
        let repeat = world
            .narrative_action("use_skill", other, &cast(other, &["светлая магия"]), 4)
            .unwrap();
        assert_eq!(repeat["practice"]["progress"]["xp"], 0.2);
        assert!(repeat["practice"].get("discovered").is_none());
    }
    assert_eq!(
        world.narrative_character_export()["skills"]["магия света"],
        1
    );
}

#[test]
fn separate_lessons_never_unlock_a_school_or_bypass_its_discovery() {
    let mut world = mage(json!({"earth magic":10,"air magic":20}));
    for key in ["earth magic", "air magic"] {
        world
            .narrative_action(
                "use_skill",
                key,
                &json!({"skill":key,"spell_power":"minor","reason":"warm up"}),
                1,
            )
            .unwrap();
    }
    let before = json!(world.narrative);
    for (op, args) in [
        (
            "classify_skill",
            json!({"skill":"Магия молний","skill_type":"magical"}),
        ),
        (
            "use_skill",
            json!({"skill":"lightning magic","spell_power":"minor","reason":"direct"}),
        ),
        (
            "practice",
            json!({"skill":"lightning","focus":"flash","training_minutes":30,"reason":"direct"}),
        ),
        (
            "resolve",
            json!({"skill":"lightning magic","ability":"int","intent":"Strike","approach":"flash","difficulty":"tricky","obstacle":"distance"}),
        ),
        (
            "learn_technique",
            json!({"technique":{"school":"lightning magic","unique":true,"name":"Flash","effect":"a flash"},"reason":"direct"}),
        ),
        (
            "learn_technique",
            json!({"technique":{"school":"air magic","unique":true,"name":"Flash","aliases":["lightning_magic"],"effect":"a flash"},"reason":"direct"}),
        ),
        ("use_skill", cast("air magic", &["air magic"])),
        (
            "use_skill",
            cast("air magic", &["earth magic", "air magic"]),
        ),
        ("use_skill", cast("air magic", &["space magic"])),
    ] {
        assert!(
            world.narrative_action(op, "blocked", &args, 1).is_err(),
            "{args}"
        );
        assert_eq!(json!(world.narrative), before);
    }
    assert!(world.resolve_downtime(&json!({"days":2,"reason":"direct","training":[{"skill":"lightning magic","skill_type":"magical","minutes":30,"casts":1,"spell_power":"minor"}]}),2).is_err());
    assert_eq!(json!(world.narrative), before);
}

#[test]
fn first_cast_is_atomic_and_repeated_blends_and_direct_use_share_xp() {
    let mut world = mage(json!({"магия воздуха":53,"магия земли":29}));
    let before = json!(world.narrative);
    let mut spell = lightning();
    spell["spell_power"] = json!("master");
    assert!(world
        .narrative_action("use_skill", "bolt", &spell, 1)
        .unwrap_err()
        .contains("major"));
    spell["spell_power"] = json!("major");
    spell["casts"] = json!(4);
    assert!(world
        .narrative_action("use_skill", "bolt", &spell, 1)
        .unwrap_err()
        .contains("mana"));
    assert!(world
        .narrative_action("resolve", "bolt", &lightning(), 1)
        .is_err());
    assert_eq!(json!(world.narrative), before);
    spell["casts"] = json!(1);
    let first = world
        .narrative_action("use_skill", "bolt", &spell, 1)
        .unwrap();
    assert_eq!(first["practice"]["discovered"], true);
    assert_eq!(first["practice"]["skill"], "магия молнии");
    assert_eq!(first["practice"]["progress"]["effective_rank"], 17);
    assert_eq!(first["practice"]["progress"]["rank"], 0);
    assert_eq!(first["practice"]["xp_earned"], 3.0);
    assert_eq!(first["mana_spent"], 30);
    assert_eq!(
        world
            .narrative_action("use_skill", "bolt", &spell, 1)
            .unwrap(),
        first
    );
    world.narrative = Some(NarrativeState::from_payload(json!(world.narrative)).unwrap());
    let again = world
        .narrative_action(
            "use_skill",
            "reverse",
            &cast("земля", &["Воздушная магия"]),
            2,
        )
        .unwrap();
    assert!(again["practice"].get("discovered").is_none());
    assert_eq!(again["practice"]["progress"]["xp"], 3.1);
    let direct=world.narrative_action("practice","direct",&json!({"skill":"lightning magic","spell_power":"minor","casts":1,"training_minutes":27,"focus":"bolt","reason":"repeat"}),3).unwrap();
    assert_eq!(direct["skill_gain"]["rank"], 1);
    assert_eq!(direct["practice"]["progress"]["effective_rank"], 18);
    assert_eq!(direct["practice"]["progress"]["xp"], 0.2);
    assert_eq!(
        world.narrative_character_export()["skills"],
        json!({"магия воздуха":53,"магия земли":29,"магия молнии":1})
    );
}

#[test]
fn darkness_must_itself_be_trained_before_blood_and_keeps_its_own_dependencies() {
    let mut world =
        mage(json!({"огненные чары":44,"магия земли":29,"магия воздуха":53,"магия воды":30}));
    let blood = cast("магия воды", &["тёмная магия"]);
    assert!(world
        .narrative_action("use_skill", "blood", &blood, 1)
        .is_err());
    let dark = cast("магия воды", &["огонь", "air magic", "earth magic"]);
    world
        .narrative_action("use_skill", "dark", &dark, 1)
        .unwrap();
    assert!(world
        .narrative_action("use_skill", "blood", &blood, 1)
        .is_err());
    let mut lesson = dark;
    lesson["focus"] = json!("Eclipse");
    lesson["training_minutes"] = json!(30);
    lesson["casts"] = json!(1);
    world
        .narrative_action("practice", "lesson", &lesson, 2)
        .unwrap();
    let result = world
        .narrative_action("use_skill", "blood", &blood, 3)
        .unwrap();
    assert_eq!(result["practice"]["skill"], "магия крови");
    let row = &result["practice"]["progress"];
    assert_eq!(row["parents"][1]["rank"], 17);
    assert_eq!(row["effective_rank"], 10);
    let mut old = json!(world.narrative);
    old["actors"]["player"]["skills"]["магия земли"] = json!(0);
    world.narrative = Some(NarrativeState::from_payload(old).unwrap());
    assert!(
        world.narrative_character_export()["skill_progress"]["магия крови"]["effective_rank"]
            .is_null()
    );
    let direct = json!({"skill":"blood magic","reason":"test","spell_power":"minor"});
    assert!(world
        .narrative_action("use_skill", "blocked", &direct, 4)
        .unwrap_err()
        .contains("земли"));
    assert!(validate_sheet(
        &json!({"name":"Mage","skills":{"blood magic":9,"dark magic":8,"water magic":30}})
    )
    .is_err());
}

#[test]
fn trained_spells_can_blend_and_gravity_checks_track_the_weakest_parent() {
    let mut world = mage(json!({"пространственная магия":24,"магия земли":29}));
    world.narrative_action("learn_technique","learn",&json!({"technique":{"school":"пространственная магия","name":"Shift","aliases":["Fold"],"effect":"Move an object","unique":true,"spell_power":"simple"},"reason":"learned"}),1).unwrap();
    let lesson = json!({"skill":"Fold","combine_with":["магия земли"],"intent":"Lift a rock","approach":"Bend space","ability":"int","difficulty":"demanding","obstacle":"weight","spell_power":"standard","casts":1,"focus":"lift","training_minutes":60});
    let result = world
        .narrative_action("resolve", "lift", &lesson, 2)
        .unwrap();
    assert_eq!(result["practice"]["skill"], "магия гравитации");
    assert_eq!(result["practice"]["progress"]["rank"], 2);
    assert_eq!(result["assessment"]["actor"]["training"], 13);
    assert_eq!(result["mana_spent"], 10);
    let mut old = json!(world.narrative);
    old["actors"]["player"]["skills"]["пространственная магия"] = json!(1);
    world.narrative = Some(NarrativeState::from_payload(old).unwrap());
    let row = &world.narrative_character_export()["skill_progress"]["магия гравитации"];
    assert_eq!(row["effective_rank"], 2);
    assert_eq!(row["max_spell_power"], "simple");
}

#[test]
fn repeated_downtime_credits_one_school_and_replays_once() {
    let mut world = mage(json!({"earth magic":1,"air magic":1}));
    let plan = json!({"days":3,"reason":"blending","training":[{"skill":"earth magic","combine_with":["air magic"],"minutes":10,"casts":2,"spell_power":"minor"}]});
    let result = world.resolve_downtime(&plan, 1).unwrap();
    let row = &result["training"][0];
    assert_eq!(row["practice"]["discovered"], true);
    assert_eq!(row["practice"]["skill"], "lightning magic");
    assert_eq!(row["practice"]["progress"]["rank"], 1);
    assert_eq!(row["practice"]["xp_earned"], 30.6);
    assert_eq!(row["mana_spent"], 6);
    let after = json!(world.narrative);
    assert_eq!(world.resolve_downtime(&plan, 1).unwrap()["replayed"], true);
    assert_eq!(json!(world.narrative), after);
}
