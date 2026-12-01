use super::{arg_str, tool_error, tool_result, Session, Sink, ToolExecutionResult};
use serde_json::{json, Value};

pub(super) fn note_conditions(session: &mut Session) {
    let Some(state) = &session.world.narrative else {
        return;
    };
    const PREFIX: &str = "CURRENT NARRATIVE CONDITIONS ";
    let current = json!({
        "place": session.world.encounter_place_id(),
        "facts": state.scene_facts(&session.world, "gm")
    });
    let context = format!("{PREFIX}{current}");
    let previous = session
        .gm_messages
        .iter()
        .rev()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .find(|message| message.starts_with(PREFIX));
    if previous != Some(context.as_str()) {
        session
            .gm_messages
            .push(json!({"role":"user","content":context}));
    }
}

pub(super) fn execute(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let error = |message: &str| {
        tool_error(
            "narrative_action",
            message,
            None,
            "invalid_narrative_action",
            &[],
        )
    };
    let op = arg_str(args, "op");
    let mut input = args.get("args").cloned().unwrap_or_else(|| json!({}));
    let Some(fields) = input.as_object_mut() else {
        return error("args must be an object");
    };
    let supplied = fields.remove("request_id");
    let request_id = supplied.as_ref().and_then(Value::as_str).or(sink.call_id());
    if op != "inspect" && request_id.is_none_or(|id| id.trim().is_empty()) {
        return error("request_id required");
    }
    let id = format!("gm:{}:{}", session.turn, request_id.unwrap_or("inspect"));
    match session
        .world
        .narrative_action(op, &id, &input, session.turn.max(0) as u64)
    {
        Ok(result) => tool_result("Narrative", Some(&result.to_string()), None, false),
        Err(reason) => error(&reason),
    }
}
