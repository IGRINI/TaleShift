use std::collections::{BTreeMap, BTreeSet};

use super::*;
use serde_json::json;

fn four_continents() -> AtlasGeneration {
    let mut plan = AtlasGeneration::default();
    for (id, terrain, color) in [
        ("ash", Biome::Desert, "#322525"),
        ("magma", Biome::Mountains, "#bc2819"),
        ("canyons", Biome::Desert, "#bd7841"),
        ("snow_peaks", Biome::Mountains, "#dce6ef"),
    ] {
        plan.biomes.push(AtlasBiome {
            id: id.into(),
            name: id.replace('_', " "),
            description: String::new(),
            color: color.into(),
            terrain,
        });
    }
    let region = |id: &str, x, y, weights, style: &str| {
        serde_json::from_value(json!({
            "id":id, "name":id, "center":{"x":x, "y":y}, "biome_weights":weights,
            "faction_id":id, "visual_style":style
        }))
        .unwrap()
    };
    plan.regions = vec![
        region(
            "inferno",
            50,
            50,
            json!({"ash":70, "magma":30}),
            "Demonic castles and lava",
        ),
        region(
            "humans",
            50,
            12,
            json!({"plains":30, "forest":25, "desert":15, "wetlands":10, "hills":10, "mountains":5, "tundra":5}),
            "Market towns, varied landscapes",
        ),
        region(
            "elves",
            18,
            75,
            json!({"forest":90, "wetlands":10}),
            "Deep old-growth forest",
        ),
        region(
            "dwarves",
            82,
            75,
            json!({"canyons":55, "snow_peaks":45}),
            "Canyon strongholds and snowy ranges",
        ),
    ];
    plan.factions = Some(
        plan.regions
            .iter()
            .map(|r| AtlasFaction {
                id: r.id.clone(),
                name: r.name.clone(),
                culture: r.name.clone(),
                architecture: r.visual_style.clone(),
            })
            .collect(),
    );
    plan
}

fn generate(seed: u32, plan: &AtlasGeneration) -> Result<WorldAtlas, String> {
    WorldAtlas::generate_with_regions(
        seed,
        plan.settings,
        plan.biomes.clone(),
        plan.factions.clone().unwrap_or_default(),
        plan.regions.clone(),
    )
}

#[test]
fn four_named_mainlands_form_at_their_anchors_with_their_own_biomes_and_cities() {
    let mut plan = four_continents();
    plan.regions[1].size = 140;
    for seed in [0, 7, 42, u32::MAX] {
        let atlas = generate(seed, &plan).unwrap();
        atlas.validate().unwrap();
        let mut mainland_sizes = BTreeMap::new();
        for region in &atlas.regions {
            let anchor = region.center.hex(&atlas.settings);
            assert_eq!(atlas.region_at(anchor), Some(region));
            let mut pending = vec![anchor];
            let mut reached = BTreeSet::from([anchor]);
            while let Some(h) = pending.pop() {
                for n in h.neighbors(atlas.settings.width, atlas.settings.height) {
                    if let Some(neighbor) = atlas.region_at(n) {
                        assert_eq!(neighbor, region);
                        if reached.insert(n) {
                            pending.push(n);
                        }
                    }
                }
            }
            let cells: Vec<_> = atlas
                .tiles
                .iter()
                .filter(|t| t.region_id.as_ref() == Some(&region.id))
                .collect();
            assert_eq!(
                reached.len(),
                cells
                    .iter()
                    .filter(|t| !atlas.geography.is_island(t.hex()))
                    .count()
            );
            mainland_sizes.insert(&region.id, reached.len());
            let mut biomes = BTreeMap::new();
            for tile in &cells {
                *biomes.entry(tile.biome_id()).or_insert(0_u32) += 1;
            }
            let weight_sum: u32 = region.biome_weights.values().copied().map(u32::from).sum();
            assert_eq!(biomes.len(), region.biome_weights.len());
            for (id, &weight) in &region.biome_weights {
                let expected = cells.len() as u32 * u32::from(weight);
                assert!((biomes[id.as_str()] * weight_sum).abs_diff(expected) <= weight_sum);
            }
            let seats: Vec<_> = atlas
                .sites
                .iter()
                .filter(|s| {
                    reached.contains(&s.hex())
                        && matches!(s.kind, SiteKind::City | SiteKind::Village)
                })
                .collect();
            assert!(seats.iter().any(|s| s.kind == SiteKind::City));
            assert!(seats.iter().all(|s| s.faction_id == region.faction_id));
        }
        assert!(mainland_sizes[&plan.regions[1].id] > mainland_sizes[&plan.regions[0].id]);
        assert!(atlas
            .tiles
            .iter()
            .all(|t| t.biome.is_land() == t.region_id.is_some()));
        for site in atlas.sites.iter().filter(|s| s.kind == SiteKind::Forest) {
            assert_eq!(atlas.tile(site.hex()).unwrap().biome, Biome::Forest);
        }
        assert_eq!(
            serde_json::from_value::<WorldAtlas>(json!(atlas)).unwrap(),
            atlas
        );
    }
}

