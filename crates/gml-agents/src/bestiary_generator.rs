use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_world::bestiary::{creature_schema, BestiaryPack, CreatureTemplate};
use serde_json::{json, Value};

pub async fn generate(
    client: &dyn Backend,
    brief: &str,
    count: usize,
    world_context: &Value,
    language: &str,
) -> Result<BestiaryPack, String> {
    if brief.trim().is_empty() || brief.chars().count() > 8000 || !(1..=20).contains(&count) {
        return Err(
            "bestiary generation requires a brief (1–8000 characters) and count 1–20".into(),
        );
    }
    let system =
        render_prompt(PromptId::BestiaryGenerator, Value::Null).map_err(|e| e.to_string())?;
    let request = json!({"brief":brief.trim(),"count":count,"world":world_context,"schema":creature_schema()});
    let mut messages = vec![
        json!({"role":"system","content":system}),
        json!({"role":"user","content":request.to_string()}),
    ];
    for attempt in 0..2 {
        let response = client
            .chat_json_in_language(&json!(messages), Some(false), "gm", language)
            .await
            .map_err(|e| e.to_string())?;
        let validate = || {
            let rows = response
                .get("creatures")
                .and_then(Value::as_array)
                .ok_or("missing creatures array")?;
            if rows.len() != count {
                return Err(format!("expected {count} creatures, got {}", rows.len()));
            }
            let creatures =
                serde_json::from_value::<Vec<CreatureTemplate>>(Value::Array(rows.clone()))
                    .map_err(|e| e.to_string())?;
            if creatures.iter().any(|c| !c.image.is_empty()) {
                return Err("omit images in generated creature text".into());
            }
            let pack = BestiaryPack::new(creatures);
            pack.validate()?;
            Ok(pack)
        };
        match validate() {
            Ok(pack) => return Ok(pack),
            Err(error) if attempt == 0 => {
                messages.push(
                    json!({"role":"assistant","content":Value::Object(response).to_string()}),
                );
                messages.push(json!({"role":"user","content":format!("Correct the complete JSON object. Validation: {error}")}));
            }
            Err(error) => return Err(format!("invalid generated bestiary: {error}")),
        }
    }
    unreachable!()
}
