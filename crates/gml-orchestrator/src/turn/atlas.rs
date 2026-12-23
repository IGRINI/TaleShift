use super::{
    air_routes, content_text, ev, event_kind, sync_canon_move_time, tool_error, tool_result,
    Session, Sink, ToolExecutionResult, TravelToExecution,
};
use gml_world::atlas::{AtlasHex, AtlasSiteChange, AtlasSiteQuery, SiteKind};
use gml_world::{World, WorldCanon};
use serde::Deserialize;
use serde_json::{json, Map, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MapAction {
    origin: String,
    destination: AtlasHex,
    label: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    landing_place_id: Option<String>,
    #[serde(default)]
    plan: bool,
}

pub(super) struct TravelQuestion {
    question: String,
    options: Vec<Value>,
}

impl TravelQuestion {
    pub(super) fn ask(self, session: &mut Session, sink: &Sink, suggest: bool) {
        session
            .gm_messages
            .push(json!({"role":"assistant","content":self.question}));
        sink.emit(ev(
            event_kind::GM_NARRATION,
            Some("GM"),
            json!(self.question),
            Some(&session.next_sid()),
        ));
        if suggest {
            sink.emit(ev(
                event_kind::PLAYER_OPTIONS,
                Some("GM"),
                json!({
                    "question": self.question, "options": self.options
                }),
                None,
            ));
        }
    }
}

fn plan(world: &mut World, action: &MapAction) -> Result<(String, TravelQuestion), &'static str> {
    if action.origin != world.world_canon.player_place_id || action.mode.is_some() || action.landing_place_id.is_some() {
        return Err("stale");
    }
    let destination = action.destination;
    let locale = world.world_canon.content_locale;
    let mut options = Vec::new();
    let mut routes = Vec::new();
    let landings = world.atlas_landings(destination);
    let question = match world.plan_atlas_trip(destination) {
        Ok(_) => {
            for (mode, ru, en) in [
                ("walk", "Иду пешком.", "I go on foot."),
                ("mount", "Еду верхом.", "I ride my mount."),
                ("vehicle", "Еду на наземном транспорте.", "I take my ground vehicle."),
                ("wings", "Лечу на своих крыльях.", "I fly on my own wings."),
                ("magic", "Лечу с помощью магии.", "I fly using magic."),
                ("flying_mount", "Лечу верхом.", "I fly on my mount."),
                ("airship", "Лечу на воздушном транспорте.", "I fly by aircraft."),
                ("teleport", "Телепортируюсь.", "I teleport."),
            ] {
                if let Ok(trip) = world.plan_atlas_mode(destination, mode) {
                    let hours = trip.minutes / 60;
                    let minutes = trip.minutes % 60;
                    let duration = match (hours, minutes) {
                        (0, 0) => content_text(locale, "Мгновенно", "Instant").into(),
                        (0, m) => format!("{m} {}", content_text(locale, "мин", "min")),
                        (h, 0) => format!("{h} {}", content_text(locale, "ч", "h")),
                        (h, m) => format!("{h} {} {m} {}", content_text(locale, "ч", "h"), content_text(locale, "мин", "min")),
                    };
                    let detail = if trip.transport.is_empty() { duration } else { format!("{} · {duration}", trip.transport) };
                    options.push(json!({"label":detail,"message":content_text(locale, ru, en)}));
                    routes.push(trip);
                }
            }
            content_text(locale, "Как вы хотите туда добраться? Нужно ли что-нибудь подготовить перед дорогой?", "How will you get there? Is there anything you want to do before leaving?")
        }
        Err(_) if !landings.is_empty() => content_text(locale, "Можно долететь прямо до знакомого места. Где хотите приземлиться?", "You can fly directly to a familiar place. Where would you like to land?"),
        Err("gateway") => content_text(locale, "Для наземного пути нужно добраться до выхода из гекса. Для полёта нужно открытое небо. Как продолжите путь?", "Ground travel requires the hex exit. Flight requires open sky. How will you continue?"),
        Err("no_route") => content_text(locale, "Известного сухопутного пути туда нет. Как собираетесь добраться до цели?", "There’s no known overland route there. How do you plan to reach it?"),
        Err(code) => return Err(code),
    };
    options.push(json!({"label":content_text(locale, "Маршрут", "Route"),"message":content_text(locale, "Что я знаю о пути туда?", "What do I know about the way there?")}));
    options.push(json!({"label":content_text(locale, "Отмена", "Cancel"),"message":content_text(locale, "Отменяю поездку. Остаюсь здесь.", "I cancel the trip and stay here.")}));
    world.world_canon.planned_destination = Some(destination);
    let context = json!({"planned_destination":destination,"available_routes":routes,"landings":landings});
    Ok((
        context.to_string(),
        TravelQuestion {
            question: question.into(),
            options,
        },
    ))
}

