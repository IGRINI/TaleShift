use super::*;
use gml_world::{bestiary::starter_pack, encounters::CreatureInstance};

#[test]
fn reply_in_new_chat_rewinds_the_kill_and_only_inherits_earlier_loot() {
    let (store, _dir) = temp_store();
    let guest = "hunt";
    let source = store
        .create_chat(guest, None, None, 0, None, None, true)
        .unwrap();
    let mut runtime = store.load_chat(guest, &source).unwrap();
    let world = &mut runtime.session.world;
    *world = World::from_seed_with_dice_seed(&json!({}), 42);
    let mut card = starter_pack().creatures.remove(0);
    card.image.clear();
    card.loot_type = Some(gml_world::bestiary::LootType::NaturalTrophy);
    let card = Arc::new(card);
    let place = world.encounter_place_id().to_owned();
    for id in ["first", "second"] {
        let creature = CreatureInstance::from_template(id, id, &place, card.clone(), true).unwrap();
        world.creatures.insert(id.into(), creature);
    }
    let proposal = json!({"world_drop":{"rule":"Always drops","species_chance_percent":100},
        "items":[{"name":"Pelt","details":"Whole","hide":true,"material":"hide"}]});
    let first = world.defeat_creature("first", &proposal).unwrap();
    world.take_item("loot_first_1", "", "pack").unwrap();
    store.save_owned(runtime).unwrap();
    commit_test_turn(&store, guest, &source, 1);
    let mut runtime = store.load_chat(guest, &source).unwrap();
    let cp = TurnCheckpoint::capture(&runtime, 2, "hunt", "finish").unwrap();
    runtime
        .session
        .world
        .defeat_creature("second", &proposal)
        .unwrap();
    runtime
        .session
        .world
        .take_item("loot_second_1", "", "pack")
        .unwrap();
    runtime.turn_count = 2;
    runtime.session.turn = 2;
    store.save_owned_with_checkpoint(runtime, cp).unwrap();
    let mut fork = store
        .prepare_history_turn(guest, &source, 2, HistoryTurnKind::Branch { title: None })
        .unwrap();
    let world = &mut fork.runtime.session.world;
    assert_eq!(world.loot_branch.as_ref(), Some(&fork.runtime.chat_id));
    assert_eq!(world.dice_seed, 42);
    assert_eq!(world.defeat_creature("first", &proposal).unwrap(), first);
    assert!(world
        .scene
        .items
        .iter()
        .all(|i| !i.item_id.starts_with("loot_")));
    assert!(world.present_creature("second").is_some());
    assert_eq!(world.economy.held().count(), 1);
    assert!(!world.economy.items.contains_key("loot_second_1"));
    let branch = finish_prepared_history_turn(&store, fork, 2, "fork", "wait");
    for turn in [2, 1] {
        store.rewind_chat_to_turn(guest, &branch, turn).unwrap();
        let runtime = store.load_chat(guest, &branch).unwrap();
        assert_eq!(runtime.session.world.loot_branch.as_ref(), Some(&branch));
        assert!(runtime.session.world.present_creature("second").is_some());
    }
    let original = store.load_chat(guest, &source).unwrap().session.world;
    assert!(original.loot_branch.is_none());
    assert_eq!(original.economy.held().count(), 2);
}
