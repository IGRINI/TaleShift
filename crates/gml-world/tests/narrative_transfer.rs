use gml_world::{bestiary::starter_pack, encounters::CreatureInstance, World};
use serde_json::json;
use std::sync::Arc;

#[test]
fn a_shared_hero_keeps_enduring_known_traits_and_their_baseline_appearance() {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 5);
    world.activate_narrative(&json!({"player_character":{"name":"Reed","current_appearance":"Honey eyes",
        "facts":[{"key":"family","text":"Three sisters"},{"key":"origin","text":"Hidden ancestry","readers":[]}]}})).unwrap();
    for (key, text, extra) in [
        (
            "appearance",
            "Painted mask",
            json!({"recovery":"Remove the paint"}),
        ),
        ("ability.flight.wings", "Wings from the ritual", json!({})),
        (
            "magic_fatigue",
            "Shaking hands",
            json!({"recovery":"Sleep","portable":true}),
        ),
        ("condition.hiding", "Behind the shed", json!({})),
        ("local_debt", "Owes the ferryman", json!({})),
        ("oath", "Oath to travel home", json!({"portable":true})),
    ] {
        let mut f = json!({"subject":"player","key":key,"text":text,"readers":["player"]});
        f.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        world
            .narrative_action(
                "record_fact",
                key,
                &json!({"fact":f,"reason":"Established in play"}),
                1,
            )
            .unwrap();
    }
    let live = world.narrative_character_export();
    assert_eq!(live["current_appearance"], "Painted mask");
    assert!(live.to_string().contains("Shaking hands"));
    let saved = world.narrative_character_package();
    assert_eq!(saved["current_appearance"], "Honey eyes");
    let encoded = saved.to_string();
    for absent in [
        "Painted mask",
        "Shaking hands",
        "Behind the shed",
        "Owes the ferryman",
        "Hidden ancestry",
    ] {
        assert!(!encoded.contains(absent), "{absent}");
    }
    for expected in [
        "Wings from the ritual",
        "Three sisters",
        "Oath to travel home",
    ] {
        assert!(encoded.contains(expected));
    }
    world
        .activate_narrative(&json!({"player_character":saved}))
        .unwrap();
    assert_eq!(
        world.narrative_character_export()["current_appearance"],
        "Honey eyes"
    );
}

#[test]
fn speaking_npc_observes_only_visible_local_creatures_and_the_witnesses_own_facts() {
    let seed = json!({"player_character":{"name":"Visitor"},"npcs":[{"id":"keeper","name":"Keeper","persona":"On duty"}],
        "scene":{"title":"Quay","location_id":"quay","items":[],"exits":[],"present_npcs":["keeper"]}});
    let mut w = World::from_seed_with_dice_seed(&seed, 5);
    w.activate_narrative(&seed).unwrap();
    let mut deer = starter_pack()
        .creatures
        .into_iter()
        .find(|c| c.id == "deer")
        .unwrap();
    deer.behavior = "secret behavior marker".into();
    let template = Arc::new(deer);
    for (id, name, here, visible, active) in [
        ("stag", "White Stag", true, true, true),
        ("doe", "Secret Doe", true, false, true),
        ("fawn", "Distant Fawn", false, true, true),
        ("hart", "Departed Hart", true, true, false),
    ] {
        let place = if here {
            w.encounter_place_id().into()
        } else {
            "elsewhere".into()
        };
        w.creatures.insert(
            id.into(),
            CreatureInstance {
                id: id.into(),
                name: name.into(),
                place_id: place,
                template: template.clone(),
                visible,
                active,
                condition: String::new(),
            },
        );
    }
    for (key, text, readers) in [
        ("injury.a", "Limping", json!(["public"])),
        ("condition.b", "Known to keeper", json!(["keeper"])),
        ("condition.c", "Personal divination", json!(["player"])),
        ("condition.d", "Secret scent", json!([])),
    ] {
        w.narrative_action("record_fact",key,&json!({"reason":"Observed","fact":{"subject":"stag","key":key,"text":text,"readers":readers}}),1).unwrap();
    }
    let seen = w.npc_scene_slice("keeper");
    for expected in ["White Stag", "Limping", "Known to keeper"] {
        assert!(seen.contains(expected), "{expected}: {seen}");
    }
    for absent in [
        "Secret Doe",
        "Distant Fawn",
        "Departed Hart",
        "Personal divination",
        "Secret scent",
        "secret behavior marker",
        "data:image/",
    ] {
        assert!(!seen.contains(absent), "{absent} leaked");
    }
}
