use serde_json::{json, Value};

pub const SHOW_CHARACTER_PICTURE_TOOL: &str = "show_character_picture";
pub const SHOW_ILLUSTRATION_TOOL: &str = "show_illustration";
pub const ILLUSTRATION_TITLE_CHARS: usize = 100;
pub const ILLUSTRATION_DETAILS_CHARS: usize = 1600;

/// The picture tools offered to the GM while image generation is on.
pub fn build_picture_gm_tools() -> Vec<Value> {
    vec![character_picture(), illustration()]
}

fn character_picture() -> Value {
    json!({"type": "function", "function": {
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
    }})
}

fn illustration() -> Value {
    json!({"type": "function", "function": {
        "name": SHOW_ILLUSTRATION_TOOL,
        "description": "Show a picture in the chat when the player asks to see a map, plan, document or object, or examines one closely. Use map for a requested area sketch even without a physical map. Use only what the player can see or already knows. Use show_character_picture for people. At most one picture per turn across both tools.",
        "parameters": {"type": "object", "additionalProperties": false,
            "required": ["kind", "title", "visible_details"],
            "properties": {
                "kind": {"type": "string", "enum": ["map", "document", "object"],
                    "description": "map for terrain, routes, street maps and floor plans, document for letters, drawings and diagrams, object for a close view of an item."},
                "title": {"type": "string", "minLength": 1, "maxLength": ILLUSTRATION_TITLE_CHARS,
                    "description": "Short player-facing caption in the response language."},
                "visible_details": {"type": "string", "minLength": 1, "maxLength": ILLUSTRATION_DETAILS_CHARS,
                    "description": "Self-contained visual description for an artist with no story context. For a map specify orientation, relative positions, landmarks, connections, visible markings and the party's position if known. For an item give its shape, materials and distinguishing marks. Omit unexplored details, internal IDs and GM-only facts."}
            }
        }
    }})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_asks_for_a_character_and_nothing_hidden() {
        let tools = build_picture_gm_tools();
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
