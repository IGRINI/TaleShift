//! Text-to-image prompts for location art and the facts a picture of a
//! character is built from.

use gml_world::{Npc, PlayerCharacter, World};

pub(crate) const LOCATION_WIDTH: u32 = 1024;
pub(crate) const LOCATION_HEIGHT: u32 = 576;
pub(crate) const PORTRAIT_WIDTH: u32 = 768;
pub(crate) const PORTRAIT_HEIGHT: u32 = 1152;

const NO_CLUTTER: &str =
    "No text, captions, interface, frame, collage, extra characters, or watermark.";

/// What a picture of one character has to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CharacterLook {
    pub id: String,
    pub name: String,
    pub role: String,
    pub age: String,
    pub physical_type: String,
    pub distinctive_features: String,
    pub current_appearance: String,
    pub condition: String,
}

impl CharacterLook {
    pub(crate) fn from_player(id: &str, player: &PlayerCharacter) -> Self {
        Self {
            id: id.to_string(),
            name: player.name.clone(),
            role: player.class_role.clone(),
            age: player.age.clone(),
            physical_type: player.physical_type.clone(),
            distinctive_features: player.distinctive_features.clone(),
            current_appearance: player.current_appearance.clone(),
            condition: player.condition.clone(),
        }
    }

    pub(crate) fn from_npc(npc: &Npc) -> Self {
        Self {
            id: npc.npc_id.clone(),
            name: npc.name.clone(),
            role: npc.role.clone(),
            age: npc.age.clone(),
            physical_type: npc.physical_type.clone(),
            distinctive_features: npc.distinctive_features.clone(),
            current_appearance: npc.current_appearance.clone(),
            condition: npc.condition.clone(),
        }
    }

    /// What a picture of the character shows and a later change can be told by:
    /// the current appearance, the visible condition and the lasting marks. Case
    /// and spacing do not count as a change.
    pub(crate) fn signature(&self) -> String {
        [
            &self.current_appearance,
            &self.condition,
            &self.distinctive_features,
        ]
        .iter()
        .map(|part| {
            part.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        })
        .collect::<Vec<_>>()
        .join(" | ")
    }

    fn identity(&self) -> String {
        join_fields(&[
            ("Name", &self.name),
            ("Role", &self.role),
            ("Age", &self.age),
            ("Physical appearance", &self.physical_type),
            ("Distinctive features", &self.distinctive_features),
        ])
    }

    /// A portrait drawn from the description alone.
    pub(crate) fn portrait_prompt(&self, context: &str) -> String {
        super::super::character_visual_prompt(
            &self.name,
            &self.role,
            &self.age,
            &self.physical_type,
            &self.distinctive_features,
            &self.current_appearance,
            &self.condition,
            context,
        )
    }

    /// A picture of the character as the player sees them while looking them
    /// over: the view asked for, the recorded look and the details the game
    /// master saw. `view` and `details` are visible facts only.
    pub(crate) fn illustration_prompt(&self, view: &str, details: &str, context: &str) -> String {
        let view = if view.trim().is_empty() {
            "full body, head to toe"
        } else {
            view.trim()
        };
        bounded(format!(
            "Illustration of one fictional character as the player sees them. View: {}. Natural \
             pose, expressive face, coherent costume and lighting, a simple background that fits \
             the setting. {} {} {} {} {NO_CLUTTER}",
            view.trim_end_matches('.'),
            self.identity(),
            join_fields(&[
                ("Current appearance", &self.current_appearance),
                ("Visible condition", &self.condition),
            ]),
            join_fields(&[("Visible right now", details)]),
            join_fields(&[("Context", context)]),
        ))
    }

    /// The portrait drawn again as an edit of an earlier picture of the same
    /// character: the face stays, the current look changes. The text carries the
    /// whole description too, so a model that cannot take a reference still draws
    /// the right person.
    pub(crate) fn portrait_update_prompt(&self, context: &str) -> String {
        bounded(format!(
            "Edit <image1>: draw this same character again with their current look. Keep the face, \
             hair, skin tone, body type and art style of <image1> identical, with the same vertical \
             2:3 portrait framing and a simple unobtrusive background; change only what the \
             description below says, and make those changes clearly visible. {} {} {} {NO_CLUTTER}",
            self.identity(),
            join_fields(&[
                ("Current appearance", &self.current_appearance),
                ("Visible condition", &self.condition),
            ]),
            join_fields(&[("Context", context)]),
        ))
    }
}

fn join_fields(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(label, value)| format!("{label}: {}.", value.trim().trim_end_matches('.')))
        .collect::<Vec<_>>()
        .join(" ")
}

