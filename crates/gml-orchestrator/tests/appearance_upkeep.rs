//! A character's recorded look follows the fiction and fades with time: the
//! engine remembers when `current_appearance` was written, asks the game master
//! once when the review time has passed, and lets a lasting mark be taken away.

use std::sync::Arc;

use serde_json::{json, Value};

use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::session::AppearanceMark;
use gml_orchestrator::{run_tool_collect, Session};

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

fn call(
    session: &mut Session,
    name: &str,
    args: Value,
) -> (Vec<gml_types::Event>, gml_types::ToolExecutionResult) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run_tool_collect(session, name, &args))
}

fn soak_the_player(session: &mut Session, review_hours: Option<i64>) {
    look_of_the_player(
        session,
        "soaked to the skin, hair plastered to the face",
        review_hours,
    );
}

/// Writing the very same look again is no change, so tests that write twice use
/// two different looks.
fn look_of_the_player(session: &mut Session, look: &str, review_hours: Option<i64>) {
    let mut args = json!({
        "target": "player",
        "fields": {"current_appearance": look},
        "reason": "the fiction changed how the hero looks",
    });
    if let Some(hours) = review_hours {
        args["appearance_review_hours"] = json!(hours);
    }
    let (_events, result) = call(session, "update_character", args);
    assert!(
        result.full.contains("current_appearance"),
        "{}",
        result.full
    );
}

fn wait(session: &mut Session, minutes: i64) -> gml_types::ToolExecutionResult {
    call(
        session,
        "advance_time",
        json!({"minutes": minutes, "reason": "waiting"}),
    )
    .1
}

#[test]
fn a_written_look_is_marked_with_its_review_time() {
    let mut s = session();
    let now = s.world.time.absolute_minutes;
    soak_the_player(&mut s, Some(6));
    let mark = s.appearance_marks["player"];
    assert_eq!(mark.set_at, now);
    assert_eq!(mark.review_at, now + 6 * 60);

    // Anything but the look leaves the marks alone.
    let before = s.appearance_marks.clone();
    call(
        &mut s,
        "update_character",
        json!({"target": "player", "fields": {"speed": "30 ft."}, "reason": "boots"}),
    );
    assert_eq!(s.appearance_marks, before);
}

#[test]
fn time_passing_asks_the_game_master_once_to_review_the_look() {
    let mut s = session();
    soak_the_player(&mut s, Some(6));

    let early = wait(&mut s, 5 * 60);
    assert!(
        !early.model.contains("APPEARANCE CHECK"),
        "too early: {}",
        early.model
    );

    let due = wait(&mut s, 2 * 60);
    assert!(due.model.contains("APPEARANCE CHECK"), "{}", due.model);
    assert!(
        due.model.contains("soaked to the skin"),
        "the recorded look is quoted: {}",
        due.model
    );
    assert!(due.model.contains("recorded 7 hours ago"), "{}", due.model);
    assert!(due.model.contains("distinctive_features_remove"));
    assert!(
        !due.full.contains("APPEARANCE CHECK"),
        "the machine payload stays untouched"
    );

    let again = wait(&mut s, 12 * 60);
    assert!(
        !again.model.contains("APPEARANCE CHECK"),
        "asked once: {}",
        again.model
    );

    // Writing a new look starts a new review; writing the same one does not.
    soak_the_player(&mut s, Some(3));
    assert!(!wait(&mut s, 4 * 60).model.contains("APPEARANCE CHECK"));
    look_of_the_player(&mut s, "mud to the knees, a torn sleeve", Some(3));
    assert!(wait(&mut s, 4 * 60).model.contains("APPEARANCE CHECK"));
}

