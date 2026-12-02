use super::Session;
use gml_world::canon::{engine, CanonEvent, ProposedAction, Rejection};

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
