use super::Session;
use serde_json::{json, Value};

pub(super) async fn defeat(session: &mut Session, id: &str, args: &Value) -> Result<Value, String> {
    let mut loot = args.get("loot").cloned().unwrap_or_else(|| json!({}));
    if !loot.is_object() {
        return Err("Expected loot object".into());
    }
    if let Some(lost) = args.get("lost_materials") {
        loot["lost_materials"] = lost.clone();
    }
    let world = &mut session.world;
    if loot.get("items").is_some()
        || loot.get("unavailable_reason").is_some()
        || loot["world_drop"]["replaces_species"] == true
        || loot["world_drop"]["species_chance_percent"] == 0
    {
        return world.defeat_creature(id, &loot);
    }
    let Some((key, context)) = world.trophy_context(id) else {
        return world.defeat_creature(id, &loot);
    };
    let excluded: Vec<String> = serde_json::from_value(
        args.get("lost_materials")
            .cloned()
            .unwrap_or_else(|| json!([])),
    )
    .map_err(|why| why.to_string())?;
    for code in &excluded {
        gml_world::economy::material(code)?;
    }
    let error="No reusable trophy plan. Retry defeat with explicit loot.items grounded in this card (material, quantity, hide, name and details), or [] for no random trophy. Use harvest separately for requested intact parts.";
    let plan = if let Some(cached) = world.economy.plans.get(&key) {
        cached.clone()
    } else {
        let (model, effort) = session.trophy_model.as_ref().ok_or(error)?;
        let child = (session.npc_client_factory)();
        if std::sync::Arc::ptr_eq(&session.client, &child) {
            return Err(error.into());
        }
        if !model.is_empty() {
            child.set_model(model);
        }
        child.set_reasoning_effort(effort);
        let system =
            gml_prompts::render_prompt(gml_prompts::PromptId::BestiaryTrophies, Value::Null)
                .map_err(|e| e.to_string())?;
        let messages = json!([{"role":"system","content":system},{"role":"user","content":context.to_string()}]);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            child.chat_json_in_language(
                &messages,
                None,
                "gm",
                world.world_canon.content_locale.code(),
            ),
        )
        .await
        .map_err(|_| error)?
        .map_err(|_| error)?;
        json!({"options":result.get("options").ok_or(error)?})
    };
    let proposal = world
        .trophy_proposal(id, &plan, &excluded)
        .map_err(|why| format!("{why}. {error}"))?;
    loot.as_object_mut()
        .unwrap()
        .extend(proposal.as_object().unwrap().clone());
    let result = world.defeat_creature(id, &loot)?;
    world.economy.plans.insert(key, plan);
    Ok(result)
}
