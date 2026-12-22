use serde_json::{json, Value};

pub fn schema() -> Value {
    let string = json!({"type":"string"});
    json!({"type":"function","function":{
        "name":"economy","strict":false,
        "description":"Authoritative material and item prices in bronze coins. Use appraise with exact name and spec once to register an existing unregistered item, including ammunition with its established quantity and kind (arrow, bolt, sling_bullet). Use catalog with a filter (code or family), inventory for held IDs, quote with spec or id before pricing, preview to simulate a service, buy with spec and a unique name, sell by id (whole lot). Actions commit once per request_id. Use process to turn a hide into fur, leather, rawhide or parchment. Craft uses an owned raw lot and charges fittings and labor. Equip before applying benefits. For a player shot outside narrative_action, use consume by lot ID when the shot is committed, before the attack roll. Spend ammunition on misses as well. If the stock is insufficient, handle the shortage before the shot. Leave routine counts in inventory. Never reapply payments or item changes via update_character.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op"],"properties":{
            "op":{"type":"string","enum":["catalog","inventory","appraise","quote","buy","sell","process","craft","enchant","repair","equip","unequip","consume"]},
            "preview":{"type":"boolean","description":"Dry run of a transaction. No change or charge."},
            "request_id":{"type":"string","description":"Unique ID for each committed operation. Reuse unchanged on retry."},
            "filter":string,"id":string,"quantity":{"type":"integer","minimum":1,"description":"Units to consume"},
            "name":{"type":"string","description":"Distinct item or lot name, without quantity or description."},"details":string,
            "enchantment":{"type":"string","description":"Code to add via enchant. See catalog for allowed effects."},
            "spec":{"type":"object","additionalProperties":false,"required":["material"],"properties":{
                "kind":{"type":"string","description":"raw by default or a recipe code such as sword, bow, arrow, bolt, sling_bullet, cuirass. See catalog."},
                "material":{"type":"string","description":"Primary material code, such as steel, ash_wood, hide. Must exist in this world."},
                "quantity":{"type":"integer","minimum":1,"maximum":1000000,"description":"Raw units in g, ml, cm2, pieces or doses per catalog. Finished items in pieces. Default 1. Hide processing computes output."},
                "wear":{"type":"string","enum":["new","worn","damaged"]},
                "grade":{"type":"string","enum":["ordinary","master"]},
                "enchantments":{"type":"array","items":string}
            }}
        }}
    }})
}
