use serde_json::{json, Value};

pub fn schema() -> Value {
    let string = json!({"type":"string"});
    json!({"type":"function","function":{
        "name":"economy","strict":false,
        "description":"Authoritative material and item prices in bronze coins. Use appraise with exact name and spec once to identify an existing unregistered gift, relic or legacy item based on established properties only. Use catalog with a filter (code or family), inventory for held IDs, quote with spec or id before stating a price, preview to simulate a service, buy with spec and a unique name, sell by id (whole lot). Actions commit once per request_id, including payment. Use process to turn a hide into fur, leather, rawhide or parchment. Craft uses an owned raw lot, charges fittings and labor. Equip before applying benefits. Use consume for ammunition. Never reapply the payment or goods via update_character.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op"],"properties":{
            "op":{"type":"string","enum":["catalog","inventory","appraise","quote","buy","sell","process","craft","enchant","repair","equip","unequip","consume"]},
            "preview":{"type":"boolean","description":"Dry run of a transaction. No change or charge."},
            "request_id":{"type":"string","description":"Unique ID for each committed operation. Reuse unchanged on retry."},
            "filter":string,"id":string,"quantity":{"type":"integer","minimum":1,"description":"Units to consume"},
            "name":{"type":"string","description":"Distinct item or lot name, without quantity or description."},"details":string,
            "enchantment":{"type":"string","description":"Code to add via enchant. See catalog for allowed effects."},
            "spec":{"type":"object","additionalProperties":false,"required":["material"],"properties":{
                "kind":{"type":"string","description":"raw by default or recipe code such as sword, bow, arrow, cuirass, cloak, pickaxe, ring. See catalog."},
                "material":{"type":"string","description":"Primary material code, such as steel, ash_wood, hide. Must exist in this world."},
                "quantity":{"type":"integer","minimum":1,"maximum":1000000,"description":"Raw units in g, ml, cm2, pieces or doses per catalog. Finished items in pieces. Default 1. Hide processing computes output."},
                "wear":{"type":"string","enum":["new","worn","damaged"]},
                "grade":{"type":"string","enum":["ordinary","master"]},
                "enchantments":{"type":"array","items":string}
            }}
        }}
    }})
}
