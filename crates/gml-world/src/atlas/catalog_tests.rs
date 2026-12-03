use super::*;
use crate::atlas::AtlasDiscovery;

#[test]
fn descriptions_and_private_notes_survive_roundtrips_without_invalidating_map_art() {
    let original = WorldAtlas::generate(42, Default::default()).unwrap();
    let old = serde_json::to_value(&original).unwrap();
    assert!(old["sites"][0].get("description").is_none());
    assert!(old["sites"][0].get("notes").is_none());
    let atlas: WorldAtlas = serde_json::from_value(old).unwrap();
    let city = &atlas.sites[0];
    let update = AtlasSiteChange {
        reason: "The story opens at the recently restored floodgate.".into(),
        place_id: Some(city.place_id.clone()),
        description: Some("A blue floodgate spans the town canal.".into()),
        add_note: Some("The archivist has the only spare key.".into()),
        ..Default::default()
    };
    let (edits, id) = atlas.site_edits(false, update.clone()).unwrap();
    let edited = atlas.edited(edits).unwrap();
    assert_ne!(atlas.revision(), edited.revision());
    assert!(atlas.same_cartography(&edited));
    assert_eq!(atlas.cartography_key(), edited.cartography_key());
    let saved: WorldAtlas = serde_json::from_value(serde_json::to_value(&edited).unwrap()).unwrap();
    assert_eq!(
        saved.site(&id).unwrap().notes,
        [update.add_note.as_deref().unwrap()]
    );
    let (again, _) = saved.site_edits(false, update.clone()).unwrap();
    assert_eq!(saved.edited(again).unwrap(), saved);
    let mut discovery = AtlasDiscovery::default();
    discovery.learn_site(&saved, &id);
    let visible_site = |fog, knowledge: &AtlasDiscovery| {
        saved
            .view(knowledge, fog, true)
            .sites
            .into_iter()
            .find(|s| s.place_id == id)
            .unwrap()
    };
    let known = visible_site(true, &discovery);
    assert!(known.description.is_empty() && known.notes.is_empty());
    discovery.visit_site(&saved, &id);
    for fog in [true, false] {
        let visible = visible_site(fog, &discovery);
        assert_eq!(visible.description, update.description.as_deref().unwrap());
        assert!(visible.notes.is_empty());
    }
}

#[test]
fn a_needed_dungeon_is_created_on_free_land_near_its_story_anchor() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let city = &atlas.sites[0];
    let create = AtlasSiteChange {
        reason: "The rescue takes place in a flooded vault near the port.".into(),
        name: Some("The Flooded Vault".into()),
        kind: Some(SiteKind::Dungeon),
        near_place_id: Some(city.place_id.clone()),
        floors: Some(3),
        ..Default::default()
    };
    let (edits, id) = atlas.site_edits(true, create.clone()).unwrap();
    let next = atlas.edited(edits).unwrap();
    let dungeon = next.site(&id).unwrap();
    assert_eq!(city.hex().distance(dungeon.hex()), 1);
    assert!(atlas.sites.iter().all(|s| s.hex() != dungeon.hex()));
    assert_eq!(dungeon.floors, Some(3));
    assert!(!atlas.same_cartography(&next));
    assert_eq!(next.sites.len(), atlas.sites.len() + 1);
    assert!(next
        .site_edits(true, create.clone())
        .unwrap_err()
        .contains(&id));
    for change in [
        AtlasSiteChange {
            reason: " ".into(),
            ..create.clone()
        },
        AtlasSiteChange {
            name: Some(city.name.to_uppercase()),
            ..create.clone()
        },
        AtlasSiteChange {
            near_place_id: Some("atlas_missing".into()),
            ..create.clone()
        },
        AtlasSiteChange {
            center: Some(city.hex()),
            near_place_id: None,
            ..create.clone()
        },
        AtlasSiteChange {
            center: Some(
                atlas
                    .tiles
                    .iter()
                    .find(|t| !t.biome.is_land())
                    .unwrap()
                    .hex(),
            ),
            near_place_id: None,
            ..create.clone()
        },
        AtlasSiteChange {
            floors: Some(0),
            ..create.clone()
        },
        AtlasSiteChange {
            buildings: Some(vec!["market".into()]),
            ..create.clone()
        },
        AtlasSiteChange {
            faction_id: Some("missing".into()),
            ..create.clone()
        },
        AtlasSiteChange {
            add_note: Some("x".repeat(1001)),
            ..create
        },
    ] {
        assert!(atlas.site_edits(true, change).is_err());
    }
}

#[test]
fn selection_combines_faction_settlement_size_and_building_criteria() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let city = &atlas.sites[0];
    let filter = AtlasSiteQuery {
        query: "market".into(),
        kind: Some(SiteKind::City),
        faction_id: city.faction_id.clone(),
        min_buildings: Some(city.buildings.len()),
        max_buildings: Some(city.buildings.len()),
        ..Default::default()
    };
    let candidates = atlas.matching_sites(&filter, Some(city.hex()));
    assert_eq!(candidates.first(), Some(&city));
    assert!(candidates.iter().all(|s| s.faction_id == city.faction_id
        && s.kind == SiteKind::City
        && s.buildings.len() == city.buildings.len()
        && s.buildings.iter().any(|b| b == "market")));
    assert!(atlas
        .matching_sites(
            &AtlasSiteQuery {
                region_id: Some("another_region".into()),
                ..filter
            },
            None
        )
        .is_empty());
}

#[test]
fn transformations_keep_the_mapped_identity_and_only_the_applicable_properties() {
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let village = atlas
        .sites
        .iter()
        .find(|s| s.kind == SiteKind::Village)
        .unwrap();
    let transform = |map: &WorldAtlas, kind: SiteKind, reason: &str| {
        let change = AtlasSiteChange {
            place_id: Some(village.place_id.clone()),
            kind: Some(kind),
            reason: reason.into(),
            ..Default::default()
        };
        let (edits, _) = map.site_edits(false, change).unwrap();
        map.edited(edits).unwrap()
    };
    let city = transform(
        &atlas,
        SiteKind::City,
        "The village has grown into a trading city.",
    );
    let city_site = city.site(&village.place_id).unwrap();
    assert_eq!(city_site.hex(), village.hex());
    assert_eq!(city_site.faction_id, village.faction_id);
    assert!(village
        .buildings
        .iter()
        .all(|b| city_site.buildings.contains(b)));
    let ruins = transform(
        &city,
        SiteKind::Ruin,
        "The entire settlement was lost in the flood.",
    );
    let ruin = ruins.site(&village.place_id).unwrap();
    assert!(ruin.buildings.is_empty() && ruin.faction_id.is_none());
    let vaults = transform(
        &ruins,
        SiteKind::Dungeon,
        "Only the buried vaults are accessible now.",
    );
    let vault = vaults.site(&village.place_id).unwrap();
    assert_eq!(vault.floors, Some(1));
    assert_eq!(vault.name, village.name);
    assert_eq!(vault.hex(), village.hex());
}
