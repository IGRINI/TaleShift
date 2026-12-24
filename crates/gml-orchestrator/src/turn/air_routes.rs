use super::{
    arg_str, ev, event_kind, json_compact, reject_travel_to, sync_canon_move_time, tool_error,
    tool_result, Session, Sink, ToolExecutionResult, TravelToExecution,
};
use gml_world::canon::{engine, Action, CanonEvent, ProposedAction, Rejection};
use serde_json::{json, Value};
use std::sync::LazyLock;

pub(super) fn requested(input: &str) -> bool {
    static FLIGHT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?x)^\s*(?:полет|перелет|flight)\s*[.!]?$|\b(?:",
            r"(?:по|пере|про|до|при|у|вы|за|под|от|об|вз|в|с)?(?:лечу|летим|лететь|летаю|летаем|летать)",
            r"|(?:я|мы)\s+(?:по|пере|про|до|при|у|вы|за|под|от|об|вз|в|с)?летел[аи]?",
            r"|(?:совершаю|начинаю|продолжаю|кастую|использую|активирую)\s+(?:заклинание\s+|магию\s+)?(?:пере|по)лета?",
            r"|(?:отправляюсь|перехожу)\s+в\s+полет",
            r"|парю|парим|взмываю|взмываем|пикирую|пикируем|летя|перелетая|пролетая",
            r"|по\s+воздуху|в\s+полете|на\s+крыльях|воздушным\s+путем",
            r"|(?:поднимаюсь|взмыть|подняться|взмываю)\s+в\s+(?:небо|воздух)",
            r"|fly|flying|flew|take\s+(?:flight|to\s+the\s+air)|by\s+air|on\s+my\s+wings|soar|glide",
            r")\b"
        )).unwrap()
    });
    explicit_action(input, &FLIGHT)
}

pub(super) fn teleport_requested(input: &str) -> bool {
    static TELEPORT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?x)\b(?:телепортируюсь|телепортируемся|телепортироваться|телепортирую\s+себя",
            r"|телепортом|телепорт(?:ация)?\s+(?:в|на|к|до)",
            r"|(?:кастую|использую|применяю|активирую|совершаю)\s+(?:заклинание\s+)?телепорт(?:ацию|ации)?",
            r"|teleport|teleporting|cast\s+teleportation|by\s+teleportation)\b"
        )).unwrap()
    });
    explicit_action(input, &TELEPORT)
}

fn explicit_action(input: &str, pattern: &regex::Regex) -> bool {
    static EXCLUDED: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?x)\b(?:не|без|вместо|если|могу\s+ли|можно\s+ли|умею|способен|способна|учусь|научиться",
            r"|no|not|never|without|instead\s+of|if|can\s+i|could\s+i|don['’]t|won['’]t|can['’]t)\b"
        ))
        .unwrap()
    });
    let Some(input) = crate::player_input::PlayerInput::parse(input) else {
        return false;
    };
    let action = input.action.to_lowercase().replace('ё', "е");
    action
        .split_inclusive(['.', ',', ';', '!', '?', '\n'])
        .any(|clause| {
            !clause.ends_with('?')
                && pattern
                    .find_iter(clause)
                    .any(|verb| !EXCLUDED.is_match(&clause[..verb.start()]))
        })
}

pub(super) fn selected(session: &Session) -> &str {
    let mode = session.movement_mode.as_str();
    if mode.is_empty() {
        return "";
    }
    static WALK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\b(?:пешком|шагом|иду пешком|walk|walking|on foot)\b").unwrap()
    });
    static RUN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"\b(?:бегом|(?:по|до|при|у|вы|за|под|от|в)?бегу|бежим|run|running|sprint)\b",
        )
        .unwrap()
    });
    let text = &session.last_player_action;
    if teleport_requested(text) {
        "teleport"
    } else if requested(text) {
        if airborne(mode) {
            mode
        } else {
            ""
        }
    } else if explicit_action(text, &RUN) {
        "run"
    } else if explicit_action(text, &WALK) {
        "walk"
    } else {
        mode
    }
}

fn airborne(mode: &str) -> bool {
    matches!(mode, "wings" | "magic" | "flying_mount" | "airship")
}

pub(super) fn wants_teleport(session: &Session) -> bool {
    selected(session) == "teleport" || teleport_requested(&session.last_player_action)
}

fn wants_flight(session: &Session) -> bool {
    airborne(selected(session)) || requested(&session.last_player_action)
}

pub(super) fn transport(session: &Session) -> Option<gml_world::atlas_travel::MovementMode> {
    let choice = selected(session);
    if choice.is_empty() || choice == "walk" {
        return None;
    }
    session.world.movement_mode(choice)
}

pub(super) fn ground_speed(mode: Option<&gml_world::atlas_travel::MovementMode>) -> u32 {
    mode.filter(|m| !m.airborne() && m.speed > 0)
        .map_or(5, |m| m.speed)
}

