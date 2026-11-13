//! Where characters stand on a location picture.
//!
//! The stage director proposes positions; everything it says is validated and
//! clamped here, and a deterministic layout stands in when it is unavailable.
//! Coordinates are fractions of the background picture: `x` is the horizontal
//! centre of the sprite, `y` the line its feet touch and `scale` its height.

use gml_persistence::StageActor;
use serde_json::{Map, Value};

pub(crate) const MIN_X: f64 = 0.06;
pub(crate) const MAX_X: f64 = 0.94;
pub(crate) const MIN_Y: f64 = 0.62;
pub(crate) const MAX_Y: f64 = 0.97;
pub(crate) const MIN_SCALE: f64 = 0.25;
pub(crate) const MAX_SCALE: f64 = 0.95;
pub(crate) const MAX_ACTORS: usize = 8;
const DEFAULT_Y: f64 = 0.9;
const CLOSE_X: f64 = 0.08;
const CLOSE_Y: f64 = 0.05;

/// A character the layout may place, with the outfits drawn for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LayoutActor {
    pub id: String,
    pub sprites: Vec<String>,
}

/// A new outfit the director asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutfitRequest {
    pub character_id: String,
    pub label: String,
    pub outfit: String,
    pub instruction: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Direction {
    pub actors: Vec<StageActor>,
    pub outfit: Option<OutfitRequest>,
    pub note: String,
}

