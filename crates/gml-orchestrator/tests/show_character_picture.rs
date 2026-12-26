//! `show_character_picture` validates and queues one picture for the host to
//! draw after the turn; nothing is drawn or persisted by the orchestrator.

use std::sync::Arc;

use serde_json::{json, Value};

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, PictureRequest, Session};

fn session() -> Session {
    std::env::set_var("GM_RAG_ENABLED", "0");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = gml_stories::StoryStore::with_legacy_catalog(dir.path()).expect("open store");
    let client: Arc<dyn Backend> = Arc::new(MockClient::new());
    let world = gml_world::World::from_seed(&store.seed("turnvale-murder").expect("Turnvale D&D fixture"));
    Session::with_world(
        client,
        world,
        Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>),
    )
}

fn show(session: &mut Session, args: Value) -> gml_types::ToolExecutionResult {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run_tool_collect(session, "show_character_picture", &args))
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
        character_id,
        name,
        view,
        details,
    } = queued[0].clone();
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
    assert_eq!(queued[0].character_id, "player");
    assert_eq!(queued[0].name, "Ada");
    assert_eq!(queued[0].view, "full body, head to toe");

    show(&mut s, json!({"character_id": "ada"}));
    assert_eq!(s.take_pending_pictures()[0].character_id, "player");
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