pub(super) fn player_input(
    world: &mut World,
    turn: i64,
    raw: &str,
) -> Result<(String, String, Option<TravelQuestion>), String> {
    let action: MapAction = serde_json::from_str(raw).map_err(|_| "Invalid map selection")?;
    let label = action.label.trim();
    if label.is_empty() || label.chars().count() > 250 {
        return Err("Invalid travel label".into());
    }
    let locale = world.world_canon.content_locale;
    let unavailable = |code: &str| {
        content_text(
            locale,
            "Маршрут недоступен. Откройте карту и выберите гекс заново.",
            "Route unavailable. Reopen the map and select a hex again.",
        )
        .to_owned()
            + " ("
            + code
            + ")"
    };
    if action.plan {
        let (context, question) = plan(world, &action).map_err(unavailable)?;
        return Ok((label.to_owned(), context, Some(question)));
    }
    let trip = if let Some(landing) = action.landing_place_id.as_deref() {
        world.travel_atlas_flight(
            Some(&action.origin),
            action.destination,
            landing,
            action.mode.as_deref().unwrap_or_default(),
            turn,
        )
    } else {
        world.travel_atlas_checked(
            &action.origin,
            action.destination,
            turn,
            action.mode.as_deref(),
        )
    }.map_err(unavailable)?;
    Ok((label.to_owned(), arrival(world, trip), None))
}

fn arrival(world: &World, trip: gml_world::atlas_travel::AtlasTrip) -> String {
    let arrival = json!({"journey":trip,"place_id":world.scene.location_id,"title":world.scene.title,
        "description":world.scene.description,"present_npcs":world.scene.present_npcs,
        "clock_minutes":world.world_canon.clock_minutes});
    format!("World map travel already completed. Narrate arrival at the exact returned place using the journey mode. Do not move again or charge travel time. Use this place as parent for new local points. {arrival}")
}

pub(super) fn travel(session: &mut Session, args: &Value, sink: &Sink) -> TravelToExecution {
    let reject = |reason| TravelToExecution {
        rejected: true,
        result: tool_error(
            "world_atlas",
            reason,
            Some("World map"),
            "invalid_atlas_travel",
            &[],
        ),
    };
    let Ok(destination) = serde_json::from_value::<AtlasHex>(args["center"].clone()) else {
        return reject("Use the exact planned_destination as center.");
    };
    let mode = args["mode"].as_str().unwrap_or("");
    if mode == "teleport" && !air_routes::teleport_requested(&session.last_player_action) {
        return reject("Teleportation requires an explicit request in the current action.");
    }
    let before = session.world.time_export();
    let clock = session.world.world_canon.clock_minutes;
    let journey = match args.get("landing_place_id") {
        Some(Value::String(id)) => session.world.travel_atlas_flight(None, destination, id, mode, session.turn),
        None | Some(Value::Null) => session.world.travel_planned(destination, mode, session.turn),
        _ => return reject("Use an exact landing_place_id from landings."),
    };
    let trip = match journey {
        Ok(trip) => trip,
        Err(code) => return reject(&format!("Journey unavailable ({code}). Stay here and explain the obstacle or ask for another choice.")),
    };
    let reason = session.last_player_action.clone();
    sync_canon_move_time(session, sink, before, clock, "", &reason);
    sink.emit(ev(
        event_kind::SCENE_UPDATE,
        Some("GM"),
        session.world.scene_export(),
        None,
    ));
    TravelToExecution {
        rejected: false,
        result: tool_result(
            "World map",
            Some(&arrival(&session.world, trip)),
            None,
            false,
        ),
    }
}

