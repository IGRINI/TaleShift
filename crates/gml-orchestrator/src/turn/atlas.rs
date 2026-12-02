use super::{tool_error, tool_result, ToolExecutionResult};
use gml_world::atlas::AtlasHex;
use gml_world::WorldCanon;
use serde::Deserialize;
use serde_json::{json, Value};

pub(super) fn private_generation(canon: &WorldCanon, args: &Value) -> bool {
    if canon.atlas.is_none()
        || ["enter_after_commit", "player_observed"]
            .iter()
            .any(|key| args.get(key).is_some_and(crate::truthy))
    {
        return false;
    }
    let route_target = args["route_transition_id"]
        .as_str()
        .and_then(|id| canon.transition(id))
        .map(|route| route.to_place.as_str());
    [
        args["target_place_id"].as_str(),
        route_target,
        args["parent_place_id"].as_str(),
    ]
    .into_iter()
    .flatten()
    .any(|id| canon.atlas_site_for_place(id).is_some())
}

pub(super) fn execute(canon: &mut WorldCanon, args: &Value) -> ToolExecutionResult {
    match perform(canon, args) {
        Ok(value) => tool_result("World map", Some(&value.to_string()), None, false),
        Err(reason) => tool_error(
            "world_atlas",
            &reason,
            Some("World map"),
            "invalid_atlas_action",
            &[],
        ),
    }
}

