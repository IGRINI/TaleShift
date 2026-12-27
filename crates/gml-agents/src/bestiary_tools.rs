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

pub fn schema(campaign: Option<gml_types::Ruleset>) -> Value {
    let creature = creature_schema();
    let strength = creature["properties"]["strength"].clone();
    let text = json!({"type":"string"});
    let number = json!({"type":"integer"});
    let list = json!({"type":"array","items":text});
    let mut ops = vec!["creature_types", "search", "get", "publish", "generate"];
    let mut fields = json!({
        "id":text,
        "brief":{"type":"string","description":"For generate: brief to the creature designer to create a species or group for the current world."},
        "count":{"type":"integer","minimum":1,"description":"Number of distinct species to generate, default one."},
        "query":{"type":"object","additionalProperties":false,"properties":{
            "q":text,"biome":text,"faction":text,"group":text,"creature_type":text,"aggression":number,"size":creature["properties"]["size"],
            "min_strength":strength,"max_strength":strength,"offset":number,"limit":number}},
        "creatures":{"type":"array","description":"Author one species or a whole pack. Use stable ids. Use public physical details for description, and GM knowledge in facts.","items":creature}
    });
    let description = if campaign.is_none() {
        ops.push("attach");
        fields["ids"] = list;
        fields["entire_library"] = json!({"type":"boolean","description":"Search all world libraries for templates to attach to this world."});
        "Build this world's reusable bestiary. Search before inventing. Read creature_types before authoring: reuse the closest existing type, or create a distinct type when none fits. For a requested creature or group, author the templates and publish them. Choose physical size for a typical adult; Medium is roughly an adult human. When placing creatures, allow room for their bodies and movement. Attach copies by id from the shared library. Publishing templates does not start an encounter."
    } else {
        ops.extend([
            "spawn",
            "encounter",
            "update",
            "defeat",
            "harvest",
            "mount",
            "release_mount",
        ]);
        fields["id"] = json!({"type":"string","description":"For mount or release_mount give the visible local individual id. Use mount only after acquisition, consent or successful taming, respecting anatomy and resolving opposition first. A Large or bigger riding animal can carry the hero. Wild or flying species require riding or animal_handling skill. A template alone never grants ownership. Release when sold or freed."});
        fields["loot"] = defeat_loot_schema();
        fields["lost_materials"] = json!({"type":"array","items":{"type":"string"},"description":"On defeat only. Permanently exclude only parts actually destroyed. Losing the whole hide does not destroy surviving individual plates. Keep world_drop if applicable."});
        fields["parts"] = json!({"type":"array","minItems":1,"maxItems":24,
            "description":"For harvest only. One lot per physical part the player actually recovers from this defeated individual. Respect anatomy, size, injuries, world laws and previous claims. No random or magical rewards. Quality comes from the source.",
            "items":{"type":"object","additionalProperties":false,"required":["material","name","details"],"properties":{
                "material":{"type":"string","description":"Raw body material code, e.g. hide (one whole skin), scute (separate armor plates), scale, claw, tooth, tusk, bone, flesh, blood. Use economy catalog for units."},
                "name":text,"details":{"type":"string","description":"What survived and was recovered, in the campaign language."},
                "quantity":{"type":"integer","minimum":1,"maximum":65535,"description":"Total recoverable units of this material from this body, including drops already counted. Only the difference is issued."},
                "wear":{"type":"string","enum":["new","worn","damaged"]}
            }}
        });
        fields["instances"] = instances_schema();
        let (properties, required, instructions) = if campaign == Some(gml_types::Ruleset::Narrative) {
            (json!({"id":text,"transition":{"type":"string","enum":["hide","reveal","withdraw","return","taken_out"]}}),
             json!(["id","transition"]),
             "For aggression 2+ establish condition.hidden or condition.withdrawal with a resolved exchange before hiding or withdrawal. A taken_out transition requires its decisive opposed result. Record injuries as Narrative consequences.")
        } else {
            (json!({"id":text,"visible":{"type":"boolean"},"active":{"type":"boolean"},"condition":text}),
             json!(["id"]), "Change visibility, activity or condition after movement or injury.")
        };
        fields["changes"] = json!({"type":"array","description":instructions,
            "items":{"type":"object","additionalProperties":false,"required":required,"properties":properties}});
        "Use this library for ordinary creatures, enemies and packs. Search by environment, type, faction, group, strength or aggression, then spawn local instances. If a fitting species is missing, consult creature_types and publish its reusable template first. Encounter shows active and defeated individuals here and can inspect one by id. Size describes physical bulk, with Medium roughly an adult human. Use size and anatomy when judging passage, reach and available cover. Narrate reactions directly when the player is present: aggression expresses hostility; initiative expresses readiness to act first. Respect behavior, intelligence and can_speak. Keep hidden creatures out of narration until observed. These creatures have no NPC client or offscreen turns. Resolve combat first (Narrative requires taken_out). Use update for withdrawal or surrender without spoils. Use defeat once per kill to resolve random trophies and world drops. For deliberate skinning or butchery use harvest with the same id and parts, even if defeat returned nothing or a different item. Use take_item for collection."
    };
    fields["op"] = json!({"type":"string","enum":ops});
    json!({"type":"function","function":{"name":"bestiary","description":description,"strict":false,
        "parameters":{"type":"object","additionalProperties":false,"properties":fields,"required":["op"]}}})
}

