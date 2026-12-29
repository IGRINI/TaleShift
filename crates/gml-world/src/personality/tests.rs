use super::*;
use serde_json::json;
use std::collections::BTreeSet;

fn person(id: &str, personality: &str) -> Npc {
    serde_json::from_value(json!({
        "npc_id":id, "name":"Test", "pronouns":"она/её", "persona":"", "personality":personality,
        "goals":"", "voice":"", "knowledge":"", "secret":""
    }))
    .unwrap()
}

#[test]
fn catalog_has_distinct_bilingual_speech_directions() {
    let mut ids = BTreeSet::new();
    let mut directions = BTreeSet::new();
    for t in CATALOG.values().flatten() {
        assert!(ids.insert(&t.id), "{}", t.id);
        assert!(directions.insert(&t.en_speech));
        assert!(directions.insert(&t.ru_speech));
        assert!(t.signals.iter().all(|s| !s.is_empty()));
        assert_ne!(inflect(&t.ru, "F"), t.ru);
        assert_ne!(inflect(&t.ru, "PL"), t.ru);
        assert_ne!(inflect(&t.ru, "N"), t.ru);
    }
    assert!(ids.len() >= 100);
    assert_eq!(inflect("искренний", "she/her"), "искренняя");
    assert_eq!(inflect("дерзкий", "она/её"), "дерзкая");
    assert_eq!(inflect("тихий", "оно"), "тихое");
    assert_eq!(inflect("бойкий", "они"), "бойкие");
}

#[test]
fn adjectives_outweigh_implicit_clues_in_both_languages() {
    for text in [
        "Упрямая, ласковая, любознательная, открытая, дерзкая, раскрепощенная.",
        "Stubborn, affectionate, curious, open, cheeky, uninhibited.",
    ] {
        let mut npc = person("a", text);
        npc.voice = "Говорит тихо и неторопливо".into();
        npc.assign_personality("world");
        let labels: BTreeSet<_> = npc.personality_traits().into_iter().map(|t| t.ru).collect();
        assert_eq!(
            labels,
            [
                "упрямая",
                "ласковая",
                "любознательная",
                "открытая",
                "дерзкая",
                "раскрепощённая"
            ]
            .map(String::from)
            .into_iter()
            .collect()
        );
    }
}

#[test]
fn a_motive_can_coexist_with_a_specific_voice_on_an_old_card() {
    let mut npc = person("tutor", "Ищет предлог побыть вдвоём после урока.");
    npc.voice = "Говорит негромко. Задаёт по одному вопросу и даёт собеседнику договорить.".into();
    npc.pressure_response = "Прямо говорит, что её задело.".into();
    npc.assign_personality("academy");
    for id in [
        "affectionate",
        "soft_spoken",
        "curious",
        "attentive",
        "direct",
    ] {
        assert!(
            npc.personality_tags.iter().any(|key| key == id),
            "{id}: {:?}",
            npc.personality_tags
        );
    }
    assert!(npc
        .personality_traits()
        .iter()
        .any(|t| t.ru == "внимательная" && t.ru_speech.contains("Даёт договорить")));
}

#[test]
fn invalid_loaded_profiles_are_repaired_and_dice_are_untouched() {
    let mut world = World::from_seed(&json!({"npcs":[{"id":"guest","name":"Guest"}]}));
    let state = world.rng_state();
    for bad in [
        ["shy", "curious", "rude", "attentive", "unknown"],
        ["shy", "curious", "rude", "attentive", "curious"],
        ["shy", "curious", "rude", "attentive", "uninhibited"],
    ] {
        world.npcs.get_mut("guest").unwrap().personality_tags = bad.map(String::from).to_vec();
        world.ensure_personality_tags();
        assert!(world.npcs["guest"].valid_personality_tags());
    }
    assert_eq!(world.rng_state(), state);
}

#[test]
fn sparse_cards_are_varied_repeatable_and_compatible() {
    let mut profiles = BTreeSet::new();
    for i in 0..64 {
        let mut npc = person(&format!("peer_{i}"), "Not shy. Не грубая.");
        npc.assign_personality("world");
        let first = npc.personality_tags.clone();
        assert!((MIN_TRAITS..=MAX_TRAITS).contains(&first.len()));
        let mut groups = BTreeSet::new();
        for (index, id) in first.iter().enumerate() {
            assert_ne!(id, "shy");
            assert_ne!(id, "rude");
            let (group, _) = CATALOG
                .iter()
                .find(|(_, tags)| tags.iter().any(|t| t.id == *id && t.fallback))
                .unwrap();
            assert!(groups.insert(group));
            assert!(first[..index].iter().all(|other| !conflict(other, id)));
        }
        npc.assign_personality("world");
        assert_eq!(first, npc.personality_tags);
        profiles.insert(first);
    }
    assert!(profiles.len() > 58, "{} distinct profiles", profiles.len());
}
