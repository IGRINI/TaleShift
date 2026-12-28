use serde_json::{json, Value};

pub(crate) fn slots_schema(npc: bool) -> Value {
    let mut properties = json!({});
    for slot in gml_world::equipment::SLOTS {
        properties[json!(slot).as_str().unwrap()] = json!({"type":"string","minLength":1});
    }
    let description = if npc {
        "Complete visible equipment by slot. Give the public item name and visible details. Omit empty slots. Use both_hands alone for a two-handed weapon or main_hand and off_hand for two items."
    } else {
        "Assign the exact names before ' — ' in equipment to their slots. Omit empty slots. Use both_hands alone for a two-handed weapon or main_hand and off_hand for two items."
    };
    json!({"type":"object","additionalProperties":false,"properties":properties,"description":description})
}

pub fn schema() -> Value {
    let string = json!({"type":"string"});
    json!({"type":"function","function":{
        "name":"economy","strict":false,
        "description":"Authoritative material and item prices in bronze coins. Use appraise with exact name and spec once to register an existing unregistered item, including ammunition with its established quantity and kind (arrow, bolt, sling_bullet). Use catalog with a filter (code or family), inventory for held IDs, quote with spec or id before pricing, preview to simulate a service, buy with spec and a unique name, sell by id (whole lot). Actions commit once per request_id. Use process to turn a hide into fur, leather, rawhide or parchment. Craft uses an owned raw lot and charges fittings and labor. Equip before applying benefits. For a player shot outside narrative_action, use consume by lot ID when the shot is committed, before the attack roll. Spend ammunition on misses as well. If the stock is insufficient, handle the shortage before the shot. Leave routine counts in inventory. Never reapply payments or item changes via update_character.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op"],"properties":{
            "op":{"type":"string","enum":["catalog","inventory","appraise","quote","buy","sell","process","craft","enchant","repair","equip","unequip","consume"]},
            "preview":{"type":"boolean","description":"Dry run of a transaction. No change or charge."},
            "slot":{"type":"string","enum":gml_world::equipment::SLOTS,"description":"Equip by id or exact item name, including to change grip. Specify the target slot for unregistered items. A replacement stows conflicting items. Choose ring_1 or ring_2, main_hand or off_hand (also shields), or both_hands for one two-handed weapon. Unequip by id or name."},
            "request_id":{"type":"string","description":"Unique ID for each committed operation. Reuse unchanged on retry."},
            "filter":string,"id":string,"quantity":{"type":"integer","minimum":1,"description":"Units to consume"},
            "name":{"type":"string","description":"Distinct item or lot name, without quantity or description."},"details":string,
            "enchantment":{"type":"string","description":"Code to add via enchant. See catalog for allowed effects."},
            "spec":{"type":"object","additionalProperties":false,"required":["material"],"properties":{
                "kind":{"type":"string","description":"raw by default or a recipe code such as sword, bow, staff, arrow, bolt, sling_bullet, cuirass. In Narrative the engine applies estimate.narrative automatically for equipped items. See catalog for recipe skills and uses. Never repeat the bonus as a fact."},
                "material":{"type":"string","description":"Primary material code, such as steel, ash_wood, hide. Must exist in this world."},
                "quantity":{"type":"integer","minimum":1,"maximum":1000000,"description":"Raw units in g, ml, cm2, pieces or doses per catalog. Finished items in pieces. Default 1. Hide processing computes output."},
                "wear":{"type":"string","enum":["new","worn","damaged"]},
                "grade":{"type":"string","enum":["ordinary","master"]},
                "enchantments":{"type":"array","items":string}
            }}
        }}
    }})
}
