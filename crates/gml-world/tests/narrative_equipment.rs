use gml_world::{
    bestiary::LootQuality,
    economy::{catalog, Economy, GearCheck, GearRole, Good, Grade, Location, Spec, Wear, RECIPES},
    World,
};
use serde_json::json;

fn equipped(kind: &str, material: &str) -> Good {
    Good {
        name: kind.to_owned(),
        spec: serde_json::from_value(json!({"kind":kind,"material":material})).unwrap(),
        quality: LootQuality::Common,
        source: None,
        location: Location::Equipment,
        basis: None,
    }
}

fn loadout(items: impl IntoIterator<Item = Good>) -> Economy {
    let mut economy = Economy::default();
    for (index, item) in items.into_iter().enumerate() {
        item.estimate().unwrap();
        economy.items.insert(format!("good_{index}"), item);
    }
    economy
}

fn check<'a>(
    ability: &'a str,
    skill: Option<&'a str>,
    skill_type: Option<&'a str>,
) -> GearCheck<'a> {
    GearCheck {
        ability,
        skill,
        skill_type,
        role: GearRole::Action,
    }
}

fn edge(gear: &Economy, context: GearCheck<'_>) -> i16 {
    gear.check_bonuses(context)
        .iter()
        .map(|(_, _, amount)| amount)
        .sum()
}

#[test]
fn staff_uses_the_school_category_in_either_role_and_never_counts_a_hybrid_twice() {
    let staff = loadout([equipped("staff", "ash_wood")]);
    for role in [GearRole::Action, GearRole::Opposition, GearRole::Defense] {
        for (skill, category) in [
            ("магия воздуха", "type:magical"),
            ("plasma magic", "type:magical"),
            ("магия земли", "magical"),
            ("a custom school", "type:magical"),
            ("доспехи теней", "type:hybrid"),
            ("бой посохом", "type:hybrid"),
            ("parry", "type:hybrid"),
        ] {
            let context = GearCheck {
                role,
                ..check("wis", Some(skill), Some(category))
            };
            assert_eq!(edge(&staff, context), 1, "{role:?} {skill}");
        }
    }
    for context in [
        check("wis", None, Some("type:magical")),
        check("int", Some("history of magic"), Some("type:intellectual")),
        check("dex", Some("fire magic"), Some("type:physical")),
        check("cha", Some("staff"), Some("type:social")),
        check("int", Some("magic in the text"), None),
        check("str", Some("lifting"), Some("type:physical")),
    ] {
        assert_eq!(edge(&staff, context), 0);
    }
}

#[test]
fn weapon_families_and_tools_require_a_catalogued_use() {
    for (kind, material, skill, unrelated) in [
        ("sword", "steel", "Ближний бой", "archery"),
        ("short_sword", "steel", "sword_fighting", "knife fighting"),
        ("training_sword", "wood", "ФЕХТОВАНИЕ", "unarmed combat"),
        ("greatsword", "iron", "parrying", "throwing"),
        ("knife", "flint", "разделка туш", "рубка дров"),
        ("axe", "bone", "woodcutting", "smithing"),
        ("hammer", "iron", "разрушение преград", "ковка"),
        ("spear", "iron", "метание копья", "стрельба из лука"),
        ("bow", "yew", "marksmanship", "crossbow"),
        ("staff", "oak", "  бой   посохом  ", "фехтование"),
        ("shield", "wood", "shield bash", "evasion"),
        ("pickaxe", "iron", "добыча руды", "hammer"),
        ("smith_hammer", "steel", "forging", "melee"),
        ("boots", "leather", "марш-бросок", "dodge"),
        ("cloak", "fur", "маскировка", "hiking"),
    ] {
        let mut item = equipped(kind, material);
        item.name = format!("Magic {unrelated} sword");
        let gear = loadout([item]);
        assert_eq!(
            edge(&gear, check("dex", Some(skill), Some("type:physical"))),
            1,
            "{kind}"
        );
        assert_eq!(
            edge(&gear, check("dex", Some(unrelated), None)),
            0,
            "{kind}"
        );
        assert_eq!(
            edge(
                &gear,
                check("dex", Some(&format!("story about {skill}")), None)
            ),
            0
        );
        assert_eq!(edge(&gear, check("dex", None, None)), 0);
    }
}

