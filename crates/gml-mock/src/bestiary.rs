use serde_json::{json, Map, Value};
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn generate(messages: &Value) -> Map<String, Value> {
    let request = messages
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
        .find(|data| data["count"].is_u64())
        .unwrap_or_default();
    let count = request["count"].as_u64().unwrap_or(1).clamp(1, 20);
    let brief = request["brief"].as_str().unwrap_or_default();
    let mut hash = DefaultHasher::new();
    brief.hash(&mut hash);
    let prefix = format!("mock_{:x}", hash.finish());
    let creatures:Vec<_>=(1..=count).map(|i|json!({
        "id":format!("{prefix}_{i}"),"name":format!("Marsh grazer {i}"),"description":"A nimble, reed-coloured herd animal.",
        "groups":["wetland fauna"],"biomes":["marsh"],"factions":[],"strength":2,"aggression":0,"initiative":1,
        "intelligence":"Recognizes familiar paths and scents.","can_speak":false,"behavior":"Freezes at unfamiliar sounds, then flees towards reeds.",
        "abilities":{"str":10,"dex":15,"con":12,"int":3,"wis":14,"cha":8},"skills":{"running":4},"facts":["A sensitive nose"]
    })).collect();
    Map::from_iter([("creatures".into(), Value::Array(creatures))])
}
