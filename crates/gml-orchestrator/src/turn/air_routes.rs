use super::Session;
use gml_world::canon::{engine, CanonEvent, ProposedAction, Rejection};
use serde_json::json;

pub(super) fn create(
    session: &mut Session,
    action: &ProposedAction,
    guarded: bool,
    forward: &str,
    reverse: &str,
) -> Result<Vec<CanonEvent>, Rejection> {
    if !guarded {
        return engine::apply(&mut session.world.world_canon, action, session.turn);
    }
    if let Some(state)=&mut session.world.narrative {
        let events=engine::apply(&mut session.world.world_canon,action,session.turn)?;
        state.record_air_routes(forward,reverse,&action.reason);
        return Ok(events);
    }
    let changes = [forward,reverse].into_iter().filter(|id|!id.is_empty()).map(|id|
        json!({"op":"record_fact","subject":id,"key":"route.flight","text":action.reason,"readers":["player"]})
    ).collect::<Vec<_>>();
    commit_with_fiction(
        session,
        action,
        "record_fiction",
        json!({
            "request_id":format!("air-passage.{forward}"),"reason":action.reason,"changes":changes
        }),
    )
}

pub(super) fn relocate(
    session: &mut Session,
    action: &ProposedAction,
    destination: &str,
    basis: &str,
) -> Result<Vec<CanonEvent>, Rejection> {
    if !session.world.direct_fate_air_route(destination) {
        return engine::apply(&mut session.world.world_canon, action, session.turn);
    }
    if !session.world.fate_relocation_basis(destination, basis) {
        return Err(Rejection{code:"use_air_transition".into(),reason:
            "Use move_player on the actual passage. For a separate rescue, portal or abduction, establish a relocation.player fact on this destination and pass its ID as cause_fact_id.".into()});
    }
    if let Some(state)=&mut session.world.narrative {
        let events=engine::apply(&mut session.world.world_canon,action,session.turn)?;
        state.consume_relocation(destination,basis);
        return Ok(events);
    }
    commit_with_fiction(
        session,
        action,
        "close_fact",
        json!({
            "request_id":format!("relocation.{basis}"), "fact_id":basis,"reason":action.reason
        }),
    )
}

fn commit_with_fiction(
    session: &mut Session,
    action: &ProposedAction,
    op: &str,
    args: serde_json::Value,
) -> Result<Vec<CanonEvent>, Rejection> {
    let mut staged = session.world.world_canon.clone();
    let events = engine::apply(&mut staged, action, session.turn)?;
    let previous = std::mem::replace(&mut session.world.world_canon, staged);
    if let Err(reason) = session.world.fate_action(false, op, &args) {
        session.world.world_canon = previous;
        return Err(Rejection {
            code: "invalid_fate_route".into(),
            reason,
        });
    }
    Ok(events)
}
