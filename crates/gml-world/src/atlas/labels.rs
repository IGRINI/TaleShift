use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{AtlasHex, AtlasSite, AtlasTile, SiteKind, WorldAtlas};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasMapLabel {
    pub hex: AtlasHex,
    pub text: String,
    pub kind: String,
}

impl WorldAtlas {
    pub fn map_labels(&self, tiles: &[AtlasTile], sites: &[AtlasSite]) -> Vec<AtlasMapLabel> {
        let named: BTreeMap<_, _> = self
            .biomes
            .iter()
            .filter(|b| !b.name.trim().is_empty())
            .map(|b| (b.id.as_str(), b.name.trim()))
            .collect();
        let visible: BTreeSet<_> = if self.regions.is_empty() && named.is_empty() {
            BTreeSet::new()
        } else {
            tiles.iter().map(AtlasTile::hex).collect()
        };
        let mut labels: Vec<_> = self
            .regions
            .iter()
            .filter_map(|region| {
                let hex = self.region_label_hex(region)?;
                visible.contains(&hex).then(|| AtlasMapLabel {
                    hex,
                    text: region.name.clone(),
                    kind: "continent".into(),
                })
            })
            .collect();
        labels.extend(
            sites
                .iter()
                .filter(|s| s.kind == SiteKind::City)
                .map(site_label),
        );
        if !named.is_empty() && !tiles.is_empty() {
            let mut seen = vec![false; self.tiles.len()];
            let mut largest = BTreeMap::new();
            for tile in &self.tiles {
                let id = tile.biome_id();
                if !named.contains_key(id) || seen[tile.hex().index(self.settings.width)] {
                    continue;
                }
                let mut component = vec![tile.hex()];
                seen[tile.hex().index(self.settings.width)] = true;
                let mut at = 0;
                while at < component.len() {
                    for hex in component[at].neighbors(self.settings.width, self.settings.height) {
                        let index = hex.index(self.settings.width);
                        if !seen[index] && self.tiles[index].biome_id() == id {
                            seen[index] = true;
                            component.push(hex);
                        }
                    }
                    at += 1;
                }
                let entry = largest.entry(id).or_insert_with(Vec::new);
                if component.len() >= 4 && component.len() > entry.len() {
                    *entry = component;
                }
            }
            for (id, component) in largest {
                if let Some(hex) = central_hex(&component).filter(|hex| visible.contains(hex)) {
                    labels.push(AtlasMapLabel {
                        hex,
                        text: named[id].into(),
                        kind: "region".into(),
                    });
                }
            }
        }
        labels.extend(
            sites
                .iter()
                .filter(|s| {
                    matches!(
                        s.kind,
                        SiteKind::Forest | SiteKind::Landmark | SiteKind::Temple | SiteKind::Ruin
                    )
                })
                .map(site_label),
        );
        labels
    }
}

fn site_label(site: &AtlasSite) -> AtlasMapLabel {
    AtlasMapLabel {
        hex: site.hex(),
        text: site.name.clone(),
        kind: site.kind.as_str().into(),
    }
}

fn central_hex(hexes: &[AtlasHex]) -> Option<AtlasHex> {
    let point = |h: AtlasHex| (i64::from(2 * h.x + h.y % 2), i64::from(h.y));
    let (sum_x, sum_y) = hexes
        .iter()
        .map(|h| point(*h))
        .fold((0, 0), |(sx, sy), (x, y)| (sx + x, sy + y));
    let n = hexes.len() as i64;
    hexes.iter().copied().min_by_key(|h| {
        let (x, y) = point(*h);
        (x * n - sum_x).pow(2) + 3 * (y * n - sum_y).pow(2)
    })
}
