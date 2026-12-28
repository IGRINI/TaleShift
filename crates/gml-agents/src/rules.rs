use std::collections::BTreeSet;
use std::sync::LazyLock;

use gml_types::Ruleset;
use indexmap::IndexMap;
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
    "show_illustration",
    "update_character",
    "quest",
    "world_atlas",
    "recall_chapter",
];

pub fn permits(ruleset: Ruleset, name: &str) -> bool {
    if matches!(name, "bestiary" | "economy" | "reputation" | "politics") {
        return true;
    }
    match ruleset {
        Ruleset::DndLegacy => !matches!(name, "narrative_action" | "resolve_downtime"),
        Ruleset::Narrative => {
            matches!(name, "narrative_action" | "resolve_downtime") || SHARED_TOOLS.contains(&name)
        }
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
    let mut list: Vec<_> = narrative_shared_tools()
        .iter()
        .filter(|(name, _)| options || name.as_str() != "ask_player")
        .map(|(_, tool)| tool.clone())
        .collect();
    list.push(narrative_tool());
    list.push(downtime_tool());
    if pictures {
        list.extend(crate::pictures::build_picture_gm_tools());
    }
    list
}

pub fn shared_tool_parameters(ruleset: Ruleset, name: &str) -> Option<&'static Value> {
    static LEGACY: LazyLock<IndexMap<String, Value>> = LazyLock::new(crate::gm_tool_catalog);
    let catalog = match ruleset {
        Ruleset::DndLegacy => &*LEGACY,
        Ruleset::Narrative => narrative_shared_tools(),
    };
    catalog.get(name)?.get("function")?.get("parameters")
}

fn narrative_shared_tools() -> &'static IndexMap<String, Value> {
    static TOOLS: LazyLock<IndexMap<String, Value>> = LazyLock::new(|| {
        let ruleset = Ruleset::Narrative;
        crate::tools::gm_tool_catalog_for(ruleset).into_iter()
        .filter(|(name, _)| permits(ruleset, name))
        .map(|(name, mut schema)| {
            match name.as_str() {
                "travel_to" => {
                    schema["function"]["description"] = json!("Travel once to a visited place before narrating departure. Direct flight between open-air locations requires flight_method and elapsed_minutes, even for a nearby destination. Describing flight in reason alone selects ground travel. Omit network_id for flight. Use move_player for an existing flight-only passage to that exact destination. For ordinary distant travel omit all flight fields and use the travel network. Respect current restrictions. Time advances automatically. Correct flight_parameters_required immediately. On journey rejection stop and await the next player action.");
                    let properties = &mut schema["function"]["parameters"]["properties"];
                    properties["teleport"] = json!({"type":"boolean","description":"Personal instantaneous teleport to an exact visited place. Only on explicit current player request with active ability.teleport. Omit network_id, flight fields and elapsed_minutes."});
                    properties["flight_method"] = json!({"type":"string","enum":["wings","magic","flying_mount","airship"],"description":"Use the selected airborne movement_mode or explicitly requested flight with an established ability or transport. Omit network_id for flight."});
                    properties["elapsed_minutes"] = json!({"type":"integer","minimum":1,"description":"Required for direct flight only. Estimate from straight-line distance and established flight speed. Inspect the destination for direct_hex_km on mapped journeys. Within one hex use local distances."});
                    properties["open_sky_confirmed"] = json!({"type":"boolean","description":"Confirm both endpoints have unobstructed sky from their descriptions when sky metadata is missing. Cannot override a closed location."});
                }
                "get_npc_profile" => schema["function"]["description"] = json!("Read the selected NPC identity, visible appearance, social or status fields. The mechanics preset returns their stored Narrative abilities and skills. Private goals, knowledge and secrets stay on the NPC card."),
                "create_passage" => schema["function"]["parameters"]["properties"]["requires_flight"] = json!({"type":"boolean","description":"Mark the new physical passage as requiring flight in each generated direction."}),
                "move_player" => schema["function"]["parameters"]["properties"]["flight_method"] = json!({"type":"string","enum":["wings","magic","flying_mount","airship"],"description":"Use a flight-only passage when the player selects or requests flight. Select the requested method."}),
                "relocate_player" => schema["function"]["parameters"]["properties"]["cause_fact_id"] = json!({"type":"string","description":"For independent scripted transport across a flight-only local route, the exact active relocation.player fact on the destination. It is consumed on relocation."}),
                _ => {}
            }
            if name == "update_character" {
                let action = ruleset.action_tool().expect("native ruleset");
                schema["function"]["description"] = json!(format!(
                    "Patch the player or an existing NPC using only the listed fields for that target. For player gear use economy equip or unequip. For NPC gear replace equipment_slots. For other visible changes write the complete current_appearance without gear in the same turn before narrating it. Append or remove permanent traits with distinctive_features_add or distinctive_features_remove. If a patch fails, correct it and retry. Use {action} for mechanical changes and scoped facts."
                ));
            }
            (name, schema)
        }).collect()
    });
    &TOOLS
}

