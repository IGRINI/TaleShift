//! Text-to-image prompts for location art and the facts a picture of a
//! character is built from.

use gml_world::{Npc, PlayerCharacter, World};
use serde_json::{json, Value};

use super::references::Picture;

pub(crate) const NEUTRAL_VIEW: &str = "One full-body character reference, front view, entire head and both feet visible with space around them. Neutral standing pose and relaxed expression on a seamless pure white background with even studio lighting. Show the ordinary visible form with clean, dry clothing and hair.";
pub(crate) const BASE_IDENTITY: &str = "Use image 1 as the definitive reference for this character's face, body proportions and lasting features. Depict the requested appearance, action and surroundings.";
pub(crate) const CURRENT_IDENTITY: &str = "Edit the current scene in image 1, carrying forward its visible details. Image 2 is the definitive reference for the character's identity, facial features and body proportions. Apply the requested changes.";

pub(super) fn identity_instruction(count: usize) -> &'static str {
    if count > 1 {
        CURRENT_IDENTITY
    } else {
        BASE_IDENTITY
    }
}

pub(super) fn portrait_instruction(
    identity_references: usize,
    with_backdrop: bool,
) -> &'static str {
    match (identity_references > 1, with_backdrop) {
        (false, false) => BASE_IDENTITY,
        (true, false) => "Use image 1 for the character's current appearance and image 2 for their identity and proportions. Show the character in the described surroundings and lighting.",
        (false, true) => "Use image 1 for the character's identity and proportions. Place them in the location shown in image 2, matching its surroundings and lighting. Apply the requested appearance and pose.",
        (true, true) => "Use image 1 for the character's current appearance and image 2 for their identity and proportions. Place them in the location shown in image 3, matching its surroundings and lighting. Apply the requested appearance and pose.",
    }
}

pub(super) struct PortraitPlace<'a> {
    pub key: String,
    title: &'a str,
    description: &'a str,
}

impl<'a> PortraitPlace<'a> {
    pub fn of(world: &'a World, id: &str) -> Option<Self> {
        let scene = &world.scene;
        if id == crate::PLAYER_VISUAL_ID || scene.present_npcs.contains(id) {
            return Some(Self {
                key: crate::scene_visual_key(scene)?,
                title: &scene.title,
                description: &scene.description,
            });
        }
        let known = world
            .npc_whereabouts
            .get(id)
            .filter(|w| w.status == "known");
        let key = world
            .world_canon
            .actors
            .get(id)
            .and_then(|actor| actor.location.place())
            .or_else(|| {
                known
                    .map(|w| w.location_id.as_str())
                    .filter(|id| !id.is_empty())
            })
            .or_else(|| {
                known
                    .map(|w| w.location_name.as_str())
                    .filter(|name| !name.is_empty())
            })?;
        let place = world.world_canon.place(key);
        Some(Self {
            key: key.to_owned(),
            title: place
                .map(|p| p.name.as_str())
                .or_else(|| {
                    known
                        .map(|w| w.location_name.as_str())
                        .filter(|name| !name.is_empty())
                })
                .unwrap_or(key),
            description: place
                .map(|p| p.default_description.as_str())
                .unwrap_or_default(),
        })
    }
}

/// What a picture of one character has to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CharacterLook {
    pub id: String,
    pub name: String,
    pub pronouns: String,
    pub role: String,
    pub age: String,
    pub physical_type: String,
    pub distinctive_features: String,
    pub current_appearance: String,
    pub worn_equipment: serde_json::Value,
    pub condition: String,
}

impl CharacterLook {
    pub(crate) fn from_player(id: &str, player: &PlayerCharacter) -> Self {
        Self {
            id: id.to_string(),
            name: player.name.clone(),
            pronouns: player.pronouns.clone(),
            role: player.class_role.clone(),
            age: player.age.clone(),
            physical_type: player.physical_type.clone(),
            distinctive_features: player.distinctive_features.clone(),
            current_appearance: player.current_appearance.clone(),
            worn_equipment: player.worn_appearance(),
            condition: player.condition.clone(),
        }
    }

