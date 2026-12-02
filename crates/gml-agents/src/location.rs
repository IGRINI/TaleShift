//! Dedicated location / travel-situation generator.
//!
//! This is deliberately separate from the GM role. The GM decides *when* a new
//! place or road situation is needed; this generator only drafts bounded,
//! structured location content that the orchestrator can validate/commit into
//! canon.

use serde_json::{json, Map, Value};

use gml_llm::{Backend, BackendError};
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use gml_world::atlas::{AtlasHex, WorldAtlas};
use gml_world::{World, WorldCanon};

fn render_location_generator_system() -> String {
    render_prompt(PromptId::LocationGeneratorSystem, json!({}))
        .expect("embedded location generator system prompt must render")
}

fn render_location_generator_user(
    scene: &str,
    canon_world: &str,
    entity_refs: &str,
    recent: &str,
    request_json: &str,
) -> String {
    render_prompt(
        PromptId::LocationGeneratorUser,
        json!({
            "scene": scene,
            "canon_world": canon_world,
            "entity_refs": entity_refs,
            "recent": recent,
            "request_json": request_json,
        }),
    )
    .expect("embedded location generator user prompt must render")
}

fn mapped_journey(
    canon: &WorldCanon,
    atlas: &WorldAtlas,
    origin: &str,
    destination: &str,
) -> Option<Value> {
    let from = canon.atlas_hex_for_place(origin)?;
    let to = canon.atlas_hex_for_place(destination)?;
    let endpoint = |id: &str, hex: AtlasHex| {
        let site = canon.atlas_site_for_place(id);
        let mut endpoint = json!({
            "place_id":id, "hex":hex, "site":site, "biome":atlas.biome_at(hex),
            "geography":atlas.local_geography(hex), "settlement_faction":site.and_then(|s| atlas.faction_for(s)),
            "seaport":site.is_some_and(|s| atlas.is_seaport(s)),
        });
        if let Some(region) = atlas.region_at(hex) {
            endpoint["continent"] = json!({"name":region.name, "visual_style":region.visual_style});
        }
        endpoint
    };
    Some(json!({
        "origin":endpoint(origin, from), "destination":endpoint(destination, to),
        "km_per_hex":atlas.settings.km_per_hex, "same_hex":from == to,
        "direct_hex_km":u32::from(from.distance(to)) * u32::from(atlas.settings.km_per_hex),
        "road_distance_km":atlas.road_distances_from(from).get(&to),
    }))
}

