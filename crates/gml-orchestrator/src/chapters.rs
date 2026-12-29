use gml_agents::{gm_stream_request, GmRequestPolicy};
use gml_config::RuntimeSettings;
use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::compact::{estimate_tokens, gm_input, Progress, Summary};
use crate::Session;

pub type Search =
    std::sync::Arc<dyn Fn(&[(usize, String, i64)], &str) -> Vec<(usize, String)> + Send + Sync>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Chapter {
    pub number: usize,
    pub end_turn: i64,
    pub source_chat_id: String,
    #[serde(flatten)]
    pub story: Recap,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recap {
    pub title: String,
    pub recap: String,
    pub consequences: Vec<String>,
    pub threads: Vec<String>,
    pub scene: String,
}

pub struct Handoff {
    pub story: Recap,
    memory: String,
}

pub fn recall(chapters: &[Chapter], args: &Value) -> Value {
    let number = args["number"].as_u64();
    let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
    let matches: Vec<_> = chapters
        .iter()
        .rev()
        .filter(|c| number.is_none_or(|n| n == c.number as u64))
        .filter(|c| query.is_empty() || json!(&c.story).to_string().to_lowercase().contains(&query))
        .take(3)
        .map(|c| json!({"number": c.number, "events": &c.story}))
        .collect();
    json!({"chapters":matches})
}

pub async fn lookup(session: &Session, args: &Value) -> Value {
    let mut result = recall(&session.chapters, args);
    if let (Some(search), Some(query)) = (
        &session.chapter_search,
        args["query"].as_str().filter(|q| !q.trim().is_empty()),
    ) {
        let number = args["number"].as_u64();
        let sources = session
            .chapters
            .iter()
            .filter(|c| number.is_none_or(|n| n == c.number as u64))
            .map(|c| (c.number, c.source_chat_id.clone(), c.end_turn))
            .collect::<Vec<_>>();
        let search = search.clone();
        let query = query.to_string();
        let excerpts = tokio::task::spawn_blocking(move || search(&sources, &query))
            .await
            .unwrap_or_default();
        result["excerpts"] = json!(excerpts
            .into_iter()
            .map(|(number, text)| json!({"number":number,"text":text}))
            .collect::<Vec<_>>());
    }
    result
}

pub fn request_tokens(session: &Session, settings: &RuntimeSettings) -> i64 {
    let policy = GmRequestPolicy {
        chapters: session.chapters.len(),
        bestiary: true,
        content_rating: settings.gm_content_rating(None),
        creative_mode: settings.creative_mode_enabled(None),
        mode_21_plus: settings.mode_21_plus(None),
        lustful_cheat: settings.lustful_cheat(None),
        romance: settings.romance_enabled(None) && session.world.romance_available(),
        pictures: settings.image_enabled(None),
    };
    let (messages, tools) = gm_stream_request(
        session.client.as_ref(),
        &session.world,
        &session.gm_messages,
        &session.gm_summary,
        Some(&session.loaded_gm_tools),
        settings.gm_suggest_options_enabled(None),
        policy,
    );
    estimate_tokens(&messages.to_string()) + estimate_tokens(&tools.to_string())
}

pub fn public_text(events: &[Value]) -> String {
    let private = crate::turn::romance::private_turns(events);
    let mut lines = Vec::new();
    for event in events {
        if event["turn"]
            .as_i64()
            .is_some_and(|turn| private.contains(&turn))
        {
            continue;
        }
        let data = &event["data"];
        let line = match event["kind"].as_str().unwrap_or_default() {
            "player" => format!(
                "Player: {}",
                data.as_str()
                    .or_else(|| data["text"].as_str())
                    .unwrap_or("")
            ),
            "gm_narration" => format!("GM: {}", data.as_str().unwrap_or("")),
            "npc_speech" => {
                let name = event["agent"].as_str().unwrap_or("NPC");
                let response = data["response"].as_str().unwrap_or_default();
                if response.trim().is_empty() {
                    let words = [data["action"].as_str(), data["speech"].as_str()]
                        .into_iter()
                        .flatten()
                        .filter(|s| !s.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("{name}: {words}")
                } else {
                    format!("{name}: {response}")
                }
            }
            _ => continue,
        };
        lines.push(line);
    }
    lines.join("\n")
}

async fn ask(
    client: &dyn Backend,
    id: PromptId,
    language: &str,
    text: &str,
) -> Result<Value, String> {
    let prompt = render_prompt(id, json!({"language":language})).map_err(|e| e.to_string())?;
    let messages = json!([{"role":"system","content":prompt},{"role":"user","content":text}]);
    client
        .chat_json(&messages, Some(true), Role::Compact.as_str())
        .await
        .map(Value::Object)
        .map_err(|e| e.to_string())
}

pub async fn prepare(
    session: &Session,
    text: String,
    language: &str,
    manual: bool,
) -> Result<Option<Handoff>, String> {
    let limit = session.compaction.batch_chars();
    if text.trim().is_empty() || limit == 0 {
        return Err("Missing playable history or invalid compression budget".into());
    }
    let client = session.client.as_ref();
    if !manual {
        let recent = text
            .chars()
            .rev()
            .take(limit.min(4500))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        let decision = ask(client, PromptId::ChapterBoundary, language, &recent).await?;
        if decision["close"].as_bool() != Some(true) {
            return Ok(None);
        }
    }
    let (earlier, recent, public_limit) = if text.chars().count() > limit {
        let tail = (limit / 4).min(2400);
        let cut = text
            .char_indices()
            .rev()
            .nth(tail.saturating_sub(1))
            .map_or(text.len(), |(i, _)| i);
        let (before, recent) = text.split_at(cut);
        (before, recent, limit.saturating_sub(tail + 1))
    } else {
        ("", text.as_str(), limit)
    };
    let history = if session.gm_messages.is_empty() {
        String::new()
    } else {
        gm_input(session, &session.gm_messages)
    };
    let names = session.world.proper_nouns();
    let gm = Summary::Gm(&names);
    let total = 1 + Summary::Public.planned(earlier, public_limit) + gm.planned(&history, limit);
    let progress = Progress::new("chapter", total);
    let recap = async {
        let visible = if earlier.is_empty() {
            recent.to_string()
        } else {
            let summary = Summary::Public
                .reduce(client, earlier.to_owned(), public_limit, &progress)
                .await?;
            format!("{summary}\n{recent}")
        };
        progress
            .run(async {
                let value = ask(client, PromptId::ChapterRecap, language, &visible).await?;
                parse_recap(value)
            })
            .await
    };
    let private = async {
        if history.is_empty() {
            Ok(session.gm_summary.clone())
        } else {
            gm.reduce(client, history, limit, &progress).await
        }
    };
    let (story, memory) = tokio::try_join!(biased; recap, private)?;
    Ok(Some(Handoff { story, memory }))
}

fn parse_recap(value: Value) -> Result<Recap, String> {
    let mut story: Recap = serde_json::from_value(value).map_err(|e| e.to_string())?;
    story.title = story.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if [&story.title, &story.recap, &story.scene]
        .iter()
        .any(|s| s.trim().is_empty())
        || json!(story).to_string().chars().count() > 6000
    {
        return Err("Invalid chapter recap".into());
    }
    Ok(story)
}

impl Session {
    pub fn set_context_budget(&mut self, selected: i64) {
        let limit = self
            .compaction
            .model_window
            .filter(|n| *n > 0)
            .map_or(selected, |window| window.min(selected));
        self.compaction.gm_history_tokens = limit;
        if self
            .chapter_pending_limit
            .is_some_and(|previous| limit > previous)
        {
            self.chapter_pending_limit = None;
        }
    }

    pub async fn compact_scene(&mut self, limit: i64) -> Result<(), String> {
        let client = self.client.clone();
        let mut cut = self.gm_messages.len();
        let mut keep = 0;
        for (index, message) in self.gm_messages.iter().enumerate().rev() {
            if !crate::compact::player_action(message) {
                continue;
            }
            if keep >= self.compaction.gm_keep_turns.max(1)
                || estimate_tokens(&json!(&self.gm_messages[index..]).to_string()) > limit / 4
            {
                break;
            }
            cut = index;
            keep += 1;
        }
        if self.gm_messages[..cut]
            .iter()
            .all(gml_agents::is_snapshot_message)
        {
            return Ok(());
        }
        crate::compact::compact_prefix(self, client.as_ref(), cut, keep).await
    }

    pub fn start_chapter(&mut self, handoff: Handoff, source_chat_id: String, end_turn: i64) {
        let chapter = Chapter {
            number: self.chapters.len() + 1,
            end_turn,
            source_chat_id,
            story: handoff.story,
        };
        self.gm_summary = render_prompt(
            PromptId::ChapterHandoff,
            json!({"memory": handoff.memory, "number": chapter.number, "story": json!(&chapter.story).to_string()}),
        ).expect("the chapter handoff template must render");
        self.chapters.push(chapter);
        self.reset_gm_history();
        self.chapter_pending_limit = None;
        self.rotate_provider_identities_for_branch();
    }

    fn reset_gm_history(&mut self) {
        self.gm_messages.clear();
        self.snapshot_options_state = None;
        self.reset_world_query_cache();
        self.loaded_gm_tools.clear();
        self.tool_loaded_turn.clear();
        self.tool_last_used.clear();
    }
}
