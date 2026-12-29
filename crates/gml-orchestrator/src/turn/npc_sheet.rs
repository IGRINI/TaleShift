use super::{commit_generated_npc, Session};
use gml_llm::{Backend, BackendError};
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use gml_world::narrative::NarrativeState;
use serde_json::{json, Value};

pub(super) const INVALID: &str = "invalid_narrative_npc_sheet";

pub(super) async fn generate_and_commit(
    session: &mut Session,
    client: &dyn Backend,
    request: &Value,
    mode_21_plus: bool,
) -> Result<(Value, Value), BackendError> {
    let recent = &session.character_generator_anti_repeat;
    let history = &session.character_generator_messages;
    let draft = gml_agents::generate_character(
        client,
        &mut session.world,
        request,
        recent,
        history,
        mode_21_plus,
    )
    .await?;
    let mut generated = Value::Object(draft);
    let applied = commit_generated_npc(session, request, &generated);
    if applied["code"] != INVALID {
        return Ok((generated, applied));
    }

    let mut messages = gml_agents::character_generator_messages(
        &mut session.world,
        request,
        &session.character_generator_anti_repeat,
        &session.character_generator_messages,
        mode_21_plus,
    );
    let feedback = render_prompt(
        PromptId::NarrativeNpcRepair,
        json!({"reason": applied["reason"]}),
    )
    .expect("embedded Narrative NPC repair prompt");
    messages.push(json!({"role":"assistant","content":generated.to_string()}));
    messages.push(json!({"role":"user","content":feedback}));
    let mut reply = client
        .chat_json(
            &Value::Array(messages),
            Some(true),
            Role::Character.as_str(),
        )
        .await?;
    let Some(sheet) = reply.remove("narrative") else {
        return Ok((generated, applied));
    };
    generated["narrative"] = sheet;
    let applied = commit_generated_npc(session, request, &generated);
    Ok((generated, applied))
}

pub(super) fn insert(
    state: &mut NarrativeState,
    id: &str,
    name: &str,
    draft: &Value,
) -> Result<(), String> {
    let mut sheet = draft
        .as_object()
        .filter(|fields| !fields.is_empty())
        .ok_or("narrative must be a non-empty NPC sheet object")?
        .clone();
    sheet.insert("name".into(), json!(name));
    for (field, keys) in [
        ("abilities", &["score", "value"][..]),
        ("skills", &["rank", "training", "value"][..]),
    ] {
        let Some(mut ratings) = sheet.remove(field) else {
            continue;
        };
        let entries = ratings
            .as_object_mut()
            .ok_or_else(|| format!("narrative.{field} must map names to integers"))?;
        for (key, rating) in entries {
            let invalid = || format!("narrative.{field}.{key} must be a single integer");
            if let Some(row) = rating.as_object() {
                let mut values = keys.iter().filter_map(|k| row.get(*k));
                let value = values.next().ok_or_else(invalid)?;
                if values.any(|other| other != value)
                    || row.keys().any(|k| {
                        !keys.contains(&k.as_str())
                            && !(field == "skills" && matches!(k.as_str(), "skill_type" | "stage"))
                    })
                {
                    return Err(invalid());
                }
                if let Some(kind) = row.get("skill_type").filter(|_| field == "skills") {
                    let types = sheet
                        .entry("skill_types")
                        .or_insert_with(|| json!({}))
                        .as_object_mut()
                        .ok_or("narrative.skill_types must be an object")?;
                    if types.entry(key).or_insert_with(|| kind.clone()) != kind {
                        return Err(format!("conflicting narrative.skill_types.{key}"));
                    }
                }
                *rating = value.clone();
            }
            if !rating.as_u64().is_some_and(|n| u8::try_from(n).is_ok()) {
                return Err(invalid());
            }
        }
        sheet.insert(field.into(), ratings);
    }
    state.add_npc(id, &Value::Object(sheet))
}