#[test]
fn a_lasting_look_is_never_reviewed_and_the_default_is_a_day() {
    let mut s = session();
    soak_the_player(&mut s, Some(0));
    assert_eq!(s.appearance_marks["player"].review_at, 0);
    assert!(!wait(&mut s, 72 * 60).model.contains("APPEARANCE CHECK"));

    look_of_the_player(&mut s, "burned, covered in soot", None);
    let mark = s.appearance_marks["player"];
    assert_eq!(mark.review_at - mark.set_at, 24 * 60);
    assert!(!wait(&mut s, 23 * 60).model.contains("APPEARANCE CHECK"));
    assert!(wait(&mut s, 2 * 60).model.contains("APPEARANCE CHECK"));
}

#[test]
fn an_absent_npc_is_asked_about_when_they_are_back_in_the_scene() {
    let mut s = session();
    let npc_id = s.world.npcs.keys().next().expect("a seeded NPC").clone();
    let (_events, result) = call(
        &mut s,
        "update_character",
        json!({
            "target": "npc",
            "npc_id": npc_id,
            "fields": {"current_appearance": "arm in a bloody bandage"},
            "reason": "wounded",
            "appearance_review_hours": 12,
        }),
    );
    assert!(
        result.full.contains("current_appearance"),
        "{}",
        result.full
    );
    assert!(s.appearance_marks.contains_key(&npc_id));

    // The review time is long past, but the NPC is not on the scene.
    assert!(s.world.time.absolute_minutes > 2);
    s.appearance_marks.insert(
        npc_id.clone(),
        AppearanceMark {
            set_at: 1,
            review_at: 2,
            ..Default::default()
        },
    );
    s.world.scene.present_npcs.remove(&npc_id);
    let (_events, away) = call(&mut s, "get_world_fact", json!({"query": "the weather"}));
    assert!(
        !away.model.contains("APPEARANCE CHECK"),
        "not on the scene: {}",
        away.model
    );

    s.world.scene.present_npcs.insert(npc_id.clone());
    let (_events, back) = call(&mut s, "get_world_fact", json!({"query": "the roads"}));
    assert!(back.model.contains("APPEARANCE CHECK"), "{}", back.model);
    assert!(back.model.contains("arm in a bloody bandage"));
    assert!(back.model.contains(&format!("({npc_id})")));
    assert!(
        back.model.contains("recorded 7 hours ago"),
        "{}",
        back.model
    );
}

#[test]
fn gm_chooses_the_portrait_source_before_the_card_changes_and_the_choice_survives_reload() {
    use gml_orchestrator::session::PortraitReference;
    let mut s = session();
    let mut args = json!({"target":"player","fields":{"current_appearance":"a blue cloak"},
                          "portrait_reference":"other","reason":"changed clothes"});
    let before = s.world.player_character.current_appearance.clone();
    assert!(call(&mut s, "update_character", args.clone())
        .1
        .full
        .contains("portrait_reference must be base or current"));
    assert_eq!(s.world.player_character.current_appearance, before);
    args["portrait_reference"] = json!("current");
    call(&mut s, "update_character", args);
    assert_eq!(
        s.appearance_marks["player"].portrait_reference,
        PortraitReference::Current
    );
    assert_eq!(
        s.to_payload()["appearance_marks"]["player"]["portrait_reference"],
        "current"
    );
    let restored = Session::from_payload(
        &s.to_payload(),
        Arc::new(MockClient::new()),
        Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>),
    )
    .unwrap();
    assert_eq!(
        restored.appearance_marks["player"].portrait_reference,
        PortraitReference::Current
    );
}

#[test]
fn marks_survive_a_save() {
    let mut s = session();
    soak_the_player(&mut s, Some(6));
    let payload = s.to_payload();
    assert_eq!(
        payload["appearance_marks"]["player"]["review_at"],
        json!(s.appearance_marks["player"].review_at)
    );

    let restored = Session::from_payload(
        &payload,
        Arc::new(MockClient::new()) as Arc<dyn Backend>,
        Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>),
    )
    .expect("restore");
    assert_eq!(restored.appearance_marks, s.appearance_marks);

    let fresh = session();
    assert!(
        fresh.to_payload().get("appearance_marks").is_none(),
        "no marks, nothing stored"
    );
}

