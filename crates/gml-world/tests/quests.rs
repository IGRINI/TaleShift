use gml_world::{
    canon::engine, Action, PassageDirectionality, Place, ProposedAction, Transition, World,
};
use serde_json::{json, Value};

fn world() -> World {
    World::from_seed_with_dice_seed(
        &json!({"scene":{"title":"Guild hall","location_id":"guild"}}),
        9,
    )
}

fn offer() -> Value {
    json!({
        "id":"beacon","title":"Tend the beacon","description":"Signal the approaching ferry.",
        "giver":"Harbor guild","destination":"Harbor beacon","difficulty":"moderate",
        "reward":"12 silver coins","objectives":["Light the beacon","Report to the harbor master"]
    })
}

fn update(world: &mut World, action: &str, extra: Value) -> Result<Value, String> {
    let mut args = json!({"id":"beacon","action":action});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    world.update_quest(&args)
}

fn establish_beacon_route(world: &mut World) {
    world.world_canon.insert_place(Place {
        place_id: "island".into(),
        name: "Harbor beacon".into(),
        ..Default::default()
    });
    let origin = world.encounter_place_id().to_owned();
    for (id, from, to) in [
        ("outbound", origin.as_str(), "island"),
        ("home", "island", origin.as_str()),
    ] {
        world.world_canon.insert_transition(Transition {
            transition_id: id.into(),
            passage_id: "causeway".into(),
            directionality: PassageDirectionality::Bidirectional,
            from_place: from.into(),
            to_place: to.into(),
            label: "Causeway".into(),
            kind: "road".into(),
            visible: true,
            passable: true,
            time_cost: 15,
            risk: "none".into(),
            ..Default::default()
        });
    }
}

fn walk(world: &mut World, exit: &str) {
    let action = Action::MovePlayer {
        transition_id: exit.into(),
    };
    engine::apply(
        &mut world.world_canon,
        &ProposedAction::new(action, "gm", "Walk the causeway"),
        1,
    )
    .unwrap();
    world.refresh_scene_from_canon();
}

#[test]
fn reaching_an_unexplored_destination_advances_only_accepted_quests() {
    let mut world = world();
    let mut offer = offer();
    offer["destination_id"] = json!("island");
    assert!(world.offer_quest(&offer).is_err());
    establish_beacon_route(&mut world);
    let offered = world.offer_quest(&offer).unwrap();
    assert_eq!(offered["status"], "offered");
    assert!(offered.get("destination_id").is_none());
    let mut second = offer.clone();
    second["id"] = json!("second");
    world.offer_quest(&second).unwrap();
    assert!(update(&mut world, "advance", json!({"objective_index":0})).is_err());
    assert!(world.accept_quest("missing").is_err());
    assert_eq!(world.accept_quest("beacon").unwrap()["arrived"], false);
    walk(&mut world, "outbound");
    let journal = &world.player_state_export()["quests"];
    assert_eq!(journal[0]["destination_id"], "island");
    assert_eq!(journal[0]["arrived"], true);
    assert_eq!(journal[1]["arrived"], false);
    assert_eq!(world.offer_quest(&offer).unwrap(), journal[0]);
    assert_eq!(world.accept_quest("second").unwrap()["arrived"], true);
    walk(&mut world, "home");
    assert_eq!(world.player_quests()[0]["arrived"], true);
}

#[test]
fn named_current_location_is_reached_when_the_player_accepts() {
    let mut world = world();
    let mut offer = offer();
    offer["destination"] = json!(world.scene.title.to_uppercase());
    world.offer_quest(&offer).unwrap();
    let accepted = world.accept_quest("beacon").unwrap();
    assert_eq!(accepted["arrived"], true);
    assert_eq!(accepted["destination_id"], world.encounter_place_id());
    assert!(accepted.get("acceptance_place_id").is_none());
}