pub(super) fn point_parent<'a>(
    canon: &'a WorldCanon,
    args: &'a Value,
) -> Result<&'a str, &'static str> {
    let parent = args["parent_place_id"].as_str().unwrap_or("").trim();
    if canon.atlas.is_none() {
        return Ok(parent);
    }
    let kind = match args["purpose"].as_str() {
        Some("city_point") => SiteKind::City,
        Some("village_point") => SiteKind::Village,
        Some("dungeon_point") => SiteKind::Dungeon,
        _ => return Ok(parent),
    };
    let route_target = args["route_transition_id"]
        .as_str()
        .and_then(|id| canon.transition(id))
        .map(|route| route.to_place.as_str());
    let hint = "Use a mapped site of the requested kind. Search world_atlas and use its target_place_id for the whole site, or its parent_place_id for a local point. If a necessary major site is missing, use create_site first. Use purpose room for an ordinary cellar or interior.";
    let mut established = false;
    for id in [args["target_place_id"].as_str(), route_target, Some(parent)]
        .into_iter()
        .flatten()
        .filter(|id| !id.is_empty())
    {
        if let Some(site) = canon.atlas_site_for_place(id) {
            if site.kind != kind {
                return Err(hint);
            }
            established = true;
        } else if canon.place(id).is_some()
            || canon.settlement(id).is_some()
            || canon.district(id).is_some()
        {
            established = true;
        } else if id == parent {
            return Err(hint);
        }
    }
    if established {
        return Ok(parent);
    }
    canon
        .atlas_site_for_place(&canon.player_place_id)
        .filter(|site| site.kind == kind)
        .map(|site| site.place_id.as_str())
        .ok_or(hint)
}

pub(super) fn ground_generated_place(
    canon: &WorldCanon,
    target: Option<&str>,
    parent: &str,
    generated: &mut Map<String, Value>,
) -> Result<(), String> {
    let Some(atlas) = &canon.atlas else {
        return Ok(());
    };
    if let Some(site) = target.and_then(|id| atlas.site(id)) {
        if canon
            .atlas_hex_for_place(parent)
            .is_some_and(|hex| hex != site.hex())
        {
            return Err("The mapped destination has its own hex. Omit the conflicting parent_place_id to materialize the site, or use the parent when generating a local interior.".into());
        }
        if generated
            .get("parent_place_id")
            .and_then(Value::as_str)
            .and_then(|id| canon.atlas_hex_for_place(id))
            .is_some_and(|hex| hex != site.hex())
        {
            generated.remove("parent_place_id");
        }
        generated.insert("name".into(), json!(site.name));
        generated.insert("kind".into(), json!(site.kind));
        return Ok(());
    }
    let name = generated
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let kind = generated
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let existing = target.and_then(|id| canon.place(id));
    if existing
        .is_some_and(|place| place.kind.to_lowercase() == kind && place.name.to_lowercase() == name)
    {
        return Ok(());
    }
    let local_parent = [
        parent,
        generated
            .get("parent_place_id")
            .and_then(Value::as_str)
            .unwrap_or(""),
    ]
    .into_iter()
    .any(|id| canon.atlas_hex_for_place(id).is_some());
    let regional_kind = serde_json::from_value::<SiteKind>(json!(kind)).ok();
    let whole_site = generated.get("geographic_scale").and_then(Value::as_str) == Some("site")
        || matches!(
            kind.as_str(),
            "city" | "village" | "town" | "settlement" | "hamlet" | "capital" | "dungeon"
        )
        || (regional_kind.is_some() && !local_parent);
    if whole_site {
        return Err("A major location requires its exact world map target_place_id. Search world_atlas for a fitting site; if none fits and the fiction requires one, use create_site and retry with the returned ID. For an interior, supply its mapped parent and a local kind.".into());
    }
    if !(local_parent && generated.get("geographic_scale").and_then(Value::as_str) == Some("local"))
    {
        if let Some(site) = atlas
            .sites
            .iter()
            .find(|site| site.name.to_lowercase() == name)
        {
            return Err(format!(
                "This place is already on the world map. Use its exact target_place_id {}.",
                site.place_id
            ));
        }
    }
    Ok(())
}

