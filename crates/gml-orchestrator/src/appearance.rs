//! Keeping the recorded look of a character true as time passes.
//!
//! The game master writes `current_appearance` when the fiction changes how
//! someone looks (new clothes, a wound, soaked, soot). Nothing in the fiction
//! undoes that by itself, so the engine remembers when each look was written and
//! when it should be looked at again, and puts one reminder into the first tool
//! result after that time has passed. The fiction stays the game master's: the
//! reminder only asks whether the temporary part has faded.

use gml_prompts::{render_prompt, PromptId};
use gml_types::ToolExecutionResult;
use serde_json::{json, Value};

use crate::session::{AppearanceMark, PortraitReference, Session};

/// Hours until a recorded look is reviewed when the game master gave no number.
const DEFAULT_REVIEW_HOURS: i64 = 24;
/// The longest review interval accepted (30 in-game days).
const MAX_REVIEW_HOURS: i64 = 720;
const PLAYER_KEY: &str = "player";

const HIT_POINT_REMINDER: &str = "A change in hit points usually shows on the body: if it left or closed a visible wound (blood, a bandage, torn or burned clothes, a limp), also record it now in current_appearance with appearance_review_hours; if nothing shows, leave the look as it is. Never mention this check to the player.";

/// The nudge for an update that moved hit points without touching how the
/// character looks, which is where a wound most often goes unrecorded.
pub(crate) fn hit_point_reminder(updated: &[String]) -> Option<&'static str> {
    let changed = |name: &str| updated.iter().any(|field| field == name);
    (changed("hp") && !changed("current_appearance")).then_some(HIT_POINT_REMINDER)
}

fn review_hours(args: &Value) -> i64 {
    let given = args.get("appearance_review_hours");
    let hours = given
        .and_then(Value::as_i64)
        .or_else(|| {
            given
                .and_then(Value::as_f64)
                .map(|hours| hours.round() as i64)
        })
        .unwrap_or(DEFAULT_REVIEW_HOURS);
    hours.clamp(0, MAX_REVIEW_HOURS)
}

/// Remember when a look was written. `updated` lists the card fields the update
/// really changed; only the look (appearance, visible condition) is tracked.
pub(crate) fn note_update(
    session: &mut Session,
    key: &str,
    args: &Value,
    updated: &[String],
    reference: PortraitReference,
) {
    if !updated
        .iter()
        .any(|field| field == "current_appearance" || field == "condition")
    {
        if updated.iter().any(|field| {
            matches!(
                field.as_str(),
                "physical_type"
                    | "equipment"
                    | "equipment_slots"
                    | "age"
                    | "distinctive_features"
                    | "distinctive_features_add"
                    | "distinctive_features_remove"
            )
        }) {
            session
                .appearance_marks
                .entry(key.to_string())
                .or_default()
                .portrait_reference = reference;
        }
        return;
    }
    let now = session.world.time.absolute_minutes;
    let hours = review_hours(args);
    session.appearance_marks.insert(
        key.to_string(),
        AppearanceMark {
            set_at: now,
            review_at: if hours == 0 { 0 } else { now + hours * 60 },
            portrait_reference: reference,
        },
    );
}

fn age_text(minutes: i64) -> String {
    let hours = (minutes / 60).max(1);
    if hours >= 48 {
        format!("{} days", hours / 24)
    } else if hours == 1 {
        "1 hour".to_string()
    } else {
        format!("{hours} hours")
    }
}

