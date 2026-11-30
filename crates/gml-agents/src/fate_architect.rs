use crate::architect_runner::{
    architect_turn, ArchitectConfig, ArchitectOutput, ArchitectStream, ToolApplication,
};
use gml_llm::{Backend, BackendError};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy)]
pub enum FateAuthor {
    World,
    Story,
    Character,
}

struct Author<'a> {
    kind: FateAuthor,
    references: &'a [String],
}

fn sheet() -> Value {
    let action = json!({"type":"string","enum":["overcome","create_advantage","attack","defend"]});
    let text = json!({"type":"string"});
    let stunt = json!({"type":"object","required":["name","action","skill","condition","bonus"],"properties":{
        "name":text,"action":action,"skill":text,"condition":text,"bonus":{"type":"integer","minimum":0,"maximum":2},
        "zone_attack":{"type":"boolean","description":"Permit an attack on everyone in a zone when the stunt condition holds."}
    }});
    let technique = json!({"type":"object","required":["name","school","action","skill","effect"],"properties":{
        "name":text,"school":text,"action":action,"skill":text,"effect":text,"permission":text,"targets":text,"conditions":text,
        "aliases":{"type":"array","items":text}
    }});
    json!({"type":"object","additionalProperties":false,"properties":{
        "name":{"type":"string"},"pronouns":{"type":"string"},"background":{"type":"string"},
        "current_appearance":{"type":"string"},"physical_type":{"type":"string"},"distinctive_features":{"type":"string"},
        "aspects":{"type":"array","items":{"type":"string"}},
        "skills":{"type":"object","additionalProperties":{"type":"integer","minimum":0,"maximum":4}},
        "stunts":{"type":"array","items":{"anyOf":[text,stunt]}},"refresh":{"type":"integer","minimum":1,"maximum":20},
        "techniques":{"type":"array","items":technique}
    }})
}

impl ArchitectConfig for Author<'_> {
    fn system_prompt(&self) -> &str {
        match self.kind {
            FateAuthor::World => "You are the world architect for a standalone Fate Condensed campaign. Author places, factions, public premises and private causes in world_lore. Facts and aspects describe what is true. Magic fatigue, when relevant, is contextual fiction that lasts until an actual respite. Use read_fate_draft and edit_fate_draft to persist requested edits. Reply in the user's language.",
            FateAuthor::Story => "You are the story architect for Fate Condensed. Author a playable opening with a public situation, private truth, scene, roster and optionally a Fate protagonist. Use four actions, aspects and skills; do not generate D&D mechanics or spell costs. Keep secrets out of public fields. Use read_fate_draft and edit_fate_draft to persist edits. Reply in the user's language.",
            FateAuthor::Character => "You are the character architect for Fate Condensed. Write a high concept, trouble and up to three other aspects, a starting skill pyramid (+4,+3,+3,+2,+2,+2,+1,+1,+1,+1), stunts and refresh. Use stable English lower-case skill identifiers. Keep magical techniques fictional, without slots, mana, a stress price or per-scene use limits. Discuss the hero's identity with the player. Read and edit the sheet with the supplied tools. Reply in the user's language.",
        }
    }

    fn extra_system_blocks(&self) -> Vec<String> {
        self.references.to_vec()
    }

    fn tools(&self) -> Vec<Value> {
        let properties = match self.kind {
            FateAuthor::Character => sheet()["properties"].clone(),
            FateAuthor::World => json!({
                "title":{"type":"string"},"genre":{"type":"string"},"tone":{"type":"string"},"world_size":{"type":"string"},"population":{"type":"string"},"public_premise":{"type":"string"},
                "world_lore":{"type":"object","description":"World bible. Use name, genre, tone, scale, public_premise, hidden_premise as strings; world_laws, public-facing locations (regions), cultures, factions (power_centers), conflicts, hidden_secrets, location_rules as string arrays."}
            }),
            FateAuthor::Story => json!({
                "title":{"type":"string"},"story_brief":{"type":"string"},"public_intro":{"type":"string"},"hidden_truth":{"type":"string"},
                "player_character":sheet(),"public_facts":{"type":"array","items":{"type":"string"}},
                "scene":{"type":"object","description":"id, location_id, title, description, present_npcs (list of NPC ids), items and exits"},
                "npcs":{"type":"array","items":{"type":"object","description":"id, name, role, persona, secret, aspects and skills"}}
            }),
        };
        vec![
            json!({"type":"function","function":{"name":"read_fate_draft","description":"Read the current draft.","parameters":{"type":"object","properties":{},"additionalProperties":false}}}),
            json!({"type":"function","function":{"name":"edit_fate_draft","description":"Update the supplied fields only. Include complete replacement arrays. Omitted fields are preserved.","parameters":{"type":"object","properties":properties,"additionalProperties":false}}}),
        ]
    }
    fn normalize_draft(&self, draft: &Value) -> Value {
        let mut clean = draft.as_object().cloned().unwrap_or_default();
        let tools = self.tools();
        let supported = &tools[1]["function"]["parameters"]["properties"];
        clean.retain(|key, _| supported.get(key).is_some());
        Value::Object(clean)
    }
    fn apply_tool(
        &self,
        name: &str,
        args: &Map<String, Value>,
        draft: &mut Value,
    ) -> ToolApplication {
        let mut changed = false;
        let result = match name {
            "read_fate_draft" => draft.to_string(),
            "edit_fate_draft" => {
                let updates = self.normalize_draft(&Value::Object(args.clone()));
                if let Some(updates) = updates.as_object() {
                    for (key, value) in updates {
                        if !value.is_null() && draft.get(key) != Some(value) {
                            if value.is_object() && draft[key].is_object() {
                                draft[key]
                                    .as_object_mut()
                                    .unwrap()
                                    .extend(value.as_object().unwrap().clone());
                            } else {
                                draft[key] = value.clone();
                            }
                            changed = true;
                        }
                    }
                }
                if changed {
                    "Draft updated.".to_string()
                } else {
                    "No changes.".to_string()
                }
            }
            _ => "Unknown Fate architect tool.".into(),
        };
        ToolApplication {
            args: Value::Object(args.clone()),
            changed,
            result,
        }
    }
    fn finalize_draft(&self, draft: Value) -> Value {
        draft
    }
}

pub async fn fate_architect_turn(
    kind: FateAuthor,
    client: &dyn Backend,
    history: &[Value],
    refs: &[String],
    draft: &Value,
    message: &str,
    sink: &mut (dyn ArchitectStream + Send),
) -> Result<ArchitectOutput, BackendError> {
    architect_turn(
        &Author {
            kind,
            references: refs,
        },
        client,
        history,
        draft,
        message,
        sink,
    )
    .await
}
