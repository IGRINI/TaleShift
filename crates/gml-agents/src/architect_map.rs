use serde_json::{json, Map, Value};
use std::{future::Future, pin::Pin};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MapScope {
    World,
    Story,
    Character,
}

impl MapScope {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::Story => "story",
            Self::Character => "character",
        }
    }
}

pub trait ArchitectMap: Send {
    fn scope(&self) -> MapScope;
    fn images_enabled(&self) -> bool;

    fn validate_sites<'a>(
        &'a mut self,
        ids: &'a [&'a str],
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

    fn execute<'a>(
        &'a mut self,
        args: &'a Map<String, Value>,
        draft: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;
}

pub fn story_start_site(draft: &Value) -> Result<Option<&str>, String> {
    let start = draft
        .get("atlas_start_site_id")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .ok_or("atlas_start_site_id must be a nonempty mapped place ID")
        })
        .transpose()?;
    let scene = draft
        .pointer("/scene/location_id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("atlas_"));
    if start
        .zip(scene)
        .is_some_and(|(anchor, place)| anchor != place)
    {
        return Err(
            "The opening scene and the story's starting place refer to different mapped places."
                .into(),
        );
    }
    Ok(start.or(scene))
}

pub fn referenced_sites(draft: &Value) -> Result<Vec<&str>, String> {
    let mut ids: Vec<_> = story_start_site(draft)?.into_iter().collect();
    let origins = std::iter::once(draft)
        .chain(
            draft
                .get("player_character")
                .or_else(|| draft.get("player")),
        )
        .chain(draft["npcs"].as_array().into_iter().flatten());
    for sheet in origins {
        if let Some(value) = sheet.get("origin_site_id").filter(|v| !v.is_null()) {
            let id = value
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("origin_site_id must be a nonempty place_id from the world map")?;
            ids.push(id);
        }
    }
    ids.extend(
        draft
            .pointer("/scene/exits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|exit| {
                exit["destination"]
                    .as_str()
                    .filter(|id| id.starts_with("atlas_"))
            }),
    );
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

pub fn new_references<'a>(before: &Value, after: &'a Value) -> Result<Vec<&'a str>, String> {
    let previous = referenced_sites(before).unwrap_or_default();
    let mut ids = referenced_sites(after)?;
    ids.retain(|id| !previous.contains(id));
    Ok(ids)
}

pub(crate) async fn validate_change(
    map: Option<&mut (dyn ArchitectMap + '_)>,
    before: &Value,
    after: &Value,
) -> Result<(), String> {
    let ids = new_references(before, after)?;
    if ids.is_empty() {
        return Ok(());
    }
    let map = map.ok_or("A saved world map is required to add an atlas place_id to this draft")?;
    map.validate_sites(&ids).await
}

pub(crate) fn origin_schema() -> Value {
    json!({"type":["string","null"],"description":"Exact place_id returned by world_map for the character's named home or birthplace. Omit for an unspecified origin."})
}

pub(crate) fn start_schema() -> Value {
    json!({"type":["string","null"],"description":"Exact place_id returned by world_map for the major site at or near the opening scene. A room or approach can have its own scene.location_id."})
}

pub(crate) fn schema(scope: MapScope, images: bool) -> Value {
    let mut fields = crate::atlas_tools::site_properties();
    let mut actions = vec!["search", "inspect", "create_site", "update_site"];
    let mut description = "Search the saved world map by geography, settlement size, buildings and faction. Inspect a place_id or a center hex. Use create_site for a necessary new place, or update_site for an established change. Supply change.reason and use the returned place_id in the draft.".to_string();
    if scope == MapScope::World {
        actions.extend(["configure", "generate"]);
        if images {
            actions.push("illustrate");
        }
        fields.extend(layout_properties());
        description.push_str(" Inspect without a place_id or center for the world overview. Generate replaces the layout and sites. Configure updates the existing geography, kilometre scale or automatic illustration. Supply the complete list for each catalog you change, reusing stable IDs.");
    }
    if scope == MapScope::Character {
        if let Some(properties) = fields["change"]["properties"].as_object_mut() {
            properties.remove("add_note");
        }
    }
    fields.insert("action".into(), json!({"type":"string","enum":actions}));
    json!({"type":"function","function":{
        "name":"world_map","strict":false,"description":description,
        "parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":fields}
    }})
}

fn layout_properties() -> Map<String, Value> {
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
    json!({
            "seed":{"type":"integer","minimum":0,"maximum":4294967295u64,"description":"Terrain seed for generate. Established maps keep their place IDs and names. Omit for a new terrain layout."},
            "settings":{"type":"object","additionalProperties":false,"description":"Generate accepts all settings. Configure accepts km_per_hex.","properties":{
                "width":count(16,160), "height":count(12,120), "continents":count(1,8),
                "land_percent":count(20,75),
                "settlement_density":{"type":"integer","minimum":1,"maximum":80,"description":"Cities and villages together per 1000 land hexes. Default 8. Set at initial creation only."},
                "dungeon_density":{"type":"integer","minimum":0,"maximum":100,"description":"Dungeons and ruins together per 1000 land hexes. Default 15. Zero disables both. Set at initial creation only."},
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
            "factions":{"type":"array","maxItems":32,"description":"Ruling factions for cities and villages. Draw from this world's public lore. Multiple factions can share a culture. Empty means independent settlements.","items":{
                "type":"object","additionalProperties":false,"required":["id","name","culture","architecture"],"properties":{
                    "id":{"type":"string","pattern":"^[a-z0-9_-]{1,64}$"},"name":{"type":"string","maxLength":100},
                    "culture":{"type":"string","maxLength":200,"description":"People or cultural tradition of this faction's settlements."},
                    "architecture":{"type":"string","maxLength":500,"description":"Distinctive materials, roof shapes and silhouettes visible on a map."}
                }
            }},
            "regions":{"type":"array","maxItems":8,"description":"One region per mainland. Generate infers the continent count from this list. Omit to keep the current plan. Generate with [] to return to procedural placement. Configure can update regional biomes, ownership, names and art direction. Adding, removing, moving or resizing continents requires generate.","items":{
                "type":"object","additionalProperties":false,"required":["id","name","center","biome_weights"],"properties":{
                    "id":{"type":"string","pattern":"^[a-z0-9_-]{1,64}$"},"name":{"type":"string","minLength":1,"maxLength":100},
                    "center":{"type":"object","additionalProperties":false,"required":["x","y"],
                        "description":"Anchor in percentages of the map from the left (x) and top (y). Keep centers at least two hexes apart.",
                        "properties":{"x":count(0,100),"y":count(0,100)}},
                    "size":{"type":"integer","minimum":50,"maximum":200,"default":100,"description":"Relative mainland size."},
                    "biome_weights":{"type":"object","minProperties":1,"additionalProperties":count(1,100),
                        "description":"Relative shares keyed by land biome IDs from the map's palette. A single ID covers the whole mainland."},
                    "faction_id":{"type":"string","description":"Optional faction ID from the map's faction catalog for this mainland's settlements."},
                    "visual_style":{"type":"string","maxLength":500,"description":"Concise English direction for this mainland's landscape, colours, vegetation and distinctive landmarks. Its faction profile supplies the settlement architecture."}
                }
            }},
            "illustrate":{"type":"boolean","description":"For generate: draw the saved map afterwards. Omit to keep the world's saved automatic illustration preference."}
    }).as_object().expect("map layout properties").clone()
}