/// The recorded look of one character as the reminder quotes it.
fn recorded_look(session: &Session, key: &str) -> Option<(String, String)> {
    let world = &session.world;
    let (label, appearance, condition) = if key == PLAYER_KEY {
        let pc = &world.player_character;
        (
            if pc.name.trim().is_empty() {
                "player character".to_string()
            } else {
                pc.name.clone()
            },
            pc.current_appearance.clone(),
            pc.condition.clone(),
        )
    } else {
        let npc = world.npcs.get(key)?;
        (
            if npc.public_label.trim().is_empty() {
                npc.name.clone()
            } else {
                npc.public_label.clone()
            },
            npc.current_appearance.clone(),
            npc.condition.clone(),
        )
    };
    let mut look = String::new();
    if !appearance.trim().is_empty() {
        look.push_str(&format!("appearance \"{}\"", appearance.trim()));
    }
    if !condition.trim().is_empty() {
        if !look.is_empty() {
            look.push_str("; ");
        }
        look.push_str(&format!("condition \"{}\"", condition.trim()));
    }
    (!look.is_empty()).then(|| (format!("{label} ({key})"), look))
}

fn present(session: &Session, key: &str) -> bool {
    key == PLAYER_KEY || session.world.scene.present_npcs.contains(key)
}

/// The reminder for every present character whose review time has come, each
/// asked about once. `None` when nothing is due.
pub(crate) fn due_reminder(session: &mut Session) -> Option<String> {
    let now = session.world.time.absolute_minutes;
    let due: Vec<String> = session
        .appearance_marks
        .iter()
        .filter(|(key, mark)| mark.review_at > 0 && mark.review_at <= now && present(session, key))
        .map(|(key, _)| key.clone())
        .collect();
    let mut lines = Vec::new();
    for key in due {
        let Some(mark) = session.appearance_marks.get_mut(&key) else {
            continue;
        };
        mark.review_at = 0;
        let age = age_text(now - mark.set_at);
        if let Some((who, look)) = recorded_look(session, &key) {
            lines.push(format!("- {who}: {look}, recorded {age} ago"));
        }
    }
    if lines.is_empty() {
        return None;
    }
    render_prompt(
        PromptId::OrchestratorAppearanceCheck,
        json!({"lines": lines.join("\n")}),
    )
    .ok()
}

/// The result with the reminder as its own paragraph on the model channel.
pub(crate) fn with_reminder(
    result: ToolExecutionResult,
    reminder: Option<String>,
) -> ToolExecutionResult {
    match reminder {
        Some(text) => {
            let model = format!("{}\n\n{}", result.model.trim_end(), text.trim_end());
            ToolExecutionResult::with_terminal(result.full, model, result.terminal)
        }
        None => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_hours_default_clamp_and_zero_means_lasting() {
        assert_eq!(review_hours(&json!({})), DEFAULT_REVIEW_HOURS);
        assert_eq!(review_hours(&json!({"appearance_review_hours": 6})), 6);
        assert_eq!(review_hours(&json!({"appearance_review_hours": 6.4})), 6);
        assert_eq!(review_hours(&json!({"appearance_review_hours": 0})), 0);
        assert_eq!(review_hours(&json!({"appearance_review_hours": -5})), 0);
        assert_eq!(
            review_hours(&json!({"appearance_review_hours": 100000})),
            MAX_REVIEW_HOURS
        );
        assert_eq!(
            review_hours(&json!({"appearance_review_hours": "soon"})),
            DEFAULT_REVIEW_HOURS
        );
    }

    #[test]
    fn hit_point_changes_without_a_look_change_ask_about_wounds() {
        let updated = |fields: &[&str]| fields.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        assert!(hit_point_reminder(&updated(&["hp"])).is_some());
        assert!(hit_point_reminder(&updated(&["hp", "condition"])).is_some());
        assert!(hit_point_reminder(&updated(&["hp", "current_appearance"])).is_none());
        assert!(hit_point_reminder(&updated(&["speed"])).is_none());
        assert!(hit_point_reminder(&[]).is_none());
    }

    #[test]
    fn ages_read_as_hours_then_days() {
        assert_eq!(age_text(10), "1 hour");
        assert_eq!(age_text(60), "1 hour");
        assert_eq!(age_text(9 * 60), "9 hours");
        assert_eq!(age_text(47 * 60), "47 hours");
        assert_eq!(age_text(72 * 60), "3 days");
    }
}
