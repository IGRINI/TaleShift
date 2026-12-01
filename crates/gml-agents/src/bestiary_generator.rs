use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_world::bestiary::{creature_schema, BestiaryPack, CreatureTemplate};
use serde_json::{json, Value};

mod novelty;
pub use novelty::{review, roster_context};

pub enum ProposalError {
    Backend(String),
    Invalid(String),
}

pub(crate) fn authored_templates(rows: &[Value]) -> Result<Vec<CreatureTemplate>, String> {
    rows.iter()
        .map(|row| {
            if row.get("size").is_none() {
                return Err(format!(
                    "Choose an explicit physical size for {}",
                    row["id"].as_str().unwrap_or("each creature")
                ));
            }
            serde_json::from_value(row.clone()).map_err(|error| error.to_string())
        })
        .collect()
}

pub struct Assignment<'a> {
    pub brief: &'a str,
    pub count: usize,
    pub world: &'a Value,
    pub language: &'a str,
}

impl Assignment<'_> {
    pub async fn propose(
        &self,
        client: &dyn Backend,
        collection: Option<&Value>,
        feedback: &[String],
    ) -> Result<BestiaryPack, ProposalError> {
        if self.brief.trim().is_empty()
            || self.brief.chars().count() > 8000
            || !(1..=20).contains(&self.count)
        {
            return Err(ProposalError::Invalid(
                "bestiary generation requires a brief (1–8000 characters) and count 1–20".into(),
            ));
        }
        let system = render_prompt(PromptId::BestiaryGenerator, Value::Null)
            .map_err(|e| ProposalError::Backend(e.to_string()))?;
        let mut request = json!({"brief":self.brief.trim(),"count":self.count,"world":self.world,"schema":creature_schema()});
        if let Some(book) = collection {
            request["collection"] = book.clone();
        }
        if !feedback.is_empty() {
            request["rejected_attempts"] = json!(feedback);
        }
        let messages = json!([{"role":"system","content":system},{"role":"user","content":request.to_string()}]);
        let response = client
            .chat_json_in_language(&messages, Some(false), "gm", self.language)
            .await
            .map_err(|e| ProposalError::Backend(e.to_string()))?;
        let rows = response
            .get("creatures")
            .and_then(Value::as_array)
            .ok_or_else(|| ProposalError::Invalid("missing creatures array".into()))?;
        if rows.len() != self.count {
            return Err(ProposalError::Invalid(format!(
                "expected {} creatures, got {}",
                self.count,
                rows.len()
            )));
        }
        let creatures = authored_templates(rows).map_err(ProposalError::Invalid)?;
        if creatures.iter().any(|c| !c.image.is_empty()) {
            return Err(ProposalError::Invalid(
                "omit images in generated creature text".into(),
            ));
        }
        let pack = BestiaryPack::new(creatures);
        pack.validate().map_err(ProposalError::Invalid)?;
        Ok(pack)
    }
}

pub async fn generate(
    client: &dyn Backend,
    brief: &str,
    count: usize,
    world_context: &Value,
    language: &str,
) -> Result<BestiaryPack, String> {
    let job = Assignment {
        brief,
        count,
        world: world_context,
        language,
    };
    let mut feedback = Vec::new();
    for _ in 0..2 {
        match job.propose(client, None, &feedback).await {
            Ok(pack) => return Ok(pack),
            Err(ProposalError::Backend(error)) => return Err(error),
            Err(ProposalError::Invalid(error)) => feedback.push(error),
        }
    }
    Err(format!(
        "invalid generated bestiary: {}",
        feedback.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::bestiary::{starter_pack, CreatureSize};

    #[test]
    fn authors_choose_a_size_even_when_a_legacy_reader_can_supply_one() {
        let mut card = json!(starter_pack().creatures.remove(0));
        card["id"] = json!("reed_mouse");
        card.as_object_mut().unwrap().remove("size");
        assert!(authored_templates(&[card.clone()])
            .unwrap_err()
            .contains("size"));
        assert_eq!(
            serde_json::from_value::<CreatureTemplate>(card.clone())
                .unwrap()
                .size,
            CreatureSize::Medium
        );
        card["size"] = json!("village");
        assert!(authored_templates(&[card.clone()]).is_err());
        card["size"] = json!("tiny");
        assert_eq!(
            authored_templates(&[card]).unwrap()[0].size,
            CreatureSize::Tiny
        );
    }
}