fn bounded(prompt: String) -> String {
    super::super::bounded_visual_prompt(prompt)
}

/// A picture prompt turned into an edit of an earlier picture of the character
/// (their portrait), which keeps the face. Pictures drawn without that reference
/// use the prompt as it is.
pub(crate) fn as_edit_of_portrait(prompt: &str) -> String {
    bounded(format!(
        "Edit <image1>: draw this same character in the view described below. Keep the face, \
         hair, skin tone, body type and art style of <image1> identical. {prompt}"
    ))
}

/// The art style the player chose, put in front of a prompt. Models that read
/// comma-separated tags (SDXL finetunes) get it as one more tag, the others as a
/// labelled sentence. A prompt without text or a style without text is returned
/// as it is.
pub(crate) fn with_style(style: &str, prompt: &str, tag_model: bool) -> String {
    let style = style.trim().trim_end_matches(['.', ',', ';']).trim_end();
    let prompt = prompt.trim();
    if style.is_empty() || prompt.is_empty() {
        return prompt.to_string();
    }
    if tag_model {
        format!("{style}, {prompt}")
    } else {
        format!("Art style: {style}. {prompt}")
    }
}

/// Time of day as the picture needs to see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimePhase {
    Dawn,
    Day,
    Dusk,
    Night,
}

impl TimePhase {
    pub(crate) fn of(world: &World) -> Self {
        let time = &world.time;
        let day = (time.minutes_per_hour.max(1) * time.hours_per_day.max(1)) as f64;
        let minute = (time.absolute_minutes.max(0) as f64) % day;
        Self::at_fraction(minute / day)
    }

    pub(crate) fn at_fraction(fraction: f64) -> Self {
        match fraction {
            f if f < 0.21 => Self::Night,
            f if f < 0.33 => Self::Dawn,
            f if f < 0.70 => Self::Day,
            f if f < 0.83 => Self::Dusk,
            _ => Self::Night,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Dawn => "dawn",
            Self::Day => "day",
            Self::Dusk => "dusk",
            Self::Night => "night",
        }
    }

    pub(crate) fn lighting(self) -> &'static str {
        match self {
            Self::Dawn => "early morning, soft golden dawn light, long gentle shadows, cool haze",
            Self::Day => "daytime, bright natural light, clear shadows",
            Self::Dusk => "evening, warm low sunset light, deepening blue shadows",
            Self::Night => "night, dim moonlight and warm artificial light sources, deep shadows",
        }
    }
}

fn scene_prompt(
    title: &str,
    description: &str,
    mood: &str,
    story: &str,
    items: &str,
    phase: TimePhase,
) -> String {
    bounded(format!(
        "Location background, cinematic horizontal 16:9 composition, wide establishing view of \
         the empty place, strong atmosphere, coherent architecture and lighting, environmental \
         storytelling. {} {} {} {} No people, no characters, no text, captions, interface, \
         frame, collage, or watermark.",
        join_fields(&[("Location", title), ("Description", description)]),
        join_fields(&[("Time of day", phase.lighting())]),
        join_fields(&[("Mood", mood), ("Story", story)]),
        join_fields(&[("Objects in view", items)]),
    ))
}

/// Everything visual that is known about the place without asking a model.
pub(crate) fn location_prompt(world: &World, phase: TimePhase) -> String {
    let scene = &world.scene;
    let items = scene
        .visible_items()
        .iter()
        .map(|item| {
            if item.details.trim().is_empty() {
                item.name.clone()
            } else {
                format!("{} ({})", item.name, item.details.trim())
            }
        })
        .take(6)
        .collect::<Vec<_>>()
        .join("; ");
    scene_prompt(
        &scene.title,
        &scene.description,
        &scene.tension,
        &world.story_title,
        &items,
        phase,
    )
}

