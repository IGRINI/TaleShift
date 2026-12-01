use serde_json::{json, Map, Value};
use std::hash::{DefaultHasher, Hash, Hasher};

const SPECIES: [(&str, &str, &str); 20] = [
    (
        "Sailhorn",
        "large",
        "A copper horn unfolds into a sail to carry this herd animal across flooded plains.",
    ),
    (
        "Burrowtail",
        "small",
        "A burrowing mammal packs peat into dams with its clubbed tail.",
    ),
    (
        "Glasswing",
        "tiny",
        "Translucent wings carry a solitary insect above the mire to feed on floating pollen.",
    ),
    (
        "Bellfoot",
        "medium",
        "Hollow hooves ring out a warning across the swamp before the herd runs.",
    ),
    (
        "Clayback",
        "large",
        "Heavy plates protect a squat reptile that grazes underwater and sleeps in mud.",
    ),
    (
        "Sievejaw",
        "medium",
        "A whiskered filter feeder clears algae from channels with a wide, toothless mouth.",
    ),
    (
        "Drumthroat",
        "large",
        "A towering wading bird inflates a throat pouch to announce its territory.",
    ),
    (
        "Fenmoth",
        "tiny",
        "An ash-colored moth grazes silver lichen before carrying spores between islands.",
    ),
    (
        "Rootshrew",
        "tiny",
        "A velvet-furred tunneller prunes floating reed roots under the ice.",
    ),
    (
        "Lightsnout",
        "small",
        "Colored organs on its blunt snout gather nocturnal insects near banks.",
    ),
    (
        "Mossmantle",
        "small",
        "Living moss conceals this slow freshwater turtle on exposed river bends.",
    ),
    (
        "Shieldcrab",
        "small",
        "A broad armored claw screens smaller crabs harvesting saltgrass seeds.",
    ),
    (
        "Stormeel",
        "medium",
        "An electric swimmer strips floating moss before summer thunderstorms.",
    ),
    (
        "Rushfox",
        "small",
        "A narrow red canid harvests falling river fruit and caches it in hollow willows.",
    ),
    (
        "Frostbeak",
        "small",
        "An ivory-billed migrant chips through winter ice and extracts dormant bulbs.",
    ),
    (
        "Siltsnake",
        "small",
        "This amphibious vine mimic loops around floating plants to collect snail eggs.",
    ),
    (
        "Pondlynx",
        "small",
        "Wide paws support a short-furred wetland cat on lily pads while it watches fish.",
    ),
    (
        "Crownstag",
        "large",
        "Crowned antlers carry seeds above deep water between otherwise isolated groves.",
    ),
    (
        "Cloudtoad",
        "tiny",
        "A grazing toad uses a buoyant throat sac to reach high grasses at dawn.",
    ),
    (
        "Windurchin",
        "tiny",
        "Spiny spheres drift in the reedbeds, scraping bacterial mats with hard beaks.",
    ),
];

fn request(messages: &Value) -> Value {
    messages
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
        .next()
        .unwrap_or_default()
}

pub(super) fn review(messages: &Value) -> Map<String, Value> {
    let request = request(messages);
    let ids: Vec<_> = request["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|card| &card["id"])
        .collect();
    Map::from_iter([
        ("reviewed_ids".into(), json!(ids)),
        ("distinct".into(), json!(true)),
        ("duplicates".into(), json!([])),
    ])
}

pub(super) fn revise(messages: &Value) -> Map<String, Value> {
    let request = request(messages);
    let edits = request["creatures"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|card| {
            let mut changes = Map::new();
            for (field, fallback) in [
                ("creature_type", "beast"),
                ("loot_type", "natural_trophy"),
                ("loot_quality", "common"),
            ] {
                if card[field].is_null() {
                    changes.insert(field.into(), json!(fallback));
                }
            }
            json!({"id":card["id"], "changes":changes})
        })
        .collect();
    Map::from_iter([("edits".into(), Value::Array(edits))])
}

pub(super) fn generate(messages: &Value) -> Map<String, Value> {
    let request = request(messages);
    let count = request["count"].as_u64().unwrap_or(1).clamp(1, 20);
    let brief = request["brief"].as_str().unwrap_or_default();
    let mut hash = DefaultHasher::new();
    brief.hash(&mut hash);
    let prefix = format!("mock_{:x}", hash.finish());
    let attempt = request["rejected_attempts"].as_array().map_or(0, Vec::len);
    let offset = request["batch"]["offset"].as_u64().unwrap_or(0) as usize;
    let total = request["batch"]["total"].as_u64().unwrap_or(count) as usize;
    let creatures:Vec<_>=(0..count as usize).map(|i| {
        let index=(offset+i+attempt*total)%SPECIES.len();
        let (name,size,description)=SPECIES[index];
        json!({
        "id":format!("{prefix}_{}",index+1),"name":format!("{name} marsh grazer"),"description":description,"size":size,
        "groups":["wetland fauna"],"biomes":["marsh"],"factions":[],"strength":2,"aggression":0,"initiative":1,
        "creature_type":"beast","loot_type":"natural_trophy","loot_quality":"common",
        "intelligence":"Recognizes familiar paths and scents.","can_speak":false,"behavior":"Freezes at unfamiliar sounds, then flees towards reeds.",
        "abilities":{"str":10,"dex":15,"con":12,"int":3,"wis":14,"cha":8},"skills":{"running":4},"facts":["A sensitive nose"]
    })}).collect();
    Map::from_iter([("creatures".into(), Value::Array(creatures))])
}