#[test]
fn armor_and_shield_depend_on_the_actual_defense() {
    let gear = loadout([
        equipped("shield", "oak"),
        equipped("cuirass", "steel"),
        equipped("helmet", "iron"),
        equipped("greaves", "iron"),
        equipped("gauntlets", "steel"),
    ]);
    let opposed = |ability, skill| GearCheck {
        role: GearRole::Opposition,
        ..check(ability, skill, Some("type:physical"))
    };
    assert_eq!(edge(&gear, opposed("str", Some("блок"))), 2);
    assert_eq!(edge(&gear, opposed("dex", Some("уклонение"))), 1);
    assert_eq!(edge(&gear, opposed("con", Some("defense"))), 1);
    assert_eq!(edge(&gear, opposed("dex", Some("fencing"))), 1);
    assert_eq!(edge(&gear, opposed("str", Some("mining"))), 0);
    assert_eq!(edge(&gear, opposed("con", None)), 0);
    assert_eq!(edge(&gear, check("dex", Some("fencing"), None)), 0);
    let defense = GearCheck {
        role: GearRole::Defense,
        ..check("con", None, None)
    };
    assert_eq!(edge(&gear, defense), 2);
    let mental = GearCheck {
        ability: "wis",
        ..defense
    };
    let braced = GearCheck {
        skill: Some("brace"),
        ..defense
    };
    assert_eq!(edge(&gear, mental), 0);
    assert_eq!(edge(&gear, braced), 1);
    for category in ["type:social", "type:magical", "type:intellectual"] {
        let unrelated = GearCheck {
            skill: Some("block"),
            skill_type: Some(category),
            ..defense
        };
        assert_eq!(edge(&gear, unrelated), 0);
    }
    let cloth = loadout([
        equipped("leggings", "leather"),
        equipped("gloves", "leather"),
        equipped("tunic", "silk"),
    ]);
    assert_eq!(edge(&cloth, defense), 0);
    assert_eq!(
        edge(&loadout([equipped("leather_armor", "leather")]), defense),
        1
    );
}

#[test]
fn strongest_in_each_group_wins_regardless_of_ids_and_repeated_effects() {
    let mut broken = equipped("knife", "adamantite");
    broken.spec.wear = Wear::Damaged;
    let mut sword = equipped("sword", "steel");
    sword.spec.enchantments.push("grace".into());
    let mut ring = equipped("ring", "silver");
    ring.spec.enchantments.push("grace".into());
    let gear = [
        broken,
        ring,
        equipped("helmet", "iron"),
        equipped("cuirass", "iron"),
        sword,
    ];
    let context = GearCheck {
        role: GearRole::Opposition,
        ..check("dex", Some("parry"), Some("type:physical"))
    };
    for set in [loadout(gear.clone()), loadout(gear.into_iter().rev())] {
        let factors = set.check_bonuses(context);
        assert_eq!(edge(&set, context), 3);
        assert_eq!(factors.len(), 2);
        assert_eq!(factors[0].1, "cuirass (+1)");
        assert_eq!(factors[1].1, "sword (+2)");
        let strength = GearCheck {
            ability: "str",
            ..context
        };
        assert_eq!(edge(&set, strength), 2);
    }
}

#[test]
fn condition_applies_to_the_relevant_use_and_not_to_ability_charms() {
    let context = check("str", Some("fencing"), None);
    let mut blade = equipped("sword", "steel");
    blade.spec.wear = Wear::Damaged;
    assert_eq!(edge(&loadout([blade.clone()]), context), -1);
    let mut spare = equipped("short_sword", "iron");
    spare.spec.wear = Wear::Worn;
    assert_eq!(edge(&loadout([blade.clone(), spare.clone()]), context), 0);
    spare.spec.grade = Grade::Master;
    assert_eq!(edge(&loadout([blade.clone(), spare.clone()]), context), 1);
    spare.spec.grade = Grade::Ordinary;
    spare.spec.material = "adamantite".into();
    assert_eq!(edge(&loadout([spare]), context), 1);
    blade.spec.enchantments = vec!["might".into()];
    let gear = loadout([blade]);
    assert_eq!(edge(&gear, context), 0);
    assert_eq!(edge(&gear, check("str", None, None)), 1);
    assert_eq!(edge(&gear, check("dex", None, None)), 0);
    let mut ring = equipped("ring", "gold");
    ring.spec.enchantments = vec!["light".into(), "warmth".into()];
    assert_eq!(edge(&loadout([ring]), context), 0);
}

