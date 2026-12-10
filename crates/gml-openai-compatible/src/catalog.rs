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
            let efforts = gml_config::supported_reasoning_efforts(Some(obj));
            if !efforts.is_empty()
                || [
                    "supported_reasoning_levels",
                    "supported_reasoning_efforts",
                    "reasoning_efforts",
                ]
                .iter()
                .any(|key| raw[*key].is_array())
            {
                row["supported_reasoning_efforts"] = json!(efforts);
            }
            Some(row)
        })
        .collect()
}

pub(crate) fn descriptors(rows: &[Value], llama_kwargs: bool) -> Vec<ModelDescriptor> {
    rows.iter()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let mut model = ModelDescriptor::new(id, row["name"].as_str().unwrap_or(id)).ok()?;
            model.supported_reasoning_efforts = if llama_kwargs {
                Some(vec!["none".into(), "low".into()])
            } else {
                serde_json::from_value(row["supported_reasoning_efforts"].clone()).ok()
            };
            Some(model.with_selectable(row["supported"].as_bool().unwrap_or(true)))
        })
        .collect()
}