#[test]
fn newly_generated_destination_requires_actual_arrival_and_pays_once_in_each_ruleset() {
    for mode in ["dnd", "narrative"] {
        let mut world = world();
        let hero = json!({"player_character":{"name":"Reed","inventory":["Rope"]}});
        if mode == "narrative" {
            world.activate_narrative(&hero).unwrap();
        }
        let start = world.player_character.card_revision;
        let offered = offer();
        world.offer_quest(&offered).unwrap();
        let active = world.accept_quest("beacon").unwrap();
        assert_eq!(world.accept_quest("beacon").unwrap(), active);
        assert!(active.get("acceptance_place_id").is_none());
        let accepted_snapshot = json!(world.quests);
        world.restore_quests(&accepted_snapshot).unwrap();
        let guild = world.encounter_place_id().to_owned();
        assert!(update(&mut world, "arrive", json!({"destination_id":guild})).is_err());
        assert!(update(&mut world, "advance", json!({"objective_index":3})).is_err());
        assert!(update(&mut world, "arrive", json!({"destination_id":"island"})).is_err());
        assert!(update(&mut world, "complete", json!({})).is_err());
        establish_beacon_route(&mut world);
        walk(&mut world, "outbound");
        let arrived = update(&mut world, "arrive", json!({"destination_id":"island"})).unwrap();
        assert_eq!(arrived["destination_id"], "island");
        assert!(arrived.get("arrival_place_id").is_none());
        update(&mut world, "advance", json!({"objective_index":0})).unwrap();
        walk(&mut world, "home");
        assert!(update(&mut world, "complete", json!({})).is_err());
        for _ in 0..2 {
            update(&mut world, "advance", json!({"objective_index":1})).unwrap();
        }
        let done = update(&mut world, "complete", json!({})).unwrap();
        assert_eq!(done["status"], "completed");
        assert!(world.abandon_quest("beacon").is_err());
        let snapshot = json!(world.quests);
        world.restore_quests(&snapshot).unwrap();
        assert_eq!(update(&mut world, "complete", json!({})).unwrap(), done);
        assert_eq!(world.offer_quest(&offered).unwrap(), done);
        assert_eq!(world.player_character.card_revision, start + 1);
        let character = world.player_character_export(true);
        assert_eq!(character["wallet"]["silver"], 12);
        assert!(character["inventory"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v != "12 silver coins"));
        if mode == "narrative" {
            assert_eq!(
                world.narrative_character_package()["inventory"],
                character["inventory"]
            );
        }
    }
}

#[test]
fn abandoning_an_offer_or_active_quest_preserves_progress_without_payment() {
    for active in [false, true] {
        let mut world = world();
        world.offer_quest(&offer()).unwrap();
        if active {
            world.accept_quest("beacon").unwrap();
            update(&mut world, "advance", json!({"objective_index":0})).unwrap();
        }
        let abandoned = world.abandon_quest("beacon").unwrap();
        assert_eq!(abandoned["status"], "abandoned");
        assert_eq!(abandoned["objectives"][0]["done"], active);
        assert!(abandoned.get("acceptance_place_id").is_none());
        world.restore_quests(&json!(world.quests)).unwrap();
        assert_eq!(world.abandon_quest("beacon").unwrap(), abandoned);
        assert!(world.accept_quest("beacon").is_err());
        assert!(update(&mut world, "advance", json!({"objective_index":1})).is_err());
        assert!(update(&mut world, "complete", json!({})).is_err());
        assert!(world.player_character.wallet.is_empty());
        assert_eq!(world.player_character.card_revision, 0);
    }
}

#[test]
fn malformed_offers_conflicting_retries_and_invalid_snapshots_are_atomic() {
    let mut world = world();
    for (field, invalid) in [
        ("id", json!("")),
        ("difficulty", json!("weird")),
        ("objectives", json!(["", "x"])),
        ("status", json!("completed")),
    ] {
        let mut bad = offer();
        bad[field] = invalid;
        assert!(world.offer_quest(&bad).is_err());
        assert!(world.quests.is_empty());
    }
    world.offer_quest(&offer()).unwrap();
    let mut changed = offer();
    changed["reward"] = json!("100 gold");
    assert!(world.offer_quest(&changed).is_err());
    assert!(update(&mut world, "fail", json!({"reason":"Too late"})).is_err());
    world.accept_quest("beacon").unwrap();
    assert!(update(&mut world, "fail", json!({"reason":" "})).is_err());
    let failed = update(&mut world, "fail", json!({"reason":"Ship left"})).unwrap();
    assert_eq!(failed["reason"], "Ship left");
    assert!(world.abandon_quest("beacon").is_err());
    assert_eq!(
        update(&mut world, "fail", json!({"reason":"Ship left"})).unwrap(),
        failed
    );
    assert!(update(&mut world, "complete", json!({})).is_err());
    assert!(world.accept_quest("beacon").is_err());
    assert_eq!(world.player_character.card_revision, 0);
    let snapshot = json!(world.quests);
    let mut invalid = snapshot.clone();
    invalid[0]["status"] = json!("completed");
    assert!(world.restore_quests(&invalid).is_err());
    assert!(world
        .restore_quests(&json!([snapshot[0], snapshot[0]]))
        .is_err());
    assert_eq!(json!(world.quests), snapshot);
}
