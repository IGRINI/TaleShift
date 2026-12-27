use super::{tool_error, tool_result, trophies::defeat, Session, ToolExecutionResult};
use serde_json::{json, Value};

pub(super) async fn execute(session: &mut Session, args: &Value) -> ToolExecutionResult {
    match perform(session, args).await {
        Ok(value) => tool_result("Bestiary", Some(&value.to_string()), None, false),
        Err(reason) => tool_error("bestiary", &reason, None, "invalid_bestiary_action", &[]),
    }
}

async fn perform(session: &mut Session, args: &Value) -> Result<Value, String> {
    let catalog = session
        .bestiary
        .as_ref()
        .ok_or("The bestiary is unavailable")?;
    let world = session.world.world_ref.as_ref().map(|r| r.id.as_str());
    match args["op"].as_str() {
        Some(op @ ("mount" | "release_mount")) => {
            let id = args["id"].as_str().ok_or("Missing creature instance id")?;
            session.world.set_player_mount(id, op == "mount")
        }
        Some("defeat") => {
            let id = args["id"].as_str().ok_or("Missing defeated creature id")?;
            defeat(session, id, args).await
        }
        Some("harvest") => {
            let id = args["id"].as_str().ok_or("Missing defeated creature id")?;
            if args.get("loot").is_some() || args.get("lost_materials").is_some() {
                return Err(
                    "Harvest uses parts only. Loot and lost_materials belong to defeat".into(),
                );
            }
            session.world.harvest_creature(id, &args["parts"])
        }
        Some("encounter") => {
            if let Some(id) = args.get("id").and_then(Value::as_str) {
                if let Some(remains) = session.world.inspect_remains(id) {
                    return Ok(remains);
                }
                let creature = session
                    .world
                    .present_creature(id)
                    .ok_or("That creature is not in this encounter")?;
                let mut template = (*creature.template).clone();
                template.image.clear();
                return Ok(
                    json!({"id":creature.id,"name":creature.name,"template":template,"visible":creature.visible,
                    "condition":creature.condition,"place_id":creature.place_id,"player_mount":creature.player_mount}),
                );
            }
            Ok(
                json!({"place_id":session.world.encounter_place_id(),"creatures":session.world.local_creatures(false),"defeated":session.world.local_remains()}),
            )
        }
        Some("spawn") => {
            let ids = session
                .world
                .spawn_creatures(&args["instances"], catalog.as_ref())?;
            if let Some(publish) = &session.publish_encounter_art {
                publish(&session.world)?;
            }
            Ok(json!({"ids":ids,"creatures":session.world.local_creatures(false)}))
        }
        Some("update") => {
            let ids = session.world.change_creatures(&args["changes"])?;
            if let Some(publish) = &session.publish_encounter_art {
                publish(&session.world)?;
            }
            Ok(json!({"updated":ids,"creatures":session.world.local_creatures(false)}))
        }
        Some("generate") => {
            let client = (session.npc_client_factory)();
            let lore = json!(session.world.world_canon.world_lore);
            let language = session.world.world_canon.content_locale.code();
            gml_agents::bestiary_tools::generate(
                catalog.as_ref(),
                client.as_ref(),
                world,
                &lore,
                language,
                args,
            )
            .await
        }
        _ => gml_agents::bestiary_tools::catalog_action(catalog.as_ref(), world, args, false),
    }
}
