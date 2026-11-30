//! The GM tool that shows the player a picture of a character on request.
//!
//! It is not part of the static catalog: like the creative-mode block it follows
//! a runtime setting (image generation), so the catalog and its cache prefix stay
//! as they are and the tool is appended to the visible list only while pictures
//! are on.

use serde_json::{json, Value};

pub const SHOW_CHARACTER_PICTURE_TOOL: &str = "show_character_picture";

/// The picture tools offered to the GM while image generation is on.
pub fn build_picture_gm_tools() -> Vec<Value> {
    vec![json!({"type": "function", "function": {
        "name": SHOW_CHARACTER_PICTURE_TOOL,
        "description":
            "Show the player a picture of one character. Call it ONLY when the player asks to \
    see someone or looks a character over closely: for example examines them from head to toe, \
    studies their face, outfit, wounds or a small detail. Never for ordinary dialogue, passing \
    glances, or a character the player cannot see. At most one picture per turn. The picture is \
    drawn after the neutral full-body reference and scene portrait, using the permanent \
    reference for identity and the current scene for continuity. It appears right after your reply; you still narrate what the player sees in \
    words as usual and never mention the picture, this tool or image generation. Keep the \
    recorded appearance current (update_character) before asking for a picture of a changed \
    look. Put only what the player can actually see into visible_details, never hidden or \
    GM-only facts.",
        "parameters": {"type": "object", "properties": {
            "character_id": {"type": "string",
                              "description": "Roster id of a character on the scene, or \"player\" for the player's own character."},
            "view": {"type": "string",
                      "description": "What the picture shows, for example \"full body, head to toe\", \"face close-up\", \"the hands and the rings\". Default: full body."},
            "visible_details": {"type": "string",
                                 "description": "A vivid, self-contained description for an image model that knows nothing about the story or the game: who or what is shown, pose and action, expression, clothing, props, the surroundings and the light, in plain concrete words. No names, plot or hidden facts. Be generous with detail about the action; the recorded look is added automatically."},
        }, "required": ["character_id"], "additionalProperties": false},
    }})]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_asks_for_a_character_and_nothing_hidden() {
        let tools = build_picture_gm_tools();
        assert_eq!(tools.len(), 1);
        let function = &tools[0]["function"];
        assert_eq!(function["name"], SHOW_CHARACTER_PICTURE_TOOL);
        assert_eq!(function["parameters"]["required"], json!(["character_id"]));
        assert_eq!(function["parameters"]["additionalProperties"], json!(false));
        let description = function["description"].as_str().unwrap();
        for policy in [
            "ONLY when the player asks",
            "At most one picture per turn",
            "never hidden or GM-only facts",
        ] {
            assert!(description.contains(policy), "missing: {policy}");
        }
    }
}
