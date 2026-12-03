use crate::atlas::{AtlasHex, AtlasSite, AtlasSiteChange, SiteKind, WorldAtlas};
use crate::WorldCanon;
use gml_types::ContentLocale;

use super::AtlasOrigin;

pub(super) fn ensure_generated_settlement(
    canon: &WorldCanon,
    atlas: WorldAtlas,
) -> Result<WorldAtlas, String> {
    if atlas.sites.iter().any(|site| site.kind.is_settlement()) {
        return Ok(atlas);
    }
    let Some(town) = canon
        .settlement_for_place(&canon.player_place_id)
        .filter(|t| t.provenance.origin == "worldgen")
    else {
        return Ok(atlas);
    };
    let (edits, _) = atlas.site_edits(
        true,
        AtlasSiteChange {
            name: Some(town.name.clone()),
            kind: Some(SiteKind::City),
            reason: "The generated settlement contains the campaign's market square and smithy."
                .into(),
            ..Default::default()
        },
    )?;
    atlas.edited(edits)
}

pub(super) fn bind_generated_geography(
    canon: &mut WorldCanon,
    atlas: &WorldAtlas,
    origin: &mut AtlasOrigin,
    current_town: Option<&str>,
) {
    let Some(town) = canon
        .settlements
        .values_mut()
        .find(|t| t.provenance.origin == "worldgen")
    else {
        return;
    };
    let preferred = origin.site_id.as_ref().and_then(|id| atlas.site(id));
    let mapped_town = preferred
        .filter(|site| site.kind.is_settlement())
        .or_else(|| {
            atlas
                .sites
                .iter()
                .filter(|site| site.kind.is_settlement())
                .min_by_key(|site| {
                    let fits_square = ["forge", "market"]
                        .iter()
                        .all(|kind| site.buildings.iter().any(|b| b == kind));
                    (!fits_square, site.hex().distance(origin.hex))
                })
        });
    if let Some(site) = mapped_town {
        town.name.clone_from(&site.name);
        town.kind = site.kind.as_str().into();
        if let Some(faction) = atlas.faction_for(site) {
            town.power.clone_from(&faction.name);
        }
        canon
            .atlas_place_hexes
            .insert(town.settlement_id.clone(), site.hex());
        if current_town == Some(town.settlement_id.as_str()) && preferred.is_none_or(|s| s == site)
        {
            origin.scope_id.clone_from(&town.settlement_id);
            origin.hex = site.hex();
            origin.site_id = Some(site.place_id.clone());
        }
    } else {
        town.name = match canon.content_locale {
            ContentLocale::English => "Roadside Market",
            ContentLocale::Russian => "Придорожный рынок",
        }
        .into();
        town.kind = "market".into();
        canon
            .atlas_place_hexes
            .insert(town.settlement_id.clone(), origin.hex);
    }
    let from = mapped_town.map_or(origin.hex, AtlasSite::hex);
    if let Some(region) = canon.regions.get_mut(&town.region_id) {
        if let Some(mainland) = atlas.region_at(from) {
            region.name.clone_from(&mainland.name);
        }
    }
    bind_dungeon(canon, atlas, from);
}

