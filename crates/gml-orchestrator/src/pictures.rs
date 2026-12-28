use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use gml_agents::pictures::{
    ILLUSTRATION_DETAILS_CHARS, ILLUSTRATION_TITLE_CHARS, SHOW_CHARACTER_PICTURE_TOOL,
    SHOW_ILLUSTRATION_TOOL,
};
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

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoutKind {
    Map,
    Document,
    Object,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureSubject {
    Character { character_id: String, view: String },
    Handout(HandoutKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureRequest {
    pub id: String,
    pub subject: PictureSubject,
    pub name: String,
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

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

pub(crate) fn character(session: &mut Session, args: &Value) -> ToolExecutionResult {
    let wanted = text(args, "character_id");
    if wanted.is_empty() {
        return tool_error(
            SHOW_CHARACTER_PICTURE_TOOL,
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
                SHOW_CHARACTER_PICTURE_TOOL,
                &message,
                None,
                "unknown_character",
                &[("character_id", json!(wanted))],
            )
        }
    };
    let view = {
        let view = clip(text(args, "view"), MAX_VIEW_CHARS);
        if view.is_empty() {
            DEFAULT_VIEW.to_string()
        } else {
            view
        }
    };
    queue(
        session,
        PictureSubject::Character { character_id, view },
        name,
        clip(text(args, "visible_details"), MAX_DETAILS_CHARS),
    )
}

pub(crate) fn handout(session: &mut Session, args: &Value) -> ToolExecutionResult {
    let Ok(kind) = serde_json::from_value(args["kind"].clone()) else {
        return tool_error(
            SHOW_ILLUSTRATION_TOOL,
            "kind must be map, document or object.",
            None,
            "invalid_illustration_kind",
            &[],
        );
    };
    let title = clip(text(args, "title"), ILLUSTRATION_TITLE_CHARS);
    let details = clip(text(args, "visible_details"), ILLUSTRATION_DETAILS_CHARS);
    if title.is_empty() || details.is_empty() {
        return tool_error(
            SHOW_ILLUSTRATION_TOOL,
            "Supply a short title and self-contained visible_details.",
            None,
            "missing_illustration_details",
            &[],
        );
    }
    queue(session, PictureSubject::Handout(kind), title, details)
}

fn queue(
    session: &mut Session,
    subject: PictureSubject,
    name: String,
    details: String,
) -> ToolExecutionResult {
    let id = format!(
        "pic-{}-{}",
        session.turn,
        session.pending_pictures.len() + 1
    );
    let mut payload = json!({"ok": true, "status": "queued", "id": id});
    let (tool, summary) = match &subject {
        PictureSubject::Character { character_id, view } => {
            payload["character_id"] = json!(character_id);
            payload["view"] = json!(view);
            (
                SHOW_CHARACTER_PICTURE_TOOL,
                format!("character: {name}\nview: {view}"),
            )
        }
        PictureSubject::Handout(kind) => {
            payload["kind"] = json!(kind);
            (SHOW_ILLUSTRATION_TOOL, format!("title: {name}"))
        }
    };
    if session.pending_pictures.len() >= MAX_PICTURES_PER_TURN {
        return tool_error(
            tool,
            "one picture is already coming for this turn; ask for another one on a later turn.",
            None,
            "one_picture_per_turn",
            &[],
        );
    }
    session.pending_pictures.push(PictureRequest {
        id,
        subject,
        name,
        details,
    });
    tool_result(
        &json_compact(&payload),
        Some(&format!(
            "PICTURE QUEUED\n{summary}\nThe player will see this picture right after your reply."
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
