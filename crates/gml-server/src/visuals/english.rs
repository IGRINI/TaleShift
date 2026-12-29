use std::time::Duration;

use axum::http::StatusCode;
use gml_llm::Backend;
use gml_orchestrator::HandoutKind;
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use whatlang::{detect, Lang};

use super::prompts::NEUTRAL_VIEW;
use crate::ImageServiceError;

mod atlas;
mod prepared;
pub(crate) use atlas::translate_atlas_terms;
pub(crate) use prepared::PreparedText;

const ATTEMPTS: usize = 3;
const PROFILE: [(&str, &str); 5] = [
    ("sex", "Gender"),
    ("species", "Visible species"),
    ("age", "Apparent age"),
    ("height", "Height"),
    ("build", "Build"),
];

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct English(String);

impl English {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn atlas_prompt(context: impl Serialize) -> Self {
        let prompt = render_prompt(PromptId::VisualAtlasKey, context)
            .expect("embedded cartographic prompt");
        Self(prompt.trim().to_owned())
    }

    pub(super) fn with_creature_scale(mut self, size: gml_world::bestiary::CreatureSize) -> Self {
        self.0.push_str("\nPhysical scale of the creature: ");
        self.0.push_str(size.image_scale_hint());
        self.0.push('.');
        self
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct PicturePrompt {
    pub(super) direction: String,
    details: English,
}

impl PicturePrompt {
    pub(super) fn directed(&self) -> English {
        English(format!("{}\n{}", self.direction, self.details.as_str()))
    }

    pub(super) async fn revise(
        &mut self,
        client: &dyn Backend,
        suggestion: &str,
    ) -> Result<(), ImageServiceError> {
        let revised = ensure(client, suggestion).await?;
        let brief = json!({"shot":self.direction, "source":self.details.as_str()});
        if let Some(reason) = rejection(client, revised.as_str(), Some(&brief), None).await? {
            return Err(failed(reason));
        }
        self.details = revised;
        Ok(())
    }
}

fn failed(message: impl Into<String>) -> ImageServiceError {
    ImageServiceError::new(StatusCode::BAD_GATEWAY, message)
}

pub(super) async fn ask(
    client: &dyn Backend,
    messages: &[Value],
) -> Result<Map<String, Value>, ImageServiceError> {
    crate::image_debug::model_input(messages);
    tokio::time::timeout(
        Duration::from_secs(120),
        client.chat_json_in_language(
            &json!(messages),
            Some(true),
            Role::ImagePrompt.as_str(),
            "en",
        ),
    )
    .await
    .map_err(|_| {
        ImageServiceError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "image prompt preparation timed out",
        )
        .with_code("image_prompt_timeout")
    })?
    .map_err(|err| {
        failed(format!("image prompt preparation failed: {err}"))
            .with_code("image_prompt_provider_failed")
    })
}

fn plain_script(text: &str) -> bool {
    text.bytes().any(|b| b.is_ascii_alphabetic())
        && text.chars().all(|c| {
            c.is_ascii_graphic()
                || c.is_whitespace()
                || matches!(c, '‘' | '’' | '“' | '”' | '–' | '—' | '…' | '×' | '°')
        })
}

const LANGUAGE_FEEDBACK: &str =
    "Rewrite every non-English word or phrase in English, including tags and setting.";

pub(super) async fn rejection(
    client: &dyn Backend,
    text: &str,
    brief: Option<&Value>,
    attempt: Option<usize>,
) -> Result<Option<String>, ImageServiceError> {
    if !plain_script(text) {
        return Ok(Some(LANGUAGE_FEEDBACK.into()));
    }
    let mut needs_review = false;
    for clause in text.split(['.', ',', ':', ';', '!', '?', '\n']) {
        let words: Vec<_> = clause.split_whitespace().collect();
        for part in words.chunks(6) {
            let sample = part.join(" ");
            if !sample.bytes().any(|b| b.is_ascii_alphabetic()) {
                continue;
            }
            match detect(&sample) {
                Some(info) if info.is_reliable() && info.lang() == Lang::Eng => {}
                Some(info) if part.len() >= 4 && info.is_reliable() => {
                    return Ok(Some(LANGUAGE_FEEDBACK.into()))
                }
                _ => needs_review = true,
            }
        }
    }
    if !needs_review && brief.is_none() {
        return Ok(None);
    }
    let system = render_prompt(
        PromptId::VisualLanguageCheck,
        json!({
            "visual":brief.is_some(),
            "scene_cast":brief.is_some_and(|b| b["cast"][0]["render_label"].is_string()),
            "adult_scene":brief.is_some_and(|b| b["adult_scene"] == true)
        }),
    )
    .expect("embedded image language check");
    let input = match brief {
        Some(brief) => json!({"brief":brief,"candidate":text}).to_string(),
        None => text.to_owned(),
    };
    crate::image_debug::step("prompt_check", attempt);
    let reply = ask(
        client,
        &[
            json!({"role":"system","content":system}),
            json!({"role":"user","content":input}),
        ],
    )
    .await?;
    if reply.get("english_only").and_then(Value::as_bool) != Some(true) {
        return Ok(Some(LANGUAGE_FEEDBACK.into()));
    }
    if brief.is_some() && reply.get("fits_shot").and_then(Value::as_bool) != Some(true) {
        return Ok(Some(
            reply
                .get("correction")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Use only details visible in the requested form and setting.")
                .to_owned(),
        ));
    }
    Ok(None)
}

fn value<'a>(reply: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    reply
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Supply a nonempty English string for {key}."))
}

