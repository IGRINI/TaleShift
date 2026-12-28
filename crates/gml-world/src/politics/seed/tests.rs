use super::*;
use crate::atlas::WorldAtlas;
use gml_types::ContentLocale;

fn realm() -> WorldCanon {
    let mut atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    atlas.factions[0].name = "Альмира".into();
    atlas.factions[1].name = "Университетская республика".into();
    let mut number = 0;
    for site in atlas.sites.iter_mut().filter(|s| s.kind.is_settlement()) {
        number += 1;
        site.name = format!("UNSEEN_{number}");
        site.faction_id = match number {
            1..=3 => Some(atlas.factions[0].id.clone()),
            4 => Some(atlas.factions[1].id.clone()),
            _ => None,
        };
    }
    let capital = atlas.sites.iter().find(|s| s.name == "UNSEEN_3").unwrap();
    let lore = WorldLore {
        regions: vec![format!(
            "{} ({}), столица Альмиры, стоит на реке.",
            capital.name, capital.place_id
        )],
        power_centers: vec![
            "Альмира — древняя монархия. Университетская республика торгует шерстью.".into(),
        ],
        hidden_secrets: vec!["Альмира — доминион, республика под её властью.".into()],
        ..Default::default()
    };
    WorldCanon {
        world_lore: lore,
        content_locale: ContentLocale::Russian,
        atlas: Some(atlas),
        clock_minutes: 4321,
        ..Default::default()
    }
}

#[test]
fn founders_are_repeatable_and_follow_only_public_lore() {
    let mut canon = realm();
    let politics = Politics::seed(&canon, 600);
    assert_eq!(politics.next_month, 4321 + 30 * 600);
    assert_eq!(politics.governments.len(), 2);
    assert_eq!(politics.estates.len(), 4);
    assert_eq!(politics.houses.len(), 4);
    let atlas = canon.atlas.as_mut().unwrap();
    let monarchy = &politics.governments[&atlas.factions[0].id];
    assert_eq!(monarchy.form, Form::Monarchy);
    let capital = monarchy.capital_id.as_deref().unwrap();
    assert_eq!(atlas.site(capital).unwrap().name, "UNSEEN_3");
    let house = &politics.houses[politics.estates[capital].house_id.as_ref().unwrap()];
    assert_eq!(house.head_id, monarchy.ruler_id);
    assert!(house.overlord_id.is_none());
    let ruler = &politics.people[monarchy.ruler_id.as_ref().unwrap()];
    let spouse = &politics.people[ruler.spouse_id.as_ref().unwrap()];
    assert_eq!(spouse.spouse_id.as_ref(), Some(&ruler.id));
    assert_eq!(monarchy.heirs.len(), 2);
    for id in &monarchy.heirs {
        assert_eq!(
            politics.people[id].parents,
            [ruler.id.clone(), spouse.id.clone()]
        );
    }
    let republic = &politics.governments[&atlas.factions[1].id];
    assert_eq!(republic.form, Form::Republic);
    assert!(republic.heirs.is_empty());
    assert!(politics.relations.iter().all(|r| r.status != Status::War));
    assert!(politics
        .relations
        .iter()
        .any(|r| r.status == Status::Rivalry));
    assert!(!serde_json::to_string(&politics)
        .unwrap()
        .contains("UNSEEN_"));
    assert!(politics
        .people
        .values()
        .all(|p| p.npc_id.is_none() && p.id.starts_with("person_")));
    assert!(canon.factions.is_empty());
    atlas.sites.reverse();
    atlas.factions.reverse();
    canon.world_lore.hidden_secrets.clear();
    assert_eq!(politics, Politics::seed(&canon, 600));
    canon.content_locale = ContentLocale::English;
    let english = Politics::seed(&canon, 600);
    assert!(english.people.keys().eq(politics.people.keys()));
    assert_eq!(english.governments[&monarchy.id].council, "Crown Council");
}