    pub(crate) fn from_npc(npc: &Npc) -> Self {
        Self {
            id: npc.npc_id.clone(),
            name: npc.name.clone(),
            pronouns: npc.pronouns.clone(),
            role: npc.role.clone(),
            age: npc.age.clone(),
            physical_type: npc.physical_type.clone(),
            distinctive_features: npc.distinctive_features.clone(),
            current_appearance: npc.current_appearance.clone(),
            worn_equipment: serde_json::json!(npc.equipment_slots),
            condition: npc.condition.clone(),
        }
    }

    /// What a picture of the character shows and a later change can be told by:
    /// the current appearance, the visible condition and the lasting marks. Case
    /// and spacing do not count as a change.
    pub(crate) fn signature(&self) -> String {
        let mut signature = [
            &self.current_appearance,
            &self.condition,
            &self.distinctive_features,
            &self.physical_type,
            &self.age,
        ]
        .iter()
        .map(|part| {
            part.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        })
        .collect::<Vec<_>>()
        .join(" | ");
        if self.worn_equipment.as_object().is_some_and(|items| !items.is_empty()) {
            signature.push_str(" | gear ");
            signature.push_str(&self.worn_equipment.to_string().to_lowercase());
        }
        signature
    }

    pub(super) fn card_fields(&self) -> serde_json::Value {
        portrait_source(
            &self.pronouns,
            &self.role,
            &self.age,
            &self.physical_type,
            &self.distinctive_features,
            &self.current_appearance,
            &self.worn_equipment,
        )
    }

    pub(crate) fn scene_prompt(&self, world: &World) -> String {
        let scene = self.scene_context(world);
        self.illustration_prompt(
            "Show the character in the scene, with natural posture and expression",
            "",
            &scene,
        )
    }

    pub(crate) fn scene_context(&self, world: &World) -> String {
        let lighting = TimePhase::of(world).lighting();
        let Some(place) = PortraitPlace::of(world, &self.id) else {
            return lighting.to_owned();
        };
        tags(&[
            place.title,
            &super::scene::description(world, &place.key, place.description),
            lighting,
        ])
    }

    pub(crate) fn illustration_prompt(&self, view: &str, details: &str, context: &str) -> String {
        let view = if view.trim().is_empty() {
            "full body, head to toe"
        } else {
            view.trim()
        };
        serde_json::json!({
            "view": view, "action": details, "surroundings": context,
            "character": self.card_fields(), "condition": self.condition,
        })
        .to_string()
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

pub(super) fn portrait_source(
    pronouns: &str,
    role: &str,
    age: &str,
    physical_type: &str,
    distinctive_features: &str,
    current_appearance: &str,
    worn_equipment: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "pronouns": pronouns, "role": role, "age": age, "physical_type": physical_type,
        "distinctive_features": distinctive_features, "current_appearance": current_appearance,
        "worn_equipment": worn_equipment,
    })
}

fn adult_portrait(card: &Value) -> bool {
    let field = |key: &str| card[key].as_str().unwrap_or_default();
    gml_world::age::is_adult(
        field("age"),
        &[
            field("role"),
            field("physical_type"),
            field("distinctive_features"),
            field("current_appearance"),
        ],
    )
}

pub(super) fn wardrobe_direction(picture: Picture, source: &str) -> Option<String> {
    if matches!(picture, Picture::Location | Picture::Handout(_)) {
        return None;
    }
    let source: Value = serde_json::from_str(source).ok()?;
    let subjects = match picture {
        Picture::BasePortrait if adult_portrait(&source) => "the main character".to_owned(),
        Picture::ScenePortrait | Picture::Illustration if adult_portrait(&source["character"]) => {
            "the main character".to_owned()
        }
        Picture::Moment => {
            let figures = source["cast"]
                .as_array()?
                .iter()
                .enumerate()
                .filter(|(_, row)| adult_portrait(&row["character"]["appearance"]))
                .map(|(i, _)| format!("Figure {}", i + 1))
                .collect::<Vec<_>>();
            if figures.is_empty() {
                return None;
            }
            figures.join(", ")
        }
        _ => return None,
    };
    Some(
        gml_prompts::render_prompt(
            gml_prompts::PromptId::VisualMode21Plus,
            json!({ "subjects": subjects }),
        )
        .expect("embedded wardrobe prompt"),
    )
}