const INTENT_REQUIRED: &str = "The current player action does not explicitly request flight. Do not fly, charge flight costs or invent a flight ability. Honor the requested ground movement using a normal route, or explain the obstacle.";

pub(super) fn check_direct_mode(session: &Session, args: &Value) -> Option<ToolExecutionResult> {
    if args["teleport"] == true {
        return None;
    }
    if wants_teleport(session) && session.world.narrative.is_some() {
        return Some(tool_error(
            "travel_to",
            "Use teleport=true for the selected teleportation mode.",
            None,
            "teleport_required",
            &[],
        ));
    }
    if !wants_flight(session) {
        return (!args["flight_method"].is_null()
            || !args["elapsed_minutes"].is_null()
            || args["open_sky_confirmed"] == true)
            .then(|| {
                tool_error(
                    "travel_to",
                    INTENT_REQUIRED,
                    None,
                    "flight_not_requested",
                    &[],
                )
            });
    }
    if session.world.narrative.is_none() {
        return None;
    }
    let destination = arg_str(args, "destination_place_id").trim();
    if session.world.direct_air_route(destination) {
        return Some(tool_error(
            "travel_to",
            "Use move_player with the existing flight-only transition and flight_method.",
            None,
            "use_air_transition",
            &[],
        ));
    }
    let method = arg_str(args, "flight_method");
    if airborne(method)
        && (!airborne(selected(session)) || method == selected(session))
        && args["elapsed_minutes"].as_i64().is_some_and(|m| m > 0)
        && args["network_id"].is_null()
    {
        return None;
    }
    Some(tool_error(
        "travel_to",
        "The player chose flight. No movement or time was committed. Correct the call now: supply the selected available flight_method and positive elapsed_minutes, omit network_id. For a planned hex use world_atlas travel with the chosen air mode. If flight is unavailable, stay here and explain why.",
        None,
        "flight_parameters_required",
        &[],
    ))
}

pub(super) fn check_atlas_mode(session: &Session, args: &Value) -> Option<ToolExecutionResult> {
    let mode = arg_str(args, "mode");
    let choice = selected(session);
    if !choice.is_empty() && choice != mode {
        return Some(tool_error(
            "world_atlas",
            "Use the selected movement mode.",
            None,
            "movement_mode_mismatch",
            &[],
        ));
    }
    let flying = airborne(mode);
    if mode == "teleport" || flying == wants_flight(session) {
        return None;
    }
    let (message, code) = if flying {
        (INTENT_REQUIRED, "flight_not_requested")
    } else {
        ("The player chose flight. No movement or time was committed. Retry world_atlas travel now with the chosen available air mode (magic, wings, flying_mount or airship). If unavailable, stay here and explain why.", "flight_parameters_required")
    };
    Some(tool_error(
        "world_atlas",
        message,
        Some("World map"),
        code,
        &[],
    ))
}

pub(super) fn check_passage(session: &Session, id: &str, args: &Value) -> Result<(), String> {
    let choice = selected(session);
    let method = args["flight_method"].as_str();
    if session.world.air_route(id) && airborne(choice) && method.is_some_and(|m| m != choice) {
        return Err("Use the selected flight method.".into());
    }
    let access = session
        .world
        .flight_access(id, method.or_else(|| airborne(choice).then_some(choice)))?;
    if access.is_some() && !wants_flight(session) {
        return Err(INTENT_REQUIRED.into());
    }
    let canon = &session.world.world_canon;
    if access.is_none()
        && session.world.narrative.is_some()
        && canon.transition(id).is_some_and(|edge| {
            canon
                .place(&edge.to_place)
                .is_some_and(|p| p.is_visited() && p.sky_access() == Some(true))
                && canon
                    .place(&edge.from_place)
                    .is_some_and(|p| p.sky_access() == Some(true))
        })
        && airborne(choice)
    {
        return Err(
            "Use travel_to with the selected flight method for this open-air destination.".into(),
        );
    }
    if choice == "teleport"
        && canon
            .transition(id)
            .is_some_and(|edge| canon.place(&edge.to_place).is_some_and(|p| p.is_visited()))
    {
        return Err("Use travel_to with teleport=true for the selected destination.".into());
    }
    if access.is_none()
        && session.world.narrative.is_some()
        && canon.transition(id).is_some_and(|edge| {
            canon
                .atlas_hex_for_place(&edge.from_place)
                .zip(canon.atlas_hex_for_place(&edge.to_place))
                .is_some_and(|(from, to)| from != to)
        })
        && wants_flight(session)
    {
        return Err("The player chose flight. Use a flight to the target hex or a visited open-air place instead of a ground crossing.".into());
    }
    Ok(())
}

