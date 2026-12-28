use serde_json::{json, Value};

pub(crate) fn tool() -> Value {
    let text = json!({"type":"string"});
    json!({
        "type":"function",
        "function":{
            "name":"quest",
            "strict":false,
            "description":"Keep the player's campaign quest journal. When the player seeks work at a guild, create distinct contracts suited to the local dangers, economy and player's abilities. A present NPC may also offer work through ask_npc. Record each offer the player actually learns about, in their language. Include only public terms. State what to do, where to go and how to get there, and how to earn payment. Offer does not accept or move the player. Accept only the job the player explicitly takes. Play travel and obstacles through normal movement and the campaign's own rules. Advance an objective only when the events of play establish it. Complete at the agreed hand-in or payment; the engine credits the reward once. Never grant it separately.",
            "parameters":{
                "type":"object","additionalProperties":false,"required":["op"],
                "properties":{
                    "op":{"type":"string","enum":["list","offer","accept","advance","arrive","complete","fail"]},
                    "id":{"type":"string","description":"Stable quest id. Required for changes. For list, supply an id for its full details or omit it to inspect the journal."},
                    "title":text,
                    "description":{"type":"string","description":"For offer: the brief, directions, known risks, contact, and any deadline or hand-in terms."},
                    "giver":{"type":"string","description":"For offer: public name of the commissioning guild or NPC."},
                    "faction_id":{"type":"string","description":"For organization contracts use the established issuing faction from reputation inspect or register. Quote the returned total after standing and travel adjustments. Settlement rulers have separate state IDs."},
                    "discreet":{"type":"boolean","description":"For confidential faction work set true. Only the issuer learns the result, with no change to local fame or standing."},
                    "difficulty":{"type":"string","enum":["easy","moderate","hard","extreme"]},
                    "reward_coins":crate::rules::coin_schema(),
                    "reward":{"type":"string","description":"For offer: a non-monetary item for the inventory. For money supply only the base reward_coins before automatic travel pay, e.g. {\"silver\":2}."},
                    "destination":{"type":"string","description":"For offer: the player-facing name or recognizable description of the destination."},
                    "destination_hex":{"type":"object","additionalProperties":false,"required":["x","y"],"properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}},"description":"For offer: exact land hex from world_atlas when the whole area is the target. Reveals these coordinates to the player. Omit destination_id. Arrival is automatic on entering the hex."},
                    "destination_id":{"type":"string","description":"For offer: an existing exact place id when known. Omit for an uncharted destination. For arrive: the actual current place id, after reaching the previously uncharted destination. Bound destinations register arrival automatically."},
                    "objectives":{"type":"array","minItems":1,"items":text,"description":"For offer: distinct, observable objectives, including returning to the giver when required. Include each step in completion order."},
                    "objective_index":{"type":"integer","minimum":0,"description":"For advance: zero-based index of the fulfilled objective in the stored quest."},
                    "reason":{"type":"string","description":"For fail: the established, player-visible event that made this contract impossible."}
                }
            }
        }
    })
}
