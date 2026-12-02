use std::collections::BTreeSet;

use gml_types::ContentLocale;
use serde::{Deserialize, Serialize};

use super::{AtlasHex, AtlasRegion, AtlasSite, SiteKind, WorldAtlas};
use crate::{canon::ids::stable_id, WorldLore};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasFaction {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub culture: String,
    #[serde(default)]
    pub architecture: String,
}

pub(super) fn validate_factions(factions: &[AtlasFaction]) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    if factions.len() > 32 {
        return Err("The map supports up to 32 settlement factions".into());
    }
    for faction in factions {
        if !super::valid_id(&faction.id)
            || !ids.insert(&faction.id)
            || faction.name.trim().is_empty()
            || faction.name.chars().count() > 100
            || faction.culture.chars().count() > 200
            || faction.architecture.chars().count() > 500
        {
            return Err(format!("Invalid or duplicate map faction: {}", faction.id));
        }
    }
    Ok(())
}

fn frontier_factions(locale: ContentLocale) -> Vec<AtlasFaction> {
    let profiles = match locale {
        ContentLocale::English => [
            (
                "river_league",
                "River League",
                "Human river towns",
                "Timber-framed market halls, tiled roofs and square gate towers",
            ),
            (
                "canopy_court",
                "Canopy Court",
                "Elven forest settlements",
                "Living branch arches, slender towers and elevated footbridges",
            ),
            (
                "stone_cantons",
                "Stone Cantons",
                "Dwarven trading holds",
                "Terraced stone halls, stepped roofs and deep-cut gatehouses",
            ),
        ],
        ContentLocale::Russian => [
            (
                "river_league",
                "Речная лига",
                "Людские речные города",
                "Фахверковые торговые ряды, черепичные крыши и квадратные надвратные башни",
            ),
            (
                "canopy_court",
                "Двор крон",
                "Эльфийские лесные поселения",
                "Арки из живых ветвей, тонкие башни и переходы между кронами",
            ),
            (
                "stone_cantons",
                "Каменные кантоны",
                "Дварфские торговые твердыни",
                "Ярусные каменные палаты, ступенчатые крыши и высеченные в скале ворота",
            ),
        ],
    };
    profiles
        .into_iter()
        .map(|(id, name, culture, architecture)| AtlasFaction {
            id: id.into(),
            name: name.into(),
            culture: culture.into(),
            architecture: architecture.into(),
        })
        .collect()
}

pub(super) fn default_factions() -> Vec<AtlasFaction> {
    frontier_factions(ContentLocale::English)
}

pub fn factions_for_lore(lore: &WorldLore, locale: ContentLocale) -> Vec<AtlasFaction> {
    let groups = [&lore.power_centers, &lore.cultures, &lore.inhabitants]
        .into_iter()
        .find(|groups| groups.iter().any(|s| !s.trim().is_empty()));
    let Some(groups) = groups else {
        if matches!(
            lore.genre.trim().to_lowercase().as_str(),
            "" | "fantasy" | "фэнтези"
        ) && lore.public_premise.trim().is_empty()
            && lore.world_laws.is_empty()
            && lore.prohibited_elements.is_empty()
            && lore.technologies.is_empty()
        {
            return frontier_factions(locale);
        }
        return Vec::new();
    };
    let mut ids = BTreeSet::new();
    groups
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(|group| {
            let id = stable_id("atlas", "world_lore", "faction", group);
            if !ids.insert(id.clone()) {
                return None;
            }
            Some(AtlasFaction {
                id,
                name: group.chars().take(100).collect(),
                culture: group_culture(group, lore),
                architecture: String::new(),
            })
        })
        .take(32)
        .collect()
}

