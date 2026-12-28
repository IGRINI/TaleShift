use gml_llm::{channel, Backend, BackendError, DeltaSink};
use gml_prompts::{render_prompt, PromptId};
use gml_world::bestiary::{
    creature_schema, BestiaryPack, CreatureTemplate, STANDARD_CREATURE_TYPES,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

mod novelty;
pub use novelty::{review, roster_context};

pub enum ProposalError {
    Backend(String),
    Invalid(String),
}

pub(crate) fn authored_templates(rows: &[Value]) -> Result<Vec<CreatureTemplate>, String> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            for key in ["size", "creature_type", "loot_type", "loot_quality"] {
                if row[key].is_null() {
                    return Err(format!(
                        "Choose an explicit {key} for {}",
                        row["id"].as_str().unwrap_or("each creature")
                    ));
                }
            }
            serde_json::from_value(row.clone()).map_err(|error| {
                let id = row["id"]
                    .as_str()
                    .unwrap_or("?")
                    .chars()
                    .take(64)
                    .collect::<String>();
                format!("Creature {} ({id}): {error}", index + 1)
            })
        })
        .collect()
}

pub struct Assignment<'a> {
    pub brief: &'a str,
    pub count: usize,
    pub world: &'a Value,
    pub creature_types: Vec<String>,
    pub language: &'a str,
}

impl Assignment<'_> {
    pub fn validate(&self) -> Result<(), String> {
        if self.brief.trim().is_empty()
            || self.brief.chars().count() > 8000
            || !(1..=20).contains(&self.count)
        {
            return Err(
                "bestiary generation requires a brief (1–8000 characters) and count 1–20".into(),
            );
        }
        Ok(())
    }

    pub async fn propose_one(
        &self,
        client: &dyn Backend,
        collection: Option<&Value>,
        published: &[CreatureTemplate],
        feedback: &[String],
        progress: Option<&(dyn Fn(usize) + Send + Sync)>,
    ) -> Result<(CreatureTemplate, String), ProposalError> {
        self.validate().map_err(ProposalError::Invalid)?;
        let system = render_prompt(PromptId::BestiaryGenerator, Value::Null)
            .map_err(|e| ProposalError::Backend(e.to_string()))?;
        let types = self
            .creature_types
            .iter()
            .chain(
                published
                    .iter()
                    .filter_map(|card| card.creature_type.as_ref()),
            )
            .collect::<BTreeSet<_>>();
        let mut request = json!({"brief":self.brief.trim(),"count":1,"world":self.world,"schema":creature_schema(),"creature_types":types});
        if self.count > 1 {
            let previous: Vec<_> = published.iter().map(|card| json!({
                "id": card.id, "name": card.name, "description": card.description.chars().take(240).collect::<String>(),
            })).collect();
            request["batch"] =
                json!({"total":self.count,"offset":published.len(),"drafted":previous});
        }
        if let Some(book) = collection {
            request["collection"] = book.clone();
        }
        if !feedback.is_empty() {
            request["rejected_attempts"] = json!(feedback);
        }
        let messages = json!([
            {"role":"system","content":system},
            {"role":"user","content":request.to_string()}
        ]);
        let response = match progress {
            Some(report) => draft_stream(client, &messages, self.language, report).await,
            None => {
                client
                    .chat_json_in_language(&messages, Some(true), "gm", self.language)
                    .await
            }
        }
        .map_err(|e| ProposalError::Backend(e.to_string()))?;
        let rows = response
            .get("creatures")
            .and_then(Value::as_array)
            .ok_or_else(|| ProposalError::Invalid("missing creatures array".into()))?;
        if rows.len() != 1 {
            return Err(ProposalError::Invalid(format!(
                "expected 1 creature, got {}",
                rows.len()
            )));
        }
        let mut cards = authored_templates(rows).map_err(ProposalError::Invalid)?;
        let card = cards.remove(0);
        if !card.image.is_empty() {
            return Err(ProposalError::Invalid(
                "omit images in generated creature text".into(),
            ));
        }
        card.validate().map_err(ProposalError::Invalid)?;
        if published.iter().any(|existing| {
            existing.id == card.id || existing.name.eq_ignore_ascii_case(&card.name)
        }) {
            return Err(ProposalError::Invalid(format!(
                "A species with this id or name was already published: {}",
                card.id
            )));
        }
        let note = response
            .get("design_note")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(500)
            .collect();
        Ok((card, note))
    }

    pub async fn generate_and_publish(
        &self,
        client: &dyn Backend,
        publish: impl Fn(&BestiaryPack) -> Result<(), String> + Send + Sync,
    ) -> Result<BestiaryPack, String> {
        self.validate()?;
        let mut published = BestiaryPack::new(Vec::new());
        while published.creatures.len() < self.count {
            let mut feedback = Vec::new();
            let card = loop {
                match self
                    .propose_one(client, None, &published.creatures, &feedback, None)
                    .await
                {
                    Ok((card, _)) => break card,
                    Err(ProposalError::Backend(reason)) => return Err(reason),
                    Err(ProposalError::Invalid(reason)) if feedback.is_empty() => {
                        feedback.push(reason)
                    }
                    Err(ProposalError::Invalid(reason)) => {
                        return Err(format!("invalid generated bestiary: {reason}"))
                    }
                }
            };
            let mut pack = BestiaryPack::new(vec![card]);
            publish(&pack)?;
            published.creatures.append(&mut pack.creatures);
        }
        Ok(published)
    }
}

struct DraftProgress<F> {
    received: usize,
    reported: Option<Instant>,
    report: F,
}

impl<F: Fn(usize)> DeltaSink for DraftProgress<F> {
    fn emit(&mut self, channel: &str, delta: &str) {
        if channel == channel::CONTENT && !delta.is_empty() {
            self.received += delta.chars().count();
            let now = Instant::now();
            if self
                .reported
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(750))
            {
                (self.report)(self.received);
                self.reported = Some(now);
            }
        }
    }

    fn reset_attempt(&mut self) -> bool {
        self.received = 0;
        self.reported = None;
        (self.report)(0);
        true
    }
}

async fn draft_stream(
    client: &dyn Backend,
    messages: &Value,
    language: &str,
    report: impl Fn(usize) + Send + Sync,
) -> Result<Map<String, Value>, BackendError> {
    report(0);
    let mut count = DraftProgress {
        received: 0,
        reported: None,
        report,
    };
    let reply = client
        .chat_json_stream_in_language(messages, Some(true), "gm", language, &mut count)
        .await?;
    Ok(reply.data)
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
        creature_types: STANDARD_CREATURE_TYPES
            .into_iter()
            .map(str::to_owned)
            .collect(),
        language,
    };
    job.generate_and_publish(client, |_| Ok(())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::bestiary::{starter_pack, CreatureSize};

    #[test]
    fn newly_authored_species_require_an_explicit_loot_profile_and_type() {
        let creature = json!(starter_pack().creatures.remove(0));
        for field in ["creature_type", "loot_type", "loot_quality"] {
            let mut card = creature.clone();
            card.as_object_mut().unwrap().remove(field);
            assert!(authored_templates(&[card]).unwrap_err().contains(field));
        }
    }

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
