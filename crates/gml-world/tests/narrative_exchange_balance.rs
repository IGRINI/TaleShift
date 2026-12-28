use std::sync::Arc;

use gml_world::{
    bestiary::starter_pack, economy::Location, encounters::CreatureInstance,
    narrative::NarrativeState, World,
};
use serde_json::{json, Value};

fn cavern() -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 11);
    world.scene.location_id = "cavern".into();
    world.activate_narrative(&json!({"player_character":{
        "name":"Pilot","abilities":{"int":12},
        "skills":{"air magic":53},"skill_types":{"air magic":"magical"},
        "facts":[
            {"key":"gift","text":"Reserve","mana":{"capacity_multiplier":100,"growth_multiplier":2}},
            {"key":"focus","text":"Precision","edge":1,"applies_to":["air magic"],"readers":["player"]}
        ]
    }})).unwrap();
    let mut card = starter_pack().creatures.remove(2);
    card.id = "obsidian_plate_archdragon".into();
    card.creature_type = Some("dragon".into());
    card.strength = 10;
    card.aggression = 2;
    card.initiative = 1;
    card.abilities.insert("con".into(), 30);
    card.skills.insert("athletics".into(), 10);
    world.creatures.insert(
        "slate".into(),
        CreatureInstance::from_template(
            "slate",
            "Slate",
            world.encounter_place_id(),
            Arc::new(card),
            true,
        )
        .unwrap(),
    );
    for (kind, material) in [("staff", "wood"), ("leather_armor", "leather")] {
        world.economy.items.insert(
            kind.into(),
            serde_json::from_value(json!({
                "name":kind,"spec":{"kind":kind,"material":material},
                "location":"equipment","quality":"common"
            }))
            .unwrap(),
        );
    }
    world
}

fn attack(effect: &str) -> Value {
    json!({"exchange":"attack","effect":effect,"skill":"air magic","ability":"int",
        "intent":"Crack the armor","approach":"Shape pressure waves",
        "opponent":"slate","opposition_ability":"con","opposition_skill":"athletics",
        "casts":1,"spell_power":"major"})
}

fn defend() -> Value {
    json!({"exchange":"defend","effect":"physical","actor":"slate","opponent":"player",
        "intent":"Sweep the ledge","approach":"Strike with a wing",
        "ability":"str","skill":"athletics","opposition_ability":"int",
        "opposition_skill":"air magic","spell_power":"major",
        "stakes":{"success":[{"subject":"player","key":"injury.arm","text":"A cut","readers":["player"]}]}})
}

fn reject(world: &mut World, request: &Value, turn: u64) {
    let before = json!(&world.narrative);
    assert!(world
        .narrative_action("resolve", &format!("try-{turn}"), request, turn)
        .is_err());
    assert_eq!(json!(&world.narrative), before);
}