pub(super) fn private_generation(canon: &WorldCanon, args: &Value) -> bool {
    canon.atlas.is_some()
        && !["enter_after_commit", "player_observed"]
            .iter()
            .any(|key| args.get(key).is_some_and(crate::truthy))
}

pub(super) fn execute(world: &mut World, args: &Value) -> ToolExecutionResult {
    match perform(world, args) {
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

fn perform(world: &mut World, args: &Value) -> Result<Value, String> {
    let canon = &mut world.world_canon;
    let atlas = canon.atlas.as_ref().ok_or("World map unavailable")?;
    let current = canon.atlas_hex_for_place(&canon.player_place_id);
    match args["op"].as_str() {
        Some("cancel_travel") => {
            canon.planned_destination = None;
            Ok(json!({"ok":true,"planned_destination":null}))
        }
        Some("search") => {
            let filters: AtlasSiteQuery =
                serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            let query = filters.query.trim().to_lowercase();
            let center = args
                .get("center")
                .map(|value| serde_json::from_value::<AtlasHex>(value.clone()))
                .transpose()
                .map_err(|e| e.to_string())?
                .or(current);
            if center.is_some_and(|hex| atlas.tile(hex).is_none()) {
                return Err("Center lies outside the map".into());
            }
            let sites = atlas.matching_sites(&filters, center);
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let mut regions = Vec::new();
            if filters.kind.is_none()
                && filters.faction_id.is_none()
                && filters.region_id.is_none()
                && filters.min_buildings.is_none()
                && filters.max_buildings.is_none()
            {
                regions.extend(
                    atlas
                        .map_labels(&atlas.tiles, &[])
                        .into_iter()
                        .filter(|area| {
                            area.text.to_lowercase().contains(&query)
                                || query == "region"
                                || query == area.kind
                        }),
                );
            }
            if let Some(center) = center {
                regions.sort_by_key(|area| area.hex.distance(center));
            }
            let region_rows: Vec<_> = regions.iter().skip(offset).take(16).map(|area| json!({
                "name":area.text, "kind":area.kind, "label_hex":area.hex, "biome":atlas.biome_at(area.hex),
                "region_id":atlas.tile(area.hex).and_then(|tile|tile.region_id.as_ref()),
                "known_to_player":canon.atlas_discovery.known_tiles.contains(&area.hex)
                    || canon.atlas_discovery.visited_tiles.contains(&area.hex),
            })).collect();
            let roads = center
                .map(|from| atlas.road_distances_from(from))
                .unwrap_or_default();
            let rows = sites.iter().skip(offset).take(16).map(|site| json!({
                "place_id":site.place_id, "name":site.name, "kind":site.kind, "hex":site.hex(),
                "seaport":atlas.is_seaport(site),"building_count":site.buildings.len(),
                "region_id":atlas.tile(site.hex()).and_then(|tile|tile.region_id.as_ref()),
                "faction":atlas.faction_for(site), "road_distance_km":roads.get(&site.hex()),
                "hex_steps":center.map(|from|from.distance(site.hex())),
                "distance_by_hex_km":center.map(|from|u32::from(from.distance(site.hex()))*u32::from(atlas.settings.km_per_hex)),
                "known_to_player":canon.atlas_discovery.known_sites.contains(&site.place_id),
            })).collect::<Vec<_>>();
            Ok(
                json!({"current_hex":current,"km_per_hex":atlas.settings.km_per_hex,"sites":rows,"total":sites.len(),
                "regions":region_rows,"region_total":regions.len()}),
            )
        }
        Some("inspect") => {
            if let Some(center) = args.get("center") {
                let hex = serde_json::from_value::<AtlasHex>(center.clone())
                    .map_err(|e| e.to_string())?;
                let tile = atlas.tile(hex).ok_or("Hex lies outside the map")?;
                let site = atlas.sites.iter().find(|site| site.hex() == hex);
                return Ok(
                    json!({"tile": tile, "site": site, "km_per_hex":atlas.settings.km_per_hex,
                    "faction":site.and_then(|s| atlas.faction_for(s)),
                    "geography":atlas.local_geography(hex), "seaport":site.is_some_and(|s|atlas.is_seaport(s)),
                    "biome_definition":atlas.biome_at(hex), "continent":atlas.region_at(hex),
                    "terrain_known": canon.atlas_discovery.known_tiles.contains(&hex),
                    "site_known": site.is_some_and(|s| canon.atlas_discovery.known_sites.contains(&s.place_id))}),
                );
            }
            let id = args["place_id"].as_str().unwrap_or(&canon.player_place_id);
            let Some(site) = canon.atlas_site_for_place(id) else {
                let place = canon
                    .place(id)
                    .ok_or("Unknown canonical place_id. Use search for atlas sites.")?;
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
        Some(op @ ("create_site" | "update_site")) => {
            let change: AtlasSiteChange =
                serde_json::from_value(args["change"].clone()).map_err(|e| e.to_string())?;
            let changes_description = change.description.is_some();
            let changes_ruler = change.faction_id.is_some() || change.kind.is_some();
            let (edits, id) = atlas.site_edits(op == "create_site", change)?;
            if op == "create_site" && atlas.site(&id).is_none() && canon.place(&id).is_some() {
                return Err("The new site ID conflicts with an existing campaign place.".into());
            }
            let next = atlas.edited(edits)?;
            let site = next.site(&id).ok_or("Missing edited site")?;
            if let Some(place) = canon.place_mut(&id) {
                place.name.clone_from(&site.name);
                place.kind = site.kind.as_str().into();
                if changes_description {
                    place.default_description.clone_from(&site.description);
                }
            }
            let mapped_towns: Vec<_> = canon
                .settlements
                .keys()
                .filter(|town_id| {
                    canon
                        .atlas_site_for_place(town_id)
                        .is_some_and(|town_site| town_site.place_id == id)
                })
                .cloned()
                .collect();
            for key in mapped_towns {
                let town = canon
                    .settlements
                    .get_mut(&key)
                    .expect("mapped settlement exists");
                town.name.clone_from(&site.name);
                town.kind = site.kind.as_str().into();
                if let Some(faction) = next.faction_for(site) {
                    town.power.clone_from(&faction.name);
                } else if changes_ruler {
                    town.power.clear();
                }
            }
            for record in world
                .npc_whereabouts
                .values_mut()
                .filter(|w| w.location_id == id)
            {
                record.location_name.clone_from(&site.name);
            }
            let result = json!({"ok":true,"site":site});
            canon.atlas = Some(next);
            if canon.player_place_id == id {
                world.refresh_scene_from_canon();
            }
            Ok(result)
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

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::{atlas::WorldAtlas, WorldSpec};

    #[test]
    fn location_author_must_use_the_map_id_for_a_whole_site_but_can_create_interiors() {
        let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
        let town = atlas
            .sites
            .iter()
            .find(|s| s.kind == SiteKind::City)
            .unwrap()
            .clone();
        let mut world = World::from_worldgen(&WorldSpec::from_seed("map-scope"));
        world.install_atlas(atlas);
        let canon = &world.world_canon;
        let draft = |value: Value| value.as_object().unwrap().clone();
        for value in [
            json!({"name":"Uncharted capital","kind":"city"}),
            json!({"name":"Uncharted keep","kind":"fortress","geographic_scale":"site"}),
            json!({"name":town.name,"kind":"place"}),
        ] {
            assert!(
                ground_generated_place(canon, None, &town.place_id, &mut draft(value)).is_err()
            );
        }
        let mut local =
            draft(json!({"name":"West Shrine","kind":"shrine","geographic_scale":"local"}));
        assert!(ground_generated_place(canon, None, &town.place_id, &mut local).is_ok());
        let mut mapped = draft(json!({"name":"Uncharted capital","kind":"city"}));
        ground_generated_place(canon, Some(&town.place_id), "", &mut mapped).unwrap();
        assert_eq!(mapped["name"], town.name);
        assert_eq!(mapped["kind"], "city");
    }
}
