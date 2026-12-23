use std::collections::BTreeSet;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use super::{
    sheet::{prose, token},
    Result,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub subject: String,
    pub key: String,
    pub text: String,
    #[serde(default)]
    pub readers: BTreeSet<String>,
    #[serde(default, alias = "applies_to_skills")]
    pub applies_to: BTreeSet<String>,
    #[serde(default)]
    pub edge: i16,
    #[serde(default)]
    pub recovery: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp_multiplier: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mana: Option<super::ResourceGift>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamina: Option<super::ResourceGift>,
}

impl Fact {
    pub(super) fn normalize_defeat_key(&mut self) {
        if self.key == "condition.taken_out" {
            self.key = "taken_out".into();
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        if !token(&self.subject)
            || !token(&self.key)
            || !prose(&self.text)
            || self.subject.contains('/')
            || self.key.contains('/')
            || self.applies_to.iter().any(|tag| {
                !token(tag)
                    || tag.starts_with("type:")
                        && !matches!(
                            tag.as_str(),
                            "type:hybrid"
                                | "type:physical"
                                | "type:magical"
                                | "type:intellectual"
                                | "type:social"
                        )
            })
            || self.readers.iter().any(|r| !token(r))
            || self.edge != 0 && self.applies_to.is_empty()
            || self.recovery.len() > 2400
        {
            return Err(
                "invalid narrative fact: a mechanical edge needs relevant abilities or skills"
                    .into(),
            );
        }
        if (self.xp_multiplier.is_some() || self.mana.is_some() || self.stamina.is_some())
            && self.subject != "player"
        {
            return Err("growth and resource gifts require a player fact".into());
        }
        for gift in [&self.mana, &self.stamina].into_iter().flatten() {
            gift.validate()?;
        }
        if self.key == "magic_fatigue" && (self.recovery.trim().is_empty() || self.edge > 0) {
            return Err("magic_fatigue requires a fictional recovery condition".into());
        }
        Ok(())
    }
    pub(super) fn id(&self) -> String {
        format!("{}/{}", self.subject, self.key)
    }
    pub(super) fn visible(&self, reader: &str) -> bool {
        reader == "gm" || self.readers.contains("public") || self.readers.contains(reader)
    }

    pub(super) fn travels_with_hero(&self) -> bool {
        if !self.recovery.trim().is_empty()
            || matches!(
                self.key.as_str(),
                "magic_fatigue" | "taken_out" | "condition"
            )
            || ["condition.", "restriction."]
                .iter()
                .any(|prefix| self.key.starts_with(prefix))
        {
            return false;
        }
        self.portable.unwrap_or_else(|| {
            matches!(
                self.key.as_str(),
                "nature" | "origin" | "heritage" | "ability"
            ) || self.key.starts_with("ability.")
        })
    }

    pub(super) fn view(&self, reader: &str) -> Option<serde_json::Value> {
        if !self.visible(reader) {
            return None;
        }
        let mut value = serde_json::json!(self);
        if reader != "gm" {
            value["readers"] = if self.readers.contains("public") {
                serde_json::json!(["public"])
            } else {
                serde_json::json!([reader])
            };
        }
        Some(value)
    }
}