pub(super) fn setting_context(world: &World) -> String {
    let lore = &world.world_canon.world_lore;
    let premise = if lore.public_premise.trim().is_empty() {
        &world.story_brief
    } else {
        &lore.public_premise
    };
    tags(&[
        &lore.genre,
        &lore
            .technologies
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", "),
        &premise.chars().take(400).collect::<String>(),
        &world.story_title,
    ])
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
    scene_prompt(
        &scene.title,
        &super::scene::description(world, &scene.location_id, &scene.description),
        &items,
        phase,
    )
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
            pronouns: "F".into(),
            role: "ranger".into(),
            age: "29".into(),
            physical_type: "lean, tanned".into(),
            distinctive_features: "scar over the left brow".into(),
            current_appearance: "green hooded cloak".into(),
            worn_equipment: serde_json::json!({}),
            condition: String::new(),
        }
    }

    #[test]
    fn wardrobe_uses_only_adult_character_cards_and_targets_numbered_figures() {
        let mut look = mira();
        let base = look.card_fields().to_string();
        assert!(wardrobe_direction(Picture::BasePortrait, &base).is_some());
        assert!(wardrobe_direction(Picture::Location, &base).is_none());
        for age in ["", "17 years", "unknown", "17-20"] {
            look.age = age.into();
            let prompt = look.illustration_prompt("full body", "age 25", "a stage");
            assert!(wardrobe_direction(Picture::ScenePortrait, &prompt).is_none());
            assert!(wardrobe_direction(Picture::Illustration, &prompt).is_none());
            assert!(
                wardrobe_direction(Picture::BasePortrait, &look.card_fields().to_string())
                    .is_none()
            );
        }
        let prompt = mira().illustration_prompt("full body", "", "");
        assert!(wardrobe_direction(Picture::ScenePortrait, &prompt).is_some());
        assert!(wardrobe_direction(Picture::Illustration, &prompt).is_some());
        let group = json!({"cast":[
            {"character":{"appearance":{"age":"15"}}},
            {"character":{"appearance":mira().card_fields()}},
            {"character":{"appearance":{"age":"adult", "physical_type":"childlike"}}},
            {"character":{"appearance":{"age":"18"}}},
            {"character":{"id":"creature"}}
        ]});
        let direction = wardrobe_direction(Picture::Moment, &group.to_string()).unwrap();
        assert!(direction.contains("Figure 2, Figure 4 only"));
        assert!(wardrobe_direction(Picture::Moment, r#"{"cast":[]}"#).is_none());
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
        assert_eq!(
            dry.signature(),
            renamed.signature(),
            "identity facts do not redraw a portrait"
        );
    }

    #[test]
    fn the_neutral_reference_uses_the_card_and_excludes_scene_conditions() {
        let mut look = mira();
        look.condition = "shivering".into();
        let source = look.card_fields();
        assert_eq!(source["pronouns"], "F");
        assert_eq!(source["current_appearance"], "green hooded cloak");
        assert!(source.get("condition").is_none());
        for detail in [
            "full-body",
            "both feet",
            "Neutral standing pose",
            "pure white background",
        ] {
            assert!(NEUTRAL_VIEW.contains(detail));
        }
    }

    #[test]
    fn an_illustration_puts_the_action_first_and_in_full() {
        let mut look = mira();
        look.condition = "shivering".into();
        let prompt = look.illustration_prompt(
            "face close-up.",
            "she squints against low sun, one hand shading her eyes, a smudge of soot on the cheek",
            "stone courtyard at dusk",
        );
        let source: serde_json::Value = serde_json::from_str(&prompt).unwrap();
        assert_eq!(source["view"], "face close-up.");
        assert_eq!(
            source["action"],
            "she squints against low sun, one hand shading her eyes, a smudge of soot on the cheek"
        );
        assert_eq!(source["surroundings"], "stone courtyard at dusk");
        assert_eq!(source["condition"], "shivering");
        assert_eq!(
            source["character"]["current_appearance"],
            "green hooded cloak"
        );

        let default_view = look.illustration_prompt("  ", "", "");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&default_view).unwrap()["view"],
            "full body, head to toe"
        );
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
