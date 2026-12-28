use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Value};

pub(crate) fn schema() -> Value {
    let instructions = render_prompt(PromptId::GmReputation, json!({}))
        .expect("embedded reputation guidance must render");
    json!({
        "type":"function",
        "function":{
            "name":"reputation",
            "strict":false,
            "description":instructions,
            "parameters":{
                "type":"object","additionalProperties":false,"required":["op"],
                "properties":{
                    "op":{"type":"string","enum":["inspect","register","join","leave","deed"]},
                    "name":{"type":"string","description":"Register only. Public name of the faction, without its client or a local branch qualifier."},
                    "faction_id":{"type":"string","description":"Required on join and leave. For deed omit only for a public act affecting this state alone."},
                    "npc_id":{"type":"string","description":"Join or leave only. Exact ID of an established NPC."},
                    "event_id":{"type":"string","description":"Deed only. Stable unique key for the incident. Reuse for retries. ASCII letters, digits, underscores or hyphens, up to 96."},
                    "impact":{"type":"string","enum":["favor","service","feat","offense","betrayal","atrocity"],"description":"Deed only. Trivial exchanges need no entry. Judge from the affected group's perspective."},
                    "public":{"type":"boolean","description":"Deed only. False confines the account to faction members. True also reaches the current state."},
                    "local_reaction":{"type":"string","enum":["same","opposite","mixed"],"description":"Public faction deed only. Defaults to same. Mixed adds fame alone in this state."},
                    "reason":{"type":"string","description":"Deed only. Short player-visible report in the story language, up to 240 characters. Exclude secrets, IDs and mechanics."}
                }
            }
        }
    })
}
