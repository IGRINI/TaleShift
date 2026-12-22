use gml_types::ContentLocale;
use gml_world::{wallet::Wallet, World};
use serde_json::json;

#[test]
fn rewards_name_and_inflect_each_coin() {
    let wallet: Wallet = serde_json::from_value(json!({
        "platinum":1, "gold":22, "silver":14, "bronze":5
    }))
    .unwrap();
    assert_eq!(
        wallet.label(ContentLocale::Russian),
        "1 платиновая монета, 22 золотые монеты, 14 серебряных монет, 5 бронзовых монет"
    );
    assert_eq!(
        wallet.label(ContentLocale::English),
        "1 Platinum coin, 22 Gold coins, 14 Silver coins, 5 Bronze coins"
    );
}

#[test]
fn all_tiers_carry_and_make_change() {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    for (count, tier) in [(20, "silver"), (1000, "gold"), (100000, "platinum")] {
        let balance: Wallet = serde_json::from_value(json!({"bronze":count})).unwrap();
        assert_eq!(json!(balance)[tier], 1);
    }
    let credit = json!({"wallet_change":{"receive":{"gold":99,"silver":49,"bronze":20}}});
    let result = world
        .update_player_character_checked(&credit, "Income")
        .unwrap();
    assert_eq!(result["player_character"]["wallet"]["platinum"], 1);
    let purchase = json!({"wallet_change":{"spend":{"bronze":1}}});
    let result = world
        .update_player_character_checked(&purchase, "Fee")
        .unwrap();
    assert_eq!(result["changes"][0]["field"], "wallet");
    assert_eq!(
        result["changes"][0]["after"],
        json!({
            "platinum":0,"gold":99,"silver":49,"bronze":19
        })
    );
}

#[test]
fn invalid_amounts_and_overflow_do_not_apply_partial_patches() {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    let before = world.player_character.clone();
    for amount in [
        json!({"silver":-1}),
        json!({"silver":0.5}),
        json!({"bronze":0}),
        json!({"unknown":1}),
        json!({"gold":u64::MAX}),
        json!([1]),
    ] {
        let fields = json!({"wallet_change":{"receive":amount}, "inventory_add":["Key"]});
        assert!(world.update_player_character_checked(&fields, "").is_err());
    }
    for fields in [
        json!({"inventory_add":["5 gp"]}),
        json!({"wallet":{"gold":5}}),
        json!({"wallet_change":{"receive":{"bronze":5},"spend":{"gold":1}}}),
    ] {
        assert!(world.update_player_character_checked(&fields, "").is_err());
    }
    assert_eq!(world.player_character, before);
}

#[test]
fn collect_exact_coin_amounts_and_preserve_unrelated_items() {
    let seed = json!({
        "player_character":{"inventory":["Кошелёк — 3 медных гроша и 1 золотая монета",
            "1 серебряный луч", "4 gp", "4 gp", "2 золотых кольца","Компас — стоит 20 монет"]},
        "scene":{"items":[{"id":"coins","name":"17 Bronze","portable":true}]}
    });
    let mut world = World::from_seed_with_dice_seed(&seed, 12);
    assert_eq!(
        world.player_character.inventory,
        ["2 золотых кольца", "Компас — стоит 20 монет"]
    );
    assert_eq!(
        world.take_item("coins", "", "").unwrap()["updated"],
        json!(["wallet"])
    );
    assert!(world.take_item("coins", "", "").is_err());
    assert_eq!(
        json!(world.player_character.wallet),
        json!({
            "platinum":0, "gold":9, "silver":2, "bronze":0
        })
    );
}