#[test]
fn reordering_profiles_keeps_seeded_results_and_secret_continents_out_of_fog() {
    let mut plan = four_continents();
    let atlas = generate(32, &plan).unwrap();
    plan.regions.reverse();
    let reordered = generate(32, &plan).unwrap();
    assert!(atlas.same_cartography(&reordered));
    assert_eq!(atlas.cartography_key(), reordered.cartography_key());
    assert_ne!(atlas.tiles, generate(33, &plan).unwrap().tiles);
    assert!(!atlas.geography.islands.is_empty());
    for &island in &atlas.geography.islands {
        let region = atlas.region_at(island).unwrap();
        assert_eq!(
            atlas.state_at(island).map(|f| &f.id),
            region.faction_id.as_ref()
        );
        for n in island.neighbors(atlas.settings.width, atlas.settings.height) {
            if atlas.geography.is_island(n) {
                assert_eq!(atlas.region_at(n), Some(region));
            }
        }
    }
    let mut discovery = AtlasDiscovery::default();
    assert!(atlas.view(&discovery, true, true).labels.is_empty());
    let first = &atlas.regions[0];
    discovery.learn_tile(&atlas, first.center.hex(&atlas.settings));
    let partial = atlas.view(&discovery, true, true);
    assert!(partial.regions.is_empty() && partial.factions.is_empty());
    let labels: Vec<_> = partial
        .labels
        .iter()
        .filter(|l| l.kind == "continent")
        .collect();
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].text, first.name);
    let full = atlas.view(&discovery, false, false);
    assert_eq!(full.regions, atlas.regions);
    assert_eq!(
        full.labels.iter().filter(|l| l.kind == "continent").count(),
        4
    );
}

