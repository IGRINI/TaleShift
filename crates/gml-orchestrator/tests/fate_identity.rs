use std::collections::BTreeSet;
use std::sync::Arc;

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{ClientFactory, Session};
use gml_world::{MersenneTwister, World};
use serde_json::{json, Value};

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn factory() -> ClientFactory {
    Arc::new(client)
}

fn game(seed: Value) -> Session {
    let mut world = World::empty_with_rng(MersenneTwister::from_u128_seed(42));
    world.activate_fate(&seed).unwrap();
    Session::with_world(client(), world, factory())
}

#[test]
fn temporary_visible_appearance_round_trips_without_becoming_the_baseline() {
    let mut s = game(
        json!({"player":{"name":"Marta","aspects":["Ferry courier"],"current_appearance":"Dark hair and linen cloak"}}),
    );
    let f = json!({"request_id":"hood","subject":"player","key":"appearance","text":"Hooded in blue","readers":["player"]});
    s.world.fate_action(false, "record_fact", &f).unwrap();
    s.world.fate_action(false,"observe",&json!({"request_id":"mirror","who":"player","fact_id":"hood","key":"appearance","text":"Hooded in blue","source":"mirror"})).unwrap();
    assert_eq!(
        s.world.player_state_export()["player_character"]["current_appearance"],
        "Hooded in blue"
    );
    let payload = s.to_payload();
    assert_eq!(
        payload["world"]["player_character"]["current_appearance"],
        "Dark hair and linen cloak"
    );
    let mut restored = Session::from_payload(&payload, client(), factory()).unwrap();
    assert_eq!(
        restored.world.player_state_export()["player_character"]["current_appearance"],
        "Hooded in blue"
    );
    restored
        .world
        .fate_action(
            false,
            "close_fact",
            &json!({"request_id":"unhood","fact_id":"hood","reason":"Marta takes off the hood"}),
        )
        .unwrap();
    let mut next = Session::from_payload(&restored.to_payload(), client(), factory()).unwrap();
    assert_eq!(
        next.world.player_state_export()["player_character"]["current_appearance"],
        "Dark hair and linen cloak"
    );
}

#[test]
fn blank_fate_sheet_has_no_inherited_investigator_items_even_on_reload() {
    let mut s = game(json!({}));
    for pass in 0..2 {
        let visible = s.world.player_state_export();
        let sheet = &visible["player_character"];
        assert_eq!(sheet["inventory"], json!([]));
        assert_eq!(sheet["equipment"], json!([]));
        for key in ["class_role", "abilities", "ac", "hp", "spell_slots"] {
            assert!(sheet.get(key).is_none(), "{key} after {pass} reloads");
        }
        s = Session::from_payload(&s.to_payload(), client(), factory()).unwrap();
    }
}

#[test]
fn role_bound_inspect_and_retrieval_never_return_backstage_facts_to_a_witness() {
    let mut s = game(json!({"npcs":{"healer":{"name":"Healer"},"ferryman":{"name":"Ferryman"}}}));
    s.world.fate_action(false,"record_fact",&json!({"request_id":"ground","subject":"player","key":"nature","aspect":"Hidden origin","text":"SECRET-CHAPEL","readers":["gm"]})).unwrap();
    s.world.fate_action(false,"observe",&json!({"request_id":"witness","who":"healer","fact_id":"ground","text":"Saw two fangs","source":"saw her yawn"})).unwrap();
    let view = s
        .world
        .fate_action(
            true,
            "inspect",
            &json!({"reader":"gm","query":"SECRET-CHAPEL"}),
        )
        .unwrap();
    assert!(!view.to_string().contains("SECRET-CHAPEL"));
    assert!(!view.to_string().contains("Hidden origin"));
    let fate = s.world.fate.as_ref().unwrap();
    assert!(fate
        .npc_view("healer")
        .to_string()
        .contains("Saw two fangs"));
    assert!(!fate
        .npc_view("healer")
        .to_string()
        .contains("SECRET-CHAPEL"));
    assert!(!fate
        .npc_view("ferryman")
        .to_string()
        .contains("Saw two fangs"));
    for reader in ["gm", "player", "healer", "ferryman"] {
        let docs = s.world.retrieval_documents(reader);
        let contains = |text: &str| {
            docs.iter()
                .any(|d| d.kind.starts_with("fate_") && d.text.contains(text))
        };
        assert_eq!(contains("SECRET-CHAPEL"), reader == "gm", "{reader}");
        assert_eq!(
            contains("Saw two fangs"),
            matches!(reader, "gm" | "healer"),
            "{reader}"
        );
    }
}

#[test]
fn a_gm_snapshot_limits_local_facts_and_does_not_copy_the_remote_catalog() {
    let mut s = game(json!({}));
    s.world.scene.location_id = "mill".into();
    for i in 0..12 {
        s.world.fate_action(false,"record_fact",&json!({"request_id":format!("mill-{i}"),"key":format!("effect-{i}"),"subject":"mill","text":format!("visible-at-mill-{i}")})).unwrap();
    }
    s.world.fate_action(false,"record_fact",&json!({"request_id":"remote","key":"code","subject":"tower","text":"REMOTE-SEALED-ARCHIVE"})).unwrap();
    let fate = s.world.fate.as_ref().unwrap();
    assert_eq!(
        fate.gm_scene_context("mill")["facts_here"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    assert!(fate.gm_scene_context("")["facts_here"]
        .as_array()
        .unwrap()
        .is_empty());
    let snapshot = gml_agents::gm_world_snapshot(&mut s.world, &BTreeSet::new(), false);
    assert!(snapshot.contains("visible-at-mill-11"));
    assert!(!snapshot.contains("REMOTE-SEALED-ARCHIVE"));
}
