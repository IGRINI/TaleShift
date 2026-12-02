//! Deciding when a location needs new art, and what the scene artist is told.

use gml_persistence::DialogVisualAssets;
use gml_world::{SceneItem, World};

use super::director::{image_guide, SceneArtInput};
use super::prompts::TimePhase;

const TRUTH_CHARS: usize = 1_200;
const EVENT_CHARS: usize = 220;
const BRIEF_CHARS: usize = 300;
const LIST_LIMIT: usize = 8;

/// Art is needed for a place that has none, and again when the player arrives
/// in a place at another time of day than its art was painted for. Art that
/// predates time-of-day tracking is kept.
pub(crate) fn needs_art(assets: &DialogVisualAssets, key: &str, phase: TimePhase) -> bool {
    if !assets.locations.contains_key(key) {
        return true;
    }
    let arrived = assets.last_location != key;
    let stale = assets
        .location_meta
        .get(key)
        .is_some_and(|meta| meta.variant.lines().next() != Some(phase.as_str()));
    arrived && stale
}

pub(super) fn description(world: &World, place: &str, baseline: &str) -> String {
    let mut environment = world.narrative_environment_at(place);
    let description = environment
        .remove("description")
        .unwrap_or_else(|| baseline.to_owned());
    std::iter::once(description)
        .chain(environment.into_values())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
}

pub(super) fn variant(world: &World, place: &str, phase: TimePhase) -> String {
    let details = world.narrative_environment_at(place);
    if details.is_empty() {
        return phase.as_str().into();
    }
    format!("{}\n{}", phase.as_str(), serde_json::json!(details))
}

pub(super) fn still_matches(world: &World, place: &str, requested: &str) -> bool {
    let desired = variant(world, place, TimePhase::of(world));
    if world.scene.location_id == place || world.world_canon.player_place_id == place {
        return desired == requested;
    }
    desired.split_once('\n').map(|(_, details)| details)
        == requested.split_once('\n').map(|(_, details)| details)
}

pub(super) fn changed_features(assets: &DialogVisualAssets, key: &str, variant: &str) -> bool {
    let recorded = assets
        .location_meta
        .get(key)
        .and_then(|meta| meta.variant.split_once('\n'))
        .map(|(_, details)| details);
    recorded != variant.split_once('\n').map(|(_, details)| details)
}

fn clip(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        flat
    } else {
        let head: String = flat.chars().take(limit.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    }
}

fn item_text(item: &SceneItem) -> String {
    let mut text = item.name.trim().to_string();
    if !item.details.trim().is_empty() {
        text.push_str(&format!(" ({})", clip(&item.details, 120)));
    }
    if !item.location.trim().is_empty() {
        text.push_str(&format!(" — {}", clip(&item.location, 80)));
    }
    text
}

/// What the scene artist may know: the visible scene, and the GM-only facts it
/// is allowed to turn into physical traces.
pub(crate) fn art_input(
    world: &World,
    phase: TimePhase,
    image_model: &str,
    style: &str,
) -> SceneArtInput {
    let scene = &world.scene;
    let canon = &world.world_canon;
    let place = (!canon.player_place_id.is_empty())
        .then(|| canon.place(&canon.player_place_id))
        .flatten();
    let features = place
        .map(|place| {
            place
                .features
                .iter()
                .cloned()
                .chain(
                    place
                        .state_flags
                        .iter()
                        .filter(|flag| flag.as_str() != "visited")
                        .cloned(),
                )
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let mut story = clip(&world.story_title, 120);
    if !world.story_brief.trim().is_empty() {
        story = format!("{story}. {}", clip(&world.story_brief, BRIEF_CHARS));
    }
    let mut input = SceneArtInput {
        location: clip(&format!("{}. {}", scene.title, scene.description), 700),
        time: format!("{}; {}", world.model_time_summary(), phase.lighting()),
        phase: phase.as_str().to_string(),
        mood: clip(
            &[scene.tension.as_str(), &scene.constraints.join("; ")]
                .iter()
                .filter(|part| !part.trim().is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("; "),
            300,
        ),
        visible_items: scene
            .visible_items()
            .iter()
            .take(LIST_LIMIT)
            .map(|item| item_text(item))
            .collect::<Vec<_>>()
            .join("; "),
        hidden_truth: clip(&world.canon, TRUTH_CHARS),
        hidden_events: world
            .hidden_events
            .iter()
            .take(6)
            .map(|event| clip(event, EVENT_CHARS))
            .collect::<Vec<_>>()
            .join("; "),
        hidden_items: scene
            .items
            .iter()
            .filter(|item| !item.visible)
            .take(LIST_LIMIT)
            .map(item_text)
            .collect::<Vec<_>>()
            .join("; "),
        features: clip(&features, 300),
        story,
        guide: image_guide(image_model).to_string(),
        style: style.trim().to_string(),
    };
    if world.narrative.is_some() {
        let mut environment = world.narrative_environment();
        if let Some(description) = environment.remove("description") {
            input.location = clip(&format!("{}. {}", scene.title, description), 900);
        }
        let details = environment.into_values().collect::<Vec<_>>().join(", ");
        if !details.is_empty() {
            input.features = clip(
                &[input.features.as_str(), &details]
                    .into_iter()
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
                    .join(", "),
                600,
            );
        }
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_persistence::{DialogVisualAsset, LocationArtMeta};

    fn assets(with_meta: Option<&str>, last: &str) -> DialogVisualAssets {
        let mut assets = DialogVisualAssets::default();
        assets.locations.insert(
            "mill".into(),
            DialogVisualAsset {
                url: "/image-files/run/a.png".into(),
                provider: String::new(),
                model: String::new(),
                ..Default::default()
            },
        );
        if let Some(variant) = with_meta {
            assets.location_meta.insert(
                "mill".into(),
                LocationArtMeta {
                    variant: variant.into(),
                    prompt: String::new(),
                },
            );
        }
        assets.last_location = last.into();
        assets
    }

    #[test]
    fn art_is_regenerated_only_when_arriving_at_another_time_of_day() {
        assert!(needs_art(
            &DialogVisualAssets::default(),
            "mill",
            TimePhase::Day
        ));
        assert!(
            !needs_art(&assets(Some("night"), "mill"), "mill", TimePhase::Day),
            "still here"
        );
        assert!(
            needs_art(&assets(Some("night"), "road"), "mill", TimePhase::Day),
            "back at day"
        );
        assert!(
            !needs_art(&assets(Some("day"), "road"), "mill", TimePhase::Day),
            "same light"
        );
        assert!(
            !needs_art(&assets(None, "road"), "mill", TimePhase::Day),
            "legacy art is kept"
        );
        assert!(!needs_art(
            &assets(Some("night"), ""),
            "mill",
            TimePhase::Night
        ));
    }

    #[test]
    fn clipping_flattens_whitespace_and_marks_the_cut() {
        assert_eq!(clip("  a\n b   c ", 20), "a b c");
        let cut = clip(&"word ".repeat(50), 20);
        assert!(cut.chars().count() <= 20 && cut.ends_with('…'));
    }
}
