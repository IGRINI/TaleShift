use gml_world::bestiary::{starter_pack, BestiaryPack, BestiaryQuery};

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
fn packs_reject_unusable_cards_before_import() {
    let template = starter_pack().creatures.remove(0);
    let mut broken = template.clone();
    broken.abilities.remove("int");
    assert!(broken.validate().is_err());
    let mut broken = template.clone();
    broken.id = "../deer".into();
    assert!(broken.validate().is_err());
    for (field, invalid) in [("strength", 0), ("initiative", 5), ("aggression", 5)] {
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
