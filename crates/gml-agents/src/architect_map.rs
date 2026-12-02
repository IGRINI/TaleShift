use serde_json::{json, Map, Value};
use std::{future::Future, pin::Pin};

pub trait ArchitectMap: Send {
    fn images_enabled(&self) -> bool;

    fn execute<'a>(
        &'a mut self,
        args: &'a Map<String, Value>,
        draft: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;
}

pub(crate) fn schema(images: bool) -> Value {
    let actions = if images {
        json!(["inspect", "configure", "generate", "illustrate"])
    } else {
        json!(["inspect", "configure", "generate"])
    };
    let count = |min, max| json!({"type":"integer","minimum":min,"maximum":max});
    let density = json!({"type":"integer","minimum":0,"maximum":3,
        "description":"Amount to add when generating new geography: 0 none, 1 sparse, 2 normal, 3 frequent."});
    let terrain = [
        "ocean",
        "coast",
        "plains",
        "forest",
        "desert",
        "wetlands",
        "hills",
        "mountains",
        "tundra",
    ];
    json!({"type":"function", "function":{
        "name":"world_map", "strict":false,
        "description":"Use inspect to read the current world's hex map. Use configure to change its biome palette, kilometre scale or automatic illustration while preserving the existing continents and sites. Supply a complete palette including water and land, reusing existing IDs for biome edits. Use generate for a requested new layout, dimensions or seed, or to distribute a fitting biome palette during initial creation: it procedurally replaces terrain and sites. After configure/generate, automatic illustration uses the completed world lore and terrain reference. Use illustrate for an image-only request. Report actual results and job status.",
        "parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
            "action":{"type":"string","enum":actions},
            "seed":{"type":"integer","minimum":0,"maximum":4294967295u64,"description":"Explicit reproducible seed; omitted for a fresh procedural roll."},
            "settings":{"type":"object","additionalProperties":false,"properties":{
                "width":count(16,160), "height":count(12,120), "continents":count(1,8),
                "land_percent":count(20,75), "site_density":count(1,30),
                "river_density":density, "lake_density":density, "island_density":density,
                "km_per_hex":{"type":"integer","minimum":1,"maximum":10000,"description":"Kilometres between adjacent hex centres. Use a larger value for a physically larger world."}
            }},
            "biomes":{"type":"array","description":"Optional full biome palette. Choose terrain for its generation behaviour, descriptive names and colours for this particular world.","items":{
                "type":"object","additionalProperties":false,"required":["id","name","description","color","terrain"],"properties":{
                    "id":{"type":"string"},"name":{"type":"string"},"description":{"type":"string"},
                    "color":{"type":"string","description":"RGB hex colour such as #51659A."},
                    "terrain":{"type":"string","enum":terrain}
                }
            }},
            "illustrate":{"type":"boolean","description":"For generate: draw the saved map afterwards. Omit to keep the world's saved automatic illustration preference."}
        }}
    }})
}