/// Sprite height for a figure whose feet are on line `y`: nearer is bigger.
pub(crate) fn perspective_scale(y: f64) -> f64 {
    let depth = ((y - MIN_Y) / (MAX_Y - MIN_Y)).clamp(0.0, 1.0);
    0.46 + depth * 0.40
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub(crate) fn place(
    id: &str,
    sprite: &str,
    x: f64,
    y: f64,
    scale: Option<f64>,
    flip: bool,
) -> StageActor {
    let y = y.clamp(MIN_Y, MAX_Y);
    StageActor {
        id: id.to_string(),
        sprite: sprite.to_string(),
        x: round3(x.clamp(MIN_X, MAX_X)),
        y: round3(y),
        scale: round3(
            scale
                .unwrap_or_else(|| perspective_scale(y))
                .clamp(MIN_SCALE, MAX_SCALE),
        ),
        flip,
    }
}

/// An even row of characters, the hero first, facing the middle of the stage.
pub(crate) fn default_layout(actors: &[LayoutActor]) -> Vec<StageActor> {
    let count = actors.len().min(MAX_ACTORS);
    actors
        .iter()
        .take(count)
        .enumerate()
        .map(|(index, actor)| {
            let x = if count == 1 {
                0.5
            } else {
                0.2 + 0.6 * index as f64 / (count - 1) as f64
            };
            let y = if count > 4 && index % 2 == 1 {
                0.8
            } else {
                DEFAULT_Y
            };
            let sprite = actor.sprites.first().map(String::as_str).unwrap_or("");
            place(&actor.id, sprite, x, y, None, x > 0.5)
        })
        .collect()
}

/// What to show for the characters present now: where the stored stage put
/// them (with a sprite that still exists), the default row for newcomers.
pub(crate) fn arrange(stored: &[StageActor], present: &[LayoutActor]) -> Vec<StageActor> {
    let defaults = default_layout(present);
    let mut shown: Vec<StageActor> = present
        .iter()
        .take(MAX_ACTORS)
        .enumerate()
        .map(
            |(index, actor)| match stored.iter().find(|kept| kept.id == actor.id) {
                Some(kept) => {
                    let mut kept = kept.clone();
                    if !actor.sprites.contains(&kept.sprite) {
                        kept.sprite = actor.sprites.first().cloned().unwrap_or_default();
                    }
                    kept
                }
                None => defaults[index].clone(),
            },
        )
        .collect();
    spread(&mut shown);
    shown
}

/// Nudge characters that would stand on top of each other.
pub(crate) fn spread(actors: &mut [StageActor]) {
    for index in 1..actors.len() {
        for _ in 0..actors.len() {
            let crowded = (0..index).any(|other| {
                (actors[other].x - actors[index].x).abs() < CLOSE_X
                    && (actors[other].y - actors[index].y).abs() < CLOSE_Y
            });
            if !crowded {
                break;
            }
            let moved = actors[index].x + CLOSE_X * 1.5;
            actors[index].x = round3(if moved > MAX_X {
                MIN_X + (moved - MAX_X)
            } else {
                moved
            });
        }
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

fn text(value: Option<&Value>, limit: usize) -> String {
    value
        .and_then(Value::as_str)
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|text| text.chars().take(limit).collect())
        .unwrap_or_default()
}

/// A short stable id for an outfit label that is not yet taken.
pub(crate) fn sprite_slug(label: &str, taken: &[String]) -> String {
    let mut slug = String::new();
    for ch in label.chars() {
        if ch.is_alphanumeric() {
            slug.extend(ch.to_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let mut slug: String = slug.trim_matches('-').chars().take(24).collect();
    if slug.is_empty() || slug == "base" {
        slug = "outfit".to_string();
    }
    let root = slug.clone();
    let mut counter = 2;
    while taken.iter().any(|id| *id == slug) {
        slug = format!("{root}-{counter}");
        counter += 1;
    }
    slug
}

/// Turn the director's JSON into a validated stage. Unknown characters and
/// sprites are dropped, numbers are clamped, and a reply without a usable actor
/// yields an empty `actors` list so the caller can fall back.
pub(crate) fn parse_direction(value: &Map<String, Value>, allowed: &[LayoutActor]) -> Direction {
    let mut actors: Vec<StageActor> = Vec::new();
    for entry in value
        .get("actors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let id = text(entry.get("id"), 80);
        let Some(known) = allowed.iter().find(|actor| actor.id == id) else {
            continue;
        };
        if actors.iter().any(|actor| actor.id == id) || actors.len() >= MAX_ACTORS {
            continue;
        }
        let wanted = text(entry.get("sprite"), 40).to_lowercase();
        let sprite = known
            .sprites
            .iter()
            .find(|candidate| candidate.to_lowercase() == wanted)
            .or_else(|| known.sprites.first())
            .cloned()
            .unwrap_or_default();
        let flip = match entry.get("facing").and_then(Value::as_str) {
            Some(direction) => direction.trim().eq_ignore_ascii_case("left"),
            None => entry.get("flip").and_then(Value::as_bool).unwrap_or(false),
        };
        let x = number(entry.get("x")).unwrap_or(0.5);
        let y = number(entry.get("y")).unwrap_or(DEFAULT_Y);
        let scale = number(entry.get("scale")).filter(|scale| *scale > 0.0);
        actors.push(place(&id, &sprite, x, y, scale, flip));
    }
    spread(&mut actors);

    let outfit = value
        .get("new_sprite")
        .or_else(|| value.get("new_outfit"))
        .and_then(Value::as_object)
        .and_then(|request| {
            let character_id = text(request.get("character_id"), 80);
            allowed.iter().find(|actor| actor.id == character_id)?;
            let label = text(request.get("label"), 40);
            let outfit = text(request.get("outfit"), 300);
            if label.is_empty() || outfit.is_empty() {
                return None;
            }
            Some(OutfitRequest {
                character_id,
                label,
                outfit,
                instruction: text(request.get("edit_instruction"), 600),
            })
        });

    Direction {
        actors,
        outfit,
        note: text(value.get("note"), 200),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            LayoutActor {
                id: "brann".into(),
                sprites: vec!["base".into()],
            },
        ]
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn perspective_makes_nearer_figures_bigger() {
        assert!(perspective_scale(0.95) > perspective_scale(0.7));
        assert!((perspective_scale(0.0) - 0.46).abs() < 1e-9);
        assert!((perspective_scale(2.0) - 0.86).abs() < 1e-9);
    }

    #[test]
    fn default_layout_is_an_even_row_facing_the_middle() {
        let single = default_layout(&cast()[..1]);
        assert_eq!((single[0].x, single[0].flip), (0.5, false));

        let row = default_layout(&cast());
        assert_eq!(
            row.iter()
                .map(|actor| actor.id.as_str())
                .collect::<Vec<_>>(),
            ["player", "mira", "brann"]
        );
        assert!(row[0].x < row[1].x && row[1].x < row[2].x);
        assert!(!row[0].flip && row[2].flip);
        assert!(row.iter().all(|actor| (MIN_X..=MAX_X).contains(&actor.x)));
        assert_eq!(row[1].sprite, "base");
    }

    #[test]
    fn arrange_keeps_stored_places_and_slots_newcomers_into_the_row() {
        let stored = vec![
            place("mira", "armor", 0.8, 0.85, None, true),
            place("gone", "base", 0.3, 0.9, None, false),
        ];
        let shown = arrange(&stored, &cast());
        assert_eq!(shown.len(), 3);
        let mira = shown.iter().find(|actor| actor.id == "mira").unwrap();
        assert_eq!(
            (mira.sprite.as_str(), mira.x, mira.y, mira.flip),
            ("armor", 0.8, 0.85, true)
        );
        assert!(shown.iter().all(|actor| actor.id != "gone"));
        assert!(shown.iter().any(|actor| actor.id == "player"));

        let stale = vec![place("mira", "deleted-outfit", 0.5, 0.9, None, false)];
        let shown = arrange(&stale, &cast());
        assert_eq!(
            shown
                .iter()
                .find(|actor| actor.id == "mira")
                .unwrap()
                .sprite,
            "base"
        );
        assert_eq!(arrange(&[], &[]).len(), 0);
    }

    #[test]
    fn a_crowd_is_staggered_in_depth() {
        let many: Vec<LayoutActor> = (0..6)
            .map(|index| LayoutActor {
                id: format!("n{index}"),
                sprites: vec!["base".into()],
            })
            .collect();
        let row = default_layout(&many);
        assert_eq!(row.len(), 6);
        assert!(row[1].y < row[0].y && row[3].y < row[2].y);
        assert!(row[1].scale < row[0].scale);
    }

    #[test]
    fn director_output_is_validated_and_clamped() {
        let direction = parse_direction(
            &object(json!({
                "actors": [
                    {"id": "mira", "sprite": "ARMOR", "x": 1.7, "y": "0.1", "facing": "left"},
                    {"id": "ghost", "x": 0.5},
                    {"id": "mira", "x": 0.2},
                    {"id": "brann", "sprite": "unknown", "x": 0.4, "y": 0.8, "scale": 9},
                    "nonsense"
                ],
                "note": "  Mira steps\nforward  "
            })),
            &cast(),
        );
        assert_eq!(direction.actors.len(), 2);
        let mira = &direction.actors[0];
        assert_eq!(
            (mira.sprite.as_str(), mira.x, mira.y, mira.flip),
            ("armor", MAX_X, MIN_Y, true)
        );
        let brann = &direction.actors[1];
        assert_eq!((brann.sprite.as_str(), brann.scale), ("base", MAX_SCALE));
        assert_eq!(direction.note, "Mira steps forward");
    }

    #[test]
    fn crowded_actors_are_moved_apart() {
        let direction = parse_direction(
            &object(json!({"actors": [
                {"id": "mira", "x": 0.5, "y": 0.9},
                {"id": "brann", "x": 0.52, "y": 0.9},
                {"id": "player", "x": 0.5, "y": 0.9}
            ]})),
            &cast(),
        );
        for (index, left) in direction.actors.iter().enumerate() {
            for right in &direction.actors[index + 1..] {
                assert!((left.x - right.x).abs() >= CLOSE_X || (left.y - right.y).abs() >= CLOSE_Y);
            }
        }
    }

    #[test]
    fn an_unusable_reply_yields_no_actors() {
        assert!(parse_direction(&object(json!({"actors": "none"})), &cast())
            .actors
            .is_empty());
        assert!(parse_direction(&Map::new(), &cast()).actors.is_empty());
    }

    #[test]
    fn outfit_requests_need_a_present_character_label_and_description() {
        let request =
            |value: Value| parse_direction(&object(json!({"new_sprite": value})), &cast()).outfit;
        let ok = request(json!({
            "character_id": "mira", "label": "Court gown", "outfit": "a silver gown",
            "edit_instruction": "Edit <image1>: put her in a silver gown."
        }))
        .unwrap();
        assert_eq!(
            (ok.character_id.as_str(), ok.label.as_str()),
            ("mira", "Court gown")
        );
        assert!(ok.instruction.starts_with("Edit <image1>:"));
        assert!(request(json!({"character_id": "ghost", "label": "x", "outfit": "y"})).is_none());
        assert!(request(json!({"character_id": "mira", "label": "", "outfit": "y"})).is_none());
        assert!(request(json!({"character_id": "mira", "label": "x"})).is_none());
    }

    #[test]
    fn sprite_slugs_are_short_and_unique() {
        let taken = vec!["base".to_string(), "court-gown".to_string()];
        assert_eq!(sprite_slug("Court Gown!", &taken), "court-gown-2");
        assert_eq!(sprite_slug("Base", &taken), "outfit");
        assert_eq!(sprite_slug("  ", &[]), "outfit");
        assert_eq!(sprite_slug("Плащ странника", &[]), "плащ-странника");
        assert!(sprite_slug(&"a".repeat(80), &[]).chars().count() <= 24);
    }
}
