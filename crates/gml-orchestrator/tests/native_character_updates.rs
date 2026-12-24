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
    if ruleset == Ruleset::Narrative {
        let seed = json!({"player_character":{"name":"Courier"}, "npcs":{"guide":{"name":"Guide","skills":{"climbing":4}}}});
        world.activate_narrative(&seed).unwrap();
    }
    let guide = json!({"npc_id":"guide","name":"Guide","persona":"","voice":"","goals":"",
        "knowledge":"","secret":"","current_appearance":"In a wool coat"});
    world
        .npcs
        .insert("guide".into(), serde_json::from_value(guide).unwrap());
    Session::with_world(client(), world, Arc::new(client))
}

#[test]
fn character_schemas_expose_only_supported_fields_for_each_target() {
    for mode in [Ruleset::Narrative, Ruleset::DndLegacy] {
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
            assert_eq!(fields.contains_key("wallet_change"), !npc);
            assert_eq!(fields.contains_key("inventory_remove"), !npc);
            assert_eq!(fields.contains_key("equipment_add"), !npc);
            assert_eq!(fields.contains_key("equipment_slots"), npc);
            assert_eq!(fields.contains_key("condition"), mode == Ruleset::DndLegacy);
            for (key, definition) in fields {
                assert!(mode.allows_character_field(key));
                assert_eq!(&catalog["properties"][key], definition);
            }
        }
        for key in ["hp", "skills", "spell_slots"] {
            assert_eq!(
                catalog["properties"].get(key).is_some(),
                mode == Ruleset::DndLegacy
            );
        }
    }
}

#[tokio::test]
async fn slots_survive_legacy_load_equipment_turns_and_npc_edits() {
    for mode in [Ruleset::Narrative, Ruleset::DndLegacy] {
        let mut snapshot = campaign(mode).to_payload();
        let player = &mut snapshot["world"]["player_character"];
        player["equipment"] = json!(["Кольцо зари — золото", "Шлем"]);
        player["inventory"] = json!(["Ночь — из лунного камня"]);
        let mut session = Session::from_payload(&snapshot, client(), Arc::new(client)).unwrap();
        let (events, result) = run_tool_collect(&mut session, "economy",
            &json!({"op":"equip","name":"Ночь","slot":"ring_2","request_id":"moon"})).await;
        assert!(result.model.contains("ring_2"), "{}", result.model);
        let update = events.iter().find(|e| e.kind == event_kind::PLAYER_CHARACTER_UPDATE).unwrap();
        let expected = json!({"ring_1":"Кольцо зари","ring_2":"Ночь","head":"Шлем"});
        assert_eq!(update.data["player_character"]["equipment_slots"], expected);
        let npc = json!({"target":"npc","npc_id":"guide","fields":{"equipment_slots":{"both_hands":"Bow"}},"reason":"Ready"});
        run_tool_collect(&mut session, "update_character", &npc).await;
        let mut restored = Session::from_payload(&session.to_payload(), client(), Arc::new(client)).unwrap();
        let view = restored.world.player_state_export();
        assert_eq!(view["player_character"]["equipment_slots"], expected);
        assert_eq!(view["player_character"]["inventory"], json!([]));
        assert!(restored.world.player_character_context().contains("Ночь"));
        assert_eq!(view["npcs"][0]["equipment_slots"]["both_hands"], "Bow");
        let invalid = json!({"equipment_slots":{"both_hands":"Bow","off_hand":"Shield"},"name":"Other"});
        assert!(restored.world.update_npc_character("guide", &invalid, "blocked").is_err());
        assert_eq!(restored.world.npcs["guide"].name, "Guide");
        let (_, result) = run_tool_collect(&mut restored, "economy",
            &json!({"op":"unequip","name":"Ночь","request_id":"remove"})).await;
        assert!(result.model.contains("inventory"));
        assert_eq!(restored.world.player_character.inventory, ["Ночь — из лунного камня"]);
    }
}

