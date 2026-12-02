use gml_world::World;
use serde_json::Value;

pub(crate) fn permitted_while_pending(tool: &str, args: &Value) -> bool {
    match tool {
        "world_atlas" => matches!(args["op"].as_str(), Some("search" | "inspect")),
        "quest" => args["op"] == "list",
        "bestiary" => matches!(
            args["op"].as_str(),
            Some("creature_types" | "search" | "get" | "encounter")
        ),
        "fate_action" => matches!(
            args["op"].as_str(),
            Some(
                "inspect"
                    | "invoke"
                    | "share_invoke"
                    | "pass"
                    | "roll"
                    | "conclude"
                    | "absorb"
                    | "answer_compel"
                    | "concede"
            )
        ),
        "ask_player"
        | "read_state"
        | "get_memory"
        | "get_world_fact"
        | "show_character_picture" => true,
        _ => false,
    }
}

pub(crate) fn player_input(
    world: &mut World,
    text: &str,
) -> Result<Option<(String, Value)>, String> {
    let Some(raw) = text.strip_prefix("/fate ") else {
        return Ok(None);
    };
    let decision: Value = serde_json::from_str(raw).map_err(|_| "Invalid Fate decision")?;
    let op = decision["op"]
        .as_str()
        .ok_or("Missing decision operation")?;
    let args = decision
        .get("args")
        .filter(|v| v.is_object())
        .ok_or("Missing decision fields")?;
    let label = decision["label"].as_str().unwrap_or(op);
    let result = world.fate_action(true, op, args)?;
    Ok(Some((label.chars().take(250).collect(), result)))
}
