use super::{clip, debug, Scene};
use crate::Session;
use gml_prompts::{render_prompt, PromptId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Outcome {
    had_sex: bool,
    reaction: Option<Reaction>,
    agreements: Vec<Agreement>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reaction {
    Delighted,
    Pleased,
    Mixed,
    Uneasy,
    Regretful,
    Neutral,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Party {
    Player,
    Npc,
    Both,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Topic {
    Meet,
    Date,
    Talk,
    Privacy,
    Intimacy,
    OralIntimacy,
    Sex,
    Other,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Agreement {
    by: Party,
    kind: Topic,
    #[serde(default)]
    context: String,
}

impl Agreement {
    fn read(value: &Value) -> Option<Self> {
        let mut item: Self = serde_json::from_value(value.clone()).ok()?;
        let text = item.context.trim().trim_end_matches('.');
        let short = text.chars().count() <= 96 && text.split_whitespace().count() <= 14;
        let plain = text.char_indices().all(|(i, c)| {
            c.is_alphanumeric()
                || matches!(c, ' ' | '-' | ',' | '’' | '\'')
                || (c == ':'
                    && text[..i].ends_with(|c: char| c.is_ascii_digit())
                    && text[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
        });
        if !short || !plain || (text.is_empty() && item.kind == Topic::Other) {
            return None;
        }
        item.context = text.to_owned();
        Some(item)
    }
}

impl Scene {
    pub(super) fn record_outcomes(&mut self, updates: Option<&Value>) {
        let Some(updates) = updates.and_then(Value::as_object) else {
            return;
        };
        for id in &self.actors {
            let Some(update) = updates.get(id).filter(|v| v.is_object()) else {
                continue;
            };
            let facts = self.outcomes.entry(id.clone()).or_default();
            facts.had_sex |= update["had_sex"] == true;
            if let Ok(reaction) = serde_json::from_value(update["reaction"].clone()) {
                facts.reaction = Some(reaction);
            }
            if update["clear_agreements"] == true {
                facts.agreements.clear();
            }
            if let Some(items) = update["agreements"].as_array() {
                for item in items.iter().filter_map(Agreement::read) {
                    if !facts.agreements.contains(&item) {
                        facts.agreements.push(item);
                        if facts.agreements.len() > 2 {
                            facts.agreements.remove(0);
                        }
                    }
                }
            }
        }
    }

    pub(in crate::turn) fn finish(self, session: &mut Session) {
        if self.recap.is_empty() {
            debug::record(session, || {
                (
                    json!({"kind":"return","model":session.client.model(),"problem":"no_recap"}),
                    json!({}),
                )
            });
            return;
        }
        let player = self
            .cast
            .first()
            .map(|m| m.name.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&session.world.player_character.name);
        let player = if player.trim().is_empty() {
            "the player".to_owned()
        } else {
            clip(player, 80)
        };
        let render = |people: &[Value], npc: bool| {
            render_prompt(
                PromptId::RomanceRecap,
                json!({
                    "player":player, "people":people, "npc":npc,
                    "rapport":self.rapport, "single":self.actors.len() == 1
                }),
            )
            .expect("embedded scene recap")
        };
        let mut people = Vec::new();
        let mut notes = Vec::new();
        for id in &self.actors {
            let label = self
                .cast
                .iter()
                .find(|member| &member.id == id)
                .map(|member| member.name.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(id);
            let person = json!({
                "id":id, "name":clip(label, 80),
                "facts":self.outcomes.get(id).cloned().unwrap_or_default()
            });
            if session.world.npcs.contains_key(id) {
                let note = render(std::slice::from_ref(&person), true);
                let summary = session.npc_summaries.entry(id.clone()).or_default();
                if !summary.is_empty() {
                    summary.push('\n');
                }
                summary.push_str(note.trim());
                if session.romance_debug.is_some() {
                    notes.push(json!({"id":id, "name":person["name"],"text":note.trim()}));
                }
                session.mark_npc_contact(id);
            }
            people.push(person);
        }
        let content = render(&people, false);
        debug::record(session, || {
            (
                json!({
                    "kind":"return", "model":session.client.model(),
                    "participants":std::iter::once(player.as_str()).chain(people.iter().filter_map(|p| p["name"].as_str())).collect::<Vec<_>>()
                }),
                json!({"gm":content,"npc_notes":notes,"outcomes":self.outcomes,"rapport":self.rapport}),
            )
        });
        session
            .gm_messages
            .push(json!({"role":"user","content":content}));
    }
}