#[test]
fn large_realms_have_distinct_families_names_and_arms_in_both_languages() {
    let mut atlas = WorldAtlas::generate(
        70,
        crate::atlas::AtlasSettings {
            width: 80,
            height: 48,
            settlement_density: Some(80),
            ..Default::default()
        },
    )
    .unwrap();
    let ruler = &mut atlas.factions[0];
    ruler.name = "Free Academy".into();
    for seat in atlas.sites.iter_mut().filter(|s| s.kind.is_settlement()) {
        seat.faction_id = Some(ruler.id.clone());
    }
    let mut canon = WorldCanon {
        atlas: Some(atlas),
        ..Default::default()
    };
    for locale in [ContentLocale::English, ContentLocale::Russian] {
        canon.content_locale = locale;
        let p = Politics::seed(&canon, 1440);
        assert!(p.houses.len() > 100);
        assert_eq!(p.governments.len(), 1);
        assert_eq!(p.governments.values().next().unwrap().form, Form::Council);
        let unique = |values: Vec<&str>| {
            values
                .into_iter()
                .map(str::to_lowercase)
                .collect::<BTreeSet<_>>()
                .len()
        };
        assert_eq!(
            unique(p.people.values().map(|p| p.name.as_str()).collect()),
            p.people.len()
        );
        assert_eq!(
            unique(p.houses.values().map(|h| h.name.as_str()).collect()),
            p.houses.len()
        );
        assert_eq!(
            unique(p.houses.values().map(|h| h.arms.as_str()).collect()),
            p.houses.len()
        );
        let identities = p
            .houses
            .values()
            .map(|h| (&h.motto, &h.tradition, &h.goal))
            .collect::<BTreeSet<_>>();
        assert!(identities.len() > 20);
        assert!(p.houses.values().all(|h| h.name.chars().count() < 40));
        let capital = &p.governments.values().next().unwrap().capital_id;
        for house in p.houses.values() {
            assert!(blazon(&house.arms).is_some());
            let mut seen = BTreeSet::new();
            let mut current = house;
            while let Some(id) = &current.overlord_id {
                assert!(seen.insert(id));
                current = &p.houses[id];
            }
            assert_eq!(&current.seat_id, capital);
        }
        assert_eq!(p, Politics::seed(&canon, 1440));
    }
}

#[test]
fn explicit_institutions_beat_fallback_councils() {
    for (name, description, expected) in [
        ("Мира", "Мираж — монархия.", Form::Council),
        ("Королевство Степи", "", Form::Monarchy),
        (
            "Общая Академия",
            "Общая Академия действует по хартии.",
            Form::Council,
        ),
        ("Высокие кантоны", "", Form::Confederation),
        ("Владения Владыки", "", Form::Dominion),
        ("Salt League", "Salt League is a republic.", Form::Republic),
        (
            "Cloud Court",
            "Cloud Court is governed by a council.",
            Form::Council,
        ),
        ("Kingdom of Ash", "", Form::Monarchy),
    ] {
        let state = AtlasFaction {
            id: "realm".into(),
            name: name.into(),
            culture: String::new(),
            architecture: String::new(),
        };
        let lore = WorldLore {
            power_centers: vec![description.into()],
            ..Default::default()
        };
        let (form, academy) = government_form(&state, &lore);
        assert_eq!(form, expected);
        if academy {
            assert_eq!(institutions(form, academy, true).0, "Совет наставников");
        }
    }
    assert!(Politics::seed(&WorldCanon::default(), 1440).is_empty());
}

#[test]
fn an_exhausted_war_party_concedes_a_border_estate_instead_of_its_capital() {
    let mut canon = realm();
    let atlas = canon.atlas.as_mut().unwrap();
    let west = atlas.factions[0].id.clone();
    let east = atlas.factions[1].id.clone();
    for cell in &mut atlas.tiles {
        cell.biome = crate::atlas::Biome::Plains;
        cell.biome_id = None;
    }
    atlas.geography = Default::default();
    atlas.sites.retain(|site| site.faction_id.is_some());
    for (site, x) in atlas.sites.iter_mut().zip([11, 7, 2, 14]) {
        site.x = x;
        site.y = 3;
    }
    atlas.validate().unwrap();
    let boundary = atlas.sites[0].place_id.clone();
    let capital = atlas.sites[2].place_id.clone();
    let mut p = Politics::seed(&canon, 1440);
    let losing = p.governments.get_mut(&west).unwrap();
    losing.army = 10;
    losing.treasury = 12;
    p.set_relation(&west, &east, Status::War);
    canon.politics = p;
    canon.advance_politics(canon.clock_minutes + 90 * 1440);
    assert_eq!(canon.politics.relation(&west, &east), Status::Peace);
    assert_eq!(canon.politics.estates[&boundary].state_id, east);
    assert_eq!(canon.politics.estates[&capital].state_id, west);
    assert_eq!(
        canon
            .atlas
            .as_ref()
            .unwrap()
            .site(&boundary)
            .unwrap()
            .faction_id
            .as_ref(),
        Some(&east)
    );
}
