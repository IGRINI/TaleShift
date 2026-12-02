use gml_world::{legacy_fate, narrative::NarrativeState, narrative_setup};
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
fn legacy_snapshot_preserves_long_private_facts_and_authored_keys() {
    let text = "ёж".repeat(1000);
    let original_actor = format!("legacy_id_{:x}", Sha256::digest("private/witness"));
    let old = json!({
        "version":1,"actors":{"player":{"name":"Mira","skills":{},"stunts":["Pilot"]},(&original_actor):{"name":"Captain","skills":{"Sailing":4}}},
        "facts":{
            "long":{"subject":"harbor/dock","key":"route/entrance","text":text,"readers":["private/witness"]},
            "a":{"subject":"player","key":"legacy.aspect.0","text":"Original aspect key","readers":["public"]},
            "o":{"subject":"harbor/dock","key":"legacy.observation.0","text":"Original observation key","readers":["public"]},
            "s":{"subject":"player","key":"legacy.stunt.0","text":"Original stunt key","readers":["public"]}
        },
        "aspects":{"a":{"active":true,"owner":"player","label":"Pilot aspect","kind":"concept","readers":["player"]}},
        "observations":[{"fact_id":"long","who":"player","text":"Heard bells"}]
    });
    let state = NarrativeState::from_fate_snapshot(&old).unwrap();
    let payload = json!(state);
    NarrativeState::from_payload(payload.clone()).unwrap();
    assert_eq!(payload["actors"][&original_actor]["skills"]["sailing"], 4);
    let facts = payload["facts"].as_object().unwrap();
    assert_eq!(
        facts["player/legacy.aspect.0"]["text"],
        "Original aspect key"
    );
    assert_eq!(facts["player/legacy.stunt.0"]["text"], "Original stunt key");
    assert!(facts
        .values()
        .any(|f| f["key"] == "legacy.observation.0" && f["text"] == "Original observation key"));
    for (body, readers) in [
        ("Pilot", json!(["player"])),
        ("Pilot aspect", json!(["player"])),
        ("Heard bells", json!(["player"])),
    ] {
        assert!(facts
            .values()
            .any(|v| v["text"] == body && v["readers"] == readers));
    }
    let mut rebuilt = String::new();
    for row in facts
        .values()
        .filter(|v| v["text"].as_str().unwrap().starts_with(['ё', 'ж']))
    {
        let reader = row["readers"][0].as_str().unwrap();
        assert_ne!(reader, original_actor);
        assert_ne!(reader, "public");
        assert_ne!(reader, "player");
        rebuilt.push_str(row["text"].as_str().unwrap());
    }
    assert_eq!(rebuilt, text);
}

#[test]
fn old_packages_preserve_long_labels_techniques_recovery_and_personal_fact_audiences() {
    let long = "river".repeat(680);
    let sheet = json!({
        "name":"Pilot".repeat(60),"skills":{ ("A".repeat(250)):3, ("a".repeat(251)):2},
        "personal_facts":[{"key":"aspect.0","text":"Authored lore","readers":["npc:self"]}],
        "aspects":[{"name":"Private oath","readers":[]}],
        "techniques":[{"name":"Crossing","school":"Wayfinding","effect":long,"aliases":[]}],
        "stunts":[{"name":"Night crossing","condition":long}]
    });
    let mut hero = sheet.clone();
    legacy_fate::convert_sheet(&mut hero, "player").unwrap();
    gml_world::narrative::validate_sheet(&hero).unwrap();
    assert_eq!(hero["skills"].as_object().unwrap().len(), 2);
    assert!(hero["facts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["key"] == "aspect.0" && f["readers"] == json!(["player"])));
    assert!(hero["facts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["text"] == "Private oath" && f["readers"] == json!([])));
    let mut story = json!({
        "player_character":sheet,"scene":{"location_id":"dock"},"fate":{"facts":[
            {"subject":"scene","key":"fog","text":"Harbor fog","readers":["public"]},
            {"subject":"dock","key":"fog","text":"Fog at the pier","readers":["player"]},
            {"subject":"player","key":"aspect.0","text":"Second authored fact","readers":[]},
            {"subject":"world","key":"magic_fatigue","text":"Magic has faded","recovery":long,"readers":["gm"]}
        ]}
    });
    legacy_fate::convert_story(&mut story).unwrap();
    narrative_setup::validate_story(&story).unwrap();
    let state = NarrativeState::from_seed(&story).unwrap();
    let payload = json!(state);
    NarrativeState::from_payload(payload.clone()).unwrap();
    let facts = payload["facts"].as_object().unwrap();
    assert_eq!(facts["player/aspect.0"]["text"], "Authored lore");
    for text in ["Second authored fact", "Harbor fog", "Fog at the pier"] {
        assert!(facts.values().any(|f| f["text"] == text));
    }
    let recovery: String = facts
        .values()
        .filter(|v| v["key"].as_str().unwrap().starts_with("legacy.recovery"))
        .map(|v| {
            assert_eq!(v["readers"], json!(["gm"]));
            v["text"].as_str().unwrap()
        })
        .collect();
    assert_eq!(recovery, long);
}
