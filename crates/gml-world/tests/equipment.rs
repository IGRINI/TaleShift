use gml_world::{economy::Location, equipment::Slot, World};
use serde_json::{json, Value};

fn world(inventory: Value, equipment: Value) -> World {
    let mut world = World::from_seed_with_dice_seed(&json!({"scene":{"title":"Road"}}), 4);
    world
        .activate_narrative(&json!({"player_character":{
            "name":"Ada","inventory":inventory,"equipment":equipment,"wallet":{"gold":10}
        }}))
        .unwrap();
    world
}

fn equip(world: &mut World, name: &str, slot: &str) -> Value {
    let mut req = json!({"op":"equip","name":name,"request_id":format!("put-{}-{}",name,world.player_character.card_revision)});
    if !slot.is_empty() {
        req["slot"] = json!(slot);
    }
    world.economy_action(&req).unwrap()
}

fn buy(world: &mut World, name: &str, kind: &str, material: &str) -> String {
    let result = world
        .economy_action(&json!({
            "op":"buy","request_id":format!("buy-{name}"),"name":name,
            "spec":{"kind":kind,"material":material}
        }))
        .unwrap();
    result["item"]["id"].as_str().unwrap().to_string()
}

#[test]
fn two_rings_and_an_explicit_swap_preserve_bonuses_and_descriptions() {
    let mut w = world(json!(["Перстень — с чёрным камнем"]), json!([]));
    let sun = buy(&mut w, "Sun", "ring", "steel");
    buy(&mut w, "Moon", "ring", "silver");
    w.economy_action(&json!({"request_id":"rune","op":"enchant","id":sun,"enchantment":"might"}))
        .unwrap();
    equip(&mut w, "Sun", "");
    equip(&mut w, "Moon", "");
    assert_eq!(w.economy.bonuses("str", None).len(), 1);
    let before = w.player_character_export(true);
    assert_eq!(
        before["equipment_slots"],
        json!({"ring_1":"Sun","ring_2":"Moon"})
    );
    let mut req = json!({"op":"equip","name":"перстень","request_id":"swap"});
    assert!(w.economy_action(&req).is_err());
    req["slot"] = json!("head");
    assert!(w.economy_action(&req).is_err());
    req["slot"] = json!("ring_1");
    req["preview"] = json!(true);
    assert_eq!(w.economy_action(&req).unwrap()["stowed"], json!(["Sun"]));
    assert_eq!(w.player_character_export(true), before);
    req["preview"] = json!(false);
    w.economy_action(&req).unwrap();
    assert_eq!(w.economy_action(&req).unwrap()["replayed"], true);
    assert!(w.economy.bonuses("str", None).is_empty());
    assert_eq!(w.economy.items[&sun].location, Location::Inventory);
    assert_eq!(w.player_character.inventory, ["Sun"]);
    assert_eq!(
        w.player_character.equipment,
        ["Moon", "Перстень — с чёрным камнем"]
    );
    assert_eq!(w.player_character.equipment_slots[&Slot::Ring1], "Перстень");
    assert_eq!(w.player_character.equipment_slots[&Slot::Ring2], "Moon");
}

