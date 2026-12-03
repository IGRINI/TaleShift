use crate::bestiary_generator::ProposalError;
use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_world::bestiary::{creature_schema, CreatureTemplate};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    id: String,
    changes: Map<String, Value>,
}

fn apply_edits(
    cards: &[CreatureTemplate],
    response: Map<String, Value>,
) -> Result<Vec<CreatureTemplate>, String> {
    let edits: Vec<Edit> =
        serde_json::from_value(response.get("edits").cloned().unwrap_or_default())
            .map_err(|why| format!("Invalid edits array: {why}"))?;
    let mut by_id = BTreeMap::new();
    for edit in edits {
        if by_id.insert(edit.id, edit.changes).is_some() {
            return Err("Duplicate creature id in revision".into());
        }
    }
    if by_id.len() != cards.len() {
        return Err("Expected exactly one edit per selected id".into());
    }
    cards
        .iter()
        .map(|card| {
            let changes = by_id
                .remove(&card.id)
                .ok_or_else(|| format!("Missing edit for {}", card.id))?;
            if changes.contains_key("id") || changes.contains_key("image") {
                return Err("A revision cannot change a creature id or portrait".into());
            }
            let mut data = json!(card);
            data.as_object_mut()
                .expect("creature object")
                .extend(changes);
            let revised: CreatureTemplate =
                serde_json::from_value(data).map_err(|why| format!("{}: {why}", card.id))?;
            revised.validate()?;
            Ok(revised)
        })
        .collect()
}

pub async fn revise(
    client: &dyn Backend,
    prompt: &str,
    cards: Vec<CreatureTemplate>,
    setting: &Value,
    creature_types: Vec<String>,
    language: &str,
) -> Result<Vec<(CreatureTemplate, CreatureTemplate)>, ProposalError> {
    let system = render_prompt(PromptId::BestiaryRevision, Value::Null)
        .map_err(|e| ProposalError::Backend(e.to_string()))?;
    let mut types: BTreeSet<_> = creature_types.into_iter().collect();
    let mut changes = Vec::with_capacity(cards.len());
    let mut cards = cards.into_iter();
    loop {
        let batch: Vec<_> = cards.by_ref().take(4).collect();
        if batch.is_empty() {
            return Ok(changes);
        }
        let mut request = json!({"prompt":prompt, "creatures":batch, "setting":setting,
            "schema":creature_schema(), "creature_types":types});
        let revised = loop {
            let messages = client.narrative_messages(json!([
                {"role":"system","content":system},
                {"role":"user","content":request.to_string()}
            ]));
            let response = client
                .chat_json_in_language(&messages, None, "gm", language)
                .await
                .map_err(|why| ProposalError::Backend(why.to_string()))?;
            match apply_edits(&batch, response) {
                Ok(revised) => break revised,
                Err(why) if request.get("validation_error").is_none() => {
                    request["validation_error"] = json!(why)
                }
                Err(why) => return Err(ProposalError::Invalid(why)),
            }
        };
        types.extend(revised.iter().filter_map(|card| card.creature_type.clone()));
        changes.extend(batch.into_iter().zip(revised));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::bestiary::starter_pack;

    #[test]
    fn revisions_only_apply_returned_fields_to_their_original_ids() {
        let mut cards = starter_pack().creatures;
        cards.truncate(2);
        let edits = json!({"edits":[
            {"id":cards[1].id,"changes":{}},
            {"id":cards[0].id,"changes":{"description":"A silver-spotted coat."}}
        ]});
        let revised = apply_edits(&cards, edits.as_object().unwrap().clone()).unwrap();
        cards[0].description = "A silver-spotted coat.".into();
        assert_eq!(cards, revised);
        for changes in [
            json!({"id":"replacement"}),
            json!({"image":""}),
            json!({"unknown":1}),
            json!({"strength":11}),
        ] {
            let edits = json!({"edits":[{"id":cards[0].id,"changes":changes}]});
            assert!(apply_edits(&cards[..1], edits.as_object().unwrap().clone()).is_err());
        }
        for id in ["not_selected", &cards[0].id] {
            let edits = json!({"edits":[{"id":cards[0].id,"changes":{}},{"id":id,"changes":{}}]});
            assert!(apply_edits(&cards, edits.as_object().unwrap().clone()).is_err());
        }
    }
}