pub(crate) fn coin_schema() -> Value {
    let count = json!({"type":"integer","minimum":0});
    json!({
        "type":"object","additionalProperties":false,"minProperties":1,
        "description":"Whole coins only. 20 bronze coins = 1 silver coin, 50 silver coins = 1 gold coin, 100 gold coins = 1 platinum coin. Keep money out of inventory.",
        "properties":{"bronze":count,"silver":count,"gold":count,"platinum":count}
    })
}

pub(crate) fn skill_type_schema() -> Value {
    json!({"type":"string","enum":["physical","magical","hybrid","intellectual","social"]})
}

pub(crate) fn power_schema() -> Value {
    json!({"type":"string","enum":["minor","simple","standard","major","master","archmage","divine"],
        "description":"Spell strength or physical intensity per use. Resource costs in order: 1, 3, 10, 30, 100, 300, 1000. Required on player magic or physical effort unless recorded on the technique."})
}

pub(crate) fn resource_schema() -> Value {
    let factor = json!({"type":"integer","minimum":1});
    json!({"type":"object","additionalProperties":false,"minProperties":1,
        "description":"Active player gift or equipment. Independent multipliers for base capacity, growth from spending and passive recovery.",
        "properties":{"capacity_multiplier":factor,"growth_multiplier":factor,"recovery_multiplier":factor}})
}

fn with_teacher_schema() -> Value {
    json!({"type":"boolean","description":"Set true only when a teacher actively instructs the player during this exercise. Doubles training XP automatically. Omit for self-study or ordinary skill use."})
}

fn combination_schema() -> Value {
    json!({"type":"array","minItems":1,"maxItems":3,"uniqueItems":true,"items":{"type":"string"},
        "description":"Other parent schools or spells fused with skill in ONE player cast. Include each parent once. The engine finds the resulting school and credits it. Omit for separate casts."})
}

