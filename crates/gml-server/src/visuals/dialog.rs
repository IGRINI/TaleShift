//! The pictures a saved dialog gets after each turn: the current location, the
//! hero and the characters on the scene, and a portrait drawn again for a
//! character whose look has changed since the last one was drawn.
//!
//! Failures are deliberately non-fatal: the completed story turn stays
//! saveable and a later turn retries whatever is still missing.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::StatusCode;
use futures::future::join_all;
use gml_persistence::{DialogRuntime, DialogVisualAsset, DialogVisualAssets, LocationArtMeta};
use gml_world::World;
use serde_json::{json, Value};

use super::super::{
    dialog_visual_asset, generate_image_with_references, image_generation_enabled,
    scene_visual_key, AppState, ImageServiceError, IMAGE_PROVIDER_LOCAL, PLAYER_VISUAL_ID,
};
use super::director::{compose_scene_art, SceneArtInput};
use super::prompts::{
    location_prompt, CharacterLook, TimePhase, LOCATION_HEIGHT, LOCATION_WIDTH, PORTRAIT_HEIGHT,
    PORTRAIT_WIDTH,
};
use super::references::reference_image;
use super::scene::{art_input, needs_art};

/// Portraits redrawn for a changed look in one turn; the rest wait for the next.
const MAX_REDRAWS_PER_TURN: usize = 2;
/// Turns a picture is left alone after it was drawn, so a fight in which the
/// condition changes every round does not redraw the portrait every round.
const MIN_TURNS_BETWEEN_REDRAWS: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Character,
    Location,
}

/// A changed look is drawn as an edit of the picture it replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Redraw {
    reference_url: String,
    prompt: String,
}

#[derive(Clone, Debug)]
struct Candidate {
    kind: Kind,
    key: String,
    prompt: String,
    width: u32,
    height: u32,
    /// Time-of-day phase a location was painted for.
    variant: String,
    /// What the scene artist is told for a location; `None` keeps `prompt`.
    art_input: Option<SceneArtInput>,
    /// What a character picture shows, kept beside it to spot a later change.
    look: String,
    redraw: Option<Redraw>,
}

pub(crate) fn look_of(world: &World, key: &str) -> Option<CharacterLook> {
    if key == PLAYER_VISUAL_ID {
        Some(CharacterLook::from_player(key, &world.player_character))
    } else {
        world.npcs.get(key).map(CharacterLook::from_npc)
    }
}