fn trait_value<'a>(reply: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    let text = value(reply, key)?;
    if !text.chars().any(|c| c.is_alphanumeric())
        || text.split_whitespace().count() > 12
        || matches!(
            text.to_ascii_lowercase().as_str(),
            "unknown"
                | "unspecified"
                | "not specified"
                | "not given"
                | "n/a"
                | "none"
                | "tbd"
                | "not applicable"
        )
    {
        return Err(format!("Give a concrete, short value for {key}."));
    }
    Ok(text)
}

#[derive(Clone, Copy)]
pub(super) enum Shot {
    Neutral,
    Scene(&'static str),
    Handout(HandoutKind),
}

struct ShotPlan {
    shot: Shot,
    direction: String,
    adult_wardrobe: bool,
}

impl Shot {
    fn plan(self, wardrobe: Option<String>) -> ShotPlan {
        let mut direction = match self {
            Self::Neutral => NEUTRAL_VIEW.to_owned(),
            Self::Scene(direction) => direction.to_owned(),
            Self::Handout(kind) => render_prompt(PromptId::VisualHandout, json!({"kind":kind}))
                .expect("embedded handout prompt")
                .trim()
                .to_owned(),
        };
        if let Some(text) = &wardrobe {
            direction.push('\n');
            direction.push_str(text);
        }
        ShotPlan {
            shot: self,
            direction,
            adult_wardrobe: wardrobe.is_some(),
        }
    }
}

fn unpack<'a>(
    reply: &'a Map<String, Value>,
    plan: Option<&ShotPlan>,
) -> Result<(String, &'a str), String> {
    let details = value(reply, "prompt")?;
    let mut direction = String::new();
    if let Some(plan) = plan {
        if details.chars().count() > 1_000 {
            return Err("Condense the visible description to at most 1,000 characters.".into());
        }
        let setting = trait_value(reply, "setting")?;
        if setting.split_whitespace().count() > 5 {
            return Err("Shorten the setting to one to five words.".into());
        }
        direction = format!("Setting: {setting}.");
        if matches!(plan.shot, Shot::Neutral) {
            for (key, label) in PROFILE {
                let part = trait_value(reply, key)?;
                direction.push_str(&format!(" {label}: {part}."));
            }
            if plan.adult_wardrobe
                && !gml_world::age::is_adult(trait_value(reply, "age")?, &[&direction, details])
            {
                return Err("The apparent age must match the adult character card. Give the age in years or an explicit adult category.".into());
            }
        }
    }
    Ok((direction, details))
}