fn append_mapped_geography(canon_world: &mut String, canon: &WorldCanon, request: &Value) {
    let Some(atlas) = canon.atlas.as_ref() else {
        return;
    };
    let route = request["route_transition_id"]
        .as_str()
        .and_then(|id| canon.transition(id));
    let purpose = request["purpose"].as_str().unwrap_or_default();
    let (origin, destination) = match (purpose, route) {
        ("travel_route", _) => (
            request["origin"]["place_id"].as_str(),
            request["destination"]["place_id"].as_str(),
        ),
        ("travel_situation", Some(transition)) => (
            Some(transition.from_place.as_str()),
            Some(transition.to_place.as_str()),
        ),
        _ => (
            request["entry_from_place_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .or_else(|| route.map(|r| r.from_place.as_str())),
            request["target_place_id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .or_else(|| route.map(|r| r.to_place.as_str())),
        ),
    };
    if matches!(purpose, "travel_route" | "passage" | "travel_situation")
        || request["requires_entry_transition"] == true
    {
        if let Some(journey) = origin
            .zip(destination)
            .and_then(|(from, to)| mapped_journey(canon, atlas, from, to))
        {
            canon_world.push_str(&format!("\nMapped travel endpoints\n{journey}"));
            return;
        }
    }
    let mut targets: Vec<_> = [
        destination,
        route.map(|r| r.to_place.as_str()),
        request["parent_place_id"].as_str(),
    ]
    .into_iter()
    .flatten()
    .filter(|id| !id.is_empty())
    .collect();
    if targets.is_empty() {
        targets.push(&canon.player_place_id);
    }
    let site = targets.iter().find_map(|id| canon.atlas_site_for_place(id));
    if let Some(site) = site {
        canon_world.push_str(&format!(
            "\nMapped geography (fixed GM canon for this site and its interiors): {}. Preserve the site's name and kind, settlement buildings and dungeon floor count. Author individual buildings, floors and rooms locally. Keep undiscovered interiors out of visible descriptions.",
            json!(site)
        ));
    }
    let hex = site
        .map(|s| s.hex())
        .or_else(|| targets.iter().find_map(|id| canon.atlas_hex_for_place(id)));
    if let Some(hex) = hex {
        if let Some(region) = atlas.region_at(hex) {
            canon_world.push_str(&format!(" Continent {}. {}", region.name, region.visual_style));
        }
        canon_world.push_str(&format!(
            " Regional biome: {}. Local geography: {}. Seaport: {}. Neighbouring hex centers are {} km apart.",
            json!(atlas.biome_at(hex)), json!(atlas.local_geography(hex)),
            site.is_some_and(|s| atlas.is_seaport(s)), atlas.settings.km_per_hex
        ));
        if let Some(faction) = site.and_then(|site| atlas.faction_for(site)) {
            canon_world.push_str(&format!(" Settlement faction {}.", json!(faction)));
        }
    }
}

pub fn location_generator_messages(
    world: &mut World,
    request: &Value,
    recent_anti_repeat: &[String],
    history: &[Value],
) -> Vec<Value> {
    let scene = world.scene_context();
    let entity_refs = world.entity_reference_context();
    let mut canon_world = world.canon_world_context();
    append_mapped_geography(&mut canon_world, &world.world_canon, request);
    let request_json = serde_json::to_string(request).unwrap_or_else(|_| "{}".to_string());
    let recent = if recent_anti_repeat.is_empty() {
        "(none)".to_string()
    } else {
        recent_anti_repeat
            .iter()
            .rev()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    };
    let user =
        render_location_generator_user(&scene, &canon_world, &entity_refs, &recent, &request_json);
    let mut messages =
        vec![json!({"role": "system", "content": render_location_generator_system()})];
    messages.extend(history.iter().filter_map(location_history_message));
    messages.push(json!({"role": "user", "content": user}));
    messages
}

pub async fn generate_location(
    client: &dyn Backend,
    world: &mut World,
    request: &Value,
    recent_anti_repeat: &[String],
    history: &[Value],
) -> Result<Map<String, Value>, BackendError> {
    let messages = client.narrative_messages(Value::Array(location_generator_messages(
        world,
        request,
        recent_anti_repeat,
        history,
    )));
    client
        .chat_json(&messages, Some(true), Role::Location.as_str())
        .await
}

fn location_history_message(message: &Value) -> Option<Value> {
    let object = message.as_object()?;
    let role = object.get("role").and_then(Value::as_str)?;
    if !matches!(role, "user" | "assistant") {
        return None;
    }
    let content = object.get("content").and_then(Value::as_str)?.trim();
    if content.is_empty() {
        return None;
    }
    Some(json!({"role": role, "content": content}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_generator_templates_render_the_legacy_message_shape() {
        let system = render_location_generator_system();
        assert!(system.starts_with("You are the TaleShift location generator"));
        assert!(system.contains(
            "An empty or disconnected supplied travel graph is missing geography for you to"
        ));
        assert!(system.contains("current-scene prose, canon descriptions, local exits"));
        assert!(system.contains("Never invent a blocker from prose"));
        assert!(system.contains("Set `directionality` explicitly to exactly"));
        assert!(system.contains("creates a return transition only for"));
        assert!(system.contains("refusal."));
        assert!(!system.contains("return `travel_unavailable_reason`"));
        assert!(system.ends_with("Return JSON only."));
        assert_eq!(
            render_location_generator_user(
                "scene",
                "world",
                "refs",
                "recent",
                "{\"request\":true}",
            ),
            "## Current Scene\nscene\n\n## Canon World Context\nworld\n\n## Entity Refs\nrefs\n\n## Recent Anti-Repeat Keys\nrecent\n\n## Generation Request JSON\n{\"request\":true}\n\nGenerate the structured location/situation now. Return JSON only."
        );
    }
}
