use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, ClientFactory, Session};
use gml_world::{
    canon::{self, Action, PassageDirectionality, Place, ProposedAction},
    World,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}
fn fact(session: &mut Session, id: &str, subject: &str, key: &str) {
    session
        .world
        .narrative_action(
            "record_fact", id,
            &json!({"reason":"Established in the scene","fact":{"subject":subject,"key":key,"text":id,"readers":["player"]}}),
            1,
        )
        .unwrap();
}
fn move_args(id: &str) -> Value {
    json!({"transition_id":id,"reason":"reach the roof"})
}

fn outdoor_session() -> Session {
    let seed = json!({"id":"harbor","title":"Harbor","public_intro":"Rising tide",
        "scene":{"id":"yard","location_id":"yard","title":"Yard","description":"An open yard","items":[],"exits":[]}});
    let mut world = World::from_seed_with_dice_seed(&seed, 43);
    world
        .activate_narrative(
            &json!({"player_character":{"name":"Courier"},"scene":{"open_sky":true}}),
        )
        .unwrap();
    for (id, kind) in [
        ("roof", "roof"),
        ("cellar", "room"),
        ("tower", "scene"),
        ("far", "field"),
    ] {
        let mut place = Place {
            place_id: id.into(),
            name: id.into(),
            kind: kind.into(),
            default_description: "Stone tiles overlook the quay.".into(),
            ..Default::default()
        };
        if id != "far" {
            place.mark_visited();
        }
        world.world_canon.insert_place(place);
    }
    Session::with_world(client(), world, Arc::new(client))
}

fn flight(destination: &str) -> Value {
    json!({"destination_place_id":destination,"flight_method":"wings","elapsed_minutes":7,"reason":"Fly over the harbor"})
}

