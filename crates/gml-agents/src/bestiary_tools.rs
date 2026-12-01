use gml_llm::Backend;
use gml_world::bestiary::{creature_schema, BestiaryCatalog, BestiaryPack, BestiaryQuery};
use serde_json::{json, Value};
use std::sync::Arc;

pub struct ArchitectBestiary {
    pub catalog: Arc<dyn BestiaryCatalog>,
    pub world_id: String,
    pub child: Arc<dyn Fn() -> Arc<dyn Backend> + Send + Sync>,
    pub language: String,
    pub lore: Value,
}

pub(crate) fn instances_schema() -> Value {
    let text = json!({"type":"string"});
    json!({"type":"array","description":"Encounter creatures at this place. Search the bestiary for template_id. Give every individual its own stable id, including when several share a species.","items":{
    "type":"object","additionalProperties":false,"required":["id","template_id"],"properties":{
        "id":text,"template_id":text,"name":text,"visible":{"type":"boolean"},"condition":text
    }}})
}

pub fn schema(architect: bool) -> Value {
    let creature = creature_schema();
    let text = json!({"type":"string"});
    let number = json!({"type":"integer"});
    let list = json!({"type":"array","items":text});
    let mut ops = vec!["search", "get", "publish", "generate"];
    let mut fields = json!({
        "id":text,
        "brief":{"type":"string","description":"For generate: brief to the creature designer to create a species or group for the current world."},
        "count":{"type":"integer","minimum":1,"description":"Number of distinct species to generate, default one."},
        "query":{"type":"object","additionalProperties":false,"properties":{
            "q":text,"biome":text,"faction":text,"group":text,"aggression":number,"size":creature["properties"]["size"],
            "min_strength":number,"max_strength":number,"offset":number,"limit":number}},
        "creatures":{"type":"array","description":"Author one species or a whole pack. Use stable ids. Use public physical details for description, and GM knowledge in facts.","items":creature}
    });
    let description = if architect {
        ops.push("attach");
        fields["ids"] = list;
        fields["entire_library"] = json!({"type":"boolean","description":"Search all world libraries for templates to attach to this world."});
        "Build this world's reusable bestiary. Search before inventing. For a requested creature or group, author the templates and publish them. Choose physical size for a typical adult; Medium is roughly an adult human. When placing creatures, allow room for their bodies and movement. Attach copies by id from the shared library. Publishing templates does not start an encounter."
    } else {
        ops.extend(["spawn", "encounter", "update"]);
        fields["instances"] = instances_schema();
        fields["changes"] = json!({"type":"array","items":{"type":"object","additionalProperties":false,"required":["id"],"properties":{
            "id":text,"visible":{"type":"boolean"},"active":{"type":"boolean"},"condition":text,
            "transition":{"type":"string","enum":["hide","reveal","withdraw","return","taken_out"]}
        }},"description":"In Narrative use only id and transition. For aggression 2+ establish condition.hidden or condition.withdrawal with a resolved exchange before hiding or withdrawal. A taken_out transition requires its decisive opposed result. Record injuries as Narrative consequences. In DnD and Fate use visible, active and condition instead."});
        "Use this library for ordinary creatures, enemies and packs. Search by environment, faction, group, strength or aggression, then spawn local instances. If a fitting species is missing, author and publish its reusable template first. Encounter shows local instances and can inspect one by id. Size describes physical bulk, with Medium roughly an adult human. Use size and anatomy when judging passage, reach and available cover. Narrate reactions directly when the player is present: aggression expresses hostility; initiative expresses readiness to act first. Respect behavior, intelligence and can_speak. Keep hidden creatures out of narration until observed. These creatures have no NPC client or offscreen turns."
    };
    fields["op"] = json!({"type":"string","enum":ops});
    json!({"type":"function","function":{"name":"bestiary","description":description,"strict":false,
        "parameters":{"type":"object","additionalProperties":false,"properties":fields,"required":["op"]}}})
}

