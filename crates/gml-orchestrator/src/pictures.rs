//! Pictures of a character the player asked to see.
//!
//! The game master asks for one with `show_character_picture` when the player
//! looks someone over. The tool only validates and queues the request: drawing
//! takes a while and needs the image service, so the host takes the queue after
//! the turn (see [`Session::take_pending_pictures`]) and draws it then, once the
//! narration is complete.

use serde_json::{json, Value};

use gml_types::ToolExecutionResult;

use crate::helpers::{json_compact, tool_error, tool_result};
use crate::session::Session;

const PLAYER_ID: &str = "player";
/// A picture takes seconds to minutes to draw, so one request per turn.
const MAX_PICTURES_PER_TURN: usize = 1;
const MAX_VIEW_CHARS: usize = 120;
const MAX_DETAILS_CHARS: usize = 900;
const DEFAULT_VIEW: &str = "full body, head to toe";
const REMINDER: &str = "Describe what the player sees in words, as you normally would. Never mention the picture, tools, or image generation to the player.";

/// One picture the player is to be shown after the turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureRequest {
    /// Unique within the chat (`pic-<turn>-<n>`).
    pub id: String,
    /// Roster id of the character, or `player`.
    pub character_id: String,
    /// The label the player knows the character by.
    pub name: String,
    pub view: String,
    pub details: String,
}

/// One line of text of at most `limit` characters.
fn clip(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars()
        .take(limit)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The character a request names, and the label the player knows them by.
fn resolve(session: &Session, wanted: &str) -> Result<(String, String), String> {
    let world = &session.world;
    let lowered = wanted.to_lowercase();
    let player_name = world.player_character.name.trim();
    if lowered == PLAYER_ID || (!player_name.is_empty() && player_name.to_lowercase() == lowered) {
        let name = if player_name.is_empty() {
            "You".to_string()
        } else {
            player_name.to_string()
        };
        return Ok((PLAYER_ID.to_string(), name));
    }
    let npc_id = world
        .npcs
        .keys()
        .find(|id| id.to_lowercase() == lowered)
        .cloned()
        .ok_or_else(|| {
            format!(
                "no character has the id `{wanted}`. Use an exact roster id of a character on the \
                 scene, or `player` for the player's own character."
            )
        })?;
    if !world.scene.present_npcs.contains(&npc_id) {
        return Err(format!(
            "`{npc_id}` is not on the scene, so the player cannot see them."
        ));
    }
    let name = world.npc_player_label(&npc_id, PLAYER_ID);
    Ok((npc_id, name))
}

/// `show_character_picture`.
pub(crate) fn run(session: &mut Session, args: &Value) -> ToolExecutionResult {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let wanted = text("character_id");
    if wanted.is_empty() {
        return tool_error(
            "show_character_picture",
            "character_id is required: a roster id of a character on the scene, or `player`.",
            None,
            "missing_character",
            &[],
        );
    }
    let (character_id, name) = match resolve(session, wanted) {
        Ok(found) => found,
        Err(message) => {
            return tool_error(
                "show_character_picture",
                &message,
                None,
                "unknown_character",
                &[("character_id", json!(wanted))],
            )
        }
    };
    if session.pending_pictures.len() >= MAX_PICTURES_PER_TURN {
        return tool_error(
            "show_character_picture",
            "one picture is already coming for this turn; ask for another one on a later turn.",
            None,
            "one_picture_per_turn",
            &[],
        );
    }

    let view = {
        let view = clip(text("view"), MAX_VIEW_CHARS);
        if view.is_empty() {
            DEFAULT_VIEW.to_string()
        } else {
            view
        }
    };
    let request = PictureRequest {
        id: format!(
            "pic-{}-{}",
            session.turn,
            session.pending_pictures.len() + 1
        ),
        character_id,
        name: name.clone(),
        view: view.clone(),
        details: clip(text("visible_details"), MAX_DETAILS_CHARS),
    };
    let payload = json!({
        "ok": true,
        "status": "queued",
        "id": request.id,
        "character_id": request.character_id,
        "view": request.view,
    });
    session.pending_pictures.push(request);
    tool_result(
        &json_compact(&payload),
        Some(&format!(
            "PICTURE QUEUED\ncharacter: {name}\nview: {view}\nThe player will see this picture right after your reply."
        )),
        Some(REMINDER),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_flattened_and_bounded() {
        assert_eq!(clip("  a \n b\t c ", 20), "a b c");
        assert_eq!(clip(&"word ".repeat(100), 12), "word word wo");
        assert_eq!(clip("", 5), "");
    }
}