fn offers_flight(session: &mut Session, id: &str) -> bool {
    session.world.player_state_export()["location_graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["id"] == id && node["can_request_flight"] == true)
}

#[tokio::test]
async fn direct_flight_lands_once_without_a_route_and_survives_reload() {
    let mut s = outdoor_session();
    assert!(!offers_flight(&mut s, "roof"));
    fact(&mut s, "gift", "player", "ability.flight.wings.gift");
    assert!(offers_flight(&mut s, "roof"));
    assert!(!offers_flight(&mut s, "cellar"));
    assert!(!offers_flight(&mut s, "far"));
    let before = s.world.world_canon.clock_minutes;
    let (events, result) = run_tool_collect(&mut s, "travel_to", &flight("roof")).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(payload["flight_method"], "wings", "{payload}");
    assert_eq!(s.world.scene.location_id, "roof");
    assert_eq!(s.world.time.absolute_minutes, before + 7);
    assert_eq!(events.iter().filter(|e| e.kind == "time").count(), 1);
    assert_eq!(
        events.iter().filter(|e| e.kind == "scene_update").count(),
        1
    );
    let mut loaded = Session::from_payload(&s.to_payload(), client(), Arc::new(client)).unwrap();
    let canon = &loaded.world.world_canon;
    assert_eq!(canon.player_place_id, "roof");
    assert_eq!(canon.clock_minutes, before + 7);
    assert!(canon.transitions.is_empty() && canon.travel_networks.is_empty());
    assert_eq!(
        canon
            .event_log
            .events
            .iter()
            .filter(|e| e.kind == "fly_player")
            .count(),
        1
    );
    assert!(!canon.place("far").unwrap().is_visited());
    assert!(offers_flight(&mut loaded, "yard"));
}

#[tokio::test]
async fn flight_skips_the_ground_chain_and_cannot_take_off_indoors() {
    let mut s = outdoor_session();
    fact(&mut s, "gift", "player", "ability.flight.wings");
    for (from, to) in [("yard", "cellar"), ("cellar", "roof")] {
        s.world.world_canon.insert_transition(canon::Transition {
            transition_id: format!("{from}_to_{to}"),
            from_place: from.into(),
            to_place: to.into(),
            visible: true,
            blocked_by: "locked gate".into(),
            ..Default::default()
        });
    }
    let before = s.world.world_canon.transitions.clone();
    s.world
        .world_canon
        .place_mut("yard")
        .unwrap()
        .set_open_sky(false);
    let mut request = flight("roof");
    request["open_sky_confirmed"] = json!(true);
    assert!(!offers_flight(&mut s, "roof"));
    let (_, refused) = run_tool_collect(&mut s, "travel_to", &request).await;
    assert!(refused.model.contains("flight_unavailable"));
    s.world
        .world_canon
        .place_mut("yard")
        .unwrap()
        .set_open_sky(true);
    let (_, result) = run_tool_collect(&mut s, "travel_to", &request).await;
    assert_eq!(s.world.scene.location_id, "roof", "{}", result.full);
    assert_eq!(s.world.world_canon.transitions, before);
    assert!(!s
        .world
        .world_canon
        .event_log
        .events
        .iter()
        .any(|e| e.place_id == "cellar"));
}

#[tokio::test]
async fn direct_flight_respects_live_restrictions_and_legacy_sky_confirmation() {
    let mut s = outdoor_session();
    let before = s.world.world_canon.clock_minutes;
    let (_, missing) = run_tool_collect(&mut s, "travel_to", &flight("roof")).await;
    assert!(missing.model.contains("flight_unavailable"));
    fact(&mut s, "wings", "player", "ability.flight.wings");
    for destination in ["cellar", "yard", "far", "missing", "tower"] {
        let mut request = flight(destination);
        request["open_sky_confirmed"] = json!(destination != "tower");
        let (_, result) = run_tool_collect(&mut s, "travel_to", &request).await;
        assert!(result.full.starts_with("(tool error:"), "{}", result.full);
    }
    for (key, value) in [
        ("network_id", json!("road")),
        ("elapsed_minutes", json!(0)),
        ("flight_method", json!("magic")),
    ] {
        let mut request = flight("roof");
        request[key] = value;
        run_tool_collect(&mut s, "travel_to", &request).await;
    }
    fact(&mut s, "storm", "roof", "restriction.flight");
    assert!(!offers_flight(&mut s, "roof"));
    run_tool_collect(&mut s, "travel_to", &flight("roof")).await;
    fact(&mut s, "injury", "player", "restriction.flight.wings");
    let mut request = flight("tower");
    request["open_sky_confirmed"] = json!(true);
    run_tool_collect(&mut s, "travel_to", &request).await;
    assert_eq!(s.world.world_canon.clock_minutes, before);
    assert_eq!(s.world.world_canon.player_place_id, "yard");
    assert!(!s
        .world
        .world_canon
        .event_log
        .events
        .iter()
        .any(|e| e.kind == "fly_player"));
    fact(&mut s, "lift", "player", "ability.flight.magic");
    request["flight_method"] = json!("magic");
    let (_, result) = run_tool_collect(&mut s, "travel_to", &request).await;
    assert_eq!(s.world.scene.location_id, "tower", "{}", result.full);
}

#[tokio::test]
async fn flight_belongs_to_a_local_path_and_live_sources_survive_loading() {
    let seed = json!({"id":"harbor","title":"Harbor","public_intro":"Rising tide","public_facts":["The tide is rising"],
        "scene":{"id":"courtyard","location_id":"courtyard","title":"Courtyard","description":"A complete courtyard","items":[],"exits":[]}});
    let mut world = World::from_seed_with_dice_seed(&seed, 43);
    world
        .activate_narrative(&json!({"player_character":{"name":"Courier"}}))
        .unwrap();
    let factory: ClientFactory = Arc::new(client);
    let mut s = Session::with_world(client(), world, factory.clone());
    let origin = s.world.world_canon.player_place_id.clone();
    let mut roof = Place {
        place_id: "roof".into(),
        name: "Roof".into(),
        kind: "roof".into(),
        default_description: "Stone tiles overlook the quay.".into(),
        ..Default::default()
    };
    roof.mark_visited();
    s.world.world_canon.insert_place(roof);
    for id in ["stairs", "air"] {
        let action = Action::CreatePassage {
            passage_id: id.into(),
            forward_transition_id: id.into(),
            reverse_transition_id: String::new(),
            from_place: origin.clone(),
            to_place: "roof".into(),
            directionality: PassageDirectionality::OneWay,
            forward_label: id.into(),
            reverse_label: String::new(),
            kind: "path".into(),
            time_cost: 1,
            risk: "none".into(),
        };
        canon::apply(
            &mut s.world.world_canon,
            &ProposedAction::new(action, "gm", "established path"),
            1,
        )
        .unwrap();
    }
    s.world.refresh_scene_from_canon();
    assert!(s
        .world
        .narrative_action("record_fact", "bad", &json!({"reason":"crossing","fact":{"key":"route.flight","subject":"missing","text":"gap","readers":["player"]}}), 1)
        .is_err());
    fact(&mut s, "crossing", "air", "route.flight");
    let before = s.world.player_state_export();
    let air = before["scene"]["exits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["transition_id"] == "air")
        .unwrap();
    assert_eq!(air["passable"], false);
    assert_eq!(air["requires_flight"], true);
    let (_, blocked) = run_tool_collect(&mut s, "move_player", &move_args("air")).await;
    assert!(
        blocked.model.contains("flight_required"),
        "{}",
        blocked.model
    );
    let (_, relocation) = run_tool_collect(
        &mut s,
        "relocate_player",
        &json!({"destination_place_id":"roof","elapsed_minutes":1,"reason":"fly there"}),
    )
    .await;
    assert!(
        relocation.model.contains("use_air_transition"),
        "{}",
        relocation.full
    );
    let (_, network) = run_tool_collect(
        &mut s,
        "travel_to",
        &json!({"destination_place_id":"roof","reason":"fly there"}),
    )
    .await;
    assert!(
        network.model.contains("use_air_transition"),
        "{}",
        network.full
    );
    assert_eq!(s.world.world_canon.player_place_id, origin);
    assert!(s.world.world_canon.transition("stairs").unwrap().passable);
    let mut rescued = Session::from_payload(&s.to_payload(), client(), factory.clone()).unwrap();
    fact(&mut rescued, "crane", "roof", "relocation.player");
    let (_,lift)=run_tool_collect(&mut rescued,"relocate_player",&json!({
        "destination_place_id":"roof","elapsed_minutes":1,"reason":"The crane lifts the hero","cause_fact_id":"roof/relocation.player"
    })).await;
    assert_eq!(
        rescued.world.world_canon.player_place_id, "roof",
        "{}",
        lift.model
    );
    assert!(!rescued
        .world
        .relocation_basis("roof", "roof/relocation.player"));
    fact(&mut s, "ritual", "player", "ability.flight.wings.ritual");
    let (_, direct) = run_tool_collect(&mut s, "travel_to", &flight("roof")).await;
    assert!(direct.model.contains("use_air_transition"));
    assert_eq!(
        s.world.flight_access("air", None).unwrap(),
        Some(("wings", "player/ability.flight.wings.ritual"))
    );
    fact(&mut s, "injury", "player", "restriction.flight.wings");
    fact(&mut s, "levitate", "player", "ability.flight.magic");
    let mut loaded = Session::from_payload(&s.to_payload(), client(), factory).unwrap();
    assert!(offers_flight(&mut loaded, "roof"));
    let view = loaded.world.player_state_export();
    let edges = view["location_graph"]["edges"].as_array().unwrap();
    assert_eq!(
        edges.iter().find(|row| row["id"] == "air").unwrap()["requires_flight"],
        true
    );
    assert!(edges
        .iter()
        .find(|row| row["id"] == "stairs")
        .unwrap()
        .get("requires_flight")
        .is_none());
    assert!(loaded.world.flight_access("air", Some("wings")).is_err());
    assert_eq!(
        loaded.world.flight_access("air", None).unwrap(),
        Some(("magic", "player/ability.flight.magic"))
    );
    let mut args = move_args("air");
    args["flight_method"] = json!("magic");
    let (_, applied) = run_tool_collect(&mut loaded, "move_player", &args).await;
    assert_eq!(
        loaded.world.world_canon.player_place_id, "roof",
        "{}",
        applied.full
    );
}
