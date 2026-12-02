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
    assert_eq!(
        s.world.flight_access("air", None).unwrap(),
        Some(("wings", "player/ability.flight.wings.ritual"))
    );
    fact(&mut s, "injury", "player", "restriction.flight.wings");
    fact(&mut s, "levitate", "player", "ability.flight.magic");
    let mut loaded = Session::from_payload(&s.to_payload(), client(), factory).unwrap();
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
