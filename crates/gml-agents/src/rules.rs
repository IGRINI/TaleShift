use std::collections::BTreeSet;

use gml_types::Ruleset;
use serde_json::{json, Value};

const SHARED_TOOLS: &[&str] = &[
    "ask_player",
    "ask_npc",
    "set_scene",
    "get_world_fact",
    "get_memory",
    "note_memory",
    "consolidate_memory",
    "advance_time",
    "set_npc_whereabouts",
    "read_state",
    "move_npc",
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
        Ruleset::DndLegacy => !matches!(name, "fate_action" | "narrative_action"),
        Ruleset::FateCondensed => name == "fate_action" || SHARED_TOOLS.contains(&name),
        Ruleset::Narrative => name == "narrative_action" || SHARED_TOOLS.contains(&name),
    }
}

pub fn system(ruleset: Ruleset) -> &'static str {
    match ruleset {
        Ruleset::DndLegacy => crate::gm_system(),
        Ruleset::FateCondensed => gml_prompts::FATE_GM_SYSTEM,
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
    let mut list: Vec<_> = crate::gm_tool_catalog().into_iter()
        .filter(|(name, _)| permits(ruleset, name) && (name != "ask_player" || options))
        .map(|(name, mut schema)| {
            match name.as_str() {
                "create_passage" => schema["function"]["parameters"]["properties"]["requires_flight"] = json!({"type":"boolean","description":"Mark the new physical passage as requiring flight in each generated direction."}),
                "move_player" => schema["function"]["parameters"]["properties"]["flight_method"] = json!({"type":"string","enum":["wings","magic"],"description":"For a flight-only route, select the method the player described. Omit to use an available method."}),
                "relocate_player" => schema["function"]["parameters"]["properties"]["cause_fact_id"] = json!({"type":"string","description":"For independent scripted transport across a flight-only local route, the exact active relocation.player fact on the destination. It is consumed on relocation."}),
                _ => {}
            }
            if name == "update_character" {
                schema["function"]["description"] = json!(if ruleset == Ruleset::Narrative {
                    "Update visible biographical details. Use narrative_action for mechanical sheet, actions and facts."
                } else {"Update visible appearance or biographical details only. Use fate_action for aspects, rolls and mechanics."});
                if let Some(fields) = schema.pointer_mut("/function/parameters/properties/fields") {
                    *fields = json!({"type":"object","description":"Visible or biographical fields such as current_appearance, distinctive_features, physical_type, condition and persona."});
                }
            }
            schema
        }).collect();
    if ruleset == Ruleset::Narrative {
        list.push(narrative_tool());
    } else {
    list.push(json!({"type":"function","function":{
        "name":"fate_action",
        "description":"Inspect or change the Fate module. Use a unique request_id per change, reuse it only to retry the same operation. The player controls their own invocations, consequences and acceptance of compels.",
        "parameters":{"type":"object","properties":{
            "op":{"type":"string","enum":["inspect","open","open_zone","move_zone","invoke","share_invoke","roll","conclude","pass","absorb","compel","answer_compel","concede","begin_conflict","end_scene","end_session","record_fiction","record_event","record_fact","close_fact","observe","learn_technique","alias_technique","recover","practice","start_task","tick_countdown"]},
            "args":{"type":"object","additionalProperties":true,"description":"Operation fields. For open: actor, action, skill, intent and difficulty or opponent + opposition_skill. For inspect: subject or query. For mutations include request_id."}
        },"required":["op","args"]}
    }}));
    }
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
        "description":"Inspect narrative facts, resolve a diceless exchange against stored comparable stats, or persist established changes. Supply request_id per change for retries. Read actual ids with inspect.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op","args"],"properties":{
            "op":{"type":"string","enum":["inspect","resolve","record_fact","close_fact","learn_technique","evolve"]},
            "args":{"type":"object","additionalProperties":false,"properties":{
                "request_id":text,"actor":text,"subject":text,"intent":text,"approach":text,"ability":ability,"skill":text,
                "opponent":text,"opposition_ability":ability,"opposition_skill":text,"obstacle":text,
                "difficulty":{"type":"string","enum":["routine","tricky","demanding","formidable","legendary"]},
                "requires":{"type":"string","description":"Optional exact capability fact key required on the actor."},
                "technique":{"anyOf":[text,{"type":"object","required":["name","school","effect"],"properties":{
                        "name":text,"school":text,"effect":text,"aliases":strings}}]},
                "stakes":{"type":"object","properties":{"success":consequences,"partial":consequences,
                        "stalemate":consequences,"setback":consequences,"failure":consequences},"additionalProperties":false},
                "fact":fact,"replaces":{"type":"string","description":"Exact previous fact text if replacing."},
                "key":text,"title":text,"reason":text
            }}
        }}
    }})
}
