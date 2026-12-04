use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::SettingsMap;

pub const FAMILIES: [&str; 2] = ["h3", "qwen21"];
pub const DEFAULT_PORT: u16 = 8189;
const WEIGHTS: [&str; 4] = [
    "image_model",
    "image_text_encoder",
    "image_vae",
    "image_lora",
];
const PRESETS: &str = "image_family_presets";

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    #[default]
    H3,
    Qwen21,
}

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H3 => "h3",
            Self::Qwen21 => "qwen21",
        }
    }

    pub fn max_references(self) -> usize {
        match self {
            Self::H3 => 8,
            Self::Qwen21 => 6,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct ComfyTarget {
    #[serde(rename = "image_family")]
    pub family: Family,
    #[serde(rename = "comfy_port")]
    pub port: u16,
}

impl From<&SettingsMap> for ComfyTarget {
    fn from(settings: &SettingsMap) -> Self {
        Self {
            family: if settings.get("image_family").and_then(Value::as_str) == Some("qwen21") {
                Family::Qwen21
            } else {
                Family::H3
            },
            port: settings
                .get("image_comfy_port")
                .and_then(port_value)
                .unwrap_or(DEFAULT_PORT),
        }
    }
}

fn port_value(value: &Value) -> Option<u16> {
    let port = match value {
        Value::String(text) => text.trim().parse().ok()?,
        _ => u16::try_from(value.as_u64()?).ok()?,
    };
    (port > 0).then_some(port)
}

fn default_port() -> u16 {
    std::env::var("IMAGE_COMFY_URL")
        .ok()
        .and_then(|url| url::Url::parse(url.trim()).ok()?.port_or_known_default())
        .filter(|port| *port > 0)
        .or_else(|| {
            std::env::var("IMAGE_COMFY_PORT")
                .ok()
                .and_then(|port| port_value(&Value::String(port)))
        })
        .unwrap_or(DEFAULT_PORT)
}

pub(crate) fn add_defaults(settings: &mut SettingsMap) {
    settings.insert("image_family".into(), json!(Family::default()));
    settings.insert("image_comfy_port".into(), json!(default_port()));
    settings.insert("image_megapixels".into(), json!(16));
    settings.insert("image_downscale_to_requested".into(), json!(false));
    settings.insert(PRESETS.into(), json!({}));
    settings.extend(preset_defaults());
}

fn preset_defaults() -> Map<String, Value> {
    let mut preset = Map::new();
    for key in WEIGHTS {
        preset.insert(key.into(), json!(""));
    }
    preset.insert("image_lora_trigger".into(), json!(""));
    preset.insert("image_lora_strength".into(), json!(1.0));
    preset
}

fn preset_fields<'a>(get: impl Fn(&str) -> Option<&'a Value>) -> Map<String, Value> {
    let mut fields = Map::new();
    for key in WEIGHTS.into_iter().chain(["image_lora_trigger"]) {
        if let Some(name) = get(key).and_then(Value::as_str).map(str::trim) {
            if name.len() <= 1024 && !name.chars().any(char::is_control) {
                let disabled = key == "image_lora" && name.eq_ignore_ascii_case("none");
                fields.insert(key.into(), json!(if disabled { "" } else { name }));
            }
        }
    }
    if let Some(strength) = get("image_lora_strength").and_then(Value::as_f64) {
        fields.insert(
            "image_lora_strength".into(),
            json!(strength.clamp(0.0, 1.0)),
        );
    }
    fields
}

pub(crate) fn migrate(input: &Map<String, Value>, output: &mut SettingsMap) {
    if !input.contains_key("image_family")
        && (input.contains_key("image_workflow")
            || input
                .get("image_model")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()))
    {
        output.insert("image_family".into(), json!(Family::Qwen21));
    }
}

pub(crate) fn clean(input: &Map<String, Value>, base: &SettingsMap, output: &mut SettingsMap) {
    if let Some(family) = input
        .get("image_family")
        .and_then(Value::as_str)
        .filter(|s| FAMILIES.contains(s))
    {
        output.insert("image_family".into(), json!(family));
    }
    if let Some(port) = input.get("image_comfy_port").and_then(port_value) {
        output.insert("image_comfy_port".into(), json!(port));
    }
    if let Some(mp) = input.get("image_megapixels").and_then(Value::as_i64) {
        output.insert("image_megapixels".into(), json!(mp.clamp(1, 16)));
    }
    if let Some(downscale) = input
        .get("image_downscale_to_requested")
        .and_then(Value::as_bool)
    {
        output.insert("image_downscale_to_requested".into(), json!(downscale));
    }
    let updated = |key| output.get(key).is_some_and(|v| Some(v) != base.get(key));
    let changed_port = updated("image_comfy_port");
    let changed_family = updated("image_family");
    if changed_port || changed_family || input.contains_key(PRESETS) {
        let current = ComfyTarget::from(base).family.as_str();
        let selected = output
            .get("image_family")
            .and_then(Value::as_str)
            .unwrap_or(current);
        let mut presets = Map::new();
        if !changed_port {
            presets = base
                .get(PRESETS)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if changed_family {
                presets.insert(
                    current.into(),
                    Value::Object(preset_fields(|key| base.get(key))),
                );
            }
        }
        if let Some(incoming) = input.get(PRESETS).and_then(Value::as_object) {
            for family in FAMILIES {
                if let Some(values) = incoming.get(family).and_then(Value::as_object) {
                    presets.insert(
                        family.into(),
                        Value::Object(preset_fields(|key| values.get(key))),
                    );
                }
            }
        }
        let restored = presets.remove(selected);
        let defaults = preset_defaults();
        presets.retain(|_, preset| {
            preset.as_object().is_some_and(|values| {
                values
                    .iter()
                    .any(|(key, value)| defaults.get(key) != Some(value))
            })
        });
        if changed_port || changed_family {
            output.extend(defaults);
            if let Some(Value::Object(fields)) = restored {
                output.extend(fields);
            }
        }
        output.insert(PRESETS.into(), Value::Object(presets));
    }
    output.extend(preset_fields(|key| input.get(key)));
}
