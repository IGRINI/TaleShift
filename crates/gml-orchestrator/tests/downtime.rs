use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, Session};
use gml_types::Ruleset;
use gml_world::{
    canon::{CanonEvent, Scope},
    World,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}

fn campaign() -> Session {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    world
        .activate_narrative(&json!({"player_character":{
            "name":"Ari","skills":{"air magic":4},"skill_types":{"air magic":"magical"}
        }}))
        .unwrap();
    world.time.absolute_minutes = 0;
    let mut session = Session::with_world(client(), world, Arc::new(client));
    session.turn = 12;
    session
}

fn plan(days: u32) -> Value {
    json!({
        "days":days,"reason":"Work and training","work_minutes":300,
        "income":{"bronze":5},"expenses":{"bronze":2},
        "training":[
            {"skill":"air magic","minutes":60,"spell_power":"standard","casts":5},
            {"skill":"fencing","skill_type":"physical","minutes":30,"exertion":"simple","repetitions":10},
            {"skill":"logic","skill_type":"intellectual","minutes":15}
        ]
    })
}

#[tokio::test]
async fn downtime_doubles_only_the_taught_skill_across_days() {
    let mut s = campaign();
    let mut routine = plan(2);
    routine["training"][1]["with_teacher"] = json!(true);
    let (_, result) = run_tool_collect(&mut s, "resolve_downtime", &routine).await;
    let report: Value = serde_json::from_str(&result.model).unwrap();
    let skills = &report["training"];
    assert_eq!(skills[0]["xp_earned"], 130.0);
    assert_eq!(skills[0]["rank"], 8);
    assert_eq!(skills[0]["stage"], "basic");
    assert_eq!(skills[1]["minutes"], 60);
    assert_eq!(skills[1]["stamina_spent"], 60);
    assert_eq!(skills[1]["xp_earned"], 132.0);
    assert_eq!(skills[2]["xp_earned"], 30.0);
}

#[tokio::test]
async fn one_dispatch_settles_two_months_and_replays_after_save_without_new_events() {
    for native in [true, false] {
        let tools = gml_agents::rules::tools(Ruleset::Narrative, native, None, false, false);
        assert!(tools
            .iter()
            .any(|t| t["function"]["name"] == "resolve_downtime"));
    }
    assert!(gml_agents::rules::system(Ruleset::Narrative).contains("resolve_downtime"));
    let mut s = campaign();
    let (events, result) = run_tool_collect(&mut s, "resolve_downtime", &plan(60)).await;
    let report: Value =
        serde_json::from_str(&result.model).unwrap_or_else(|_| panic!("{}", result.model));
    assert_eq!(report["days_completed"], 60);
    assert_eq!(report["wallet"]["silver"], 9);
    assert_eq!(report["resources"]["mana"]["maximum"], 130);
    assert_eq!(report["resources"]["mana"]["current"], 130);
    assert_eq!(report["resources"]["stamina"]["maximum"], 118);
    assert_eq!(report["training"][0]["xp_earned"], 3900.0);
    assert_eq!(report["training"][0]["rank"], 30);
    assert_eq!(report["training"][0]["stage"], "expert");
    assert_eq!(report["training"][1]["xp_earned"], 1980.0);
    assert_eq!(report["training"][2]["xp_earned"], 900.0);
    assert_eq!(s.world.time.absolute_minutes, 86400);
    assert_eq!(s.turn_time_advances.len(), 1);
    assert_eq!(events.iter().filter(|e| e.kind == "time").count(), 1);
    assert_eq!(events.iter().filter(|e| e.kind == "skill_gain").count(), 3);
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "player_character_update")
            .count(),
        1
    );
    assert_eq!(s.world.narrative.as_ref().unwrap().revision(), 1);
    let (_,extra) = run_tool_collect(&mut s,"narrative_action",&json!({
        "op":"practice","args":{"skill":"logic","training_minutes":901,"focus":"proof","reason":"one more","request_id":"extra"}
    })).await;
    assert!(extra.model.contains("Only 900 minutes"), "{}", extra.model);

    let mut restored = Session::from_payload(&s.to_payload(), client(), Arc::new(client)).unwrap();
    let (events, replay) = run_tool_collect(&mut restored, "resolve_downtime", &plan(60)).await;
    assert!(replay.model.contains("replayed"), "{}", replay.model);
    assert!(!events.iter().any(|e| matches!(
        e.kind.as_str(),
        "skill_gain" | "time" | "player_character_update"
    )));
    assert!(restored.world.resolve_downtime(&plan(30), 12).is_err());
    assert_eq!(restored.world.time.absolute_minutes, 86400);
    assert_eq!(
        restored.world.narrative_character_export(),
        s.world.narrative_character_export()
    );
}

