//! Text-to-image and reference-edit prompts for sprites and location art.
//!
//! Sprites follow the character-passport recipe of the artist tooling: a base
//! picture on a plain white background, outfits drawn as reference edits of the
//! base picture, background cut out afterwards. Edit prompts address the picture
//! to keep as `<image1>`.

use gml_world::{Npc, PlayerCharacter, World};

pub(crate) const SPRITE_WIDTH: u32 = 768;
pub(crate) const SPRITE_HEIGHT: u32 = 1344;
pub(crate) const LOCATION_WIDTH: u32 = 1024;
pub(crate) const LOCATION_HEIGHT: u32 = 576;

const SPRITE_FRAMING: &str = "the entire body visible from head to feet with a little empty space \
    around it, standing in a relaxed neutral pose, front view facing the viewer";
const SPRITE_BACKDROP: &str = "plain pure white background, even soft studio lighting, no floor, \
    no ground shadow, no scenery";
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

    fn identity(&self) -> String {
        join_fields(&[
            ("Name", &self.name),
            ("Role", &self.role),
            ("Age", &self.age),
            ("Physical appearance", &self.physical_type),
            ("Distinctive features", &self.distinctive_features),
        ])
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

/// A fresh full-body sprite drawn from the description alone.
pub(crate) fn base_sprite_prompt(look: &CharacterLook, outfit: &str, context: &str) -> String {
    bounded(format!(
        "Full-body character sprite for a visual novel, one fictional character, {SPRITE_FRAMING}, \
         {SPRITE_BACKDROP}, detailed polished digital illustration. Preserve the described identity. \
         {} {} {} {NO_CLUTTER}",
        look.identity(),
        join_fields(&[("Outfit and visible state", outfit), ("Condition", &look.condition)]),
        join_fields(&[("Context", context)]),
    ))
}

/// The same sprite, but anchored to an existing picture of the character (their
/// portrait) so the face and hair do not drift.
pub(crate) fn sprite_from_reference_prompt(look: &CharacterLook, outfit: &str) -> String {
    bounded(format!(
        "Edit <image1>: draw the same character as a full-body sprite for a visual novel, \
         {SPRITE_FRAMING}. Keep the face, hair, skin tone, body type and art style of <image1> \
         identical. {} {} {SPRITE_BACKDROP}. {NO_CLUTTER}",
        join_fields(&[
            ("Outfit and visible state", outfit),
            ("Condition", &look.condition)
        ]),
        join_fields(&[("Distinctive features", &look.distinctive_features)]),
    ))
}

/// A new outfit drawn as an edit of the character's base sprite. `instruction`
/// is the edit text the director wrote; without one a plain clothing change is
/// requested.
pub(crate) fn outfit_variant_prompt(outfit: &str, instruction: &str) -> String {
    let instruction = instruction.trim();
    let change = if instruction.is_empty() {
        format!(
            "Change only the clothing and accessories to: {}.",
            outfit.trim().trim_end_matches('.')
        )
    } else {
        instruction
            .strip_prefix("Edit <image1>:")
            .unwrap_or(instruction)
            .trim()
            .to_string()
    };
    bounded(format!(
        "Edit <image1>: {change} Keep the same character: identical face, hair, skin tone, body \
         proportions, pose, camera angle and art style of <image1>. Full body from head to feet, \
         {SPRITE_BACKDROP}. {NO_CLUTTER}"
    ))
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
        "Visual novel location background, cinematic horizontal 16:9 composition, wide establishing \
         view of the empty place with a clear open floor area in the lower middle, detailed polished \
         digital illustration, strong atmosphere, coherent architecture and lighting, environmental \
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

    fn look() -> CharacterLook {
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
    fn base_sprite_asks_for_a_cutout_friendly_full_body_on_white() {
        let prompt =
            base_sprite_prompt(&look(), "green hooded cloak, travel boots", "Frontier tale");
        assert!(prompt.contains("plain pure white background"));
        assert!(prompt.contains("head to feet"));
        assert!(prompt.contains("Name: Mira."));
        assert!(prompt.contains("Outfit and visible state: green hooded cloak, travel boots."));
        assert!(!prompt.contains("Condition:"), "empty fields are left out");
        assert!(prompt.contains("no floor, no ground shadow, no scenery"));
    }

    #[test]
    fn reference_prompts_address_the_picture_to_keep_as_image_one() {
        let from_portrait = sprite_from_reference_prompt(&look(), "green hooded cloak");
        assert!(from_portrait.starts_with("Edit <image1>:"));
        assert!(from_portrait.contains("identical"));

        let plain = outfit_variant_prompt("silver court gown", "");
        assert!(plain.starts_with(
            "Edit <image1>: Change only the clothing and accessories to: silver court gown."
        ));
        assert!(plain.contains("identical face, hair"));

        let directed =
            outfit_variant_prompt("ignored", "Edit <image1>: Dress her in a red riding coat.");
        assert!(directed
            .starts_with("Edit <image1>: Dress her in a red riding coat. Keep the same character"));
        assert_eq!(directed.matches("Edit <image1>:").count(), 1);
    }

    #[test]
    fn prompts_stay_within_the_provider_budget() {
        let mut long = look();
        long.physical_type = "tall ".repeat(400);
        assert!(
            base_sprite_prompt(&long, &"cloak ".repeat(300), "x")
                .chars()
                .count()
                <= 1_000
        );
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