fn defeat_loot_schema() -> Value {
    let item = json!({"type":"object","additionalProperties":false,"required":["name","details"],"properties":{
        "name":{"type":"string","description":"An item or bundle name in the campaign language."},
        "details":{"type":"string","description":"Describe the actual size, material and usefulness. Scale yields to the animal's size and anatomy: one larger hide, only its own claws, teeth or characteristic organs. Humanoids can leave the equipment they carried; powerful ancient creatures can leave artifacts of their stated quality."},
        "quantity":{"type":"integer","minimum":1,"maximum":65535},
        "material":{"type":"string","description":"Economy material code for a salvageable part, e.g. hide, claw, scale. Use its physical unit. Omit for complete objects."},
        "wear":{"type":"string","enum":["new","worn","damaged"]},
        "hide":{"type":"boolean","description":"Required on natural trophies. Always set true for a whole skin, pelt or hide, including one granted by a world law; only one per body. Set false for other parts."},
        "quality":{"type":"string","enum":["junk","common","uncommon","rare","epic","legendary","divine"],"description":"For a world-granted item only, when the law specifies a different quality."}
    }});
    let items = json!({"type":"array","maxItems":24,"items":item});
    let world_drop = json!({"type":"object","additionalProperties":false,"required":["rule"],
        "description":"Apply an established setting rule to this defeat. For example, when every slain monster leaves a mana crystal, add a 100% crystal with power proportional to this creature. Check the actual trigger (death versus surrender).",
        "properties":{
            "rule":{"type":"string","description":"The specific applicable world or campaign rule."},
            "species_chance_percent":{"type":"integer","minimum":0,"maximum":100,"description":"Override the normal chance, using the ordinary species items above. Use 100 if trophies are guaranteed. Zero suppresses; other positive chances have a 10% floor."},
            "chance_percent":{"type":"integer","minimum":0,"maximum":100,"description":"Chance of the distinct world-granted items, default 0. Use 100 for a mandatory grant; other positive chances have a 10% floor."},
            "replaces_species":{"type":"boolean","description":"True if this law replaces the normal chance/items entirely; otherwise its drop is additional."},
            "items":items
        }});
    json!({"type":"object","additionalProperties":false,
        "description":"For defeat only. Roll random trophies once per individual according to loot_type, loot_notes, strength and rarity. Type none means no species drop. For natural_trophy and material omit items to use the automatic planner. This roll never determines body condition or prevents later harvest.",
        "properties":{
            "items":items, "world_drop":world_drop,
            "unavailable_reason":{"type":"string","description":"Only if no recoverable remains exist, e.g. complete disintegration. Permanently blocks harvest. Omit species items. For no random trophy with the body intact use items: [] instead. World laws still apply."}
    }})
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
        Some("creature_types") => Ok(json!({"creature_types": catalog.creature_types()?})),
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
                "biomes":t.biomes,"factions":t.factions,"groups":t.groups,"can_speak":t.can_speak,
                "creature_type":t.creature_type,"loot_type":t.loot_type,"loot_quality":t.loot_quality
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