async fn write(
    client: &dyn Backend,
    plan: Option<&ShotPlan>,
    source: &str,
    setting: &str,
    creature_feedback: Option<&str>,
) -> Result<PicturePrompt, ImageServiceError> {
    let shot = plan.map(|p| p.shot);
    let creature = creature_feedback.is_some();
    let system = render_prompt(
        PromptId::VisualPromptWriter,
        json!({
            "translate":shot.is_none(), "neutral":matches!(shot, Some(Shot::Neutral)), "creature":creature,
            "handout":matches!(shot, Some(Shot::Handout(_))),
        }),
    )
    .expect("embedded image prompt writer");
    let brief = plan.map(|plan| {
        let source = serde_json::from_str::<Value>(source)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| Value::from(source));
        json!({"shot":plan.direction, "setting_context":setting, "source":source})
    });
    let brief = brief.or_else(|| {
        creature_feedback.map(|reason| {
            let mut brief = creature_brief(source, setting);
            brief["correction"] = json!(reason);
            brief
        })
    });
    let input = brief
        .as_ref()
        .map(Value::to_string)
        .unwrap_or_else(|| source.to_owned());
    let mut messages = vec![
        json!({"role":"system","content":system}),
        json!({"role":"user","content":input}),
    ];
    let mut reason = String::new();
    for attempt in 1..=ATTEMPTS {
        crate::image_debug::step("prompt_write", Some(attempt));
        let reply = ask(client, &messages).await?;
        reason = match unpack(&reply, plan) {
            Ok((_, details)) if creature && has_scale_comparison(details) => SCALE_FEEDBACK.into(),
            Ok((fields, details)) => {
                match rejection(
                    client,
                    &format!("{fields}\n{details}"),
                    brief.as_ref(),
                    Some(attempt),
                )
                .await?
                {
                    None => {
                        return Ok(PicturePrompt {
                            direction: plan
                                .map(|p| format!("{}\n{fields}", p.direction))
                                .unwrap_or_default(),
                            details: English(details.to_owned()),
                        })
                    }
                    Some(reason) => reason,
                }
            }
            Err(reason) => reason,
        };
        crate::image_debug::rejection(&reason);
        messages.push(json!({"role":"assistant","content":json!(reply).to_string()}));
        messages.push(json!({"role":"user","content":format!("Rejected. {reason} Regenerate the complete JSON from the original source.")}));
    }
    let status = if creature {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::BAD_GATEWAY
    };
    Err(ImageServiceError::new(
        status,
        format!("Could not prepare an English image prompt after {ATTEMPTS} attempts. {reason}"),
    )
    .with_code("image_prompt_rejected"))
}

pub(super) async fn compose(
    client: &dyn Backend,
    shot: Shot,
    source: &str,
    setting: &str,
) -> Result<PicturePrompt, ImageServiceError> {
    write(client, Some(&shot.plan(None)), source, setting, None).await
}

pub(super) async fn prepared_shot(
    state: &crate::AppState,
    writer: &super::prompt_model::PromptModel<'_>,
    shot: Shot,
    picture: super::references::Picture,
    source: &str,
    setting: &str,
    references: impl Serialize,
) -> Result<PicturePrompt, ImageServiceError> {
    let wardrobe = if state.settings.mode_21_plus(None) {
        super::prompts::wardrobe_direction(picture, source)
    } else {
        None
    };
    let plan = shot.plan(wardrobe);
    let input = json!([
        writer.binding(),
        state.settings.role_settings("image_prompt", None).effort,
        matches!(shot, Shot::Neutral),
        plan.direction,
        source,
        setting,
        references
    ]);
    let key = format!("shot-v1/{:x}", Sha256::digest(input.to_string().as_bytes()));
    let saved = prepared::cached(state, key, async {
        let prepared = write(writer.client()?, Some(&plan), source, setting, None).await?;
        serde_json::to_string(&prepared).map_err(prepared::cache_error)
    })
    .await?;
    serde_json::from_str(&saved).map_err(prepared::cache_error)
}

fn has_scale_comparison(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "the size of",
        "the scale of",
        "sized like",
        "as small as",
        "as big as",
        "as large as",
        "as tall as",
        "larger than",
        "smaller than",
        "small enough to",
        "fits in the palm",
        "fits in a palm",
        "palm-sized",
        "hand-sized",
        "comparable in size",
        "comparable to",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
        || lower
            .split(|c: char| !c.is_ascii_alphabetic() && c != '-')
            .filter_map(|word| word.strip_suffix("-sized"))
            .any(|reference| {
                !matches!(
                    reference,
                    "small" | "medium" | "large" | "normal" | "full" | "life"
                )
            })
}

fn creature_brief(source: &str, style: &str) -> Value {
    json!({"source":source,"art_style":style,"shot":"Illustrate the creature and the explicitly requested scene. Express size directly. Omit subjects mentioned solely to convey scale, even in a negation."})
}

const SCALE_FEEDBACK: &str =
    "State the size directly and omit the comparison and its reference subject.";

pub(super) async fn creature_prompt(
    client: &dyn Backend,
    text: &str,
    style: &str,
) -> Result<English, ImageServiceError> {
    let reason = if has_scale_comparison(text) {
        Some(SCALE_FEEDBACK.to_owned())
    } else {
        rejection(client, text, Some(&creature_brief(text, style)), None).await?
    };
    let Some(reason) = reason else {
        return Ok(English(text.to_owned()));
    };
    Ok(write(client, None, text, style, Some(&reason))
        .await?
        .details)
}

pub(crate) async fn ensure(client: &dyn Backend, text: &str) -> Result<English, ImageServiceError> {
    if text.trim().is_empty() {
        return Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "prompt is required",
        ));
    }
    if text == gml_config::DEFAULT_IMAGE_STYLE
        || rejection(client, text, None, None).await?.is_none()
    {
        return Ok(English(text.to_owned()));
    }
    Ok(write(client, None, text, "", None).await?.details)
}
