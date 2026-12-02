use std::collections::{BTreeMap, BTreeSet};

use gml_world::atlas::{AtlasBiome, AtlasFaction, SiteKind, WorldAtlas};
use serde::Serialize;
use serde_json::Value;

use super::{reference, regions, settlement_lore};
use crate::visuals::{english, prompt_model::PromptModel};
use crate::{AppState, ImageServiceError};

#[derive(Serialize)]
struct MapPlace {
    name: String,
    kind: SiteKind,
    position: [f64; 2],
    faction_id: Option<String>,
}

#[derive(Serialize)]
pub(super) struct MapBrief {
    width: u32,
    height: u32,
    ratio: [u32; 2],
    style: String,
    setting: Vec<String>,
    direction: String,
    lore: BTreeMap<&'static str, Vec<String>>,
    regions: Vec<regions::RegionGuide>,
    biomes: Vec<AtlasBiome>,
    factions: Vec<AtlasFaction>,
    settlement_inks: BTreeMap<String, String>,
    places: Vec<MapPlace>,
}

impl MapBrief {
    pub(super) fn new(
        map: &WorldAtlas,
        world: &Value,
        direction: Option<&str>,
        style: String,
        (width, height): (u32, u32),
    ) -> Self {
        let lore = &world["world_lore"];
        let setting = [
            &world["title"],
            &lore["genre"],
            &lore["tone"],
            &lore["public_premise"],
        ]
        .into_iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .collect();
        let places = map
            .sites
            .iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    SiteKind::City
                        | SiteKind::Temple
                        | SiteKind::Ruin
                        | SiteKind::Landmark
                        | SiteKind::Forest
                )
            })
            .take(64)
            .map(|s| MapPlace {
                name: s.name.clone(),
                kind: s.kind,
                faction_id: s.faction_id.clone(),
                position: reference::percent_position(&map.settings, s.hex()),
            })
            .collect();
        let settlement_inks: BTreeMap<_, _> = map
            .factions
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                map.sites
                    .iter()
                    .any(|s| s.faction_id.as_ref() == Some(&f.id))
            })
            .map(|(i, f)| {
                let [r, g, b] = reference::faction_color(i).0;
                (f.id.clone(), format!("#{r:02X}{g:02X}{b:02X}"))
            })
            .collect();
        let used_biomes: BTreeSet<_> = map.tiles.iter().map(|t| t.biome_id()).collect();
        let (mut divisor, mut next) = (width, height);
        while next != 0 {
            (divisor, next) = (next, divisor % next);
        }
        Self {
            width,
            height,
            ratio: [width / divisor, height / divisor],
            style,
            setting,
            direction: direction
                .or_else(|| lore["world_map_prompt_en"].as_str())
                .unwrap_or_default()
                .into(),
            lore: settlement_lore(lore)
                .into_iter()
                .map(|(k, items)| (k, items.into_iter().map(str::to_owned).collect()))
                .collect(),
            regions: regions::guides(map),
            places,
            biomes: map
                .biomes
                .iter()
                .filter(|b| used_biomes.contains(b.id.as_str()))
                .cloned()
                .collect(),
            factions: map
                .factions
                .iter()
                .filter(|f| {
                    map.regions
                        .iter()
                        .any(|r| r.faction_id.as_ref() == Some(&f.id))
                        || settlement_inks.contains_key(&f.id)
                })
                .cloned()
                .collect(),
            settlement_inks,
        }
    }

    fn visit_text(&mut self, mut visit: impl FnMut(&mut String)) {
        visit(&mut self.style);
        visit(&mut self.direction);
        for text in self
            .setting
            .iter_mut()
            .chain(self.lore.values_mut().flatten())
        {
            visit(text);
        }
        for r in &mut self.regions {
            visit(&mut r.name);
            visit(&mut r.visual_style);
        }
        for b in &mut self.biomes {
            visit(&mut b.name);
            visit(&mut b.description);
        }
        for f in &mut self.factions {
            visit(&mut f.name);
            visit(&mut f.culture);
            visit(&mut f.architecture);
        }
        for p in &mut self.places {
            visit(&mut p.name);
        }
    }

    fn remove_repeated_lore(&mut self) {
        let normalized = |s: &str| {
            let words = s
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            format!(" {words} ")
        };
        let mut named = BTreeSet::new();
        for f in &mut self.factions {
            if normalized(&f.culture) == normalized(&f.name) {
                f.culture.clear();
            }
            for value in [&f.name, &f.culture, &f.architecture] {
                named.insert(normalized(value));
            }
        }
        for r in &self.regions {
            named.insert(normalized(&r.visual_style));
            named.insert(normalized(&r.name));
        }
        for b in &self.biomes {
            named.insert(normalized(&b.name));
            named.insert(normalized(&b.description));
        }
        named.insert(normalized(&self.style));
        if normalized(&self.direction) == normalized(&self.style) {
            self.direction.clear();
        }
        named.insert(normalized(&self.direction));
        self.setting.retain(|s| named.insert(normalized(s)));
        for entries in self.lore.values_mut() {
            entries.retain(|s| {
                let phrase = normalized(s);
                if named.iter().any(|claimed| claimed.contains(&phrase)) {
                    return false;
                }
                named.insert(phrase)
            });
        }
        self.lore.retain(|_, entries| !entries.is_empty());
    }

    pub(super) async fn prepare(
        mut self,
        state: &AppState,
        writer: &PromptModel<'_>,
    ) -> Result<english::English, ImageServiceError> {
        let mut terms = BTreeSet::new();
        self.visit_text(|s| {
            if !s.trim().is_empty() {
                terms.insert(s.trim().to_owned());
            }
        });
        let rating = state.settings.image_content_rating(None);
        for term in &terms {
            crate::image_content::check_rating(term, rating)?;
        }
        let translated = english::translate_atlas_terms(state, writer, &terms).await?;
        self.visit_text(|s| {
            if let Some(value) = translated.get(s.trim()) {
                s.clone_from(value);
            }
        });
        self.remove_repeated_lore();
        Ok(english::English::atlas_prompt(&self))
    }
}