#[test]
fn the_same_maneuver_has_to_fit_focus_and_the_creature_can_answer_it() {
    let mut w = cavern();
    let shield = json!({"skill":"air magic","reason":"Raise a shield","spell_power":"master",
        "concentration":[{"kind":"shield","name":"Ward","sustain":true}]});
    w.narrative_action("use_skill", "ward", &shield, 1).unwrap();
    let mut volley = attack("air");
    volley["casts"] = json!(120);
    volley["concentration"] = json!([{"kind":"combat_teleport"}]);
    reject(&mut w, &volley, 2);
    volley.as_object_mut().unwrap().remove("concentration");
    let shot = w.narrative_action("resolve", "try-2", &volley, 2).unwrap();
    assert_eq!(shot["assessment"]["actor"]["score"], 23);
    assert_eq!(shot["assessment"]["defense"]["bonus"], 8);
    assert_eq!(shot["assessment"]["resistance"], 28);
    assert_eq!(shot["outcome"], "failure");
    assert_eq!(shot["mana_spent"], 3600);
    assert_eq!(shot["concentration_cost"], 2);
    assert_eq!(shot["concentration"]["used"], 1);
    assert_eq!(shot["exchange"]["player_at_risk"], true);
    let status = w.narrative.as_ref().unwrap().player_view(&w);
    assert!(status["history"][0]["approach"].is_null());
    assert!(status["history"][0]["assessment"]["opposition"]
        .get("score")
        .is_none());
    assert!(status["history"][0]["assessment"].get("defense").is_none());
    assert!(w
        .resolve_downtime(&json!({"days":1,"reason":"Skip battle"}), 3)
        .is_err());
    reject(&mut w, &attack("vibration"), 3);
    w.narrative = Some(NarrativeState::from_payload(json!(&w.narrative)).unwrap());
    assert_eq!(
        w.narrative_action("resolve", "try-2", &volley, 2).unwrap(),
        shot
    );
    let mut counter = defend();
    counter.as_object_mut().unwrap().remove("spell_power");
    reject(&mut w, &counter, 3);
    counter["spell_power"] = json!("major");
    counter["concentration"] = json!([{"kind":"hold","name":"Wing bind","sustain":true}]);
    let defense = w.narrative_action("resolve", "wing", &counter, 3).unwrap();
    assert_eq!(defense["outcome"], "failure");
    assert_eq!(defense["practice"]["skill"], "air magic");
    assert_eq!(defense["mana_spent"], 30);
    assert_eq!(defense["concentration"]["used"], 2);
    assert_eq!(defense["exchange"]["can_finish"], true);
    assert_eq!(
        w.narrative_action("resolve", "wing", &counter, 3).unwrap(),
        defense
    );
    assert!(w.narrative_character_package()["skills"]
        .get("athletics")
        .is_none());
    assert!(w
        .narrative_character_package()
        .get("concentration")
        .is_none());
    let mut finish = attack("vibration");
    finish["stakes"] = json!({"success":[{"subject":"slate","key":"taken_out","text":"Down"}]});
    let win = w
        .narrative_action("resolve", "resonate", &finish, 4)
        .unwrap();
    assert_eq!(win["assessment"]["opening_bonus"], 3);
    assert!(w.narrative.as_ref().unwrap().is_taken_out("slate"));
    assert_eq!(win["exchange"]["phase"], "ended");
    assert!(w
        .resolve_downtime(&json!({"days":1,"reason":"Rest"}), 5)
        .is_ok());
    assert_eq!(
        w.narrative.as_ref().unwrap().concentration_view("player")["used"],
        0
    );
}

#[test]
fn a_real_weakness_and_the_equipped_weapon_can_decide_the_first_strike() {
    let mut w = cavern();
    let mut lethal = attack("air");
    lethal["stakes"] =
        json!({"success":[{"subject":"slate","key":"condition.taken_out","text":"Down"}]});
    reject(&mut w, &lethal, 1);
    lethal["effect"] = json!("vibration");
    let mut unarmed = cavern();
    unarmed.economy.items.get_mut("staff").unwrap().location = Location::Inventory;
    let close = unarmed
        .narrative_action("resolve", "hit", &lethal, 1)
        .unwrap();
    assert_eq!(close["assessment"]["margin"], 2);
    assert_eq!(close["outcome"], "partial");
    assert!(!unarmed.narrative.as_ref().unwrap().is_taken_out("slate"));
    let precise = w.narrative_action("resolve", "hit", &lethal, 1).unwrap();
    assert_eq!(precise["assessment"]["margin"], 3);
    assert_eq!(precise["outcome"], "success");
    assert!(w.narrative.as_ref().unwrap().is_taken_out("slate"));
}

#[test]
fn armor_applies_to_the_actual_physical_defense_only() {
    for (effect, score) in [("physical", 1), ("suffocation", 0)] {
        let mut w = cavern();
        w.narrative_action("resolve", "bait", &attack("air"), 1)
            .unwrap();
        let mut response = defend();
        response["effect"] = json!(effect);
        response["opposition_ability"] = json!("con");
        for key in ["opposition_skill", "spell_power"] {
            response.as_object_mut().unwrap().remove(key);
        }
        let result = w
            .narrative_action("resolve", "answer", &response, 2)
            .unwrap();
        assert_eq!(result["assessment"]["resistance"], score);
        assert!(result.get("practice").is_none());
    }
}