/// A prompt for a place the player is not standing in, from its name and
/// description alone.
pub(crate) fn place_prompt(name: &str, description: &str, phase: TimePhase) -> String {
    scene_prompt(name, description, "", "", "", phase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mira() -> CharacterLook {
        CharacterLook {
            id: "mira".into(),
            name: "Mira".into(),
            role: "ranger".into(),
            age: "29".into(),
            physical_type: "lean, tanned".into(),
            distinctive_features: "scar over the left brow".into(),
            current_appearance: "green hooded cloak".into(),
            condition: String::new(),
        }
    }

    #[test]
    fn the_signature_follows_what_is_visible_and_ignores_wording_noise() {
        let dry = mira();
        let mut reworded = mira();
        reworded.current_appearance = "  Green   hooded CLOAK ".into();
        assert_eq!(dry.signature(), reworded.signature());

        for change in [
            |look: &mut CharacterLook| look.current_appearance = "soaked green cloak".into(),
            |look: &mut CharacterLook| look.condition = "bleeding from the left arm".into(),
            |look: &mut CharacterLook| look.distinctive_features += ", pale scar on the arm",
        ] {
            let mut changed = mira();
            change(&mut changed);
            assert_ne!(dry.signature(), changed.signature());
        }

        let mut renamed = mira();
        renamed.role = "captain".into();
        renamed.age = "30".into();
        assert_eq!(
            dry.signature(),
            renamed.signature(),
            "identity facts do not redraw a portrait"
        );
    }

    #[test]
    fn an_updated_portrait_is_an_edit_that_still_describes_the_whole_character() {
        let mut look = mira();
        look.current_appearance = "soaked through, hair plastered to the face".into();
        look.condition = "shivering".into();
        let prompt = look.portrait_update_prompt("Frontier tale");
        assert!(prompt.starts_with("Edit <image1>:"));
        assert!(prompt.contains("Name: Mira."));
        assert!(prompt.contains("Current appearance: soaked through, hair plastered to the face."));
        assert!(prompt.contains("Visible condition: shivering."));
        assert!(prompt.contains("Distinctive features: scar over the left brow."));
        assert!(prompt.chars().count() <= 1_000);

        look.physical_type = "tall ".repeat(400);
        assert!(look.portrait_update_prompt("x").chars().count() <= 1_000);
    }

    #[test]
    fn an_illustration_shows_the_view_asked_for_and_only_visible_facts() {
        let mut look = mira();
        look.condition = "shivering".into();
        let prompt = look.illustration_prompt(
            "face close-up.",
            "a smudge of soot on the cheek",
            "Frontier tale",
        );
        assert!(prompt.starts_with("Illustration of one fictional character"));
        assert!(prompt.contains("View: face close-up."));
        assert!(prompt.contains("Current appearance: green hooded cloak."));
        assert!(prompt.contains("Visible condition: shivering."));
        assert!(prompt.contains("Visible right now: a smudge of soot on the cheek."));
        assert!(prompt.ends_with("watermark."));

        let default_view = look.illustration_prompt("  ", "", "");
        assert!(default_view.contains("View: full body, head to toe."));
        assert!(!default_view.contains("Visible right now"));
        assert!(
            look.illustration_prompt(&"tall ".repeat(300), &"x ".repeat(400), "")
                .chars()
                .count()
                <= 1_000
        );
    }

    #[test]
    fn an_edit_of_the_portrait_keeps_the_prompt_and_the_budget() {
        let plain = mira().illustration_prompt("full body", "", "");
        let edit = as_edit_of_portrait(&plain);
        assert!(edit.starts_with("Edit <image1>:"));
        assert!(edit.contains("Illustration of one fictional character"));
        assert!(as_edit_of_portrait(&"long ".repeat(400)).chars().count() <= 1_000);
    }

    #[test]
    fn the_style_leads_the_prompt_in_the_way_the_model_reads_it() {
        assert_eq!(
            with_style("anime, cel shading.", "A quiet tavern.", false),
            "Art style: anime, cel shading. A quiet tavern."
        );
        assert_eq!(
            with_style(" anime, cel shading ", " 1girl, tavern ", true),
            "anime, cel shading, 1girl, tavern"
        );
        assert_eq!(with_style("", "A quiet tavern.", false), "A quiet tavern.");
        assert_eq!(
            with_style("  ,", "A quiet tavern.", true),
            "A quiet tavern."
        );
        assert_eq!(with_style("anime", "  ", false), "");
    }

    #[test]
    fn a_place_prompt_keeps_the_empty_composition_and_the_light() {
        let prompt = place_prompt(
            "Old Mill",
            "A wheel groans over black water.",
            TimePhase::Night,
        );
        assert!(prompt.contains("Location: Old Mill."));
        assert!(prompt.contains("night, dim moonlight"));
        assert!(prompt.contains("No people, no characters"));
        assert!(!prompt.contains("Mood:"), "unknown fields are left out");
    }

    #[test]
    fn day_fraction_maps_to_a_phase() {
        assert_eq!(TimePhase::at_fraction(0.0), TimePhase::Night);
        assert_eq!(TimePhase::at_fraction(5.5 / 24.0), TimePhase::Dawn);
        assert_eq!(TimePhase::at_fraction(12.0 / 24.0), TimePhase::Day);
        assert_eq!(TimePhase::at_fraction(18.5 / 24.0), TimePhase::Dusk);
        assert_eq!(TimePhase::at_fraction(23.0 / 24.0), TimePhase::Night);
        assert_eq!(TimePhase::Dusk.as_str(), "dusk");
    }
}