fn downtime_tool() -> Value {
    let count = json!({"type":"integer","minimum":1});
    let exercise = json!({
        "type":"object","additionalProperties":false,"required":["skill","minutes"],
        "properties":{
            "skill":{"type":"string","description":"One discipline, using the existing key when known."},
            "combine_with":combination_schema(),
            "skill_type":skill_type_schema(),
            "minutes":count, "with_teacher":with_teacher_schema(),
            "spell_power":power_schema(),"casts":count,
            "exertion":power_schema(),"repetitions":count
        }
    });
    json!({"type":"function","function":{
        "name":"resolve_downtime","strict":false,
        "description":"Commit a whole time skip once per turn. Give ONE typical day repeated for days. Every quantity except days is PER DAY. Work first, then training in order, then rest. The clock, wallet, ammunition, resources and XP settle together. Apply the resulting ranks to the player's training goals in this turn. May stop at a scheduled event. No travel or quest payout. On error nothing changed, correct the plan and retry.",
        "parameters":{"type":"object","additionalProperties":false,"required":["days","reason"],
            "properties":{
                "days":{"type":"integer","minimum":1,"maximum":366},
                "reason":{"type":"string","description":"Short player-safe summary of the routine."},
                "work_minutes":{"type":"integer","minimum":0,"description":"Paid or unpaid work outside training."},
                "income":coin_schema(),"expenses":coin_schema(),
                "stop_at":{"type":"object","additionalProperties":false,"required":["day","hour","minute","reason"],
                    "description":"Optional known future commitment requiring a decision. Use the absolute world day and local time within the skip.",
                    "properties":{"day":count,"hour":{"type":"integer","minimum":0},"minute":{"type":"integer","minimum":0},"reason":{"type":"string"}}},
                "training":{"type":"array","maxItems":16,"items":exercise,
                    "description":"Active minutes per skill. Supply skill_type for new disciplines. Include spell_power and casts for magic, exertion and repetitions for physical skills, both for hybrid."},
                "ammo":{"type":"object","additionalProperties":false,"required":["id","quantity"],
                    "properties":{"id":{"type":"string"},"quantity":count},"description":"Shots per day from one registered ammunition lot."}
            }}
    }})
}

