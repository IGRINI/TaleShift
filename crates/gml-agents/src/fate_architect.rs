use crate::architect_runner::{
    architect_turn, creative_mode_block, ArchitectConfig, ArchitectKind, ArchitectOutput,
    ArchitectStream, ToolApplication,
};
use gml_llm::{Backend, BackendError};
use gml_world::fate::{authoring, FateState};
use serde_json::{json, Map, Value};

#[derive(Clone, Copy)]
pub enum FateAuthor {
    World(crate::WorldArchitectOptions),
    Story(crate::StoryArchitectOptions),
    Character(crate::CharacterArchitectOptions),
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
        "id":text,"name":text,"school":text,"action":action,"skill":text,"effect":text,"permission":text,"targets":text,"conditions":text,
        "aliases":{"type":"array","items":text}
    }});
    let strings = json!({"type":"array","items":text});
    let aspect = json!({"type":"object","required":["name"],"properties":{
        "kind":{"type":"string","enum":["concept","trouble","relationship","free"]},"name":text
    }});
    let personal = json!({"type":"object","required":["key","text"],"properties":{
        "key":text,"text":text,"aspect":text
    }});
    json!({"type":"object","additionalProperties":false,"properties":{
        "name":text,"pronouns":{"type":"string","enum":["M","F","N","PL","OTHER"]},"background":text,
        "current_appearance":text,"physical_type":text,"distinctive_features":text,"age":text,
        "personality":text,"values":text,"life_status":text,"life_status_note":text,"condition":text,
        "inventory":strings,"equipment":strings,
        "personal_facts":{"type":"array","items":personal,"description":"Persistent facts the hero knows about themselves. Use distinct keys such as nature or ability.flight."},
        "aspects":{"type":"array","items":{"anyOf":[text,aspect]}},
        "skills":{"type":"object","additionalProperties":{"type":"integer","minimum":0,"maximum":8}},
        "stunts":{"type":"array","items":{"anyOf":[text,stunt]}},"refresh":{"type":"integer","minimum":1,"maximum":20},
        "techniques":{"type":"array","items":technique}
    }})
}

fn world_properties(options: crate::WorldArchitectOptions) -> Value {
    let text = json!({"type":"string"});
    let strings = json!({"type":"array","items":text});
    let mut lore = json!({
        "name":text,"genre":text,"tone":text,"scale":text,"public_premise":text,"hidden_premise":text,
        "open_questions":strings
    });
    if options.image_prompts {
        lore["world_image_prompt_en"] = json!({"type":"string","description":"An English image prompt showing the world at a glance."});
        lore["world_map_prompt_en"] = json!({"type":"string","description":"An English image prompt for a readable map of the named regions."});
    }
    for key in crate::world_architect::LORE_LIST_FIELDS {
        lore[key] = strings.clone();
    }
    json!({"title":text,"genre":text,"tone":text,"world_size":text,"population":text,"public_premise":text,
        "world_lore":{"type":"object","properties":lore,"additionalProperties":false}
    })
}

fn story_properties() -> Value {
    let text = json!({"type":"string"});
    let strings = json!({"type":"array","items":text});
    let character = sheet();
    let sheet_fields = &character["properties"];
    let npc = json!({"type":"object","required":["id","name"],"additionalProperties":false,"properties":{
        "id":text,"name":text,"role":text,"persona":text,"secret":text,"goals":text,"voice":text,"knowledge":text,
        "age":text,"physical_type":text,"current_appearance":text,"distinctive_features":text,
        "minor":{"type":"boolean"},"aspects":sheet_fields["aspects"],"skills":sheet_fields["skills"],"stunts":sheet_fields["stunts"]
    }});
    let fact = json!({"type":"object","required":["subject","key","text","readers"],"additionalProperties":false,"properties":{
        "subject":{"type":"string","description":"world, scene, the exact scene.location_id, player or an NPC id."},
        "key":{"type":"string","description":"Distinct property of the subject, e.g. biome."},
        "text":text,"aspect":text,
        "readers":{"type":"array","items":text,"description":"Use [\"public\"] for a public fact, [] for GM only, or named actor ids."},
        "basis":{"type":"string","enum":["established"]},"limits":text,"recovery":text
    }});
    json!({"title":text,"description":text,"story_brief":text,"public_intro":text,"hidden_truth":text,
        "player_character":{"anyOf":[character,{"type":"null"}],"description":"Suggested playable hero. Set null to remove an existing protagonist so the player selects one from the library."},
        "public_facts":strings,"scene":crate::story_architect::opening_scene_schema(),
        "npcs":{"type":"array","items":npc},"fate":{"type":"object","additionalProperties":false,"properties":{
            "facts":{"type":"array","items":fact}
        }}
    })
}