pub(super) fn fly(
    session: &mut Session,
    destination: &str,
    args: &Value,
    sink: &Sink,
) -> TravelToExecution {
    let method = arg_str(args, "flight_method");
    let reason = arg_str(args, "reason").trim();
    if let Err(message) = session.world.check_direct_flight(destination, method) {
        return reject_travel_to(destination, "flight_unavailable", message, sink);
    }
    let origin = session.world.world_canon.player_place_id.clone();
    let before_time = session.world.time_export();
    let before_clock = session.world.world_canon.clock_minutes;
    let transport = session.world.movement_mode(method);
    let proposed = ProposedAction::new(
        Action::FlyPlayer {
            destination_place_id: destination.into(),
            flight_method: method.into(),
            elapsed_minutes: args["elapsed_minutes"].as_i64().unwrap_or_default(),
            open_sky_confirmed: args["open_sky_confirmed"] == true,
        },
        "gm",
        reason,
    );
    let events = match engine::apply(&mut session.world.world_canon, &proposed, session.turn) {
        Ok(events) => events,
        Err(err) => return reject_travel_to(destination, &err.code, err.reason, sink),
    };
    if let Some(mode) = transport {
        session.world.move_ridden_mount(&mode);
    }
    let elapsed = sync_canon_move_time(session, sink, before_time, before_clock, "", reason);
    session.world.refresh_scene_from_canon();
    sink.emit(ev(
        event_kind::SCENE_UPDATE,
        Some("GM"),
        session.world.scene_export(),
        None,
    ));
    let payload = json!({
        "ok":true, "status":"travelled", "flight_method":method,
        "origin_place_id":origin, "destination_place_id":destination, "place_id":destination,
        "title":session.world.scene.title, "elapsed_minutes":elapsed,
        "clock_minutes":session.world.world_canon.clock_minutes, "events":events.len(),
        "current":session.world.time_export(), "time_summary":session.world.time_summary()
    });
    let model = format!(
        "Flew directly by {method} to '{}' ({destination}) in {elapsed} min. Time: {}",
        session.world.scene.title,
        session.world.model_time_summary(),
    );
    TravelToExecution {
        result: tool_result(&json_compact(&payload), Some(&model), None, false),
        rejected: false,
    }
}

pub(super) fn teleport(
    session: &mut Session,
    destination: &str,
    args: &Value,
    sink: &Sink,
) -> TravelToExecution {
    if !args["network_id"].is_null()
        || !args["flight_method"].is_null()
        || args["open_sky_confirmed"] == true
        || (!args["elapsed_minutes"].is_null() && args["elapsed_minutes"] != 0)
    {
        return reject_travel_to(
            destination,
            "invalid_teleport",
            "Teleportation is instantaneous. Omit flight, duration and network fields.",
            sink,
        );
    }
    let origin = session.world.world_canon.player_place_id.clone();
    if let Err(message) = session.world.teleport_player(destination, session.turn) {
        return reject_travel_to(destination, "teleport_unavailable", message, sink);
    }
    session.world.time.last_advance_reason = arg_str(args, "reason").to_owned();
    sink.emit(ev(
        event_kind::SCENE_UPDATE,
        Some("GM"),
        session.world.scene_export(),
        None,
    ));
    let payload = json!({
        "ok":true, "status":"teleported", "origin_place_id":origin,
        "destination_place_id":destination, "place_id":destination, "title":session.world.scene.title,
        "elapsed_minutes":0, "clock_minutes":session.world.world_canon.clock_minutes
    });
    let model = format!("Teleported instantly to '{}' ({destination}). No intermediate places visited. Time unchanged.",session.world.scene.title);
    TravelToExecution {
        result: tool_result(&json_compact(&payload), Some(&model), None, false),
        rejected: false,
    }
}

pub(super) fn create(
    session: &mut Session,
    action: &ProposedAction,
    guarded: bool,
    forward: &str,
    reverse: &str,
) -> Result<Vec<CanonEvent>, Rejection> {
    let events = engine::apply(&mut session.world.world_canon, action, session.turn)?;
    if guarded {
        if let Some(state) = &mut session.world.narrative {
            state.record_air_routes(forward, reverse, &action.reason);
        }
    }
    Ok(events)
}

pub(super) fn relocate(
    session: &mut Session,
    action: &ProposedAction,
    destination: &str,
    basis: &str,
) -> Result<Vec<CanonEvent>, Rejection> {
    if !session.world.direct_air_route(destination) {
        return engine::apply(&mut session.world.world_canon, action, session.turn);
    }
    if !session.world.relocation_basis(destination, basis) {
        return Err(Rejection{code:"use_air_transition".into(),reason:
            "Use move_player on the actual passage. For a separate rescue, portal or abduction, establish a relocation.player fact on this destination and pass its ID as cause_fact_id.".into()});
    }
    let events = engine::apply(&mut session.world.world_canon, action, session.turn)?;
    if let Some(state) = &mut session.world.narrative {
        state.consume_relocation(destination, basis);
    }
    Ok(events)
}
