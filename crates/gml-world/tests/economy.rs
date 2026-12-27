use gml_world::{
    bestiary::{starter_pack, CreatureSize, LootQuality},
    economy::{Spec, MATERIALS},
    encounters::CreatureInstance,
    World,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

fn world() -> World {
    let mut w =
        World::from_seed_with_dice_seed(&json!({"scene":{"title":"Road","location_id":"road"}}), 7);
    w.player_character.wallet = serde_json::from_value(json!({"gold":5})).unwrap();
    w
}

fn spawn(w: &mut World, id: &str) {
    let mut card = starter_pack().creatures.remove(0);
    card.image.clear();
    card.size = CreatureSize::Large;
    card.loot_quality = Some(LootQuality::Epic);
    let beast =
        CreatureInstance::from_template(id, id, w.encounter_place_id(), Arc::new(card), true)
            .unwrap();
    w.creatures.insert(id.into(), beast);
}

fn action(w: &mut World, req: Value) -> Value {
    w.economy_action(&req).unwrap()
}

#[test]
fn material_catalog_is_complete_and_units_have_positive_prices() {
    let mut codes = BTreeSet::new();
    assert_eq!(MATERIALS.len(), 100);
    for m in MATERIALS.iter() {
        assert!(codes.insert(&m.code));
        let spec: Spec =
            serde_json::from_value(json!({"material":m.code,"quantity":m.per})).unwrap();
        let value = spec.quote(LootQuality::Common, None, None).unwrap();
        assert_eq!(value.buy_bronze, m.bronze);
        assert!(value.sell_bronze < value.buy_bronze);
    }
    let mut w = world();
    for spec in [
        json!({"material":"steel","kind":"short_sword","wear":"worn"}),
        json!({"material":"ash_wood","kind":"bow","wear":"worn"}),
        json!({"material":"ash_wood","kind":"arrow","quantity":6}),
    ]
    .into_iter()
    .zip([40, 38, 9])
    {
        assert_eq!(
            action(&mut w, json!({"op":"quote","spec":spec.0}))["estimate"]["buy_bronze"],
            spec.1
        );
    }
}

#[test]
fn failed_trades_and_previews_leave_state_unchanged_and_retries_replay() {
    let mut w = world();
    let before = w.player_character.clone();
    for spec in [
        json!({"material":"platinum","kind":"sword"}),
        json!({"material":"steel","kind":"sword","price":1}),
        json!({"material":"steel","kind":"sword","enchantments":["might","light"]}),
        json!({"material":"steel","kind":"sword","enchantments":["light","light"]}),
        json!({"material":"bogus"}),
        json!({"material":"wax","kind":"bow"}),
        json!({"material":"glass","quantity":0}),
    ] {
        assert!(w
            .economy_action(&json!({"op":"buy","spec":spec,"request_id":"bad","name":"X"}))
            .is_err());
    }
    let mut request = json!({"op":"buy","request_id":"get","name":"Sword","spec":{"material":"steel","kind":"sword"},"preview":true});
    assert_eq!(action(&mut w, request.clone())["spent_bronze"], 100);
    assert_eq!(w.player_character, before);
    assert!(w.economy.is_empty());
    request["preview"] = json!(false);
    let bought = action(&mut w, request.clone());
    let saved = json!(w.economy);
    w.restore_economy(&saved).unwrap();
    assert_eq!(action(&mut w, request.clone())["replayed"], true);
    assert_eq!(
        w.player_character.inventory.len(),
        before.inventory.len() + 1
    );
    request["name"] = json!("Another");
    assert!(w.economy_action(&request).is_err());
    assert!(w
        .update_player_character_checked(
            &json!({"inventory_remove":["Sword"],"wallet_change":{"receive":{"gold":12}}}),
            ""
        )
        .is_err());
    let sold = action(
        &mut w,
        json!({"op":"sell","id":bought["item"]["id"],"request_id":"sell"}),
    );
    assert_eq!(sold["received_bronze"], 50);
    assert_eq!(
        sold["wallet"],
        json!({"gold":4,"silver":47,"bronze":10,"platinum":0})
    );
    assert_eq!(w.player_character.inventory, before.inventory);
}

#[test]
fn species_trophy_is_one_persistent_lot_and_consumed_once() {
    let mut w = world();
    spawn(&mut w, "stag");
    let (key, info) = w.trophy_context("stag").unwrap();
    assert!(info.get("image").is_none());
    let plan = json!({"options":[{"material":"hide","name":"Deer hide","details":"Whole","evidence":info["name"],"quantity":1}]});
    w.economy.plans.insert(key, plan.clone());
    assert_eq!(
        w.trophy_proposal("stag", &json!({"options":[]}), &[])
            .unwrap(),
        json!({"items":[]})
    );
    assert_eq!(
        w.trophy_proposal("stag", &plan, &["hide".into()]).unwrap()["items"],
        json!([])
    );
    let mut bad = plan.clone();
    bad["options"][0]["quantity"] = json!(2);
    assert!(w.trophy_proposal("stag", &bad, &[]).is_err());
    bad["options"][0]["evidence"] = json!("invented");
    bad["options"][0]["quantity"] = json!(1);
    assert!(w.trophy_proposal("stag", &bad, &[]).is_err());
    let mut proposal = w.trophy_proposal("stag", &plan, &[]).unwrap();
    proposal["world_drop"] = json!({"rule":"Guaranteed","species_chance_percent":100});
    let settled = w.defeat_creature("stag", &proposal).unwrap();
    let receipt = &settled["loot"]["materials"][0];
    assert_eq!(receipt["quality"], "epic");
    assert_eq!(receipt["source"]["creature_id"], "stag");
    let id = receipt["id"].as_str().unwrap();
    assert!(w.goods_view().as_array().unwrap().is_empty());
    w.take_item(id, "", "").unwrap();
    assert!(w
        .update_player_character_checked(&json!({"inventory":[]}), "")
        .is_err());
    assert_eq!(w.drop_item("Deer hide", "", "").unwrap()["item_id"], id);
    w.take_item(id, "", "").unwrap();
    assert_eq!(w.defeat_creature("stag", &json!({})).unwrap(), settled);
    assert!(w.scene.items.is_empty());
    let req =
        json!({"op":"process","id":id,"name":"Fur","spec":{"material":"fur"},"request_id":"tan"});
    let fur = action(&mut w, req.clone());
    assert_eq!(fur["item"]["spec"]["quantity"], 18750);
    assert_eq!(
        fur["item"]["basis"].as_u64().unwrap(),
        receipt["estimate"]["buy_bronze"].as_u64().unwrap() + fur["spent_bronze"].as_u64().unwrap()
    );
    assert!(w.economy_action(&json!({"request_id":"duplicate","op":"process","id":id,"name":"Fur","spec":{"material":"fur"}})).is_err());
    let cloak = action(
        &mut w,
        json!({"op":"craft","id":fur["item"]["id"],"spec":{"kind":"cloak","material":"fur"},"name":"Cloak","request_id":"sew"}),
    );
    assert_eq!(cloak["item"]["source"], receipt["source"]);
    assert_eq!(cloak["input_consumed"], 18000);
    assert_eq!(
        w.economy.items[fur["item"]["id"].as_str().unwrap()]
            .spec
            .quantity,
        750
    );
}

#[test]
fn consuming_arrows_preserves_the_lot_and_does_not_restore_spent_ammunition() {
    let mut w = world();
    let item = action(
        &mut w,
        json!({"op":"buy","spec":{"kind":"arrow","material":"wood","quantity":5},"name":"Arrows","details":"Black feathers","request_id":"buy"}),
    );
    let id = &item["item"]["id"];
    let shot = json!({"op":"consume","id":id,"request_id":"shoot","quantity":2});
    assert_eq!(action(&mut w, shot.clone())["remaining"], 3);
    assert_eq!(action(&mut w, shot)["replayed"], true);
    assert_eq!(w.player_character.inventory.last().unwrap(), "Arrows — Black feathers");
    assert_eq!(
        w.inventory_for_character_package().last().unwrap(),
        "Arrows × 3 — Black feathers"
    );
    assert_eq!(w.goods_view()[0]["id"], *id);
    assert_eq!(w.goods_view()[0]["spec"]["quantity"], 3);
}

#[test]
fn legacy_ammunition_loads_with_a_stable_name_and_the_saved_count() {
    let mut w = world();
    let lot = action(
        &mut w,
        json!({"op":"buy","spec":{"kind":"arrow","material":"wood","quantity":4},"name":"Arrows","request_id":"buy"}),
    );
    let id = lot["item"]["id"].as_str().unwrap();
    let mut saved = json!(w.economy);
    saved["items"][id]["name"] = json!("Arrows × 4");
    w.player_character.inventory = vec!["Arrows × 4 — Black feathers".into()];
    w.restore_economy(&saved).unwrap();
    assert_eq!(w.player_character.inventory, ["Arrows — Black feathers"]);
    assert_eq!(w.goods_view()[0]["id"], id);
    assert_eq!(w.goods_view()[0]["spec"]["quantity"], 4);
}

#[test]
fn narrative_shots_spend_ammo_on_misses_and_reject_invalid_actions_without_spending() {
    let mut w = world();
    w.activate_narrative(&json!({"player_character":{"name":"Reed","inventory":["Bolts × 3"]}}))
        .unwrap();
    let lot = action(
        &mut w,
        json!({"op":"appraise","name":"Bolts × 3","spec":{"kind":"bolt","material":"wood","quantity":3},"request_id":"register"}),
    );
    let id = &lot["item"]["id"];
    let shot = json!({"ability":"dex","intent":"Hit","approach":"Shoot","difficulty":"legendary",
        "obstacle":"A tiny mark", "ammo":{"id":id,"quantity":2}});
    let mut invalid = shot.clone();
    invalid["ability"] = json!("unknown");
    assert!(w.narrative_action("resolve", "first", &invalid, 1).is_err());
    assert_eq!(w.goods_view()[0]["spec"]["quantity"], 3);

    let result = w.narrative_action("resolve", "first", &shot, 1).unwrap();
    assert_eq!(result["outcome"], "failure");
    assert_eq!(result["ammo"]["remaining"], 1);
    assert_eq!(w.narrative_action("resolve", "first", &shot, 1).unwrap(), result);
    assert!(w.narrative_action("resolve", "too_many", &shot, 2).is_err());
    assert_eq!(w.goods_view()[0]["spec"]["quantity"], 1);

    let mut last = shot;
    last["ammo"] = json!({"id":id});
    assert_eq!(w.narrative_action("resolve", "last", &last, 2).unwrap()["ammo"]["remaining"], 0);
    assert!(w.player_character.inventory.is_empty());
    assert_eq!(w.goods_view(), json!([]));
    assert!(w.narrative_action("resolve", "empty", &last, 3).is_err());
}

#[test]
fn equipment_only_gives_its_bonus_while_equipped() {
    let mut w = world();
    w.activate_narrative(&json!({"player_character":{"name":"Reed"}}))
        .unwrap();
    w.player_character.wallet = serde_json::from_value(json!({"gold":5})).unwrap();
    let item = action(
        &mut w,
        json!({"op":"buy","request_id":"s","name":"Blade","spec":{"material":"steel","kind":"sword"}}),
    );
    let id = &item["item"]["id"];
    let result = action(
        &mut w,
        json!({"op":"enchant","id":id,"request_id":"rune","enchantment":"might"}),
    );
    assert_eq!(result["spent_bronze"], 640);
    let check = json!({"ability":"str","intent":"Move","approach":"Lift","difficulty":"tricky","obstacle":"Beam"});
    let first = w.narrative_action("resolve", "before", &check, 1).unwrap();
    action(&mut w, json!({"op":"equip","id":id,"request_id":"wear"}));
    let boosted = w.narrative_action("resolve", "boost", &check, 2).unwrap();
    action(
        &mut w,
        json!({"op":"unequip","id":id,"request_id":"remove"}),
    );
    let last = w.narrative_action("resolve", "after", &check, 3).unwrap();
    let score = |r: &Value| r["assessment"]["actor"]["score"].as_i64().unwrap();
    assert_eq!(score(&boosted), score(&first) + 1);
    assert_eq!(score(&first), score(&last));
    assert_eq!(w.player_character_export(true)["goods"][0]["id"], *id);
}
