use std::sync::Arc;

use gml_world::{
    bestiary::starter_pack, encounters::CreatureInstance, narrative::NarrativeState, World,
};
use serde_json::{json, Value};

fn game(hero: Value) -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    world
        .activate_narrative(&json!({"player_character": hero}))
        .unwrap();
    world
}

fn resolve(world: &mut World, turn: u64, args: &Value) -> Value {
    world
        .narrative_action("resolve", &turn.to_string(), args, turn)
        .unwrap()
}

fn trial(difficulty: &str) -> Value {
    json!({"intent":"Hit the mark","approach":"Thrust between the bars",
        "ability":"dex","skill":"fencing","difficulty":difficulty,"obstacle":"A moving target"})
}

fn duel(actor: &str, opponent: &str) -> Value {
    json!({"intent":"Disarm the opponent","approach":"Catch the blade",
        "actor":actor,"ability":"dex","skill":"fencing",
        "opponent":opponent,"opposition_ability":"dex","opposition_skill":"fencing"})
}

fn assert_hidden(side: &Value) {
    assert!(side["actor"].is_string());
    for key in [
        "ability_score",
        "training",
        "training_bonus",
        "strength_bonus",
        "score",
    ] {
        assert!(side.get(key).is_none(), "{side}");
    }
}

#[test]
fn training_keeps_its_rank_and_advances_the_bonus_every_four_ranks_after_ten() {
    for (rank, bonus) in [
        (0, 0),
        (1, 1),
        (9, 9),
        (10, 10),
        (11, 10),
        (13, 10),
        (14, 11),
        (17, 11),
        (18, 12),
        (50, 20),
        (53, 20),
        (54, 21),
        (69, 24),
        (70, 25),
    ] {
        let mut world = game(json!({"name":"Aron","skills":{"fencing":rank}}));
        let result = resolve(&mut world, 1, &trial("routine"));
        let actor = &result["assessment"]["actor"];
        assert_eq!(actor["training"], rank);
        assert_eq!(actor["training_bonus"], bonus, "rank {rank}");
        assert_eq!(actor["score"], bonus, "rank {rank}");
        assert_eq!(
            world.narrative_character_package()["skills"]["fencing"],
            rank
        );
    }
}

#[test]
fn named_obstacles_keep_existing_scores_and_extend_through_divine() {
    let mut world = game(json!({"name":"Aron","skills":{"fencing":53}}));
    for (turn, (name, resistance)) in [
        ("routine", -2),
        ("tricky", 1),
        ("demanding", 4),
        ("formidable", 7),
        ("legendary", 11),
        ("master", 17),
        ("archmage", 21),
        ("divine", 25),
    ]
    .into_iter()
    .enumerate()
    {
        let result = resolve(&mut world, turn as u64 + 1, &trial(name));
        assert_eq!(result["assessment"]["resistance"], resistance, "{name}");
        assert_eq!(result["assessment"]["margin"], 20 - resistance, "{name}");
    }
}

fn aron_and_guard() -> World {
    let mut world = game(json!({"name":"Aron","abilities":{"dex":14},"skills":{"fencing":53}}));
    let mut card = starter_pack().creatures.remove(1);
    card.strength = 15;
    card.abilities.insert("dex".into(), 20);
    card.skills.insert("fencing".into(), 10);
    card.validate().unwrap();
    let guard = CreatureInstance::from_template(
        "guard",
        "Guard",
        world.encounter_place_id(),
        Arc::new(card),
        true,
    )
    .unwrap();
    world.creatures.insert("guard".into(), guard);
    world
}

