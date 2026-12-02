use serde_json::{json, Value};

pub fn schema() -> Value {
    let hex = json!({"type":"object","additionalProperties":false,"required":["x","y"],
        "properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}}});
    let text = json!({"type":"string"});
    json!({"type":"function","function":{"name":"world_atlas","strict":false,
        "description":"Consult the procedural world map before inventing a major destination. Search nearby places, optionally by kind or name and a center hex. Inspect a place_id for its fixed name, buildings or dungeon floor count. For a mapped destination use its exact place_id as generate_location.target_place_id. Create buildings, floors and rooms as ordinary local places under parent_place_id. The catalog is GM-only. To record what the player actually learned, use learn with the hexes shown or described, and only the site_ids whose exact positions were explicitly marked or established. An unmarked dungeon, a rumor without directions, or private GM knowledge does not reveal a site. Movement records visits automatically.",
        "parameters":{"type":"object","additionalProperties":false,"required":["op"],"properties":{
            "op":{"type":"string","enum":["search","inspect","learn","locate"],
                "description":"Inspect by place_id or by center hex. Use locate with an existing unmapped place_id and its established center hex, e.g. a wilderness camp. Interiors inherit their parent's geography. Locating terrain does not reveal other sites there."},
            "query":{"type":"string","description":"Search by place or named region, kind, faction, culture, port, or building. A region's label_hex is its map anchor. Sites return road distance when connected to the center. Inspect a hex or place for shores, river, road connections, bridges and settlement architecture. Established roads support trade and usually make travel easier and safer than crossing the same terrain off-road."},
            "center":hex,"offset":{"type":"integer","minimum":0},
            "place_id":text,"source":{"type":"string","enum":["map","directions","sighting"]},
            "hexes":{"type":"array","maxItems":19200,"items":hex},
            "site_ids":{"type":"array","maxItems":256,"items":text}
        }}
    }})
}
