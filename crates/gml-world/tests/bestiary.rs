use gml_world::bestiary::{
    creature_schema, starter_pack, BestiaryPack, BestiaryQuery, CreatureSize, CreatureTemplate,
};
use std::collections::BTreeSet;

#[test]
fn loot_is_portable_and_distinguishes_unclassified_species_from_no_drops() {
    let schema = creature_schema();
    let mut raw = serde_json::to_value(&starter_pack().creatures[0]).unwrap();
    for key in ["creature_type", "loot_type", "loot_quality", "loot_notes"] {
        raw.as_object_mut().unwrap().shift_remove(key);
    }
    let legacy: CreatureTemplate = serde_json::from_value(raw.clone()).unwrap();
    legacy.validate().unwrap();
    assert_eq!(serde_json::to_value(&legacy).unwrap(), raw);
    raw["loot_type"] = "none".into();
    raw["creature_type"] = "living_constellation".into();
    let qualities = [
        "junk",
        "common",
        "uncommon",
        "rare",
        "epic",
        "legendary",
        "divine",
    ];
    assert_eq!(
        schema["properties"]["loot_quality"]["enum"],
        serde_json::json!(qualities)
    );
    for (rank, quality) in qualities.into_iter().enumerate() {
        raw["loot_quality"] = quality.into();
        let card: CreatureTemplate = serde_json::from_value(raw.clone()).unwrap();
        card.validate().unwrap();
        assert_eq!(usize::from(card.loot_quality.unwrap().rank()), rank);
        assert_eq!(serde_json::to_value(card).unwrap(), raw);
    }
    for invalid in [
        "",
        "Beast",
        "_beast",
        "beast_",
        "dark__beast",
        "1beast",
        "two words",
    ] {
        raw["creature_type"] = invalid.into();
        let card: CreatureTemplate = serde_json::from_value(raw.clone()).unwrap();
        assert!(card.validate().is_err(), "{invalid}");
    }
    raw["loot_type"] = "invalid".into();
    assert!(serde_json::from_value::<CreatureTemplate>(raw).is_err());
}

#[test]
fn sizes_have_stable_wire_names_and_upgrade_only_missing_sizes() {
    let schema = creature_schema();
    assert!(schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .any(|key| key == "size"));
    let mut card = serde_json::to_value(&starter_pack().creatures[2]).unwrap();
    assert_eq!(card["size"], "huge");
    for size in CreatureSize::ALL {
        let name = size.as_str();
        assert!(schema["properties"]["size"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == name));
        card["size"] = name.into();
        let decoded: CreatureTemplate = serde_json::from_value(card.clone()).unwrap();
        assert_eq!(decoded.size, size);
        assert!(!decoded.size_was_omitted());
    }
    for invalid in [
        serde_json::json!(null),
        serde_json::json!("vast"),
        serde_json::json!(5),
    ] {
        card["size"] = invalid;
        assert!(serde_json::from_value::<CreatureTemplate>(card.clone()).is_err());
    }
    card.as_object_mut().unwrap().shift_remove("size");
    let old: CreatureTemplate = serde_json::from_value(card.clone()).unwrap();
    assert!(old.size_was_omitted());
    assert_eq!(old.size, CreatureSize::Huge);
    card["id"] = "custom_dragon".into();
    let custom: CreatureTemplate = serde_json::from_value(card).unwrap();
    assert_eq!(custom.size, CreatureSize::Medium);
    assert_eq!(serde_json::to_value(custom).unwrap()["size"], "medium");
}

#[test]
fn starter_catalog_spans_encounter_tiers_and_related_species() {
    let pack = starter_pack();
    pack.validate().unwrap();
    let creatures = &pack.creatures;
    assert_eq!(creatures.len(), 13);
    let original_ids: Vec<_> = creatures[..3].iter().map(|c| c.id.as_str()).collect();
    assert_eq!(original_ids, ["deer", "orc_sentry", "dragon"]);
    let strengths: BTreeSet<_> = creatures.iter().map(|c| c.strength).collect();
    assert!((1..=9).all(|n| strengths.contains(&n)));
    let aggression: BTreeSet<_> = creatures.iter().map(|c| c.aggression).collect();
    assert_eq!(aggression, (0..=4).collect());
    assert!(creatures
        .iter()
        .any(|c| c.aggression == 0 && c.initiative == 4));
    assert!(creatures
        .iter()
        .any(|c| c.aggression == 4 && c.initiative <= 1));
    assert!(creatures
        .iter()
        .all(|c| !c.biomes.is_empty() && !c.skills.is_empty() && !c.facts.is_empty()));
    let watch: Vec<_> = creatures
        .iter()
        .filter(|c| {
            c.biomes.iter().any(|b| b == "fortress") && c.factions.iter().any(|f| f == "orc_watch")
        })
        .collect();
    assert!(watch.iter().any(|c| c.can_speak));
    assert!(watch
        .iter()
        .any(|c| !c.can_speak && c.capabilities.iter().any(|k| k == "ability.flight.wings")));
}

#[test]
fn starters_distinguish_strength_social_behavior_and_aggression() {
    let pack = starter_pack();
    pack.validate().unwrap();
    let deer = pack.creatures.iter().find(|c| c.id == "deer").unwrap();
    let dragon = pack.creatures.iter().find(|c| c.id == "dragon").unwrap();
    assert!(!deer.can_speak);
    assert!(dragon.can_speak);
    assert!(deer.strength < dragon.strength);
    assert!(deer.aggression < dragon.aggression);
    assert!(deer.initiative < dragon.initiative);
    assert!(BestiaryPack::new(vec![deer.clone(), deer.clone()])
        .validate()
        .is_err());
}

#[test]
fn high_strength_search_matches_card_limits() {
    assert_eq!(creature_schema()["properties"]["strength"]["maximum"], 15);
    let mut query = BestiaryQuery {
        min_strength: Some(11),
        ..Default::default()
    };
    query.validate().unwrap();
    query.max_strength = Some(15);
    query.validate().unwrap();
    query.max_strength = Some(16);
    assert!(query.validate().is_err());
}

#[test]
fn packs_reject_unusable_cards_before_import() {
    let template = starter_pack().creatures.remove(0);
    let mut broken = template.clone();
    broken.abilities.remove("int");
    assert!(broken.validate().is_err());
    let mut broken = template.clone();
    broken.id = "../deer".into();
    assert!(broken.validate().is_err());
    for (field, invalid) in [
        ("strength", 0),
        ("strength", 16),
        ("initiative", 5),
        ("aggression", 5),
    ] {
        let mut raw = serde_json::to_value(&template).unwrap();
        raw[field] = invalid.into();
        let broken: gml_world::bestiary::CreatureTemplate = serde_json::from_value(raw).unwrap();
        assert!(broken.validate().is_err());
    }
    let mut broken = template;
    broken.biomes = vec!["Лес".into(), " лес ".into()];
    assert!(broken.validate().is_err());
    assert!(BestiaryQuery {
        limit: Some(0),
        ..Default::default()
    }
    .validate()
    .is_err());
}
