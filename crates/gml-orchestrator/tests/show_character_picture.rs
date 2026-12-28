//! `show_character_picture` validates and queues one picture for the host to
//! draw after the turn; nothing is drawn or persisted by the orchestrator.

use std::sync::Arc;

use serde_json::{json, Value};

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, HandoutKind, PictureRequest, PictureSubject, Session};

fn session() -> Session {
    std::env::set_var("GM_RAG_ENABLED", "0");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = gml_stories::StoryStore::with_legacy_catalog(dir.path()).expect("open store");
    let client: Arc<dyn Backend> = Arc::new(MockClient::new());
    let world =
        gml_world::World::from_seed(&store.seed("turnvale-murder").expect("Turnvale D&D fixture"));
    Session::with_world(
        client,
        world,
        Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>),
    )
}

fn show(session: &mut Session, args: Value) -> gml_types::ToolExecutionResult {
    call(session, "show_character_picture", args)
}

fn call(session: &mut Session, tool: &str, args: Value) -> gml_types::ToolExecutionResult {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run_tool_collect(session, tool, &args))
        .1
}

fn present_npc(session: &mut Session) -> String {
    let id = session
        .world
        .npcs
        .keys()
        .next()
        .expect("a seeded NPC")
        .clone();
    session.world.scene.present_npcs.insert(id.clone());
    id
}

#[test]
fn a_character_on_the_scene_is_queued_with_the_view_and_visible_details() {
    let mut s = session();
    s.turn = 7;
    let id = present_npc(&mut s);
    let result = show(
        &mut s,
        json!({
            "character_id": id,
            "view": "  full body,\n head to toe ",
            "visible_details": "arms crossed, a smudge of soot on the cheek",
        }),
    );

    let full: Value = serde_json::from_str(&result.full).expect("json");
    assert_eq!(full["status"], "queued");
    assert_eq!(full["id"], "pic-7-1");
    assert!(
        result.model.starts_with("PICTURE QUEUED"),
        "{}",
        result.model
    );
    assert!(result.model.contains("Never mention the picture"));

    let queued = s.take_pending_pictures();
    assert_eq!(queued.len(), 1);
    let PictureRequest {
        id,
        subject: PictureSubject::Character { character_id, view },
        name,
        details,
    } = queued[0].clone()
    else {
        panic!("expected a character")
    };
    assert_eq!(id, "pic-7-1");
    assert_eq!(character_id, s.world.npcs.keys().next().unwrap().clone());
    assert_eq!(name, s.world.npc_player_label(&character_id, "player"));
    assert_eq!(view, "full body, head to toe");
    assert_eq!(details, "arms crossed, a smudge of soot on the cheek");
    assert!(
        s.take_pending_pictures().is_empty(),
        "the queue is taken once"
    );
}

#[test]
fn the_view_defaults_to_the_whole_figure_and_the_hero_can_be_shown() {
    let mut s = session();
    s.world.player_character.name = "Ada".to_string();
    show(&mut s, json!({"character_id": "Player"}));
    let queued = s.take_pending_pictures();
    let player = PictureSubject::Character {
        character_id: "player".into(),
        view: "full body, head to toe".into(),
    };
    assert_eq!(queued[0].subject, player);
    assert_eq!(queued[0].name, "Ada");

    show(&mut s, json!({"character_id": "ada"}));
    assert_eq!(s.take_pending_pictures()[0].subject, player);
}

#[test]
fn a_map_needs_no_character_and_shares_the_turn_limit_with_portraits() {
    let mut s = session();
    s.turn = 8;
    let map = json!({
        "kind":"map", "title":"  План\n местности  ",
        "visible_details":"Переправа к северу от леса.  \n  Восточнее мельница."
    });
    let result = call(&mut s, "show_illustration", map.clone());
    let full: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(full["status"], "queued");
    assert_eq!(full["kind"], "map");
    assert!(full.get("character_id").is_none());
    assert!(show(&mut s, json!({"character_id": "player"}))
        .model
        .contains("one_picture_per_turn"));
    assert_eq!(
        s.take_pending_pictures(),
        vec![PictureRequest {
            id: "pic-8-1".into(),
            subject: PictureSubject::Handout(HandoutKind::Map),
            name: "План местности".into(),
            details: "Переправа к северу от леса. Восточнее мельница.".into(),
        }]
    );

    show(&mut s, json!({"character_id":"player"}));
    assert!(call(&mut s, "show_illustration", map)
        .model
        .contains("one_picture_per_turn"));
    assert_eq!(s.pending_pictures.len(), 1);
}

#[test]
fn invalid_illustrations_leave_the_slot_free_for_a_corrected_request() {
    let mut s = session();
    for args in [
        json!({"kind":"character", "title":"Ada", "visible_details":"a face"}),
        json!({"kind":"map", "visible_details":"a path"}),
        json!({"kind":"document", "title":"Letter", "visible_details":"   "}),
    ] {
        assert!(call(&mut s, "show_illustration", args)
            .model
            .contains("code:"));
        assert!(s.pending_pictures.is_empty());
    }
    for (kind, expected) in [
        ("document", HandoutKind::Document),
        ("object", HandoutKind::Object),
    ] {
        call(
            &mut s,
            "show_illustration",
            json!({
                "kind":kind, "title":"Я".repeat(200), "visible_details":"Щ".repeat(2000)
            }),
        );
        let queued = s.take_pending_pictures();
        assert_eq!(queued[0].subject, PictureSubject::Handout(expected));
        assert_eq!(queued[0].name.chars().count(), 100);
        assert_eq!(queued[0].details.chars().count(), 1600);
    }
}

#[test]
fn only_one_picture_per_turn_and_only_for_someone_the_player_can_see() {
    let mut s = session();
    let id = present_npc(&mut s);
    show(&mut s, json!({"character_id": id}));
    let second = show(&mut s, json!({"character_id": "player"}));
    assert!(
        second.model.contains("code: one_picture_per_turn"),
        "{}",
        second.model
    );
    assert_eq!(s.pending_pictures.len(), 1);
    s.take_pending_pictures();

    let missing = show(&mut s, json!({"character_id": "nobody-here"}));
    assert!(
        missing.model.contains("code: unknown_character"),
        "{}",
        missing.model
    );

    s.world.scene.present_npcs.remove(&id);
    let absent = show(&mut s, json!({"character_id": id}));
    assert!(
        absent.model.contains("code: unknown_character"),
        "{}",
        absent.model
    );
    assert!(
        absent.model.contains("not on the scene"),
        "{}",
        absent.model
    );

    let blank = show(&mut s, json!({"character_id": "  "}));
    assert!(
        blank.model.contains("code: missing_character"),
        "{}",
        blank.model
    );
    assert!(
        s.pending_pictures.is_empty(),
        "a refused request queues nothing"
    );
}

#[test]
fn queued_pictures_are_not_part_of_the_saved_session() {
    let mut s = session();
    show(&mut s, json!({"character_id": "player"}));
    assert_eq!(s.pending_pictures.len(), 1);
    let payload = s.to_payload();
    assert!(
        !payload.to_string().contains("pic-"),
        "a queue never reaches a save"
    );
}
