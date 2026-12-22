use gml_llm::ModelDescriptor;
use serde_json::{json, Value};

pub(crate) fn model_rows(data: &Value) -> Vec<Value> {
    let items = data["data"]
        .as_array()
        .filter(|items| !items.is_empty())
        .or_else(|| data["models"].as_array());
    items
        .into_iter()
        .flatten()
        .filter_map(|raw| {
            let obj = raw.as_object()?;
            let id = ["id", "slug", "model"]
                .iter()
                .find_map(|key| obj.get(*key)?.as_str().filter(|id| !id.trim().is_empty()))?;
            let name = raw["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(id);
            let mut row = json!({"id": id, "name": name, "supported": true});
            if let Some(window) = ["context_window", "max_context_window", "context_length"]
                .iter()
                .find_map(|key| raw[*key].as_i64().filter(|n| *n > 0))
            {
                row["context_window"] = json!(window);
            }
            if let Some(efforts) = gml_config::advertised_reasoning_efforts(obj) {
                row["supported_reasoning_efforts"] = json!(efforts);
            }
            row["additional_speed_tiers"] = json!(gml_llm::GameSpeed::advertised(raw));
            Some(row)
        })
        .collect()
}

pub(crate) fn descriptors(rows: &[Value], llama_kwargs: bool) -> Vec<ModelDescriptor> {
    rows.iter()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let mut model = ModelDescriptor::new(id, row["name"].as_str().unwrap_or(id)).ok()?;
            model.context_window = row["context_window"].as_i64();
            model.supported_reasoning_efforts = row
                .as_object()
                .and_then(gml_config::advertised_reasoning_efforts)
                .or_else(|| llama_kwargs.then(|| vec!["none".into(), "low".into()]));
            model.supports_reasoning_summaries = Some(false);
            model.supported_speeds = gml_llm::GameSpeed::advertised(row);
            Some(model.with_selectable(row["supported"].as_bool().unwrap_or(true)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carries_advertised_windows_through_the_model_catalog() {
        let rows = model_rows(&json!({"data":[
            {"id":"a","context_length":32768},
            {"id":"b","max_context_window":65536},
            {"id":"c","context_window":-1}
        ]}));
        let models = descriptors(&rows, false);
        assert_eq!(models[0].context_window, Some(32768));
        assert_eq!(models[1].context_window, Some(65536));
        assert_eq!(models[2].context_window, None);
    }

    #[test]
    fn template_fallback_only_applies_when_the_provider_omits_levels() {
        let rows = model_rows(&json!({"models":[
            {"id":"binary"},
            {"id":"off","supports_reasoning":false},
            {"id":"empty","reasoning_efforts":[]},
            {"id":"custom","supported_reasoning_levels":[null, 1, {"effort":" MAX "}, "max", "default"]}
        ]}));
        let models = descriptors(&rows, true);
        assert_eq!(
            models[0].supported_reasoning_efforts,
            Some(vec!["none".into(), "low".into()])
        );
        assert_eq!(models[1].supported_reasoning_efforts, Some(vec![]));
        assert_eq!(models[2].supported_reasoning_efforts, Some(vec![]));
        assert_eq!(
            models[3].supported_reasoning_efforts,
            Some(vec!["max".into()])
        );
        assert_eq!(
            descriptors(&rows, false)[0].supported_reasoning_efforts,
            None
        );
    }
}