fn narrative_tool() -> Value {
    let text = json!({"type":"string"});
    let strings = json!({"type":"array","items":text});
    let ability = json!({"type":"string","enum":["str","dex","con","int","wis","cha"]});
    let fact = json!({"type":"object","required":["subject","key","text","readers"],"additionalProperties":false,
        "properties":{"subject":text,"key":text,"text":text,"readers":strings,"applies_to":strings,
            "edge":{"type":"integer","description":"Signed check modifier. Target skills, abilities or type:physical, type:magical, type:hybrid, type:intellectual, type:social using applies_to."},
            "xp_multiplier":{"type":"integer","minimum":1,"description":"Player learning gift only. Multiplies all skill XP."},
            "mana":resource_schema(),"stamina":resource_schema(),"recovery":text,
            "portable":{"type":"boolean","description":"Allow an enduring personal fact to travel when saving the hero. Temporary conditions stay in the campaign."}}});
    let consequences = json!({"type":"array","maxItems":3,"items":fact});
    let concentration = json!({
        "type":"array","minItems":1,"maxItems":4,
        "description":"New simultaneous player effects only, including active defense. The engine includes sustained effects. Supply a short player-visible name for effects that persist.",
        "items":{"type":"object","additionalProperties":false,"required":["kind"],"properties":{
            "kind":{"type":"string","enum":["shield","hold","combat_teleport","volley","mass_control"]},
            "name":{"type":"string","minLength":1,"maxLength":180},
            "sustain":{"type":"boolean"}
        }}
    });
    json!({"type":"function","function":{"name":"narrative_action","strict":false,
        "description":"Use the current discipline even on first use. Call use_skill for routine costs, practice for training, resolve once per contested intent or combat exchange. Inspect for ids, defenses, exchanges and concentration. Supply request_id per change for retries. For record_fact send args.fact and args.reason for lasting changes only. Omit drill logs and untested limits. Read actual ids with inspect.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op","args"],"properties":{
            "op":{"type":"string","enum":["inspect","resolve","practice","use_skill","release_concentration","classify_skill","record_fact","close_fact","learn_technique"]},
            "args":{"type":"object","additionalProperties":false,"properties":{
                "request_id":text,"actor":text,"subject":text,
                "intent":{"type":"string","description":"The actor's whole attainable goal for this exchange at the requested scale, range, control and duration. Success achieves this in full."},
                "approach":{"type":"string","description":"How the actor pursues the whole intent at their current rank. Preserve the requested scope even on a first attempt."},
                "ability":ability,
                "skill":{"type":"string","description":"Use the main discipline key from skill_progress. Reuse the same school for all its spells and exercises. For a new discipline use a broad name such as air magic or fencing."},
                "combine_with":combination_schema(),
                "skill_type":skill_type_schema(),
                "spell_power":power_schema(),"exertion":power_schema(),
                "repetitions":{"type":"integer","minimum":1,"description":"Number of physical efforts in this action."},
                "ammo":{"type":"object","additionalProperties":false,"required":["id"],
                    "description":"Player resolve, practice or use_skill that spends ammunition. Use the existing economy lot ID. The engine deducts projectiles once, even on a miss.",
                    "properties":{"id":text,"quantity":{"type":"integer","minimum":1,"description":"Projectiles fired in this action. Defaults to one."}}},
                "casts":{"type":"integer","minimum":1,"description":"Number of new casts covered by this action. Include each repetition during training."},
                "concentration":concentration,
                "effect_id":{"type":"string","minLength":1,"description":"Exact sustained effect id from inspect, for release_concentration."},
                "focus":{"type":"string","description":"End goal of the full session. Pair with training_minutes. Repeats earn full credit. Unopposed training uses the final rank."},
                "with_teacher":with_teacher_schema(),
                "training_minutes":{"type":"integer","minimum":1,"description":"Total active minutes already spent training this skill this turn, including repetitions. Advance time first. Exclude breaks and other activities. Use on practice or a focused resolve."},
                "opponent":text,"opposition_ability":ability,"opposition_skill":text,"obstacle":text,
                "exchange":{"type":"string","enum":["other","attack","defend","disengage"],"description":"For combat with a creature use attack or disengage as player. On defend the creature acts against player after a declared response. Player resource fields then pay for opposition_skill."},
                "effect":{"type":"string","enum":["physical","magic","lift","displacement","suffocation","air","fire","cold","lightning","vibration"],"description":"Actual mechanism reaching the target. Use the most specific applicable effect, even when delivered by magic."},
                "difficulty":{"type":"string","enum":["routine","tricky","demanding","formidable","legendary","master","archmage","divine"]},
                "requires":{"type":"string","description":"Only an independent, established prerequisite. Omit for the capability being developed."},
                "technique":{"anyOf":[text,{"type":"object","required":["name","school","effect","unique"],"properties":{
                        "name":text,"school":text,"effect":text,"aliases":strings,"spell_power":power_schema(),"exertion":power_schema(),
                        "unique":{"type":"boolean","const":true,"description":"Only for a distinct, exceptional capability with an independent effect. Training variations use the main skill."}}}]},
                "stakes":{"type":"object","description":"Optional lasting consequences only. Success must support the full player goal. Omit exercise benchmarks, speculative limits and progress notes.","properties":{"success":consequences,"partial":consequences,
                        "stalemate":consequences,"setback":consequences,"failure":consequences},"additionalProperties":false},
                "fact":fact,"replaces":{"type":"string","description":"Exact previous fact text if replacing."},
                "key":text,"reason":{"type":"string","minLength":1,"description":"State what happened. For practice describe the completed work. For learn_technique explain which independent capability was gained."}
            }}
        },"allOf":[{
            "if":{"properties":{"op":{"enum":["record_fact","close_fact","learn_technique","practice","use_skill"]}}},
            "then":{"properties":{"args":{"required":["reason"]}}}
        },{
            "if":{"properties":{"op":{"const":"release_concentration"}}},
            "then":{"properties":{"args":{"required":["effect_id","reason"]}}}
        },{
            "if":{"properties":{"op":{"const":"classify_skill"}}},
            "then":{"properties":{"args":{"required":["skill","skill_type"]}}}
        },{
            "if":{"properties":{"op":{"const":"practice"}}},
            "then":{"properties":{"args":{"required":["skill","focus","training_minutes"]}}}
        }]}
    }})
}
