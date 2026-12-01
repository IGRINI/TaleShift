use gml_prompts::NARRATION_STYLE_PRESETS;
use serde_json::{Map, Value};

use crate::{RuntimeSettings, SettingsMap};

const SELECTION: &str = "narration_style";
const CUSTOM_PROMPT: &str = "narration_style_prompt";
const NONE: &str = "none";
const CUSTOM: &str = "custom";

fn preset_prompt(id: &str) -> Option<&'static str> {
    NARRATION_STYLE_PRESETS
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, text)| text.trim())
}

pub(crate) fn add_defaults(settings: &mut SettingsMap) {
    settings.insert(SELECTION.into(), Value::from(NONE));
    settings.insert(CUSTOM_PROMPT.into(), Value::from(""));
}

pub(crate) fn add_options(options: &mut Map<String, Value>) {
    let mut ids = vec![Value::from(NONE)];
    let mut prompts = Map::new();
    for (id, text) in NARRATION_STYLE_PRESETS {
        ids.push(Value::from(id));
        prompts.insert(id.into(), Value::from(text.trim()));
    }
    ids.push(Value::from(CUSTOM));
    options.insert("narration_styles".into(), Value::Array(ids));
    options.insert("narration_style_prompts".into(), Value::Object(prompts));
}

pub(crate) fn clean(input: &Map<String, Value>, output: &mut SettingsMap) {
    if let Some(id) = input.get(SELECTION).and_then(Value::as_str) {
        if matches!(id, NONE | CUSTOM) || preset_prompt(id).is_some() {
            output.insert(SELECTION.into(), Value::from(id));
        }
    }
    if let Some(prompt) = input.get(CUSTOM_PROMPT).and_then(Value::as_str) {
        output.insert(CUSTOM_PROMPT.into(), Value::from(prompt));
    }
}

impl RuntimeSettings {
    pub fn narration_style_prompt(&self) -> String {
        let settings = self.get();
        match settings.get(SELECTION).and_then(Value::as_str) {
            Some(CUSTOM) => settings
                .get(CUSTOM_PROMPT)
                .and_then(Value::as_str)
                .unwrap_or_default(),
            Some(id) => preset_prompt(id).unwrap_or_default(),
            None => "",
        }
        .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn existing_settings_are_neutral_and_switching_preserves_the_custom_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"response_language":"ru"}"#).unwrap();
        let config = crate::Config::from_env();
        let settings = RuntimeSettings::new(&config, path.clone());
        assert_eq!(settings.get()[SELECTION], NONE);
        assert_eq!(settings.narration_style_prompt(), "");

        let custom = "Говори как за игровым столом.\n\n<<пример>>";
        settings.update(
            json!({"narration_style":"custom", "narration_style_prompt":custom}).as_object(),
        );
        assert_eq!(settings.narration_style_prompt(), custom);
        for id in ["conversational", "atmospheric"] {
            settings.update(json!({"narration_style":id}).as_object());
            assert_eq!(
                settings.options()["narration_style_prompts"][id],
                settings.narration_style_prompt()
            );
        }
        settings.update(json!({"narration_style":"none"}).as_object());
        let reopened = RuntimeSettings::new(&config, path);
        assert!(reopened.narration_style_prompt().is_empty());
        assert_eq!(reopened.get()[CUSTOM_PROMPT], custom);
        reopened.update(json!({"narration_style":"custom"}).as_object());
        reopened.update(
            json!({"narration_style":"unknown", "narration_style_prompt":null}).as_object(),
        );
        assert_eq!(reopened.narration_style_prompt(), custom);
    }
}