pub async fn generate(
    catalog: &dyn BestiaryCatalog,
    client: &dyn Backend,
    world: Option<&str>,
    lore: &Value,
    language: &str,
    args: &Value,
) -> Result<Value, String> {
    let brief = args["brief"]
        .as_str()
        .ok_or("Missing creature generation brief")?;
    let count = args.get("count").map_or(Ok(1), |n| {
        n.as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Invalid creature count")
    })?;
    let mut context = lore.as_object().cloned().unwrap_or_default();
    for key in [
        "world_image_url",
        "world_map_url",
        "world_image_prompt_en",
        "world_map_prompt_en",
    ] {
        context.remove(key);
    }
    let job = crate::bestiary_generator::Assignment {
        brief,
        count,
        world: &Value::Object(context),
        creature_types: catalog.creature_types()?,
        language,
    };
    let pack = job
        .generate_and_publish(client, |pack| catalog.publish(world, pack))
        .await?;
    Ok(
        json!({"published":pack.creatures.iter().map(|t|json!({"id":t.id,"name":t.name})).collect::<Vec<_>>()}),
    )
}

pub async fn architect_action(
    context: &ArchitectBestiary,
    args: &Value,
    draft: &Value,
) -> Result<Value, String> {
    let world = Some(context.world_id.as_str());
    if args["op"] == "generate" {
        let client = (context.child)();
        return generate(
            context.catalog.as_ref(),
            client.as_ref(),
            world,
            draft.get("world_lore").unwrap_or(&context.lore),
            &context.language,
            args,
        )
        .await;
    }
    catalog_action(context.catalog.as_ref(), world, args, true)
}

pub fn catalog_action(
    catalog: &dyn BestiaryCatalog,
    world_id: Option<&str>,
    args: &Value,
    architect: bool,
) -> Result<Value, String> {
    let scope = Some(world_id.unwrap_or(""));
    match args["op"].as_str() {
        Some("search") => {
            let mut query: BestiaryQuery =
                serde_json::from_value(args.get("query").cloned().unwrap_or_else(|| json!({})))
                    .map_err(|e| e.to_string())?;
            query.world_id = if architect && args["entire_library"] == true {
                None
            } else {
                scope.map(str::to_owned)
            };
            query.limit = Some(query.limit.unwrap_or(12).min(32));
            let rows = catalog.search(&query)?.into_iter().map(|t|json!({
                "id":t.id,"name":t.name,"size":t.size,"strength":t.strength,"aggression":t.aggression,"initiative":t.initiative,
                "biomes":t.biomes,"factions":t.factions,"groups":t.groups,"can_speak":t.can_speak
            })).collect::<Vec<_>>();
            Ok(json!({"creatures":rows}))
        }
        Some("get") => {
            let id = args["id"].as_str().ok_or("Missing species id")?;
            let scope = if architect && args["entire_library"] == true {
                None
            } else {
                scope
            };
            let mut template = catalog
                .get(scope, id)?
                .ok_or("Unknown bestiary template in this world")?;
            template.image.clear();
            Ok(json!(template))
        }
        Some("publish") => {
            let rows = args["creatures"]
                .as_array()
                .ok_or("Expected a creature array")?;
            let templates = crate::bestiary_generator::authored_templates(rows)?;
            let pack = BestiaryPack::new(templates);
            pack.validate()?;
            catalog.publish(world_id, &pack)?;
            Ok(json!({"published":pack.creatures.iter().map(|t|&t.id).collect::<Vec<_>>()}))
        }
        Some("attach") if architect => {
            let ids: Vec<String> =
                serde_json::from_value(args["ids"].clone()).map_err(|e| e.to_string())?;
            let world = world_id.ok_or("An authored world is required to attach templates")?;
            let templates = ids
                .iter()
                .map(|id| {
                    catalog
                        .get(None, id)?
                        .ok_or_else(|| format!("Unknown creature template: {id}"))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let pack = BestiaryPack::new(templates);
            pack.validate()?;
            catalog.import(Some(world), &pack)?;
            Ok(json!({"attached":ids}))
        }
        _ => Err("Unsupported bestiary operation".into()),
    }
}
