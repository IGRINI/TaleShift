//! Text-to-image prompts for location art and the facts a picture of a
//! character is built from.

use gml_world::{Npc, PlayerCharacter, World};

pub(crate) const LOCATION_WIDTH: u32 = 1024;
pub(crate) const LOCATION_HEIGHT: u32 = 576;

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
