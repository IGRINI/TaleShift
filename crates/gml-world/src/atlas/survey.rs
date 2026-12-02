use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{AtlasGeography, AtlasHex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyedPaths {
    pub hex: AtlasHex,
    pub road: bool,
    pub river: bool,
    pub bridge: bool,
}

impl AtlasGeography {
    pub(super) fn surveyed_paths(&self, visited: &BTreeSet<AtlasHex>) -> Vec<SurveyedPaths> {
        let mut cells = BTreeMap::new();
        let mut record = |hex, road, river, bridge| {
            if visited.contains(&hex) {
                let cell = cells.entry(hex).or_insert(SurveyedPaths {
                    hex,
                    road: false,
                    river: false,
                    bridge: false,
                });
                cell.road |= road;
                cell.river |= river;
                cell.bridge |= bridge;
            }
        };
        for road in &self.roads {
            record(road.from, true, false, false);
            record(road.to, true, false, false);
        }
        for river in &self.rivers {
            record(river.from, false, true, false);
            record(river.to, false, true, false);
        }
        for bridge in &self.bridges {
            record(bridge.hex, true, true, true);
        }
        cells.into_values().collect()
    }
}