#[test]
fn quotes_and_item_views_expose_the_same_rules_without_extending_saved_specs() {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 1);
    world.player_character.equipment.push("Focus".into());
    let spec = json!({"kind":"staff","material":"yew","enchantments":["clarity"]});
    let quote = world
        .economy_action(&json!({"op":"quote","spec":spec}))
        .unwrap();
    let estimate = &quote["estimate"];
    assert_eq!(estimate["skill_edge"], 0);
    assert_eq!(
        estimate["narrative"],
        json!({
            "uses":["staff","melee","parry","magic"], "group":"item", "edge":1, "enchantment_edge":1
        })
    );
    assert_eq!(estimate["effects"][0]["ability"], "int");
    let catalog = catalog("wood");
    assert_eq!(
        catalog["narrative"]["magic_skill_types"],
        json!(["magical", "hybrid"])
    );
    assert!(catalog["narrative"]["additional_skills"]["parry"]
        .as_array()
        .unwrap()
        .contains(&json!("парирование")));
    assert_eq!(
        catalog["recipes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["code"] == "staff")
            .unwrap()["uses"],
        estimate["narrative"]["uses"]
    );
    assert!(
        serde_json::from_value::<Spec>(json!({"kind":"staff","material":"wood","edge":99}))
            .is_err()
    );
    let item = world
        .register_good("Focus", serde_json::from_value(spec).unwrap())
        .unwrap();
    assert_eq!(item["estimate"], *estimate);
    let saved = json!(world.economy);
    assert!(saved["items"]["good_1"].get("estimate").is_none());
    world.restore_economy(&saved).unwrap();
    assert_eq!(world.goods_view()[0]["estimate"], *estimate);
    let dnd = world.player_character_export(true);
    assert!(dnd["goods"][0]["estimate"].get("narrative").is_none());
    assert_eq!(dnd["goods"][0]["estimate"]["skill_edge"], 0);
    assert!(!world.economy_summary().contains("checks +"));
    let mut sheet = json!({});
    world.economy.project_narrative(&mut sheet);
    assert_eq!(sheet["goods"][0]["estimate"], *estimate);
    for recipe in RECIPES.iter().filter(|r| r.slot.is_empty()) {
        assert!(recipe.uses.is_empty());
    }
}

#[test]
fn only_equipped_catalog_items_contribute_and_reading_bonuses_is_pure() {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 2);
    world
        .activate_narrative(&json!({"player_character":{
            "name":"Reed","inventory":["Focus"],"equipment":["Wooden staff"]
        }}))
        .unwrap();
    let spec: Spec =
        serde_json::from_value(json!({"kind":"staff","material":"yew","enchantments":["clarity"]}))
            .unwrap();
    let item = world.register_good("Focus", spec).unwrap();
    let mut dropped = equipped("staff", "wood");
    dropped.location = Location::Scene;
    world.economy.items.insert("lost".into(), dropped);
    let context = check("int", Some("magic of light"), Some("type:magical"));
    assert_eq!(edge(&world.economy, context), 0);
    let equip = json!({"op":"equip","id":item["id"],"request_id":"hold"});
    world.economy_action(&equip).unwrap();
    assert_eq!(world.economy_action(&equip).unwrap()["replayed"], true);
    let saved = json!(world.economy);
    assert_eq!(edge(&world.economy, context), 2);
    assert_eq!(edge(&world.economy, context), 2);
    assert_eq!(
        world.player_character_export(true)["goods"][0]["estimate"]["narrative"]["edge"],
        1
    );
    assert!(world.economy_summary().contains("checks +1"));
    assert_eq!(saved, json!(world.economy));
    world
        .economy_action(&json!({"op":"unequip","id":item["id"],"request_id":"stow"}))
        .unwrap();
    assert_eq!(edge(&world.economy, context), 0);
    assert!(!world.economy_summary().contains("checks +1"));
}