#[test]
fn a_lasting_mark_can_be_taken_away_for_the_player_and_for_npcs() {
    let mut s = session();
    call(
        &mut s,
        "update_character",
        json!({
            "target": "player",
            "fields": {"distinctive_features_add": ["pale scar across the left forearm"]},
            "reason": "the wound healed",
        }),
    );
    assert!(s
        .world
        .player_character
        .distinctive_features
        .contains("pale scar across the left forearm"));

    let (_events, result) = call(
        &mut s,
        "update_character",
        json!({
            "target": "player",
            "fields": {"distinctive_features_remove": ["SCAR"]},
            "reason": "the healer closed it",
        }),
    );
    let full: Value = serde_json::from_str(&result.full).expect("json");
    assert_eq!(full["updated"], json!(["distinctive_features"]));
    assert!(!s
        .world
        .player_character
        .distinctive_features
        .to_lowercase()
        .contains("scar"));

    let npc_id = s.world.npcs.keys().next().expect("a seeded NPC").clone();
    call(
        &mut s,
        "update_character",
        json!({
            "target": "npc",
            "npc_id": npc_id,
            "fields": {"distinctive_features_add": ["fresh burn on the left palm"]},
            "reason": "touched the forge",
        }),
    );
    let before = s.world.npcs[&npc_id].distinctive_features.clone();
    assert!(before.contains("fresh burn on the left palm"));

    let (_events, result) = call(
        &mut s,
        "update_character",
        json!({
            "target": "npc",
            "npc_id": npc_id,
            "fields": {"distinctive_features_remove": ["fresh burn"]},
            "reason": "treated by the healer",
        }),
    );
    let full: Value = serde_json::from_str(&result.full).expect("json");
    assert_eq!(full["updated"], json!(["distinctive_features"]));
    let after = s.world.npcs[&npc_id].distinctive_features.clone();
    assert!(!after.contains("fresh burn"));
    assert!(
        before.len() > after.len(),
        "only the named trait went: {before} -> {after}"
    );

    // A vague or unmatched name removes nothing.
    let (_events, vague) = call(
        &mut s,
        "update_character",
        json!({
            "target": "npc",
            "npc_id": npc_id,
            "fields": {"distinctive_features_remove": ["a", "no such trait"]},
            "reason": "nothing to remove",
        }),
    );
    let full: Value = serde_json::from_str(&vague.full).expect("json");
    assert_eq!(full["updated"], json!([]));
    assert_eq!(s.world.npcs[&npc_id].distinctive_features, after);
}

#[test]
fn a_hit_point_change_asks_whether_a_wound_shows() {
    let mut s = session();
    let (_events, hurt) = call(
        &mut s,
        "update_character",
        json!({
            "target": "player",
            "fields": {"hp": {"current": 4, "max": 9}},
            "reason": "a blade caught the arm",
        }),
    );
    assert!(
        hurt.model
            .contains("A change in hit points usually shows on the body"),
        "{}",
        hurt.model
    );
    assert!(hurt.model.contains("current_appearance"));
    assert!(
        !hurt.full.contains("hit points usually"),
        "the machine payload stays untouched"
    );

    let (_events, recorded) = call(
        &mut s,
        "update_character",
        json!({
            "target": "player",
            "fields": {
                "hp": {"current": 3, "max": 9},
                "current_appearance": "left sleeve cut open, blood running down the forearm",
            },
            "reason": "the wound bled on",
            "appearance_review_hours": 12,
        }),
    );
    assert!(
        !recorded
            .model
            .contains("A change in hit points usually shows on the body"),
        "the look was recorded together with the damage: {}",
        recorded.model
    );

    let (_events, other) = call(
        &mut s,
        "update_character",
        json!({"target": "player", "fields": {"speed": "25 ft."}, "reason": "limping"}),
    );
    assert!(!other.model.contains("hit points usually"));
}