fn bind_dungeon(canon: &mut WorldCanon, atlas: &WorldAtlas, from: AtlasHex) {
    let Some(old_id) = canon
        .places
        .values()
        .find(|place| {
            place.provenance.origin == "worldgen"
                && place.kind == "dungeon"
                && !place.is_visited()
                && place.state_flags.contains("shell")
        })
        .map(|place| place.place_id.clone())
    else {
        return;
    };
    let target = atlas.nearest_overland_site(from, SiteKind::Dungeon);
    let trail = match canon.content_locale {
        ContentLocale::English => "Trail beyond the road",
        ContentLocale::Russian => "Тропа за трактом",
    };
    let mut shell = canon
        .places
        .remove(&old_id)
        .expect("matched generated dungeon");
    for region in canon
        .regions
        .values_mut()
        .filter(|region| region.site_ids.contains(&old_id))
    {
        region.site_ids.retain(|id| id != &old_id);
        region.hinted_sites.clear();
        if let Some(site) = target {
            region.site_ids.push(site.place_id.clone());
            region.hinted_sites.push(site.name.clone());
        }
    }
    for town in canon
        .settlements
        .values_mut()
        .filter(|t| t.provenance.origin == "worldgen")
    {
        town.local_rumors = target
            .map(|site| match canon.content_locale {
                ContentLocale::English => {
                    format!("A traveler has been asking about {}.", site.name)
                }
                ContentLocale::Russian => format!("Путник расспрашивает про «{}».", site.name),
            })
            .into_iter()
            .collect();
    }
    canon.transitions.retain(|_, route| {
        if route.to_place == old_id {
            route.to_place = target.map(|s| s.place_id.clone()).unwrap_or_default();
            route.label = trail.into();
            if target.is_none() {
                route.passage_id.clear();
                route.directionality = crate::canon::PassageDirectionality::Unspecified;
                route.destination_hint = trail.into();
            }
        } else if route.from_place == old_id {
            let Some(site) = target else { return false };
            route.from_place.clone_from(&site.place_id);
        } else {
            return true;
        }
        route.kind.clear();
        route.time_cost = 0;
        route.risk.clear();
        true
    });
    if let Some(site) = target {
        if let Some(existing) = canon.places.get_mut(&site.place_id) {
            existing.transition_ids.extend(shell.transition_ids);
        } else {
            shell.place_id.clone_from(&site.place_id);
            shell.name.clone_from(&site.name);
            shell.default_description.clone_from(&site.description);
            shell.features.clear();
            shell.provenance = super::super::Provenance::by("atlas", "mapped dungeon", 0);
            canon.insert_place(shell);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{World, WorldSpec};

    #[test]
    fn authored_exits_to_mapped_sites_keep_their_destinations() {
        let map = WorldAtlas::generate(42, Default::default()).unwrap();
        let target = map
            .sites
            .iter()
            .find(|site| site.kind == SiteKind::Dungeon)
            .unwrap()
            .clone();
        let opening = serde_json::json!({"npcs":[],"scene":{"location_id":"pier","title":"Pier","items":[],
            "exits":[{"id":"trail","name":"Trail","destination":target.place_id}]}});
        let mut world = World::from_seed(&opening);
        world.install_story_atlas(map, None).unwrap();
        let canon = &world.world_canon;
        let exit = canon.exits_from(&canon.player_place_id)[0];
        assert_eq!(exit.to_place, target.place_id);
        assert_eq!(exit.destination_hint, target.name);
        assert!(canon.place(&target.place_id).is_some());
        assert!(!canon.atlas_discovery.known_sites.contains(&target.place_id));
    }

    #[test]
    fn generated_settlement_and_dungeon_paths_use_sites_from_the_campaign_map() {
        let map = WorldAtlas::generate(42, Default::default()).unwrap();
        let mut world = World::from_worldgen(&WorldSpec::from_seed("123"));
        let old_dungeon = world
            .world_canon
            .places
            .values()
            .find(|p| p.kind == "dungeon")
            .unwrap()
            .place_id
            .clone();
        world.install_story_atlas(map.clone(), None).unwrap();
        let canon = &world.world_canon;
        let town = canon.settlement_for_place(&canon.player_place_id).unwrap();
        let site = canon.atlas_site_for_place(&town.settlement_id).unwrap();
        assert_eq!(site.name, town.name);
        assert_eq!(site.kind.as_str(), town.kind);
        assert!(!canon.places.contains_key(&old_dungeon));
        assert!(canon
            .transitions
            .values()
            .all(|route| route.to_place != old_dungeon && route.from_place != old_dungeon));
        let mapped = map
            .nearest_overland_site(site.hex(), SiteKind::Dungeon)
            .unwrap();
        assert_eq!(canon.place(&mapped.place_id).unwrap().name, mapped.name);
        assert!(!canon.atlas_discovery.known_sites.contains(&mapped.place_id));
    }

    #[test]
    fn a_map_without_dungeons_keeps_the_road_open_for_later_exploration() {
        let mut map = WorldAtlas::generate(42, Default::default()).unwrap();
        map.sites.retain(|site| site.kind != SiteKind::Dungeon);
        let mut world = World::from_worldgen(&WorldSpec::from_seed("123"));
        world.install_story_atlas(map, None).unwrap();
        let canon = &world.world_canon;
        assert!(canon.places.values().all(|place| place.kind != "dungeon"));
        assert!(canon
            .transitions
            .values()
            .any(|route| route.to_place.is_empty() && !route.destination_hint.is_empty()));
        assert!(canon
            .settlements
            .values()
            .all(|town| town.local_rumors.is_empty()));
    }
}
