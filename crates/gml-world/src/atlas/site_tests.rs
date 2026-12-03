use super::*;
use crate::atlas::{default_biomes, AtlasDiscovery, AtlasEdits, RiverSegment};

fn marsh() -> WorldAtlas {
    let settings = AtlasSettings {
        width: 16,
        height: 12,
        ..Default::default()
    };
    let lake = AtlasHex { x: 8, y: 5 };
    let junction = AtlasHex { x: 8, y: 6 };
    let tiles = (0..settings.height)
        .flat_map(|y| {
            (0..settings.width).map(move |x| AtlasTile {
                x,
                y,
                biome: if x == 0 || (AtlasHex { x, y }) == lake {
                    Biome::Ocean
                } else {
                    Biome::Plains
                },
                biome_id: None,
                region_id: None,
            })
        })
        .collect();
    WorldAtlas {
        seed: 1,
        settings,
        tiles,
        biomes: default_biomes(),
        factions: vec![],
        regions: vec![],
        sites: vec![AtlasSite {
            place_id: "atlas_foundry".into(),
            name: "Foundry".into(),
            kind: SiteKind::City,
            x: 5,
            y: 4,
            buildings: vec!["Glassworks".into()],
            floors: None,
            faction_id: None,
            description: String::new(),
            notes: Vec::new(),
        }],
        geography: AtlasGeography {
            lakes: vec![lake],
            islands: vec![],
            rivers: vec![
                RiverSegment {
                    from: AtlasHex { x: 7, y: 6 },
                    to: junction,
                },
                RiverSegment {
                    from: junction,
                    to: lake,
                },
                RiverSegment {
                    from: AtlasHex { x: 8, y: 7 },
                    to: junction,
                },
            ],
            ..Default::default()
        },
    }
}

#[test]
fn marine_cities_have_shipyards_and_trade_facilities() {
    for seed in [0, 3, 5, 42, 155, u32::MAX] {
        let atlas = WorldAtlas::generate(seed, Default::default()).unwrap();
        let mut ports = 0;
        for city in atlas.sites.iter().filter(|s| s.kind == SiteKind::City) {
            if atlas.local_geography(city.hex()).unwrap().sea_coast {
                ports += 1;
                assert!(atlas.is_seaport(city));
                assert!(PORT_BUILDINGS
                    .iter()
                    .all(|id| city.buildings.iter().any(|b| b == id)));
            } else {
                assert!(!city
                    .buildings
                    .iter()
                    .any(|b| b == "shipyard" || b == "harbor"));
            }
        }
        assert!(ports >= 1, "no seaport in seed {seed}");
    }
}

#[test]
fn a_lake_outlet_and_its_upstream_village_have_freshwater_rosters() {
    let atlas = marsh();
    let confluence = atlas.local_geography(AtlasHex { x: 8, y: 6 }).unwrap();
    assert!(confluence.lakeshore && confluence.river_mouth && confluence.river);
    assert!(!confluence.sea_coast);
    assert_eq!(confluence.incoming_channels, 2);
    let mut rng = DetRng::from_parts(&["shore settlements"]);
    let lake_town = buildings(SiteKind::City, &confluence, &mut rng);
    assert!(lake_town.iter().any(|b| b == "fishery"));
    assert!(!lake_town.iter().any(|b| b == "shipyard" || b == "harbor"));
    let upstream = atlas.local_geography(AtlasHex { x: 8, y: 7 }).unwrap();
    assert!(upstream.river && !upstream.lakeshore);
    assert!(buildings(SiteKind::Village, &upstream, &mut rng)
        .iter()
        .any(|b| b == "river_landing"));
}

#[test]
fn moving_a_city_onto_the_coast_adds_its_port_without_losing_authored_buildings() {
    let atlas = marsh();
    let mut city = atlas.sites[0].clone();
    city.x = 1;
    city.y = 5;
    let moved = atlas
        .edited(AtlasEdits {
            sites: vec![city],
            ..Default::default()
        })
        .unwrap();
    let mut port = moved.sites[0].clone();
    assert!(moved.is_seaport(&port));
    assert!(port.buildings.iter().any(|b| b == "Glassworks"));
    let mut knowledge = AtlasDiscovery::default();
    knowledge.learn_site(&moved, &port.place_id);
    assert!(moved.view(&knowledge, true, true).port_ids.is_empty());
    knowledge.visit_site(&moved, &port.place_id);
    assert_eq!(
        moved.view(&knowledge, true, true).port_ids,
        vec![port.place_id.clone()]
    );
    port.x = 8;
    port.y = 6;
    let lakeside = moved
        .edited(AtlasEdits {
            sites: vec![port.clone()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(lakeside.sites[0], port);
    assert!(!lakeside.is_seaport(&lakeside.sites[0]));
    assert!(lakeside.view(&knowledge, false, false).port_ids.is_empty());
}
