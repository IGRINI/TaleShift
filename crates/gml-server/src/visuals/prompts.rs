//! Text-to-image prompts for location art and the facts a picture of a
//! character is built from.

use gml_world::{Npc, PlayerCharacter, World};

pub(crate) const LOCATION_WIDTH: u32 = 1024;
pub(crate) const LOCATION_HEIGHT: u32 = 576;
pub(crate) const PORTRAIT_WIDTH: u32 = 768;
pub(crate) const PORTRAIT_HEIGHT: u32 = 1152;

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

    fn age_tag(&self) -> String {
        if self.age.trim().is_empty() {
            String::new()
        } else {
            format!("age {}", self.age.trim())
        }
    }

    /// A portrait drawn from the description alone: a short list of what is
    /// visible, nothing about the story.
    pub(crate) fn portrait_prompt(&self, _context: &str) -> String {
        portrait_tags(
            &self.role,
            &self.age,
            &self.physical_type,
            &self.distinctive_features,
            &self.current_appearance,
            &self.condition,
        )
    }

    /// A picture of the character as the player sees them while looking them
    /// over. The image model knows nothing of the game, so the action and the
    /// surroundings come first and in full, then the look in a few tags.
    pub(crate) fn illustration_prompt(&self, view: &str, details: &str, _context: &str) -> String {
        let view = if view.trim().is_empty() {
            "full body, head to toe"
        } else {
            view.trim()
        };
        bounded(tags(&[
            view,
            details,
            &self.age_tag(),
            &self.physical_type,
            &self.distinctive_features,
            &self.current_appearance,
            &self.condition,
        ]))
    }

    /// The portrait drawn again as an edit of an earlier picture of the same
    /// character: the face stays, the look changes. The tags carry the whole look
    /// too, so a model that cannot take a reference still draws the right person.
    pub(crate) fn portrait_update_prompt(&self, _context: &str) -> String {
        bounded(format!(
            "Edit <image1>: same face, hair and art style, new look, the change clearly visible. {}",
            tags(&[
                &self.current_appearance,
                &self.condition,
                &self.distinctive_features,
                &self.physical_type,
                &self.age_tag(),
            ])
        ))
    }
}

/// Non-empty parts joined as a tag list.
fn tags(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|part| part.trim().trim_end_matches(['.', ',', ';']).to_string())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The portrait tags of one character, from card fields.
pub(crate) fn portrait_tags(
    role: &str,
    age: &str,
    physical_type: &str,
    distinctive_features: &str,
    current_appearance: &str,
    condition: &str,
) -> String {
    let age = if age.trim().is_empty() {
        String::new()
    } else {
        format!("age {}", age.trim())
    };
    bounded(tags(&[
        "portrait of one character, waist-up",
        role,
        &age,
        physical_type,
        distinctive_features,
        current_appearance,
        condition,
        "plain simple background",
    ]))
}

fn bounded(prompt: String) -> String {
    super::super::bounded_visual_prompt(prompt)
}

/// A picture prompt turned into an edit of an earlier picture of the character
/// (their portrait), which keeps the face. Pictures drawn without that reference
/// use the prompt as it is.
pub(crate) fn as_edit_of_portrait(prompt: &str) -> String {
    bounded(format!(
        "Edit <image1>: same face, hair and art style. {prompt}"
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

fn scene_prompt(title: &str, description: &str, items: &str, phase: TimePhase) -> String {
    let description: String = description.chars().take(300).collect();
    bounded(tags(&[
        "wide establishing shot",
        title,
        &description,
        phase.lighting(),
        items,
        "empty scene, no people",
    ]))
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
        .join(", ");
    scene_prompt(&scene.title, &scene.description, &items, phase)
}

/// A prompt for a place the player is not standing in, from its name and
/// description alone.
pub(crate) fn place_prompt(name: &str, description: &str, phase: TimePhase) -> String {
    scene_prompt(name, description, "", phase)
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
    fn a_portrait_is_a_short_tag_list_without_story_or_names() {
        let mut look = mira();
        look.condition = "shivering".into();
        let prompt = look.portrait_prompt("Frontier tale");
        assert_eq!(
            prompt,
            "portrait of one character, waist-up, ranger, age 29, lean, tanned, \
             scar over the left brow, green hooded cloak, shivering, plain simple background"
        );
        assert!(!prompt.contains("Mira") && !prompt.contains("Frontier"));
        assert!(prompt.chars().count() <= 1_000);
    }

    #[test]
    fn an_updated_portrait_is_an_edit_that_leads_with_the_change() {
        let mut look = mira();
        look.current_appearance = "soaked through, hair plastered to the face".into();
        look.condition = "shivering".into();
        let prompt = look.portrait_update_prompt("Frontier tale");
        assert_eq!(
            prompt,
            "Edit <image1>: same face, hair and art style, new look, the change clearly \
             visible. soaked through, hair plastered to the face, shivering, \
             scar over the left brow, lean, tanned, age 29"
        );

        look.physical_type = "tall ".repeat(400);
        assert!(look.portrait_update_prompt("x").chars().count() <= 1_000);
    }

    #[test]
    fn an_illustration_puts_the_action_first_and_in_full() {
        let mut look = mira();
        look.condition = "shivering".into();
        let prompt = look.illustration_prompt(
            "face close-up.",
            "she squints against low sun, one hand shading her eyes, a smudge of soot on the cheek",
            "Frontier tale",
        );
        assert!(prompt.starts_with(
            "face close-up, she squints against low sun, one hand shading her eyes, \
             a smudge of soot on the cheek, age 29"
        ));
        assert!(prompt.ends_with("green hooded cloak, shivering"));
        assert!(!prompt.contains("Frontier"));

        let default_view = look.illustration_prompt("  ", "", "");
        assert!(default_view.starts_with("full body, head to toe, age 29"));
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
        assert!(edit.starts_with("Edit <image1>: same face, hair and art style. full body"));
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
    fn a_place_prompt_is_a_short_tag_list_with_the_light_and_nobody_in_it() {
        let prompt = place_prompt(
            "Old Mill",
            "A wheel groans over black water.",
            TimePhase::Night,
        );
        assert!(prompt.starts_with(
            "wide establishing shot, Old Mill, A wheel groans over black water, night, dim moonlight"
        ));
        assert!(prompt.ends_with("empty scene, no people"));
        assert!(!prompt.contains("Mood") && !prompt.contains("Story"));
        let long = place_prompt("Hall", &"word ".repeat(200), TimePhase::Day);
        assert!(long.chars().count() < 500);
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
