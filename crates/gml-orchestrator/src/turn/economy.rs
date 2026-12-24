use super::{ev, event_kind, tool_error, tool_result, Session, Sink, ToolExecutionResult};
use serde_json::{json, Value};

pub(super) fn execute(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let world = &mut session.world;
    let before = world.player_character_export(true);
    match world.economy_action(args) {
        Ok(value) => {
            if value.get("op").is_some() && value["replayed"] != true && value["ammunition"] != true
            {
                let sheet = world.player_character_export(true);
                let mut fields = vec![];
                let mut changes = vec![];
                for field in ["inventory", "equipment", "equipment_slots", "wallet"] {
                    if before[field] != sheet[field] {
                        fields.push(field);
                        changes.push(
                            json!({"field":field,"before":before[field],"after":sheet[field]}),
                        );
                    }
                }
                sink.emit(ev(event_kind::PLAYER_CHARACTER_UPDATE,Some("GM"),json!({
                    "ok":true,"updated":fields,"changes":changes,"player_character":sheet,"economy":value
                }),None));
                if fields.contains(&"equipment") || fields.contains(&"equipment_slots") {
                    session
                        .appearance_marks
                        .entry("player".into())
                        .or_default()
                        .portrait_reference = crate::session::PortraitReference::Base;
                }
            }
            tool_result("Economy", Some(&value.to_string()), None, false)
        }
        Err(reason) => tool_error("economy", &reason, None, "invalid_economy_action", &[]),
    }
}
