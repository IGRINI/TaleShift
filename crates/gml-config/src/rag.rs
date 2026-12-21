use std::path::{Path, PathBuf};

use crate::{api_key::ApiKey, Config, RuntimeSettings, SettingsMap};

pub const MODELS: [&str; 2] = ["text-embedding-3-small", "text-embedding-3-large"];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpenAI {
    pub model: String,
    pub settings_path: PathBuf,
}

pub fn key(settings_path: &Path) -> ApiKey {
    let path = settings_path
        .with_file_name("connectors")
        .join("openai-rag")
        .join("auth.json");
    ApiKey::new(path, std::env::var("OPENAI_API_KEY").ok())
}

impl RuntimeSettings {
    pub fn local_rag_available(&self) -> bool {
        self.local_rag_available
    }

    pub fn local_rag_enabled(&self) -> bool {
        self.get()["rag_provider"] == "local"
    }

    pub fn configure_retrieval(&self, config: &mut Config) {
        let settings = self.get();
        config.rag_enabled = settings["rag_provider"] != "off";
        config.rag_openai = openai_selection(self.settings_path(), &settings);
        if !config.rag_enabled || config.rag_openai.is_some() {
            config.rag_rerank_enabled = false;
            config.npc_dedup_enabled = false;
        }
    }
}

fn openai_selection(path: &Path, settings: &SettingsMap) -> Option<OpenAI> {
    (settings["rag_provider"] == "openai").then(|| OpenAI {
        model: settings["rag_openai_model"]
            .as_str()
            .unwrap_or(MODELS[0])
            .to_owned(),
        settings_path: path.to_owned(),
    })
}

pub fn retrieval_config() -> Config {
    let mut config = Config::from_env();
    if let Some(path) = std::env::var_os("GM_SETTINGS_PATH").filter(|p| !p.is_empty()) {
        RuntimeSettings::new(&config, path.into()).configure_retrieval(&mut config);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn openai_works_without_sidecar_and_settings_never_contain_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        let mut config = Config::from_env();
        config.rag_enabled = false;
        let settings = RuntimeSettings::new(&config, path.clone());
        assert_eq!(settings.get()["rag_provider"], "off");
        assert_eq!(settings.options()["rag_local_available"], false);
        settings.update(
            json!({"rag_provider":"openai","rag_openai_model":MODELS[1],
            "rag_openai_api_key":"not-persisted"})
            .as_object(),
        );
        settings.update(json!({"rag_provider":"local","rag_openai_model":"invalid"}).as_object());
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("not-persisted"));
        let loaded = RuntimeSettings::new(&config, path);
        loaded.configure_retrieval(&mut config);
        assert!(config.rag_enabled && !config.rag_rerank_enabled && !config.npc_dedup_enabled);
        assert_eq!(config.rag_openai.unwrap().model, MODELS[1]);
        assert!(!loaded.local_rag_enabled());
    }
}