fn merge_fields(target: &mut Value, patch: &Value, parent: &str) {
    if let (Some(target), Some(fields)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in fields {
            if !value.is_null() {
                let stored_key = if parent == "skills" {
                    target
                        .keys()
                        .find(|old| old.eq_ignore_ascii_case(key))
                        .unwrap_or(key)
                } else {
                    key
                }
                .clone();
                merge_fields(target.entry(stored_key).or_insert(Value::Null), value, key);
            }
        }
    } else {
        *target = patch.clone();
    }
}

impl Author<'_> {
    fn edit(&self, args: &Map<String, Value>, draft: &mut Value) -> Result<bool, String> {
        let mut patch = self.normalize_draft(&Value::Object(args.clone()));
        if matches!(self.kind, FateAuthor::World(_)) {
            authoring::normalize_world_draft(&mut patch)?;
        }
        let mut next = draft.clone();
        merge_fields(&mut next, &patch, "");
        match self.kind {
            FateAuthor::World(_) => authoring::normalize_world_draft(&mut next)?,
            FateAuthor::Story(_) => {
                if patch.get("player_character") == Some(&Value::Null) {
                    next["player_character"] = Value::Null;
                }
                let remove_hero = next.get("player_character") == Some(&Value::Null);
                authoring::normalize_story_draft(&mut next)?;
                if remove_hero {
                    next["player_character"] = Value::Null;
                }
            }
            FateAuthor::Character(_) => {
                if next.get("aspects").is_some() && next.get("name").is_some() {
                    FateState::from_seed(&json!({"player_character":next}))?;
                }
            }
        }
        if next == *draft {
            return Ok(false);
        }
        *draft = next;
        Ok(true)
    }
}