fn speakers_of_turn(transcript: &[Value], turn_no: i64) -> BTreeSet<String> {
    transcript
        .iter()
        .filter(|row| row.get("turn").and_then(Value::as_i64) == Some(turn_no))
        .filter_map(|row| row.get("event"))
        .filter(|event| event.get("kind").and_then(Value::as_str) == Some("npc_speech"))
        .filter_map(|event| event.get("data"))
        .filter_map(|data| data.get("npc_id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

/// The hero and everyone on the scene or speaking this turn: the characters
/// whose picture is worth keeping up to date right now.
fn tracked_characters(world: &World, speakers: BTreeSet<String>) -> Vec<String> {
    let mut ids = Vec::new();
    if !world.player_character.name.trim().is_empty() {
        ids.push(PLAYER_VISUAL_ID.to_string());
    }
    let mut npc_ids = world.scene.present_npcs.clone();
    npc_ids.extend(speakers);
    ids.extend(npc_ids.into_iter().filter(|id| world.npcs.contains_key(id)));
    ids
}

/// Pictures drawn before looks were recorded take the current look as theirs, so
/// the first turn after an update does not redraw every portrait of an old chat.
fn adopt_current_looks(world: &World, assets: &mut DialogVisualAssets, ids: &[String], turn: i64) {
    for id in ids {
        let Some(look) = look_of(world, id) else {
            continue;
        };
        if let Some(asset) = assets.characters.get_mut(id) {
            if asset.look.is_empty() {
                asset.look = look.signature();
                asset.turn = turn;
            }
        }
    }
}

/// Whether the picture no longer shows the character: the look recorded with it
/// differs from the current one and the picture has had a couple of turns.
fn needs_redraw(asset: &DialogVisualAsset, look: &CharacterLook, turn: i64) -> bool {
    !asset.look.is_empty()
        && asset.look != look.signature()
        && turn - asset.turn >= MIN_TURNS_BETWEEN_REDRAWS
}

fn character_candidate(look: &CharacterLook, story: &str, redraw: Option<Redraw>) -> Candidate {
    Candidate {
        kind: Kind::Character,
        key: look.id.clone(),
        prompt: look.portrait_prompt(story),
        width: PORTRAIT_WIDTH,
        height: PORTRAIT_HEIGHT,
        variant: String::new(),
        art_input: None,
        look: look.signature(),
        redraw,
    }
}

fn plan(
    world: &World,
    assets: &DialogVisualAssets,
    ids: &[String],
    turn: i64,
    image_model: &str,
    style: &str,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();

    if let Some(key) = scene_visual_key(&world.scene) {
        let phase = TimePhase::of(world);
        if needs_art(assets, &key, phase) {
            candidates.push(Candidate {
                kind: Kind::Location,
                key,
                prompt: location_prompt(world, phase),
                width: LOCATION_WIDTH,
                height: LOCATION_HEIGHT,
                variant: phase.as_str().to_string(),
                art_input: Some(art_input(world, phase, image_model, style)),
                look: String::new(),
                redraw: None,
            });
        }
    }

    let mut redraws = Vec::new();
    for id in ids {
        let Some(look) = look_of(world, id) else {
            continue;
        };
        match assets.characters.get(id) {
            None => candidates.push(character_candidate(&look, &world.story_title, None)),
            Some(asset) if needs_redraw(asset, &look, turn) => {
                // An edit keeps the face, but only within one art style: a picture
                // drawn in another style is no reference for this one.
                let redraw = asset.drawn_in(style).then(|| Redraw {
                    reference_url: asset.url.clone(),
                    prompt: look.portrait_update_prompt(&world.story_title),
                });
                redraws.push(character_candidate(&look, &world.story_title, redraw));
            }
            Some(_) => {}
        }
    }
    redraws.truncate(MAX_REDRAWS_PER_TURN);
    candidates.extend(redraws);
    candidates
}

async fn draw(
    state: &AppState,
    artist: &dyn gml_llm::Backend,
    mut candidate: Candidate,
) -> (Candidate, Result<Value, ImageServiceError>) {
    if let Some(input) = candidate.art_input.take() {
        if let Some(art) = compose_scene_art(artist, &input).await {
            candidate.prompt = art.prompt;
        }
    }
    let mut prompt = candidate.prompt.clone();
    let mut references = Vec::new();
    if let Some(redraw) = &candidate.redraw {
        if let Some(reference) = reference_image(state, &redraw.reference_url).await {
            references.push(reference);
            prompt = redraw.prompt.clone();
        }
    }
    let request = json!({
        "prompt": prompt,
        "width": candidate.width,
        "height": candidate.height,
        "batch": 1,
    });
    let generated = generate_image_with_references(
        state,
        request
            .as_object()
            .expect("dialog visual request is an object"),
        &references,
    )
    .await;
    (candidate, generated)
}

/// Draw what the dialog is missing after a completed turn: art for a new place
/// (or the same place at another time of day), portraits of characters that have
/// none, and a new portrait for a character whose look has changed.
pub(crate) async fn generate_missing_dialog_visuals(
    state: &AppState,
    runtime: &mut DialogRuntime,
    turn_no: i64,
) {
    if !image_generation_enabled(state) {
        return;
    }
    let provider = state.settings.image_provider(None);
    if provider == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none() {
        return;
    }
    let image_model = state
        .settings
        .get()
        .get("image_model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let style = state.settings.image_style(None);

    let ids = tracked_characters(
        &runtime.session.world,
        speakers_of_turn(&runtime.transcript, turn_no),
    );
    adopt_current_looks(
        &runtime.session.world,
        &mut runtime.visual_assets,
        &ids,
        turn_no,
    );
    let candidates = plan(
        &runtime.session.world,
        &runtime.visual_assets,
        &ids,
        turn_no,
        &image_model,
        &style,
    );
    if let Some(key) = scene_visual_key(&runtime.session.world.scene) {
        runtime.visual_assets.last_location = key;
    }
    if candidates.is_empty() {
        return;
    }
    // The scene artist is the chat's own model, asked once per new location
    // picture while the portraits are being drawn.
    let artist: Arc<dyn gml_llm::Backend> = (runtime.session.npc_client_factory)();
    artist.set_model(runtime.session.model_binding().model_id());

    let results = join_all(candidates.into_iter().map(|candidate| {
        let artist = artist.clone();
        async move { draw(state, artist.as_ref(), candidate).await }
    }))
    .await;

    for (candidate, result) in results {
        let mut asset = match result.and_then(|value| {
            dialog_visual_asset(&value)
                .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
        }) {
            Ok(asset) => asset,
            Err(error) => {
                tracing::warn!(
                    visual_kind = ?candidate.kind,
                    visual_key = candidate.key,
                    status = %error.status,
                    error = %error.message,
                    "dialog visual generation failed"
                );
                continue;
            }
        };
        match candidate.kind {
            Kind::Character => {
                asset.look = candidate.look;
                asset.turn = turn_no;
                runtime
                    .visual_assets
                    .characters
                    .insert(candidate.key, asset);
            }
            Kind::Location => {
                runtime.visual_assets.location_meta.insert(
                    candidate.key.clone(),
                    LocationArtMeta {
                        variant: candidate.variant,
                        prompt: candidate.prompt,
                    },
                );
                runtime.visual_assets.locations.insert(candidate.key, asset);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_types::ContentLocale;
    use gml_world::WorldSpec;

    fn world_with_hero() -> World {
        let mut world =
            World::from_worldgen_for_locale(&WorldSpec::default(), ContentLocale::English);
        world.player_character.name = "Ada".to_string();
        world.player_character.current_appearance = "dry travel clothes".to_string();
        world
    }

    fn portrait(look: &str, turn: i64) -> DialogVisualAsset {
        DialogVisualAsset {
            url: "/image-files/run/ada.png".to_string(),
            look: look.to_string(),
            turn,
            ..DialogVisualAsset::default()
        }
    }

    fn hero_plan(
        world: &World,
        assets: &DialogVisualAssets,
        turn: i64,
        style: &str,
    ) -> Vec<Candidate> {
        let ids = tracked_characters(world, BTreeSet::new());
        plan(world, assets, &ids, turn, "", style)
            .into_iter()
            .filter(|candidate| candidate.kind == Kind::Character)
            .collect()
    }

    #[test]
    fn a_hero_without_a_portrait_gets_one_that_remembers_the_look_it_shows() {
        let world = world_with_hero();
        let candidates = hero_plan(&world, &DialogVisualAssets::default(), 3, "anime");
        assert_eq!(candidates.len(), 1);
        let signature = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assert_eq!(candidates[0].look, signature);
        assert!(candidates[0].redraw.is_none());
        assert!(candidates[0].prompt.starts_with("Character portrait"));
    }

    #[test]
    fn a_changed_look_redraws_the_portrait_as_an_edit_of_the_old_one() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        let mut asset = portrait(&old_look, 1);
        asset.style = "anime".to_string();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), asset);

        assert!(
            hero_plan(&world, &assets, 5, "anime").is_empty(),
            "same look"
        );

        world.player_character.current_appearance =
            "travel clothes soaked through, mud to the knees".to_string();
        let candidates = hero_plan(&world, &assets, 5, "anime");
        assert_eq!(candidates.len(), 1);
        let redraw = candidates[0].redraw.as_ref().expect("an edit");
        assert_eq!(redraw.reference_url, "/image-files/run/ada.png");
        assert!(redraw.prompt.starts_with("Edit <image1>:"));
        assert!(redraw.prompt.contains("soaked through"));
        assert_eq!(
            candidates[0].look,
            look_of(&world, PLAYER_VISUAL_ID).unwrap().signature()
        );
    }

    #[test]
    fn a_new_style_redraws_from_the_description_instead_of_the_old_picture() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        let mut asset = portrait(&old_look, 1);
        asset.style = "anime".to_string();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), asset);
        world.player_character.condition = "bleeding from a cut on the cheek".to_string();

        let candidates = hero_plan(&world, &assets, 5, "photorealistic");
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].redraw.is_none());
    }

    #[test]
    fn a_picture_is_left_alone_for_a_couple_of_turns_and_old_ones_are_adopted() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&old_look, 4));
        world.player_character.current_appearance = "burned, covered in soot".to_string();
        assert!(
            hero_plan(&world, &assets, 5, "").is_empty(),
            "drawn last turn"
        );
        assert_eq!(
            hero_plan(&world, &assets, 6, "").len(),
            1,
            "two turns later"
        );

        let mut legacy = DialogVisualAssets::default();
        legacy
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), portrait("", 0));
        let ids = tracked_characters(&world, BTreeSet::new());
        adopt_current_looks(&world, &mut legacy, &ids, 9);
        let adopted = &legacy.characters[PLAYER_VISUAL_ID];
        assert_eq!(
            adopted.look,
            look_of(&world, PLAYER_VISUAL_ID).unwrap().signature()
        );
        assert_eq!(adopted.turn, 9);
        assert!(
            hero_plan(&world, &legacy, 12, "").is_empty(),
            "an old picture is not redrawn just because looks are tracked now"
        );
    }
}