#[test]
fn regional_style_weights_and_allegiance_can_change_without_moving_an_authored_place() {
    let mut plan = four_continents();
    let original = generate(42, &plan).unwrap();
    let mut city = original
        .sites
        .iter()
        .find(|s| s.faction_id.as_deref() == Some("inferno"))
        .unwrap()
        .clone();
    city.name = "The Red Keep".into();
    city.faction_id = Some("elves".into());
    let edited = original
        .edited(AtlasEdits {
            sites: vec![city.clone()],
            ..Default::default()
        })
        .unwrap();
    plan.regions[0].visual_style = "Basalt and red glass".into();
    let mut next = edited.reconfigured(&plan).unwrap();
    assert_eq!(next.tiles, edited.tiles);
    assert_eq!(next.sites, edited.sites);
    assert!(!next.same_cartography(&edited));
    plan.regions[0].biome_weights = BTreeMap::from([("magma".into(), 1)]);
    plan.regions[0].faction_id = Some("dwarves".into());
    next = next.reconfigured(&plan).unwrap();
    assert_eq!(next.site(&city.place_id), Some(&city));
    assert_eq!(next.geography.islands, edited.geography.islands);
    for (before, after) in edited.tiles.iter().zip(&next.tiles) {
        if before.region_id.as_deref() == Some("inferno") {
            assert_eq!(after.biome_id(), "magma");
        } else {
            assert_eq!(after, before);
        }
    }
    for site in next.sites.iter().filter(|s| {
        s.place_id != city.place_id && matches!(s.kind, SiteKind::City | SiteKind::Village)
    }) {
        assert_eq!(
            site.faction_id,
            next.region_at(site.hex()).unwrap().faction_id
        );
    }
    let mut painted = next.tile(next.start_hex()).unwrap().clone();
    let old_region = painted.region_id.take();
    painted.biome = Biome::Tundra;
    painted.biome_id = None;
    let retouched = next
        .edited(AtlasEdits {
            tiles: vec![painted.clone()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(retouched.tile(painted.hex()).unwrap().region_id, old_region);
    assert_eq!(retouched.tile(painted.hex()).unwrap().biome, Biome::Tundra);
    painted.biome = Biome::Ocean;
    let flooded = next
        .edited(AtlasEdits {
            tiles: vec![painted.clone()],
            ..Default::default()
        })
        .unwrap();
    assert!(flooded.region_at(painted.hex()).is_none());
}

#[test]
fn invalid_region_references_and_touching_continent_centers_are_rejected() {
    let original = four_continents();
    let mut plan = original.clone();
    plan.regions[0].center = plan.regions[1].center;
    assert!(plan.validate().is_err());
    plan = original.clone();
    plan.regions.pop();
    assert!(plan.validate().is_err());
    for (biome, weight) in [("ocean", 1), ("unknown", 1), ("ash", 0), ("ash", 101)] {
        let mut plan = original.clone();
        plan.regions[0].biome_weights = BTreeMap::from([(biome.into(), weight)]);
        assert!(plan.validate().is_err());
    }
    plan = original.clone();
    plan.regions[0].faction_id = Some("unknown".into());
    assert!(plan.validate().is_err());
    plan.factions = None;
    plan.validate().unwrap();
    assert!(generate(7, &plan).is_err());
    let atlas = generate(7, &original).unwrap();
    let i = atlas.start_hex().index(atlas.settings.width);
    let mut invalid = json!(atlas);
    invalid["tiles"][i]["region_id"] = json!("lost");
    assert!(serde_json::from_value::<WorldAtlas>(invalid).is_err());
}

#[test]
fn sparse_maps_accept_anchors_on_the_rim_and_independent_regions() {
    let mut plan = four_continents();
    plan.settings = AtlasSettings {
        width: 16,
        height: 12,
        land_percent: 20,
        site_density: 1,
        lake_density: 3,
        ..Default::default()
    };
    for (r, (x, y)) in plan
        .regions
        .iter_mut()
        .zip([(0, 0), (100, 0), (100, 100), (0, 100)])
    {
        r.center = AtlasRegionCenter { x, y };
    }
    let mut owned = generate(37, &plan).unwrap();
    assert_eq!(owned.sites.len(), 1);
    assert_eq!(
        owned.sites[0].faction_id,
        owned.region_at(owned.sites[0].hex()).unwrap().faction_id
    );
    owned.assign_lore_factions(&Default::default(), gml_types::ContentLocale::English);
    owned.validate().unwrap();
    for r in &mut plan.regions {
        r.faction_id = None;
    }
    for seed in [0, 37, u32::MAX] {
        let independent = generate(seed, &plan).unwrap();
        independent.validate().unwrap();
        assert!(independent.sites.iter().all(|s| s.faction_id.is_none()));
        for region in &plan.regions {
            assert_eq!(
                independent.region_at(region.center.hex(&plan.settings)),
                Some(region)
            );
        }
    }
}
