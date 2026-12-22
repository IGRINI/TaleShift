use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameSpeed {
    #[default]
    Standard,
    Fast,
    Ultrafast,
}

impl GameSpeed {
    pub fn advertised(row: &Value) -> Vec<Self> {
        let tiers = row["service_tiers"]
            .as_array()
            .or_else(|| row["additional_speed_tiers"].as_array());
        let Some(tiers) = tiers else {
            return Vec::new();
        };
        let mut speeds = Vec::new();
        for tier in tiers {
            let id = tier
                .as_str()
                .or_else(|| tier["id"].as_str())
                .unwrap_or_default();
            let speed = match id {
                "priority" | "fast" => Self::Fast,
                "ultrafast" => Self::Ultrafast,
                _ => continue,
            };
            if !speeds.contains(&speed) {
                speeds.push(speed);
            }
        }
        speeds
    }

    pub fn service_tier(self, role: &str, supported: &[Self]) -> Option<&'static str> {
        if matches!(role, "compact" | "image_prompt") || !supported.contains(&self) {
            return None;
        }
        match self {
            Self::Standard => None,
            Self::Fast => Some("priority"),
            Self::Ultrafast => Some("ultrafast"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_announced_service_tiers_can_accelerate_gameplay() {
        let speeds = GameSpeed::advertised(&json!({"service_tiers":[
            {"id":"priority","name":"Fast"}, "fast", {"id":"ultrafast"}, "flex"
        ]}));
        assert_eq!(speeds, [GameSpeed::Fast, GameSpeed::Ultrafast]);
        assert_eq!(GameSpeed::Standard.service_tier("gm", &speeds), None);
        assert_eq!(
            GameSpeed::Fast.service_tier("gm", &speeds),
            Some("priority")
        );
        assert_eq!(
            GameSpeed::Ultrafast.service_tier("npc", &speeds),
            Some("ultrafast")
        );
        for role in ["compact", "image_prompt"] {
            assert_eq!(GameSpeed::Ultrafast.service_tier(role, &speeds), None);
        }
        let older = GameSpeed::advertised(&json!({"additional_speed_tiers":["fast"]}));
        assert_eq!(older, [GameSpeed::Fast]);
        assert_eq!(GameSpeed::Ultrafast.service_tier("gm", &older), None);
        assert!(GameSpeed::advertised(
            &json!({"service_tiers":[],"additional_speed_tiers":["fast"]})
        )
        .is_empty());
    }
}
