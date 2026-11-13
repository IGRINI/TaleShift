//! The model as scene artist and stage director.
//!
//! The connector's own model stays the brain of image work: it writes the
//! prompt for a location picture from what the world knows (including GM-only
//! facts that leave a visible trace), and decides who stands where on it and
//! which prepared outfit each character wears. Whatever it returns is checked in
//! [`super::layout`] and [`SceneArt::sanitized`]; a failed call simply means the
//! deterministic prompt and layout are used.

use gml_llm::Backend;
use gml_persistence::DialogSprite;
use gml_prompts::{render_prompt, PromptId};
use gml_types::Role;
use serde_json::{json, Map, Value};

use super::layout::{self, Direction, LayoutActor};

const NATURAL_GUIDE: &str = "A natural-language image model. Write full sentences, medium and \
    style first (for example 'An anime illustration of...' or 'A detailed digital painting \
    of...'), then the place, materials, light and atmosphere, then the composition. Do not name \
    the model and do not add a negative prompt.";
const TAG_GUIDE: &str = "A Stable Diffusion / SDXL style model. Write a comma-separated list of \
    tags instead of sentences: quality tags first (masterpiece, best quality, very aesthetic), \
    then the scenery, place, objects, lighting, atmosphere and composition.";
const TAG_MODELS: [&str; 8] = [
    "illustrious",
    "wai",
    "nova",
    "obsession",
    "spicy",
    "lustify",
    "sdxl",
    "pony",
];
const NO_PEOPLE: &str = "No people, no characters, no text, captions, interface, frame, collage, \
    or watermark.";