#[test]
fn invalid_plans_rollback_even_on_late_failure() {
    let mut s = campaign();
    let w = &mut s.world;
    w.player_character.wallet = serde_json::from_value(json!({"bronze":29})).unwrap();
    let mut costly = plan(30);
    costly["expenses"] = json!({"bronze":6});
    let mut exhausted = plan(30);
    exhausted["training"][1]["repetitions"] = json!(9999);
    let mut overlap = plan(30);
    overlap["work_minutes"] = json!(1400);
    let mut duplicate = plan(30);
    duplicate["training"][1] =
        json!({"skill":"air charms","minutes":1,"casts":1,"spell_power":"minor"});
    let mut changed_type = plan(30);
    changed_type["training"][0] = json!({"skill":"air magic","minutes":20,"skill_type":"social"});
    let state = json!(w.narrative);
    let wallet = w.player_character.wallet;
    for (bad, expected) in [
        (costly, "day 30"),
        (exhausted, "insufficient stamina"),
        (overlap, "1440"),
        (duplicate, "combine"),
        (changed_type, "established"),
        (plan(0), "366"),
        (plan(367), "366"),
    ] {
        let error = w.resolve_downtime(&bad, 12).unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert_eq!(json!(w.narrative), state);
        assert_eq!(w.player_character.wallet, wallet);
        assert_eq!(w.time.absolute_minutes, 0);
    }
    w.resolve_downtime(&plan(30), 12).unwrap();
    assert_eq!(w.time.absolute_minutes, 43200);
}

#[test]
fn calendar_and_earliest_player_event_limit_only_completed_routines() {
    let mut s = campaign();
    let w = &mut s.world;
    w.time.minutes_per_hour = 50;
    w.time.hours_per_day = 20;
    for (id, due, scope) in [
        ("later", 5100, Scope::Player),
        ("private", 600, Scope::GmPrivate),
        ("visit", 2030, Scope::Player),
    ] {
        w.world_canon.event_log.append(CanonEvent {
            event_id: id.into(),
            kind: id.into(),
            scheduled: true,
            due_minutes: due,
            scope,
            ..Default::default()
        });
    }
    let report = w.resolve_downtime(&plan(30), 12).unwrap();
    assert_eq!(report["days_completed"], 2);
    assert_eq!(report["time"]["elapsed_minutes"], 2030);
    assert_eq!(report["interruption"]["event_id"], "visit");
    assert_eq!(report["wallet"]["bronze"], 6);
    assert_eq!(report["training"][0]["active_minutes"], 120);
    assert_eq!(w.world_canon.clock_minutes, 2030);
    assert!(w.world_canon.event_log.is_resolved("private"));
    assert!(w.world_canon.event_log.is_resolved("visit"));
    assert!(w.world_canon.event_log.is_pending("later"));
}

#[test]
fn past_lessons_cannot_stop_a_skip_and_an_appointment_today_cannot_grant_a_full_day() {
    let mut s = campaign();
    let w = &mut s.world;
    w.time.absolute_minutes = 36 * 1440 + 480;
    let mut p = plan(30);
    p["stop_at"] = json!({"day":36,"hour":10,"minute":0,"reason":"Lesson"});
    assert!(w.resolve_downtime(&p, 12).is_err());
    p["stop_at"]["day"] = json!(37);
    let report = w.resolve_downtime(&p, 12).unwrap();
    assert_eq!(report["days_completed"], 0);
    assert_eq!(report["time"]["elapsed_minutes"], 120);
    assert_eq!(report["interruption"]["appointment"], "Lesson");
    assert_eq!(report["training"], json!([]));
    assert_eq!(report["income"]["bronze"], 0);
    assert!(w.player_character.wallet.is_empty());
}

#[test]
fn one_ammunition_lot_is_charged_for_the_completed_period() {
    let mut s = campaign();
    let w = &mut s.world;
    w.player_character.wallet = serde_json::from_value(json!({"gold":1})).unwrap();
    let item = w.economy_action(&json!({"op":"buy","spec":{"kind":"arrow","material":"wood","quantity":60},"name":"Arrows","request_id":"buy"})).unwrap();
    let mut p = plan(30);
    p["ammo"] = json!({"id":item["item"]["id"],"quantity":3});
    assert!(w.resolve_downtime(&p, 12).is_err());
    assert_eq!(w.time.absolute_minutes, 0);
    p["ammo"]["quantity"] = json!(2);
    let result = w.resolve_downtime(&p, 12).unwrap();
    assert_eq!(result["ammo"]["consumed"], 60);
    assert_eq!(result["ammo"]["remaining"], 0);
    assert!(!w
        .player_character
        .inventory
        .iter()
        .any(|item| item.contains("Arrows")));
}
