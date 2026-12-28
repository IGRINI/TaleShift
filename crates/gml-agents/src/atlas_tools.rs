use serde_json::{json, Map, Value};

fn hex_schema() -> Value {
    let coordinate = json!({"type":"integer","minimum":0});
    json!({"type":"object","additionalProperties":false,"required":["x","y"],
        "properties":{"x":coordinate,"y":coordinate}})
}

pub fn site_properties() -> Map<String, Value> {
    let text = json!({"type":"string"});
    let count = json!({"type":"integer","minimum":0});
    let kind = json!({"type":"string","enum":["city","village","forest","cave","dungeon","temple","ruin","shrine","landmark"]});
    let change = json!({"type":"object","additionalProperties":false,"required":["reason"],"properties":{
        "reason":{"type":"string","minLength":1,"maxLength":1000,"description":"What in the established fiction or requested premise requires this addition or change?"},
        "place_id":{"type":"string","description":"Exact existing atlas site ID for update_site."},
        "name":text,"kind":kind,
        "center":hex_schema(),
        "near_place_id":{"type":"string","description":"For create_site, place the new site on available land near this existing atlas site."},
        "faction_id":{"type":"string","description":"Map state ID governing this settlement. Changes redraw nearby borders. An empty string makes it independent."},
        "buildings":{"type":"array","items":text,"description":"Complete resulting list of building types in this settlement."},
        "floors":{"type":"integer","minimum":1,"description":"Total floors of a dungeon."},
        "description":{"type":"string","maxLength":4000,"description":"Player-safe, lasting description of the site."},
        "add_note":{"type":"string","minLength":1,"maxLength":1000,"description":"Append an author/GM-only narrative note about this site. Hidden history, preparations and secrets belong here."}
    }});
    let Value::Object(properties) = json!({
        "query":{"type":"string","description":"Search text for the name, kind, faction, culture, port, or building. Use filters together to narrow settlement size, ruler and region."},
        "kind":kind,"faction_id":{"type":"string","description":"Exact ruling faction ID. An empty string selects independent settlements."},"region_id":text,
        "min_buildings":count,"max_buildings":count,
        "center":hex_schema(),"offset":count,"place_id":text,
        "change":change
    }) else {
        unreachable!();
    };
    properties
}

pub fn schema() -> Value {
    let mut properties = site_properties();
    properties.insert("op".into(), json!({"type":"string","enum":["search","inspect","learn","locate","create_site","update_site","travel","cancel_travel"]}));
    properties.insert("mode".into(), json!({"type":"string","description":"For travel only. Use the player's selected movement_mode id (walk, run, mount, vehicle, wings, magic, flying_mount, airship, teleport or a granted movement.* id)."}));
    properties.insert("landing_place_id".into(), json!({"type":"string","description":"For flight only, pass the exact place_id from landings for the player's chosen open-air location in the destination hex. Omit for the normal hex entrance."}));
    properties.insert(
        "source".into(),
        json!({"type":"string","enum":["map","directions","sighting"]}),
    );
    properties.insert(
        "hexes".into(),
        json!({"type":"array","maxItems":19200,"items":hex_schema()}),
    );
    properties.insert(
        "site_ids".into(),
        json!({"type":"array","maxItems":256,"items":{"type":"string"}}),
    );
    json!({"type":"function","function":{"name":"world_atlas","strict":false,
        "description":"The campaign's canonical map. Search by kind, settlement size (city/village and building counts), faction and region, optionally nearest a center hex. Inspect a place_id or center for its geography, roads, narrative notes, building roster or dungeon floors. Use a mapped destination's exact place_id as generate_location.target_place_id. Create a site's buildings, floors and rooms locally under parent_place_id. When the fiction genuinely needs a missing major site, create_site with change.name, kind, reason and a location; use the returned ID. Use update_site with change.place_id, reason and the fields that changed. Map work is GM-private. Learn records only the hexes and exact sites explicitly shown or described to the player. A rumor without directions does not reveal a site. Movement records visits automatically. Locate anchors an existing unmapped local place at its established center hex; its interiors inherit that geography.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op"],"properties":properties}
    }})
}