const MAX_ART_PROMPT_CHARS: usize = 900;
/// A model that stops answering must not hold a turn (or a stage) hostage.
const MODEL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// How the image model wants to be spoken to.
pub(crate) fn image_guide(model: &str) -> &'static str {
    let model = model.to_ascii_lowercase();
    if TAG_MODELS.iter().any(|tag| model.contains(tag)) {
        TAG_GUIDE
    } else {
        NATURAL_GUIDE
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SceneArtInput {
    pub location: String,
    pub time: String,
    pub phase: String,
    pub mood: String,
    pub visible_items: String,
    pub hidden_truth: String,
    pub hidden_events: String,
    pub hidden_items: String,
    pub features: String,
    pub story: String,
    pub guide: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SceneArt {
    pub prompt: String,
    pub notes: String,
}

impl SceneArt {
    /// The model's prompt made safe to send on: single line, bounded, and always
    /// ending with the no-people clause the composition depends on.
    fn sanitized(prompt: &str, notes: &str) -> Option<Self> {
        let flat = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.chars().count() < 20 {
            return None;
        }
        let head: String = flat
            .chars()
            .take(MAX_ART_PROMPT_CHARS - NO_PEOPLE.len() - 1)
            .collect();
        Some(Self {
            prompt: format!("{} {NO_PEOPLE}", head.trim_end()),
            notes: notes.split_whitespace().collect::<Vec<_>>().join(" "),
        })
    }
}

fn none_if_empty(text: &str) -> String {
    if text.trim().is_empty() {
        "(none)".to_string()
    } else {
        text.trim().to_string()
    }
}

/// Ask the model for the location prompt. `None` when the model is unreachable
/// or returns nothing usable.
pub(crate) async fn compose_scene_art(
    client: &dyn Backend,
    input: &SceneArtInput,
) -> Option<SceneArt> {
    let system = render_prompt(
        PromptId::VisualSceneArtistSystem,
        json!({"guide": input.guide}),
    )
    .ok()?;
    let user = render_prompt(
        PromptId::VisualSceneArtistUser,
        json!({
            "location": none_if_empty(&input.location),
            "time": none_if_empty(&input.time),
            "phase": input.phase,
            "mood": none_if_empty(&input.mood),
            "visible_items": none_if_empty(&input.visible_items),
            "hidden_truth": none_if_empty(&input.hidden_truth),
            "hidden_events": none_if_empty(&input.hidden_events),
            "hidden_items": none_if_empty(&input.hidden_items),
            "features": none_if_empty(&input.features),
            "story": none_if_empty(&input.story),
        }),
    )
    .ok()?;
    let messages = json!([
        {"role": "system", "content": system},
        {"role": "user", "content": user},
    ]);
    let reply = tokio::time::timeout(
        MODEL_TIMEOUT,
        client.chat_json(&messages, Some(true), Role::Compact.as_str()),
    )
    .await
    .map_err(|_| tracing::warn!("scene artist call timed out"))
    .ok()?
    .map_err(|error| tracing::warn!(%error, "scene artist call failed"))
    .ok()?;
    SceneArt::sanitized(
        reply.get("prompt").and_then(Value::as_str)?,
        reply
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
}

#[derive(Clone, Debug, Default)]
pub(crate) struct StageInput {
    pub scene: String,
    pub time: String,
    pub mood: String,
    pub narration: String,
    pub characters: String,
    pub previous: String,
}

/// One line of the director's cast list.
pub(crate) fn cast_line(id: &str, description: &str, sprites: &[DialogSprite]) -> String {
    let outfits = if sprites.is_empty() {
        "none yet".to_string()
    } else {
        sprites
            .iter()
            .map(|sprite| {
                if sprite.label.is_empty() {
                    sprite.id.clone()
                } else {
                    format!("{} (\"{}\")", sprite.id, sprite.label)
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!("- {id}: {description}; sprites: {outfits}")
}

/// Ask the model to arrange the stage. `None` when the call fails or names no
/// usable character, so the caller falls back to the default layout.
pub(crate) async fn direct_stage(
    client: &dyn Backend,
    input: &StageInput,
    allowed: &[LayoutActor],
) -> Option<Direction> {
    let system = render_prompt(PromptId::VisualStageDirectorSystem, json!({})).ok()?;
    let user = render_prompt(
        PromptId::VisualStageDirectorUser,
        json!({
            "scene": none_if_empty(&input.scene),
            "time": none_if_empty(&input.time),
            "mood": none_if_empty(&input.mood),
            "narration": none_if_empty(&input.narration),
            "characters": none_if_empty(&input.characters),
            "previous": none_if_empty(&input.previous),
        }),
    )
    .ok()?;
    let messages = json!([
        {"role": "system", "content": system},
        {"role": "user", "content": user},
    ]);
    let reply: Map<String, Value> = tokio::time::timeout(
        MODEL_TIMEOUT,
        client.chat_json(&messages, Some(true), Role::Compact.as_str()),
    )
    .await
    .map_err(|_| tracing::warn!("stage director call timed out"))
    .ok()?
    .map_err(|error| tracing::warn!(%error, "stage director call failed"))
    .ok()?;
    let direction = layout::parse_direction(&reply, allowed);
    (!direction.actors.is_empty()).then_some(direction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use gml_llm::{BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput};
    use std::sync::Mutex;

    struct Scripted {
        reply: Mutex<Result<Map<String, Value>, String>>,
        seen: Mutex<Vec<Value>>,
    }

    impl Scripted {
        fn replying(value: Value) -> Self {
            Self {
                reply: Mutex::new(Ok(value.as_object().cloned().unwrap_or_default())),
                seen: Mutex::new(Vec::new()),
            }
        }

        fn failing() -> Self {
            Self {
                reply: Mutex::new(Err("offline".to_string())),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl Backend for Scripted {
        fn model(&self) -> String {
            "scripted".to_string()
        }

        fn set_model(&self, _model: &str) {}

        async fn list_models(&self) -> Vec<Value> {
            Vec::new()
        }

        async fn chat(
            &self,
            _messages: &Value,
            _tools: Option<&Value>,
            _think: Option<bool>,
            _role: &str,
        ) -> Result<ChatOutput, BackendError> {
            Err(BackendError::new("unused"))
        }

        async fn chat_json(
            &self,
            messages: &Value,
            _think: Option<bool>,
            _role: &str,
        ) -> Result<Map<String, Value>, BackendError> {
            self.seen.lock().unwrap().push(messages.clone());
            self.reply
                .lock()
                .unwrap()
                .clone()
                .map_err(BackendError::new)
        }

        async fn summarize(&self, _text: &str, _nouns: &[String]) -> Result<String, BackendError> {
            Err(BackendError::new("unused"))
        }

        async fn chat_stream(
            &self,
            _messages: &Value,
            _tools: Option<&Value>,
            _think: Option<bool>,
            _role: &str,
            _sink: &mut (dyn DeltaSink + Send),
        ) -> Result<ChatStreamOutput, BackendError> {
            Err(BackendError::new("unused"))
        }

        async fn chat_json_stream(
            &self,
            _messages: &Value,
            _think: Option<bool>,
            _role: &str,
            _sink: &mut (dyn DeltaSink + Send),
        ) -> Result<JsonStreamOutput, BackendError> {
            Err(BackendError::new("unused"))
        }
    }

    fn art_input() -> SceneArtInput {
        SceneArtInput {
            location: "Old Mill".into(),
            time: "Day 3, 21:10".into(),
            phase: "night".into(),
            hidden_truth: "The miller hid an iron key under the third step.".into(),
            guide: image_guide("flux-2-klein-4b").into(),
            ..SceneArtInput::default()
        }
    }

    #[test]
    fn guides_follow_the_image_model_family() {
        assert!(image_guide("redqw21UNLOCKEDV2_fp8.safetensors").starts_with("A natural-language"));
        assert!(image_guide("WAI-Illustrious-v14.safetensors").starts_with("A Stable Diffusion"));
        assert!(image_guide("").starts_with("A natural-language"));
    }

    #[tokio::test]
    async fn scene_artist_gets_hidden_truths_and_returns_a_people_free_prompt() {
        let backend = Scripted::replying(json!({
            "prompt": "A detailed digital painting of a moonlit watermill interior, a rusted iron key half hidden under the third wooden step.",
            "notes": "iron key under the step"
        }));
        let art = compose_scene_art(&backend, &art_input()).await.unwrap();
        assert!(art.prompt.contains("iron key"));
        assert!(art.prompt.ends_with(NO_PEOPLE));
        assert_eq!(art.notes, "iron key under the step");

        let sent = backend.seen.lock().unwrap()[0].to_string();
        assert!(sent.contains("The miller hid an iron key under the third step."));
        assert!(sent.contains("Hidden or unseen objects here: (none)"));
        assert!(sent.contains("A natural-language image model"));
    }

    #[tokio::test]
    async fn unusable_scene_artist_replies_fall_back() {
        assert!(compose_scene_art(&Scripted::failing(), &art_input())
            .await
            .is_none());
        assert!(compose_scene_art(
            &Scripted::replying(json!({"prompt": "too short"})),
            &art_input()
        )
        .await
        .is_none());
        assert!(
            compose_scene_art(&Scripted::replying(json!({"nothing": 1})), &art_input())
                .await
                .is_none()
        );
        let long = Scripted::replying(json!({"prompt": "word ".repeat(600)}));
        let art = compose_scene_art(&long, &art_input()).await.unwrap();
        assert!(art.prompt.chars().count() <= MAX_ART_PROMPT_CHARS);
        assert!(art.prompt.ends_with(NO_PEOPLE));
    }

    fn cast() -> Vec<LayoutActor> {
        vec![
            LayoutActor {
                id: "player".into(),
                sprites: vec!["base".into()],
            },
            LayoutActor {
                id: "mira".into(),
                sprites: vec!["base".into(), "armor".into()],
            },
        ]
    }

    #[tokio::test]
    async fn stage_director_reply_becomes_a_validated_direction() {
        let backend = Scripted::replying(json!({
            "actors": [
                {"id": "player", "sprite": "base", "x": 0.3, "y": 0.92, "facing": "right"},
                {"id": "mira", "sprite": "armor", "x": 0.7, "y": 0.88, "facing": "left"}
            ],
            "new_sprite": null,
            "note": "They face each other."
        }));
        let input = StageInput {
            scene: "Old Mill".into(),
            narration: "Mira draws her sword.".into(),
            characters: cast_line("mira", "Mira, ranger", &[]),
            ..StageInput::default()
        };
        let direction = direct_stage(&backend, &input, &cast()).await.unwrap();
        assert_eq!(direction.actors.len(), 2);
        assert_eq!(direction.actors[1].sprite, "armor");
        assert!(direction.actors[1].flip);
        assert!(direction.outfit.is_none());
        let sent = backend.seen.lock().unwrap()[0].to_string();
        assert!(sent.contains("- mira: Mira, ranger; sprites: none yet"));
        assert!(sent.contains("Mira draws her sword."));
    }

    #[tokio::test]
    async fn a_director_without_usable_actors_defers_to_the_default_layout() {
        let silent = Scripted::replying(json!({"actors": [{"id": "ghost"}]}));
        assert!(direct_stage(&silent, &StageInput::default(), &cast())
            .await
            .is_none());
        assert!(
            direct_stage(&Scripted::failing(), &StageInput::default(), &cast())
                .await
                .is_none()
        );
    }

    #[test]
    fn cast_lines_list_outfits_with_their_labels() {
        let sprite = |id: &str, label: &str| DialogSprite {
            id: id.into(),
            label: label.into(),
            ..DialogSprite::default()
        };
        assert_eq!(
            cast_line(
                "mira",
                "ranger",
                &[sprite("base", "Everyday"), sprite("armor", "")]
            ),
            "- mira: ranger; sprites: base (\"Everyday\"), armor"
        );
    }
}