#[test]
fn hand_changes_handle_dual_wield_shields_and_two_handed_weapons() {
    let mut w = world(json!(["Кинжал — из кости"]), json!([]));
    let sword = buy(&mut w, "Steel", "sword", "steel");
    let shield = buy(&mut w, "Oak", "shield", "iron");
    let great = buy(&mut w, "Long", "greatsword", "iron");
    equip(&mut w, "Steel", "");
    equip(&mut w, "кинжал", "");
    assert_eq!(w.player_character.equipment_slots[&Slot::OffHand], "Кинжал");
    assert_eq!(
        equip(&mut w, "Oak", "")["stowed"],
        json!(["Кинжал — из кости"])
    );
    let mut req = json!({"op":"equip","request_id":"big","id":great,"slot":"main_hand"});
    assert!(w.economy_action(&req).is_err());
    req["slot"] = json!("both_hands");
    let result = w.economy_action(&req).unwrap();
    assert_eq!(result["stowed"], json!(["Steel", "Oak"]));
    assert_eq!(result["equipment_slots"], json!({"both_hands":"Long"}));
    for id in [&shield, &sword] {
        assert_eq!(w.economy.items[id].location, Location::Inventory);
    }
    equip(&mut w, "Кинжал", "main_hand");
    assert_eq!(w.economy.items[&great].location, Location::Inventory);
    assert_eq!(w.player_character.equipment, ["Кинжал — из кости"]);
    assert!(w
        .economy_action(&json!({"op":"equip","request_id":"no","name":"Missing","slot":"head"}))
        .is_err());
    assert!(w
        .economy_action(&json!({"op":"equip","request_id":"no","name":"Oak","slot":"main_hand"}))
        .is_err());
}

#[test]
fn change_grip_stows_the_off_hand_once_and_keeps_the_same_item() {
    let mut w = world(json!([]), json!(["Кинжал", "Посох — с резьбой"]));
    let result = equip(&mut w, "Посох", "both_hands");
    assert_eq!(result["stowed"], json!(["Кинжал"]));
    assert_eq!(w.player_character.equipment, ["Посох — с резьбой"]);
    let result = equip(&mut w, "Посох", "main_hand");
    assert_eq!(result["equipment_slots"], json!({"main_hand":"Посох"}));
    assert_eq!(w.player_character.inventory, ["Кинжал"]);
    let before = w.player_character_export(true);
    assert!(w
        .economy_action(&json!({"op":"equip","name":"Посох","slot":"legs","request_id":"bad"}))
        .is_err());
    assert_eq!(before, w.player_character_export(true));
}

#[test]
fn all_armor_slots_are_distinct_and_non_equipment_cannot_be_worn() {
    let mut w = world(json!([]), json!([]));
    for (kind, slot) in [
        ("helmet", "head"),
        ("cuirass", "body"),
        ("greaves", "legs"),
        ("gauntlets", "gloves"),
        ("amulet", "amulet"),
        ("ring", "ring_1"),
        ("sword", "main_hand"),
    ] {
        buy(&mut w, kind, kind, "iron");
        equip(&mut w, kind, slot);
    }
    assert_eq!(w.player_character.equipment_slots.len(), 7);
    buy(&mut w, "ore", "raw", "iron");
    assert!(w
        .economy_action(&json!({"op":"equip","request_id":"no","name":"ore","slot":"body"}))
        .is_err());
    assert_eq!(w.player_character.inventory, ["ore"]);
    assert!(w.player_character_context().contains("equipment_slots"));
    assert_eq!(
        w.narrative_character_package()["equipment_slots"]["legs"],
        "greaves"
    );
}

#[test]
fn legacy_deltas_move_whole_items_without_duplicates_and_reject_mixed_conflicts_atomically() {
    let mut w = world(
        json!(["Новый шлем — бронзовый", "Фонарь"]),
        json!(["Шлем — старый", "Плащ", "Знак дома"]),
    );
    let original = w.player_character_export(true);
    assert_eq!(original["equipment_slots"]["back"], "Плащ");
    assert_eq!(
        w.player_character.worn_appearance()["other"],
        json!(["Знак дома"])
    );
    w.update_player_character_checked(&json!({"equipment_add":["новый шлем"]}), "swap")
        .unwrap();
    assert_eq!(w.player_character.inventory, ["Фонарь", "Шлем — старый"]);
    assert_eq!(
        w.player_character.worn_appearance()["head"],
        "Новый шлем — бронзовый"
    );
    w.update_player_character_checked(
        &json!({"equipment_remove":["Новый шлем"],"inventory_add":["Новый шлем"]}),
        "stow",
    )
    .unwrap();
    assert_eq!(w.player_character.inventory[2], "Новый шлем — бронзовый");
    assert!(!w.player_character.equipment_slots.contains_key(&Slot::Head));
    buy(&mut w, "Crown", "helmet", "iron");
    equip(&mut w, "Crown", "");
    let before = w.player_character_export(true);
    assert!(w
        .update_player_character_checked(&json!({"name":"Other","equipment_add":["Шлем"]}), "bad")
        .is_err());
    assert_eq!(w.player_character_export(true), before);
    assert_eq!(w.narrative_character_export()["name"], "Ada");
    assert_eq!(equip(&mut w, "Шлем", "head")["stowed"], json!(["Crown"]));
}

