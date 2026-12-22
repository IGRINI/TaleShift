use std::collections::BTreeSet;

use gml_types::Ruleset;
use serde_json::{json, Value};

const SHARED_TOOLS: &[&str] = &[
    "ask_player",
    "ask_npc",
    "set_scene",
    "get_npc_profile",
    "world_debug",
    "get_world_fact",
    "get_memory",
    "note_memory",
    "consolidate_memory",
    "advance_time",
    "set_npc_whereabouts",
    "read_state",
    "move_npc",
    "set_npc_presence",
    "update_player_character",
    "move_player",
    "travel_to",
    "relocate_player",
    "create_passage",
    "set_passage_state",
    "take_item",
    "drop_item",
    "generate_location",
    "generate_npc",
    "show_character_picture",
    "update_character",
    "quest",
    "world_atlas",
];

pub fn permits(ruleset: Ruleset, name: &str) -> bool {
    if name == "bestiary" { return true; }
    match ruleset {
        Ruleset::DndLegacy => name != "narrative_action",
        Ruleset::Narrative => name == "narrative_action" || SHARED_TOOLS.contains(&name),
    }
}

pub fn system(ruleset: Ruleset) -> &'static str {
    match ruleset {
        Ruleset::DndLegacy => crate::gm_system(),
        Ruleset::Narrative => gml_prompts::NARRATIVE_GM_SYSTEM,
    }
}

pub fn tools(
    ruleset: Ruleset,
    native_search: bool,
    loaded: Option<&BTreeSet<String>>,
    options: bool,
    pictures: bool,
) -> Vec<Value> {
    if ruleset == Ruleset::DndLegacy {
        return crate::gm_request_tools(native_search, loaded, options, pictures);
    }
    let mut list: Vec<_> = crate::tools::gm_tool_catalog_for(ruleset).into_iter()
        .filter(|(name, _)| permits(ruleset, name) && (name != "ask_player" || options))
        .map(|(name, mut schema)| {
            match name.as_str() {
                "get_npc_profile" => schema["function"]["description"] = json!("Read the selected NPC identity, visible appearance, social or status fields. The mechanics preset returns their stored Narrative abilities and skills. Private goals, knowledge and secrets stay on the NPC card."),
                "create_passage" => schema["function"]["parameters"]["properties"]["requires_flight"] = json!({"type":"boolean","description":"Mark the new physical passage as requiring flight in each generated direction."}),
                "move_player" => schema["function"]["parameters"]["properties"]["flight_method"] = json!({"type":"string","enum":["wings","magic"],"description":"For a flight-only route, select the method the player described. Omit to use an available method."}),
                "relocate_player" => schema["function"]["parameters"]["properties"]["cause_fact_id"] = json!({"type":"string","description":"For independent scripted transport across a flight-only local route, the exact active relocation.player fact on the destination. It is consumed on relocation."}),
                _ => {}
            }
            if name == "update_character" {
                let action = ruleset.action_tool().expect("native ruleset");
                schema["function"]["description"] = json!(format!(
                    "Patch the player or an existing NPC using only the listed fields for that target. When clothing is changed or removed, or another visible detail changes, write the complete current_appearance in the same turn before narrating it. Append or remove permanent traits with distinctive_features_add or distinctive_features_remove. If a patch fails, correct it and retry. Use {action} for mechanical changes and scoped facts."
                ));
            }
            schema
        }).collect();
    list.push(narrative_tool());
    if pictures {
        list.extend(crate::pictures::build_picture_gm_tools());
    }
    list
}

fn narrative_tool() -> Value {
    let text = json!({"type":"string"});
    let strings = json!({"type":"array","items":text});
    let ability = json!({"type":"string","enum":["str","dex","con","int","wis","cha"]});
    let fact = json!({"type":"object","required":["subject","key","text","readers"],"additionalProperties":false,
        "properties":{"subject":text,"key":text,"text":text,"readers":strings,"applies_to":strings,
            "edge":{"type":"integer","minimum":-2,"maximum":2},"recovery":text,
            "portable":{"type":"boolean","description":"Allow an enduring personal fact to travel when saving the hero. Temporary conditions stay in the campaign."}}});
    let consequences = json!({"type":"array","maxItems":3,"items":fact});
    json!({"type":"function","function":{"name":"narrative_action","strict":false,
        "description":"Inspect narrative facts, resolve a diceless exchange against stored comparable stats, or persist established changes. Supply request_id per change for retries. For record_fact send args.fact and args.reason describing what established the fact. Read actual ids with inspect.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op","args"],"properties":{
            "op":{"type":"string","enum":["inspect","resolve","practice","record_fact","close_fact","learn_technique"]},
            "args":{"type":"object","additionalProperties":false,"properties":{
                "request_id":text,"actor":text,"subject":text,"intent":text,"approach":text,"ability":ability,
                "skill":{"type":"string","description":"Use the main discipline key from skill_progress. Reuse the same school for all its spells and exercises. For a new discipline use a broad name such as air magic or fencing."},
                "focus":{"type":"string","description":"Short, stable exercise goal, e.g. range or precision. Required for practice (deliberate training without a check). Include on resolve for a training challenge instead of calling practice again."},
                "opponent":text,"opposition_ability":ability,"opposition_skill":text,"obstacle":text,
                "difficulty":{"type":"string","enum":["routine","tricky","demanding","formidable","legendary"]},
                "requires":{"type":"string","description":"Optional exact capability fact key required on the actor."},
                "technique":{"anyOf":[text,{"type":"object","required":["name","school","effect","unique"],"properties":{
                        "name":text,"school":text,"effect":text,"aliases":strings,
                        "unique":{"type":"boolean","const":true,"description":"Only for a distinct, exceptional capability with an independent effect. Training variations use the main skill."}}}]},
                "stakes":{"type":"object","properties":{"success":consequences,"partial":consequences,
                        "stalemate":consequences,"setback":consequences,"failure":consequences},"additionalProperties":false},
                "fact":fact,"replaces":{"type":"string","description":"Exact previous fact text if replacing."},
                "key":text,"reason":{"type":"string","minLength":1,"description":"State what happened. For practice describe the completed work. For learn_technique explain which independent capability was gained."}
            }}
        },"allOf":[{
            "if":{"properties":{"op":{"enum":["record_fact","close_fact","learn_technique","practice"]}}},
            "then":{"properties":{"args":{"required":["reason"]}}}
        },{
            "if":{"properties":{"op":{"const":"practice"}}},
            "then":{"properties":{"args":{"required":["skill","focus"]}}}
        }]}
    }})
}
