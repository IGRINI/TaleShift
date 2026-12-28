use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Value};

pub(crate) fn schema() -> Value {
    let instructions = render_prompt(PromptId::GmPolitics, json!({}))
        .expect("embedded politics guidance must render");
    let id = json!({"type":"string","minLength":1});
    let short = json!({"type":"string","minLength":1,"maxLength":100});
    let charter = json!({"type":"string","minLength":1,"maxLength":200});
    let rule = json!({"type":"string","minLength":1,"maxLength":240});
    let args = json!({
        "type":"object","additionalProperties":false,
        "properties":{
            "state_id":id,"site_id":id,"capital_id":id,
            "form":{"type":"string","enum":["monarchy","council","confederation","dominion","republic"]},
            "council":{"type":"string","minLength":1,"maxLength":120},
            "laws":{"type":"array","minItems":1,"maxItems":8,"items":rule},
            "succession":rule,
            "house_id":id,"founder_id":id,"head_id":id,"overlord_id":id,
            "name":short,"motto":charter,"arms":charter,"tradition":charter,"goal":charter,
            "person_id":id,"npc_id":id,"spouse_id":id,"title":short,
            "parents":{"type":"array","items":id,"maxItems":2},
            "heirs":{"type":"array","items":id,"maxItems":20},
            "a":id,"b":id,"status":{"type":"string","enum":["alliance","peace","rivalry","war"]},
            "order_id":id
        }
    });
    json!({
        "type":"function",
        "function":{
            "name":"politics","strict":false,"description":instructions,
            "parameters":{
                "type":"object","additionalProperties":false,"required":["op"],
                "properties":{
                    "op":{"type":"string","enum":[
                        "inspect","reveal","government","house","charter","person","identity","bind",
                        "marriage","vassal","grant","appoint","heirs","enthrone","death",
                        "diplomacy","coup","transfer","found_state","cancel"
                    ]},
                    "args":args,
                    "request_id":{"type":"string","minLength":1,"maxLength":96,"description":"Unique per change. ASCII letters, digits, underscores or hyphens. Reuse for identical retries."},
                    "reason":{"type":"string","minLength":1,"maxLength":360,"description":"Established cause of the change, private to the GM."},
                    "delay_days":{"type":"integer","minimum":1,"maximum":365},
                    "player_consent":{"type":"boolean","description":"True only for a commitment the player explicitly accepts now."}
                }
            }
        }
    })
}