#[test]
fn legacy_outfits_keep_the_fitted_version_and_separate_plain_shirts_and_trousers() {
    let mut w = world(
        json!(["Кожаный жилет — примерка", "Синяя мантия — готова"]),
        json!([
            "Белая рубаха и чёрные брюки",
            "Кожаный жилет — по фигуре",
            "Синяя мантия — поверх жилета",
            "Бант"
        ]),
    );
    assert!(w.player_character.inventory.is_empty());
    assert_eq!(
        w.player_character.worn_appearance(),
        json!({
            "shirt":"Белая рубаха", "legs":"чёрные брюки", "body":"Кожаный жилет — по фигуре",
            "back":"Синяя мантия — поверх жилета", "other":["Бант"]
        })
    );
    w.reconcile_equipment();
    assert_eq!(w.player_character.equipment.len(), 5);
    w.economy_action(&json!({"op":"unequip","name":"Синяя мантия","request_id":"stow"}))
        .unwrap();
    assert_eq!(
        w.player_character.inventory,
        ["Синяя мантия — поверх жилета"]
    );
    assert_eq!(
        w.player_character.equipment_slots[&Slot::Body],
        "Кожаный жилет"
    );
}

#[test]
fn obsolete_saves_recover_catalog_slots_and_keep_the_displaced_items() {
    let mut w = world(
        json!([]),
        json!(["Ring of ice", "Ring of air", "Ring of fire"]),
    );
    assert_eq!(w.player_character.inventory, ["Ring of fire"]);
    let id = buy(&mut w, "Night", "bow", "ash_wood");
    equip(&mut w, "Night", "");
    let saved = json!(w.economy);
    w.player_character.equipment_slots.clear();
    w.restore_economy(&saved).unwrap();
    assert_eq!(
        w.player_character.equipment_slots[&Slot::BothHands],
        "Night"
    );
    assert_eq!(w.economy.items[&id].location, Location::Equipment);
    let before = w.player_character_export(true);
    w.reconcile_equipment();
    assert_eq!(w.player_character_export(true), before);
}

#[test]
fn explicit_slots_support_named_relics_and_reject_impossible_loadouts() {
    let mut w = world(json!([]), json!([]));
    w.seed_player_character(Some(
        &json!({"inventory":[], "equipment":["Dawn — copper","Dusk"],
        "equipment_slots":{"ring_2":"Dawn","ring_1":"Dusk"}}),
    ));
    assert_eq!(
        w.player_character.worn_appearance()["ring_2"],
        "Dawn — copper"
    );
    w.seed_player_character(Some(&json!({"inventory":["Dawn — copper"], "equipment":[],
        "equipment_slots":{"ring_2":"Dawn"}})));
    assert!(w.player_character.equipment_slots.is_empty());
    assert_eq!(w.player_character.inventory, ["Dawn — copper"]);
    w.seed_player_character(Some(&json!({"inventory":["Dawn — copper"],
        "equipment_slots":{"ring_2":"Dawn"}})));
    assert_eq!(w.player_character.equipment, ["Dawn — copper"]);
    assert!(w.player_character.inventory.is_empty());
    for invalid in [
        json!({"ring_1":"A","ring_2":"a"}),
        json!({"both_hands":"A","off_hand":"B"}),
        json!({"head":"2 gp"}),
        json!({"third_hand":"A"}),
    ] {
        assert!(gml_world::equipment::read_slots(Some(&invalid)).is_err());
    }
}
