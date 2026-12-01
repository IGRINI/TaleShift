use super::{Assignment, ProposalError};
use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_world::bestiary::{BestiarySpeciesSummary, CreatureTemplate};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|s| s.chars().count() > 2)
        .map(str::to_lowercase)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the" | "and" | "with" | "from" | "its" | "это" | "для" | "при" | "как" | "его"
            )
        })
        .collect()
}

type Index<'a> = Vec<(&'a BestiarySpeciesSummary, BTreeSet<String>)>;

fn index(roster: &[BestiarySpeciesSummary]) -> Index<'_> {
    roster
        .iter()
        .map(|row| {
            let text = format!(
                "{} {} {} {} {}",
                row.id,
                row.name,
                row.size.as_str(),
                row.description,
                row.behavior
            );
            (row, words(&text))
        })
        .collect()
}

fn ranking<'a>(query: &str, roster: &Index<'a>, limit: usize) -> Vec<&'a BestiarySpeciesSummary> {
    if roster.len() <= limit {
        return roster.iter().map(|(row, _)| *row).collect();
    }
    let terms = words(query);
    let mut ranked: Vec<_> = roster
        .iter()
        .map(|(row, tokens)| {
            let overlap = tokens.intersection(&terms).count();
            (std::cmp::Reverse(overlap), *row)
        })
        .collect();
    ranked.sort_by(|(a, l), (b, r)| a.cmp(b).then_with(|| l.id.cmp(&r.id)));
    ranked.into_iter().take(limit).map(|(_, row)| row).collect()
}

pub fn roster_context(brief: &str, roster: &[BestiarySpeciesSummary]) -> Value {
    json!({"total":roster.len(),"examples":ranking(brief,&index(roster),32)})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    reviewed_ids: Vec<String>,
    distinct: bool,
    duplicates: Vec<Duplicate>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Duplicate {
    candidate_id: String,
    matches_id: String,
    reason: String,
}

fn excerpt(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

pub async fn review(
    client: &dyn Backend,
    job: &Assignment<'_>,
    cards: &[CreatureTemplate],
    roster: &[BestiarySpeciesSummary],
) -> Result<(), ProposalError> {
    if cards.len() == 1 && roster.is_empty() {
        return Ok(());
    }
    let indexed = index(roster);
    let mut matched = BTreeMap::new();
    for row in ranking(job.brief, &indexed, 16) {
        matched.insert(&row.id, row);
    }
    let mut candidates = Vec::new();
    for card in cards {
        let description = excerpt(&card.description, 480);
        let behavior = excerpt(&card.behavior, 240);
        let query = format!(
            "{} {} {} {} {}",
            card.id,
            card.name,
            card.size.as_str(),
            description,
            behavior
        );
        for row in ranking(&query, &indexed, 4) {
            matched.insert(&row.id, row);
        }
        let traits: Vec<_> = card
            .facts
            .iter()
            .take(3)
            .map(|fact| excerpt(fact, 120))
            .collect();
        candidates.push(json!({"id":card.id,"name":card.name,"size":card.size,"description":description,"behavior":behavior,"traits":traits,"capabilities":card.capabilities.iter().take(5).collect::<Vec<_>>()}));
    }
    let system = render_prompt(PromptId::BestiaryNoveltyReview, Value::Null)
        .map_err(|e| ProposalError::Backend(e.to_string()))?;
    let request = json!({"setting":job.brief,"candidates":candidates,"roster":matched.values().collect::<Vec<_>>()});
    let messages =
        json!([{"role":"system","content":system},{"role":"user","content":request.to_string()}]);
    let result = client
        .chat_json_in_language(&messages, Some(false), "gm", job.language)
        .await
        .map_err(|e| ProposalError::Backend(e.to_string()))?;
    let verdict: Verdict = serde_json::from_value(Value::Object(result))
        .map_err(|e| ProposalError::Invalid(format!("Invalid species novelty review: {e}")))?;
    let ids: BTreeSet<_> = cards.iter().map(|c| c.id.as_str()).collect();
    let reviewed = verdict
        .reviewed_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if reviewed != ids
        || verdict.reviewed_ids.len() != cards.len()
        || verdict.distinct != verdict.duplicates.is_empty()
    {
        return Err(ProposalError::Invalid(
            "Novelty reviewer did not provide a complete verdict for the proposed batch".into(),
        ));
    }
    let mut reasons = Vec::new();
    for duplicate in verdict.duplicates {
        let candidate = duplicate.candidate_id.as_str();
        let peer = duplicate.matches_id.as_str();
        if !ids.contains(candidate)
            || !(matched.contains_key(&duplicate.matches_id)
                || (peer != candidate && ids.contains(peer)))
            || duplicate.reason.trim().is_empty()
        {
            return Err(ProposalError::Invalid(
                "Novelty reviewer referenced an unknown species or omitted its explanation".into(),
            ));
        }
        reasons.push(format!(
            "{candidate} duplicates {peer}: {}",
            excerpt(&duplicate.reason, 300)
        ));
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(ProposalError::Invalid(format!(
            "Propose different species concepts. {}",
            reasons.join("; ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_world::bestiary::CreatureSize;

    #[test]
    fn a_candidate_can_retrieve_a_peer_outside_the_general_roster_sample() {
        let mut roster: Vec<_> = (0..100)
            .map(|n| BestiarySpeciesSummary {
                id: format!("species_{n:03}"),
                name: format!("Shore animal {n}"),
                size: CreatureSize::Medium,
                description: "A furred grazer at the water's edge.".into(),
                behavior: "Hides among reeds.".into(),
            })
            .collect();
        roster[99].description = "Luminous diatoms collect in a floating jellyfish.".into();
        roster[99].size = CreatureSize::Tiny;
        let general = roster_context("Winter", &roster);
        assert_eq!(general["examples"].as_array().unwrap().len(), 32);
        assert!(!general["examples"].to_string().contains("species_099"));
        let indexed = index(&roster);
        let nearest = ranking("jellyfish gathers luminous diatoms", &indexed, 4);
        assert_eq!(nearest[0].id, "species_099");
        let tiny = roster_context("Tiny species", &roster);
        assert_eq!(tiny["examples"][0]["id"], "species_099");
        assert_eq!(tiny["examples"][0]["size"], "tiny");
    }
}