fn group_culture(group: &str, lore: &WorldLore) -> String {
    let group = group.to_lowercase();
    let candidates = |values: &[String]| {
        let rows: Vec<_> = values
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let matched = rows.iter().find(|row| {
            let lower = row.to_lowercase();
            group.contains(&lower) || lower.contains(&group)
        });
        matched
            .copied()
            .or_else(|| {
                if let [only] = rows.as_slice() {
                    Some(*only)
                } else {
                    None
                }
            })
            .map(str::to_owned)
    };
    let people = candidates(&lore.inhabitants);
    let culture = candidates(&lore.cultures);
    let description = match (people, culture) {
        (Some(people), Some(culture))
            if !culture.to_lowercase().contains(&people.to_lowercase()) =>
        {
            format!("{people} — {culture}")
        }
        (_, Some(culture)) => culture,
        (people, None) => people.unwrap_or_default(),
    };
    description.chars().take(200).collect()
}

fn owners(sites: &[AtlasSite], factions: &[AtlasFaction]) -> Vec<Option<usize>> {
    let mut capitals: Vec<AtlasHex> = Vec::new();
    let mut nearest = vec![u16::MAX; sites.len()];
    for _ in factions {
        let capital = sites
            .iter()
            .enumerate()
            .filter(|(i, site)| {
                nearest[*i] > 0 && matches!(site.kind, SiteKind::City | SiteKind::Village)
            })
            .max_by_key(|(i, site)| {
                (
                    site.kind == SiteKind::City,
                    nearest[*i],
                    std::cmp::Reverse(*i),
                )
            });
        let Some((_, site)) = capital else { break };
        let hex = site.hex();
        capitals.push(hex);
        for (site, distance) in sites.iter().zip(&mut nearest) {
            *distance = (*distance).min(site.hex().distance(hex));
        }
    }
    sites
        .iter()
        .map(|site| match site.kind {
            SiteKind::City | SiteKind::Village => capitals
                .iter()
                .enumerate()
                .min_by_key(|(_, capital)| site.hex().distance(**capital))
                .map(|(i, _)| i),
            _ => None,
        })
        .collect()
}

impl WorldAtlas {
    pub fn matches_after_faction_update(&self, previous: &Self) -> bool {
        let mut updated = previous.clone();
        updated.set_profiles(self.factions.clone(), previous.regions.clone());
        self == &updated
    }

    pub fn assign_lore_factions(&mut self, lore: &WorldLore, locale: ContentLocale) {
        let factions = factions_for_lore(lore, locale);
        let owners_known = self
            .regions
            .iter()
            .filter_map(|r| r.faction_id.as_ref())
            .all(|id| factions.iter().any(|f| f.id == *id));
        if owners_known {
            self.set_profiles(factions, self.regions.clone());
        }
    }

    pub fn faction_for(&self, site: &AtlasSite) -> Option<&AtlasFaction> {
        let id = site.faction_id.as_ref()?;
        self.factions.iter().find(|f| f.id == *id)
    }

    fn settlement_owners(
        &self,
        factions: &[AtlasFaction],
        regions: &[AtlasRegion],
    ) -> Vec<Option<usize>> {
        if regions.is_empty() {
            return owners(&self.sites, factions);
        }
        self.sites
            .iter()
            .map(|site| {
                if !matches!(site.kind, SiteKind::City | SiteKind::Village) {
                    return None;
                }
                let region_id = self.tile(site.hex())?.region_id.as_ref()?;
                let owner = regions
                    .iter()
                    .find(|r| r.id == *region_id)?
                    .faction_id
                    .as_ref()?;
                factions.iter().position(|f| f.id == *owner)
            })
            .collect()
    }

    pub(super) fn set_profiles(&mut self, factions: Vec<AtlasFaction>, regions: Vec<AtlasRegion>) {
        if !self
            .factions
            .iter()
            .map(|f| &f.id)
            .eq(factions.iter().map(|f| &f.id))
            || self.regions != regions
        {
            let old = self.settlement_owners(&self.factions, &self.regions);
            let new = self.settlement_owners(&factions, &regions);
            for ((site, before), after) in self.sites.iter_mut().zip(old).zip(new) {
                let was_generated =
                    site.faction_id.as_ref() == before.map(|i| &self.factions[i].id);
                let removed = site
                    .faction_id
                    .as_ref()
                    .is_some_and(|id| !factions.iter().any(|f| f.id == *id));
                if was_generated || removed {
                    site.faction_id = after.map(|i| factions[i].id.clone());
                }
            }
        }
        self.factions = factions;
        self.regions = regions;
    }
}