impl ArchitectConfig for Author<'_> {
    fn system_prompt(&self) -> &str {
        match self.kind {
            FateAuthor::World(_) => "You are the world architect for a roleplaying campaign. Write a named setting, its public premise, places, laws, factions and pressures into world_lore. Put GM secrets in hidden_premise or hidden_secrets. Describe what characters can do in the fiction; magical fatigue follows events and actual respite. Use read_fate_draft before editing an existing setting and edit_fate_draft to save. Answer in the user's language.",
            FateAuthor::Story(_) => "You are the story architect for a roleplaying campaign. Use the bound world's canon to author a playable opening with a public situation, private truth, the starting location and its cast. Use matching ASCII snake_case NPC ids in the scene and roster. Put lasting or invokable opening conditions into fate.facts with explicit readers; hidden_truth and NPC secrets belong to the GM. A selected library hero needs no player_character field. If authoring a protagonist, supply their name, high concept, trouble, skill pyramid (+4,+3,+3,+2,+2,+2,+1,+1,+1,+1), conditional stunts and refresh. Use the four Fate Condensed actions; magical fatigue follows fictional events. Read the draft before changing it, save with edit_fate_draft, and answer in the user's language.",
            FateAuthor::Character(_) => "You are the player-facing character architect for a roleplaying campaign. Use the public setting and story context when supplied. For a playable new hero write a high concept, trouble and up to three other aspects, a starting skill pyramid (+4,+3,+3,+2,+2,+2,+1,+1,+1,+1), three conditional stunts and refresh 3. Use Fate Condensed skill keys in English and the user's language for names and prose. Store enduring transformations or abilities in personal_facts and magical techniques in techniques. Magical fatigue follows the fiction; it has no mana, slots, automatic stress cost or per-scene cap. Read the sheet before editing and save the requested changes with edit_fate_draft.",
        }
    }

    fn extra_system_blocks(&self) -> Vec<String> {
        let mut blocks = self.references.to_vec();
        if matches!(self.kind, FateAuthor::Character(_) | FateAuthor::Story(_)) {
            blocks.push("For every newly authored character, state apparent age in age. In physical_type specify sex, visible race or species, height and build. Choose missing traits to fit the setting. Use the ordinary visible form for the first portrait. Keep voice, reputation and latent transformations out of visible appearance.".into());
        }
        match self.kind {
            FateAuthor::World(options) => blocks.extend(
                crate::world_architect::world_authoring_instructions(options),
            ),
            FateAuthor::Story(options) if options.creative_mode => {
                blocks.push(creative_mode_block(ArchitectKind::Story))
            }
            FateAuthor::Character(options) if options.creative_mode => {
                blocks.push(creative_mode_block(ArchitectKind::Character))
            }
            _ => {}
        }
        blocks
    }

    fn tools(&self) -> Vec<Value> {
        let properties = match self.kind {
            FateAuthor::Character(_) => sheet()["properties"].clone(),
            FateAuthor::World(options) => world_properties(options),
            FateAuthor::Story(_) => story_properties(),
        };
        vec![
            json!({"type":"function","function":{"name":"read_fate_draft","description":"Read the current draft.","parameters":{"type":"object","properties":{},"additionalProperties":false}}}),
            json!({"type":"function","function":{"name":"edit_fate_draft","strict":false,"description":"Update the supplied fields only. Include complete replacement arrays. Omitted fields are preserved. Correct and retry rejected edits.","parameters":{"type":"object","properties":properties,"additionalProperties":false}}}),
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
            "edit_fate_draft" => match self.edit(args, draft) {
                Ok(true) => {
                    changed = true;
                    format!(
                        "Saved draft fields: {}.",
                        args.keys().cloned().collect::<Vec<_>>().join(", ")
                    )
                }
                Ok(false) => "No changes.".into(),
                Err(reason) => format!("Draft unchanged: {reason}. Correct the fields and retry."),
            },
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

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(author: &Author<'_>, draft: &mut Value, patch: Value) -> ToolApplication {
        author.apply_tool("edit_fate_draft", patch.as_object().unwrap(), draft)
    }

    #[test]
    fn edit_lore_renames_the_saved_world_and_preserves_its_regions() {
        let author = Author {
            kind: FateAuthor::World(Default::default()),
            references: &[],
        };
        let mut draft = json!({"title":"Ash","world_lore":{"name":"Ash","regions":["Quay"]}});
        let result = apply(&author, &mut draft, json!({"world_lore":{"name":"Ember"}}));
        assert!(result.changed);
        assert_eq!(draft["title"], "Ember");
        assert_eq!(draft["world_lore"]["regions"], json!(["Quay"]));
        assert!(!apply(&author, &mut draft, json!({"world_lore":{"name":"Ember"}})).changed);
    }

    #[test]
    fn bad_protagonist_is_rejected_and_can_be_repaired_in_the_same_turn() {
        let author = Author {
            kind: FateAuthor::Story(Default::default()),
            references: &[],
        };
        let original = json!({"title":"Crossing","fate":{"facts":[{
            "subject":"world","key":"tide","text":"Tide is high","readers":["public"]
        }]}});
        let mut draft = original.clone();
        let bad = apply(
            &author,
            &mut draft,
            json!({"player_character":{"name":"Ash","skills":{"Crafts":4}}}),
        );
        assert!(!bad.changed);
        assert!(bad.result.contains("player_requires_fate_aspects"));
        assert_eq!(draft, original);
        let good = apply(
            &author,
            &mut draft,
            json!({"player_character":{"name":"Ash","aspects":["Ferry pilot"],"skills":{"Crafts":1}}}),
        );
        assert!(good.changed);
        assert_eq!(draft["fate"], original["fate"]);
        assert!(
            apply(
                &author,
                &mut draft,
                json!({"player_character":{"skills":{"Will":1}}})
            )
            .changed
        );
        assert_eq!(
            draft["player_character"]["skills"],
            json!({"Crafts":1,"Will":1})
        );
        assert!(
            apply(
                &author,
                &mut draft,
                json!({"player_character":{"skills":{"crafts":2}}})
            )
            .changed
        );
        assert_eq!(
            draft["player_character"]["skills"],
            json!({"Crafts":2,"Will":1})
        );
        assert!(apply(&author, &mut draft, json!({"player_character":null})).changed);
        assert_eq!(draft.get("player_character"), Some(&Value::Null));
    }
}