#[test]
fn aron_and_a_trained_creature_have_the_same_scores_on_attack_and_defense() {
    let mut world = aron_and_guard();
    let attack = resolve(&mut world, 1, &duel("player", "guard"));
    let defense = resolve(&mut world, 2, &duel("guard", "player"));
    let assessment = &attack["assessment"];
    assert_eq!(assessment["actor"]["training"], 53);
    assert_eq!(assessment["actor"]["stage"], "archmage");
    assert_eq!(assessment["actor"]["training_bonus"], 20);
    assert_eq!(assessment["actor"]["score"], 22);
    assert_eq!(assessment["opposition"]["training_bonus"], 10);
    assert_eq!(assessment["opposition"]["strength_bonus"], 5);
    assert_eq!(assessment["resistance"], 20);
    assert_eq!(attack["outcome"], "partial");
    assert_eq!(defense["assessment"]["actor"]["strength_bonus"], 5);
    assert_eq!(defense["assessment"]["actor"]["score"], 20);
    assert_eq!(defense["assessment"]["opposition"]["training_bonus"], 20);
    assert_eq!(defense["assessment"]["resistance"], 22);
    assert_eq!(defense["outcome"], "setback");

    let player = world.narrative.as_ref().unwrap().player_view(&world);
    for (i, own, other) in [(0, "actor", "opposition"), (1, "opposition", "actor")] {
        let view = &player["history"][i]["assessment"];
        assert_eq!(view[own]["training"], 53);
        assert_eq!(view[own]["training_bonus"], 20);
        assert_hidden(&view[other]);
        assert!(view.get("resistance").is_none());
        assert!(view.get("margin").is_none());
    }
}

#[test]
fn sparring_uses_the_starting_bonus_and_compresses_npc_ranks_in_both_roles() {
    let mut world = game(json!({"name":"Aron","skills":{"fencing":13}}));
    world
        .narrative
        .as_mut()
        .unwrap()
        .add_npc("tutor", &json!({"name":"Tutor","skills":{"fencing":17}}))
        .unwrap();
    world.scene.present_npcs.insert("tutor".into());
    world.scene.presence.insert(
        "tutor".into(),
        serde_json::from_value(json!({"npc_id":"tutor","location":"courtyard"})).unwrap(),
    );
    let mut sparring = duel("player", "tutor");
    sparring["focus"] = json!("Parry");
    sparring["training_minutes"] = json!(90);
    let first = resolve(&mut world, 1, &sparring);
    assert_eq!(first["assessment"]["actor"]["training"], 13);
    assert_eq!(first["assessment"]["actor"]["training_bonus"], 10);
    assert_eq!(first["assessment"]["resistance"], 11);
    assert_eq!(first["outcome"], "setback");
    assert_eq!(first["skill_gain"]["rank"], 14);
    let counter = resolve(&mut world, 2, &duel("tutor", "player"));
    assert_eq!(counter["assessment"]["actor"]["training"], 17);
    assert_eq!(counter["assessment"]["actor"]["training_bonus"], 11);
    assert_eq!(counter["assessment"]["resistance"], 11);
    assert_eq!(counter["outcome"], "stalemate");
}

#[test]
fn solo_training_resolves_at_the_final_bonus_even_when_several_gains_add_nothing() {
    let mut world = game(json!({"name":"Aron","skills":{"fencing":10}}));
    let mut lesson = trial("legendary");
    lesson["focus"] = json!("Timing");
    lesson["training_minutes"] = json!(270);
    let first = resolve(&mut world, 1, &lesson);
    assert_eq!(first["practice"]["xp_earned"], 270.0);
    assert_eq!(first["practice"]["progress"]["xp_per_level"], 90);
    assert_eq!(first["assessment"]["actor"]["training"], 13);
    assert_eq!(first["assessment"]["actor"]["training_bonus"], 10);
    assert_eq!(first["outcome"], "setback");
    lesson["training_minutes"] = json!(90);
    let next = resolve(&mut world, 2, &lesson);
    assert_eq!(next["skill_gain"]["rank"], 14);
    assert_eq!(next["assessment"]["actor"]["training_bonus"], 11);
    assert_eq!(next["outcome"], "stalemate");
}

