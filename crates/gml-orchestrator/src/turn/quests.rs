use gml_world::World;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{tool_error, tool_result, ToolExecutionResult};

pub(super) fn execute(world: &mut World, args: &Value) -> ToolExecutionResult {
    let result = perform(world, args);
    match result {
        Ok(value) => tool_result("Quest journal", Some(&value.to_string()), None, false),
        Err(reason) => tool_error("quest", &reason, None, "invalid_quest_action", &[]),
    }
}

fn perform(world: &mut World, args: &Value) -> Result<Value, String> {
    let mut fields = args.as_object().cloned().ok_or("Expected quest fields")?;
    let op = fields.remove("op").ok_or("Missing quest operation")?;
    match op.as_str() {
        Some("list") => {
            if let Some(id) = fields.get("id").and_then(Value::as_str) {
                let quest = world
                    .quests
                    .iter()
                    .find(|q| q.terms.id == id)
                    .ok_or("Unknown quest id")?;
                return Ok(json!(quest));
            }
            Ok(json!(world
                .quests
                .iter()
                .map(|quest| json!({
                    "id":quest.terms.id,"title":quest.terms.title,"status":quest.status
                }))
                .collect::<Vec<_>>()))
        }
        Some("offer") => world.offer_quest(&Value::Object(fields)),
        Some("accept" | "advance" | "arrive" | "complete" | "fail") => {
            fields.insert("action".into(), op);
            let mut result = world.update_quest(&Value::Object(fields))?;
            if result["reward_coins"].is_object() && result["status"] == "completed" {
                result["wallet"] = json!(world.player_character.wallet);
            }
            if matches!(result["status"].as_str(), Some("completed" | "failed")) {
                if let Some(change) =
                    world.quest_reputation(result["id"].as_str().unwrap_or_default())
                {
                    result["reputation"] = change;
                }
            }
            Ok(result)
        }
        _ => Err("Unknown quest operation".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JournalAction {
    op: String,
    id: String,
    label: Option<String>,
}

pub(super) fn player_input(world: &mut World, raw: &str) -> Result<(String, String), String> {
    let action: JournalAction = serde_json::from_str(raw).map_err(|_| "Invalid quest selection")?;
    let (decision, quest) = match action.op.as_str() {
        "accept" => ("Accepted", world.accept_quest(&action.id)?),
        "abandon" => ("Abandoned", world.abandon_quest(&action.id)?),
        _ => return Err("The player can only accept or abandon quests from the journal".into()),
    };
    let label = action
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| quest["title"].as_str().unwrap_or(&action.id));
    Ok((
        label.chars().take(250).collect(),
        format!("{decision} quest: {quest}"),
    ))
}