fn perform(canon: &mut WorldCanon, args: &Value) -> Result<Value, String> {
    let atlas = canon.atlas.as_ref().ok_or("World map unavailable")?;
    let current = canon.atlas_hex_for_place(&canon.player_place_id);
    match args["op"].as_str() {
        Some("search") => {
            let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
            let center = args
                .get("center")
                .map(|value| serde_json::from_value::<AtlasHex>(value.clone()))
                .transpose()
                .map_err(|e| e.to_string())?
                .or(current);
            if center.is_some_and(|hex| atlas.tile(hex).is_none()) {
                return Err("Center lies outside the map".into());
            }
            let mut sites: Vec<_> = atlas
                .sites
                .iter()
                .filter(|site| {
                    site.name.to_lowercase().contains(&query)
                        || site.kind.as_str().contains(&query)
                        || atlas.faction_for(site).is_some_and(|f| [&f.id, &f.name, &f.culture]
                            .into_iter().any(|field| field.to_lowercase().contains(&query)))
                        || site.buildings.iter().any(|b| b.to_lowercase().contains(&query))
                        || (matches!(query.as_str(), "port" | "seaport" | "порт") && atlas.is_seaport(site))
                })
                .collect();
            if let Some(center) = center {
                sites.sort_by_key(|site| site.hex().distance(center));
            }
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let mut regions: Vec<_> = atlas.map_labels(&atlas.tiles, &[]).into_iter()
                .filter(|area| area.text.to_lowercase().contains(&query) || query == "region" || query == area.kind)
                .collect();
            if let Some(center) = center {
                regions.sort_by_key(|area| area.hex.distance(center));
            }
            let region_rows: Vec<_> = regions.iter().skip(offset).take(16).map(|area| json!({
                "name":area.text, "kind":area.kind, "label_hex":area.hex, "biome":atlas.biome_at(area.hex),
                "known_to_player":canon.atlas_discovery.known_tiles.contains(&area.hex)
                    || canon.atlas_discovery.visited_tiles.contains(&area.hex),
            })).collect();
            let roads = center.map(|from| atlas.road_distances_from(from)).unwrap_or_default();
            let rows = sites.iter().skip(offset).take(16).map(|site| json!({
                "place_id":site.place_id, "name":site.name, "kind":site.kind, "hex":site.hex(),
                "seaport":atlas.is_seaport(site),
                "faction":atlas.faction_for(site), "road_distance_km":roads.get(&site.hex()),
                "hex_steps":center.map(|from|from.distance(site.hex())),
                "distance_by_hex_km":center.map(|from|u32::from(from.distance(site.hex()))*u32::from(atlas.settings.km_per_hex)),
                "known_to_player":canon.atlas_discovery.known_sites.contains(&site.place_id),
            })).collect::<Vec<_>>();
            Ok(json!({"current_hex":current,"km_per_hex":atlas.settings.km_per_hex,"sites":rows,"total":sites.len(),
                "regions":region_rows,"region_total":regions.len()}))
        }
        Some("inspect") => {
            if let Some(center) = args.get("center") {
                let hex = serde_json::from_value::<AtlasHex>(center.clone())
                    .map_err(|e| e.to_string())?;
                let tile = atlas.tile(hex).ok_or("Hex lies outside the map")?;
                let site = atlas.sites.iter().find(|site| site.hex() == hex);
                return Ok(json!({"tile": tile, "site": site, "km_per_hex":atlas.settings.km_per_hex,
                    "faction":site.and_then(|s| atlas.faction_for(s)),
                    "geography":atlas.local_geography(hex), "seaport":site.is_some_and(|s|atlas.is_seaport(s)),
                    "biome_definition":atlas.biome_at(hex), "continent":atlas.region_at(hex),
                    "terrain_known": canon.atlas_discovery.known_tiles.contains(&hex),
                    "site_known": site.is_some_and(|s| canon.atlas_discovery.known_sites.contains(&s.place_id))}));
            }
            let id = args["place_id"].as_str().unwrap_or(&canon.player_place_id);
            let Some(site) = canon.atlas_site_for_place(id) else {
                let place = canon.place(id).ok_or("Unknown canonical place_id. Use search for atlas sites.")?;
                let hex = canon.atlas_hex_for_place(id);
                return Ok(json!({
                    "place_id":id, "name":place.name, "hex":hex, "site":null,
                    "geography":hex.and_then(|hex| atlas.local_geography(hex)),
                    "biome_definition":hex.and_then(|hex| atlas.biome_at(hex)), "continent":hex.and_then(|hex| atlas.region_at(hex)),
                    "terrain_known":hex.is_some_and(|hex| canon.atlas_discovery.known_tiles.contains(&hex)),
                    "km_per_hex":atlas.settings.km_per_hex,
                }));
            };
            Ok(
                json!({"site":site, "biome":atlas.tile(site.hex()).map(|tile|tile.biome_id()), "km_per_hex":atlas.settings.km_per_hex,
                "faction":atlas.faction_for(site),
                "geography":atlas.local_geography(site.hex()), "seaport":atlas.is_seaport(site),
                "biome_definition":atlas.biome_at(site.hex()), "continent":atlas.region_at(site.hex()),
                "known_to_player":canon.atlas_discovery.known_sites.contains(&site.place_id)}),
            )
        }
        Some("locate") => {
            let id = args["place_id"]
                .as_str()
                .ok_or("Specify an existing canonical place_id")?;
            let hex = serde_json::from_value::<AtlasHex>(args["center"].clone())
                .map_err(|e| e.to_string())?;
            canon.locate_atlas_place(id, hex)?;
            Ok(json!({"ok":true,"place_id":id,"hex":hex}))
        }
        Some("learn") => {
            #[derive(Deserialize)]
            struct Learning {
                source: String,
                #[serde(default)]
                hexes: Vec<AtlasHex>,
                #[serde(default)]
                site_ids: Vec<String>,
            }
            let input: Learning =
                serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            if !matches!(input.source.as_str(), "map" | "directions" | "sighting") {
                return Err("Specify the source as map, directions or sighting".into());
            }
            if input.hexes.is_empty() && input.site_ids.is_empty() {
                return Err("Specify the exact hexes or marked site_ids the player learned".into());
            }
            if input.hexes.len() > atlas.tiles.len()
                || input.site_ids.len() > 256
                || input.hexes.iter().any(|&hex| atlas.tile(hex).is_none())
                || input.site_ids.iter().any(|id| atlas.site(id).is_none())
            {
                return Err("Invalid hexes or site_ids for this map".into());
            }
            for hex in input.hexes {
                canon.atlas_discovery.learn_tile(atlas, hex);
            }
            for id in input.site_ids {
                canon.atlas_discovery.learn_site(atlas, &id);
            }
            Ok(json!({"ok":true,"source":input.source}))
        }
        _ => Err("Unsupported world_atlas operation".into()),
    }
}
