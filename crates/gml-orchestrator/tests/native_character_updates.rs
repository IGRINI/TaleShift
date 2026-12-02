use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, Session};
use gml_types::{event_kind, Ruleset};
use gml_world::{MersenneTwister, World};
use serde_json::json;

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn campaign(ruleset: Ruleset) -> Session {
    let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(42));
    let mut seed =
        json!({"player_character":{"name":"Courier"}, "npcs":{"guide":{"name":"Guide"}}});
    match ruleset {
        Ruleset::Narrative => world.activate_narrative(&seed).unwrap(),
        Ruleset::FateCondensed => {
            seed["player_character"]["aspects"] = json!(["Courier of the valley"]);
            world.activate_fate(&seed).unwrap();
        }
        Ruleset::DndLegacy => unreachable!(),
    }
    let guide = json!({"npc_id":"guide","name":"Guide","persona":"","voice":"","goals":"",
        "knowledge":"","secret":"","current_appearance":"In a wool coat"});
    world
        .npcs
        .insert("guide".into(), serde_json::from_value(guide).unwrap());
    Session::with_world(client(), world, Arc::new(client))
}

#[test]
fn native_character_schemas_expose_only_supported_fields_for_each_target() {
    for mode in [Ruleset::Narrative, Ruleset::FateCondensed] {
        let schema = gml_agents::rules::tools(mode, false, None, true, true)
            .into_iter()
            .find(|schema| schema["function"]["name"] == "update_character")
            .unwrap();
        let parameters = &schema["function"]["parameters"];
        let catalog = &parameters["properties"]["fields"];
        assert_eq!(catalog["additionalProperties"], false);
        for variant in parameters["oneOf"].as_array().unwrap() {
            let properties = &variant["properties"];
            let npc = properties["target"]["enum"][0] == "npc";
            let fields = properties["fields"]["properties"].as_object().unwrap();
            for key in [
                "name",
                "current_appearance",
                "distinctive_features_add",
                "distinctive_features_remove",
            ] {
                assert!(fields.contains_key(key), "{mode:?} {key}");
            }
            assert_eq!(fields.contains_key("public_label"), npc);
            assert_eq!(fields.contains_key("pressure_response"), npc);
            assert_eq!(fields.contains_key("boundaries"), npc);
            assert_eq!(fields.contains_key("inventory_remove"), !npc);
            assert_eq!(fields.contains_key("equipment_add"), !npc);
            assert_eq!(
                fields.contains_key("condition"),
                mode == Ruleset::FateCondensed
            );
            for (key, definition) in fields {
                assert!(mode.allows_character_field(key));
                assert_eq!(&catalog["properties"][key], definition);
            }
        }
        for key in ["hp", "skills", "spell_slots"] {
            assert!(catalog["properties"].get(key).is_none());
        }
    }
}

#[tokio::test]
async fn native_card_edits_apply_as_one_patch_and_survive_reload() {
    for mode in [Ruleset::Narrative, Ruleset::FateCondensed] {
        let mut session = campaign(mode);
        let changed = json!({"target":"npc","npc_id":"guide","reason":"The guide introduces herself and removes her coat",
            "fields":{"name":"Ada","public_label":"Ada","current_appearance":"In a linen shirt"},
            "portrait_reference":"current","appearance_review_hours":6});
        let (events, result) = run_tool_collect(&mut session, "update_character", &changed).await;
        assert!(
            events
                .iter()
                .any(|event| event.kind == event_kind::CHARACTER_UPDATE),
            "{}",
            result.model
        );
        let card = &session.world.npcs["guide"];
        assert_eq!(card.current_appearance, "In a linen shirt");
        assert_eq!(card.public_label, "Ada");
        assert_eq!(card.card_revision, 1);
        assert!(session.appearance_marks.contains_key("guide"));

        let mut fields = json!({"distinctive_features_add":["A silver streak"],"current_appearance":"In a cape","gm_notes":"A private note"});
        if mode == Ruleset::FateCondensed {
            fields["condition"] = json!("Tired");
        }
        let (events, result) = run_tool_collect(
            &mut session,
            "update_character",
            &json!({"target":"player","fields":fields,"reason":"The journey leaves its marks"}),
        )
        .await;
        assert!(
            events
                .iter()
                .any(|event| event.kind == event_kind::PLAYER_CHARACTER_UPDATE),
            "{}",
            result.model
        );
        assert!(!result.model.contains("A private note"));

        let before = session.to_payload();
        let blocked = if mode == Ruleset::Narrative {
            "condition"
        } else {
            "hp"
        };
        let mut invalid = changed.clone();
        invalid["fields"] = json!({"current_appearance":"Lost update"});
        invalid["fields"][blocked] = json!("bad");
        let (events, result) = run_tool_collect(&mut session, "update_character", &invalid).await;
        for expected in [
            blocked,
            mode.id(),
            mode.action_tool().unwrap(),
            "wrong_ruleset",
        ] {
            assert!(result.model.contains(expected), "{}", result.model);
        }
        assert!(!events
            .iter()
            .any(|event| event.kind == event_kind::CHARACTER_UPDATE));
        assert_eq!(session.to_payload()["world"], before["world"]);
        let restored =
            Session::from_payload(&session.to_payload(), client(), Arc::new(client)).unwrap();
        assert_eq!(restored.world.npcs["guide"].name, "Ada");
        assert_eq!(
            restored.world.npcs["guide"].current_appearance,
            "In a linen shirt"
        );
        assert_eq!(
            restored.world.player_character.distinctive_features,
            "A silver streak"
        );
        let state_key = if mode == Ruleset::Narrative {
            "narrative"
        } else {
            "fate"
        };
        assert_eq!(before["world"][state_key]["actors"]["guide"]["name"], "Ada");
    }
}