#[tokio::test]
async fn card_edits_apply_as_one_patch_and_survive_reload() {
    for mode in [Ruleset::Narrative, Ruleset::DndLegacy] {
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
        if mode == Ruleset::DndLegacy {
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
            "gm_notes"
        };
        let mut invalid = changed.clone();
        invalid["fields"] = json!({"current_appearance":"Lost update"});
        invalid["fields"][blocked] = json!("bad");
        let (events, result) = run_tool_collect(&mut session, "update_character", &invalid).await;
        assert!(result.model.contains(blocked), "{}", result.model);
        if mode == Ruleset::Narrative {
            for expected in [mode.id(), mode.action_tool().unwrap(), "wrong_ruleset"] {
                assert!(result.model.contains(expected), "{}", result.model);
            }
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
        if mode == Ruleset::Narrative {
            assert_eq!(
                before["world"]["narrative"]["actors"]["guide"]["name"],
                "Ada"
            );
        }
    }
}

#[tokio::test]
async fn read_npc_profiles_uses_the_campaign_sheet_and_preserves_private_fields() {
    for mode in [Ruleset::DndLegacy, Ruleset::Narrative] {
        let mut session = campaign(mode);
        session
            .try_apply_debug_edit(
                "guide",
                &json!({"fields":{
                    "color":"#937846","knowledge":"A private map","secret":"A hidden cache"
                }}),
            )
            .unwrap();
        let card = session.world.npcs.get_mut("guide").unwrap();
        assert_eq!(card.secret, "A hidden cache");
        assert_eq!(card.color, "#937846");
        assert_eq!(card.knowledge, "A private map");
        card.skills.insert("climbing".into(), json!(2));
        card.hp.insert("current".into(), json!(8));
        let (_, blocked) = run_tool_collect(
            &mut session,
            "update_character",
            &json!({
                "target":"npc","npc_id":"guide","fields":{"secret":"Invented"},"reason":"overwrite"
            }),
        )
        .await;
        assert!(blocked.model.contains("secret"));
        assert_eq!(session.world.npcs["guide"].secret, "A hidden cache");
        let (events, result) = run_tool_collect(
            &mut session,
            "get_npc_profile",
            &json!({
                "npc_id":"guide", "preset":"mechanics","fields":["secret","knowledge"]
            }),
        )
        .await;
        let result: serde_json::Value = serde_json::from_str(&result.full).unwrap();
        let profile = &result["profile"];
        assert!(profile.get("secret").is_none() && profile.get("knowledge").is_none());
        assert_eq!(profile.get("hp").is_some(), mode == Ruleset::DndLegacy);
        if mode == Ruleset::Narrative {
            assert_eq!(profile["skills"]["climbing"], 4);
            assert!(events.iter().all(|e| e.kind != event_kind::NPC_PROFILE));
            assert!(session
                .try_apply_debug_edit(
                    "guide",
                    &json!({"fields":{
                        "knowledge":"Discarded edit", "hp":{"current":0}
                    }})
                )
                .is_err());
            assert_eq!(session.world.npcs["guide"].knowledge, "A private map");
        } else {
            assert_eq!(profile["skills"]["climbing"], 2);
        }
    }
}

#[tokio::test]
async fn every_advertised_gm_tool_reaches_a_handler_and_common_tools_match() {
    use std::collections::BTreeSet;
    let mut common = Vec::new();
    for mode in [Ruleset::DndLegacy, Ruleset::Narrative] {
        let mut tools = gml_agents::rules::tools(mode, false, None, true, true);
        tools.push(gml_agents::atlas_tools::schema());
        tools.push(gml_agents::bestiary_tools::schema(Some(mode)));
        let mut names = BTreeSet::new();
        for tool in &tools {
            let name = tool["function"]["name"].as_str().unwrap();
            assert!(names.insert(name.to_owned()), "duplicate tool {name}");
            let mut session = campaign(mode);
            let (_, result) = run_tool_collect(&mut session, name, &json!({})).await;
            assert!(
                !result.model.contains("unknown_tool") && !result.model.contains("wrong_ruleset"),
                "{mode:?} {name}: {}",
                result.model
            );
            if name == "bestiary" {
                let change =
                    &tool["function"]["parameters"]["properties"]["changes"]["items"]["properties"];
                assert_eq!(
                    change.get("transition").is_some(),
                    mode == Ruleset::Narrative
                );
                assert_eq!(
                    change.get("condition").is_some(),
                    mode == Ruleset::DndLegacy
                );
            }
            if name == "get_npc_profile" {
                let fields = tool
                    .pointer("/function/parameters/properties/fields/items/enum")
                    .unwrap()
                    .as_array()
                    .unwrap();
                assert!(fields
                    .iter()
                    .all(|f| mode.allows_npc_profile_field(f.as_str().unwrap())));
            }
        }
        let dnd = [
            "roll_dice",
            "cast_spell",
            "long_rest",
            "tool_search",
            "load_tool_schema",
            "invoke_loaded_tool",
        ];
        for tool in dnd {
            assert_eq!(
                names.remove(tool),
                mode == Ruleset::DndLegacy,
                "{mode:?} {tool}"
            );
        }
        assert_eq!(names.remove("narrative_action"), mode == Ruleset::Narrative);
        assert_eq!(names.remove("resolve_downtime"), mode == Ruleset::Narrative);
        common.push(names);
    }
    assert_eq!(common[0], common[1]);
}

#[test]
fn legacy_snapshot_refreshes_the_gm_context_and_keeps_chat_history() {
    let mut saved = campaign(Ruleset::DndLegacy).to_payload();
    saved["world"]["ruleset_id"] = json!("fate_condensed_v1");
    saved["world"]["fate"] = json!({"version":1,"actors":{
        "player":{"name":"Courier","skills":{"Athletics":3}},
        "guide":{"name":"Guide","skills":{"Notice":2}}
    },"facts":{}});
    let action = gml_agents::gm_user_message("Look around");
    saved["gm_messages"] = json!([
        gml_agents::gm_snapshot_message("WORLD SNAPSHOT (retired rules)"),
        action
    ]);
    let restored = Session::from_payload(&saved, client(), Arc::new(client)).unwrap();
    assert_eq!(restored.world.ruleset(), Ruleset::Narrative);
    assert_eq!(restored.gm_messages.len(), 2);
    assert!(gml_agents::is_snapshot_message(&restored.gm_messages[0]));
    assert!(!restored.gm_messages[0]["content"]
        .as_str()
        .unwrap()
        .contains("retired rules"));
    assert_eq!(restored.gm_messages[1], action);
    let next = restored.to_payload();
    assert_eq!(next["world"]["ruleset_id"], "narrative_v1");
    assert!(next["world"].get("fate").is_none());
    let again = Session::from_payload(&next, client(), Arc::new(client)).unwrap();
    assert_eq!(again.gm_messages, restored.gm_messages);
}

#[tokio::test]
async fn legacy_money_migrates_once_and_purchases_make_change_in_both_rulesets() {
    for mode in [Ruleset::Narrative, Ruleset::DndLegacy] {
        let mut snapshot = campaign(mode).to_payload();
        let card = &mut snapshot["world"]["player_character"];
        card.as_object_mut().unwrap().remove("wallet");
        card["inventory"] = json!(["17 медных грошей", "4 медных гроша", "Compass — 3 gp"]);
        let mut session = Session::from_payload(&snapshot, client(), Arc::new(client)).unwrap();
        let hero = session.world.player_character_export(true);
        assert_eq!(hero["inventory"], json!(["Compass — 3 gp"]));
        assert_eq!(hero["wallet"], json!({"bronze":1,"silver":1,"gold":0,"platinum":0}));
        assert!(session.world.player_character_context().contains("silver"));
        let (_, wrong_tool) = run_tool_collect(
            &mut session,
            "drop_item",
            &json!({"name":"20 медных грошей"}),
        )
        .await;
        assert!(wrong_tool.model.contains("wallet_change.spend"));
        assert!(wrong_tool.model.contains("Compass"));
        let buy = json!({"target":"player","fields":{
            "wallet_change":{"spend":{"bronze":20}},"inventory_add":["Ticket"]
        }});
        let (events, result) = run_tool_collect(&mut session, "update_character", &buy).await;
        assert!(result.model.contains("wallet"), "{}", result.model);
        assert_eq!(events[0].data["player_character"]["wallet"]["bronze"], 1);
        assert_eq!(events[0].data["player_character"]["wallet"]["silver"], 0);
        let saved = session.to_payload();
        let mut restored = Session::from_payload(&saved, client(), Arc::new(client)).unwrap();
        assert_eq!(restored.world.player_character.inventory, ["Compass — 3 gp", "Ticket"]);
        let denied = json!({"target":"player","fields":{
            "wallet_change":{"spend":{"bronze":2}},"inventory_add":["Free sword"],"name":"Changed"
        }});
        let (_, error) = run_tool_collect(&mut restored, "update_character", &denied).await;
        assert!(error.model.contains("Insufficient funds"), "{}", error.model);
        assert_eq!(restored.to_payload()["world"], saved["world"]);
    }
}