#[test]
fn combined_school_compresses_only_the_final_effective_rank_and_replays_once() {
    let mut world = game(
        json!({"name":"Aron","skills":{"air magic":53,"earth magic":29},
        "skill_types":{"air magic":"magical","earth magic":"magical"}}),
    );
    let lesson = json!({"intent":"Split a rock","approach":"Direct a bolt","ability":"int",
        "skill":"air magic","combine_with":["earth magic"],"focus":"Aim","training_minutes":150,
        "casts":1,"spell_power":"standard","difficulty":"legendary","obstacle":"Hard granite"});
    let result = resolve(&mut world, 1, &lesson);
    assert_eq!(result["mana_spent"], 10);
    assert_eq!(result["practice"]["xp_earned"], 151.0);
    let progress = &result["practice"]["progress"];
    assert_eq!(progress["rank"], 5);
    assert_eq!(progress["stage"], "basic");
    assert_eq!(progress["effective_rank"], 20);
    assert_eq!(progress["max_spell_power"], "master");
    let actor = &result["assessment"]["actor"];
    assert_eq!(actor["training"], 20);
    assert_eq!(actor["stage"], "advanced");
    assert_eq!(actor["training_bonus"], 12);
    assert_eq!(actor["score"], 12);
    assert_eq!(result["outcome"], "partial");
    let saved = json!(world.narrative);
    world.narrative = Some(NarrativeState::from_payload(saved.clone()).unwrap());
    assert_eq!(resolve(&mut world, 1, &lesson), result);
    assert_eq!(json!(world.narrative), saved);

    let spell = json!({"intent":"Split a rock","approach":"Direct a bolt","ability":"int",
        "skill":"lightning magic","spell_power":"standard","difficulty":"legendary","obstacle":"Hard granite"});
    let cast = resolve(&mut world, 2, &spell);
    assert_eq!(cast["assessment"]["actor"]["training"], 20);
    assert_eq!(cast["assessment"]["actor"]["training_bonus"], 12);
    assert_eq!(cast["assessment"]["actor"]["score"], 12);
}

#[test]
fn a_private_factor_hides_the_bonus_along_with_the_other_numbers() {
    let mut world = game(json!({"name":"Aron","skills":{"fencing":53},
        "facts":[{"key":"curse","text":"Hidden curse","edge":-2,"applies_to":["fencing"],"readers":[]}]}));
    let result = resolve(&mut world, 1, &trial("master"));
    assert_eq!(result["assessment"]["actor"]["training_bonus"], 20);
    assert_eq!(result["assessment"]["actor"]["score"], 18);
    let player = world.narrative.as_ref().unwrap().player_view(&world);
    assert_hidden(&player["history"][0]["assessment"]["actor"]);
    assert!(player["history"][0]["assessment"]
        .get("resistance")
        .is_none());
    assert!(!player.to_string().contains("Hidden curse"));
}

#[test]
fn legacy_scores_and_receipts_survive_without_inventing_a_bonus() {
    let mut world = aron_and_guard();
    let args = duel("player", "guard");
    let mut receipt = resolve(&mut world, 1, &args);
    let mut old = json!(world.narrative);
    let decision = &mut old["history"][0];
    for (stored, shown) in [("actor", "actor"), ("opponent", "opposition")] {
        decision[stored]
            .as_object_mut()
            .unwrap()
            .remove("training_bonus");
        receipt["assessment"][shown]
            .as_object_mut()
            .unwrap()
            .remove("training_bonus");
    }
    decision["actor"]["score"] = json!(55);
    decision["outcome"] = json!("success");
    receipt["assessment"]["actor"]["score"] = json!(55);
    receipt["assessment"]["margin"] = json!(35);
    receipt["outcome"] = json!("success");
    old["receipts"]["1"]["result"] = receipt.clone();
    world.narrative = Some(NarrativeState::from_payload(old.clone()).unwrap());
    assert_eq!(resolve(&mut world, 1, &args), receipt);
    assert_eq!(json!(world.narrative), old);
    let gm = world.narrative.as_ref().unwrap().scene_context(&world);
    assert_eq!(gm["last_decision"]["assessment"], receipt["assessment"]);
    assert_eq!(resolve(&mut world, 2, &args)["outcome"], "partial");
    let player = world.narrative.as_ref().unwrap().player_view(&world);
    let past = &player["history"][0]["assessment"]["actor"];
    assert_eq!(past["score"], 55);
    assert!(past.get("training_bonus").is_none());
    assert_eq!(
        player["history"][1]["assessment"]["actor"]["training_bonus"],
        20
    );
}
