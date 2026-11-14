//! The pictures a saved dialog gets after each turn: the current location and
//! the portraits of the hero and the characters on the scene, drawn before the
//! turn is saved. Choosing which portraits have gone out of date because the
//! character's look changed lives here too; drawing those again is the
//! background job in [`super::redraw`].
//!
//! Failures are deliberately non-fatal: the completed story turn stays
//! saveable and a later turn retries whatever is still missing.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::StatusCode;
use futures::future::join_all;
use gml_orchestrator::{PictureRequest, Session};
use gml_persistence::{DialogRuntime, DialogVisualAsset, DialogVisualAssets, LocationArtMeta};
use gml_world::World;
use serde_json::Value;

use super::super::TurnControl;
use super::super::{
    dialog_visual_asset, image_generation_enabled, scene_visual_key, AppState, ImageServiceError,
    IMAGE_PROVIDER_LOCAL, PLAYER_VISUAL_ID,
};
use super::director::{compose_scene_art, SceneArtInput};
use super::illustrations;
use super::prompts::{
    location_prompt, CharacterLook, TimePhase, LOCATION_HEIGHT, LOCATION_WIDTH, PORTRAIT_HEIGHT,
    PORTRAIT_WIDTH,
};
use super::references::generate_picture;
use super::scene::{art_input, needs_art};

/// Portraits redrawn for a changed look in one pass; the rest wait for the next.
const MAX_REDRAWS_PER_TURN: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Character,
    Location,
}

/// A changed look is drawn as an edit of the picture it replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Redraw {
    pub reference_url: String,
    pub prompt: String,
}

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub kind: Kind,
    pub key: String,
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    /// Time-of-day phase a location was painted for.
    pub variant: String,
    /// What the scene artist is told for a location; `None` keeps `prompt`.
    pub art_input: Option<SceneArtInput>,
    /// What a character picture shows, kept beside it to spot a later change.
    pub look: String,
    pub redraw: Option<Redraw>,
    /// The picture a redraw replaces, so a result is merged only if that one is
    /// still the character's current picture; empty for a new picture.
    pub replaces: String,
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

/// Before a turn: pictures drawn before looks were recorded take the look the
/// character has now, so a change made during the turn is seen as a change.
pub(crate) fn adopt_all_looks(runtime: &mut DialogRuntime) {
    let ids: Vec<String> = runtime.visual_assets.characters.keys().cloned().collect();
    let turn = runtime.turn_count;
    adopt_current_looks(
        &runtime.session.world,
        &mut runtime.visual_assets,
        &ids,
        turn,
    );
}

/// Put the portrait each speaker had on this turn into the saved events, so the
/// history keeps showing the face that was current then, not the latest one.
pub(crate) fn stamp_portraits(runtime: &mut DialogRuntime, turn_no: i64) {
    let assets = &runtime.visual_assets;
    for row in &mut runtime.transcript {
        if row.get("turn").and_then(Value::as_i64) != Some(turn_no) {
            continue;
        }
        let Some(event) = row.get_mut("event").and_then(Value::as_object_mut) else {
            continue;
        };
        let speaks = matches!(
            event.get("kind").and_then(Value::as_str),
            Some("npc_speech") | Some("npc_start")
        );
        if !speaks {
            continue;
        }
        let Some(data) = event.get_mut("data").and_then(Value::as_object_mut) else {
            continue;
        };
        let url = data
            .get("npc_id")
            .and_then(Value::as_str)
            .and_then(|id| assets.characters.get(id))
            .and_then(|asset| super::super::safe_dialog_visual_url(&asset.url));
        if let Some(url) = url {
            data.insert("portrait_url".to_string(), Value::String(url));
        }
    }
}

/// Whether the picture no longer shows the character: the look recorded with it
/// differs from the current one and the picture has had a couple of turns.
fn needs_redraw(
    asset: &DialogVisualAsset,
    look: &CharacterLook,
    turn: i64,
    min_turns: i64,
) -> bool {
    !asset.look.is_empty() && asset.look != look.signature() && turn - asset.turn >= min_turns
}

fn character_candidate(
    look: &CharacterLook,
    story: &str,
    redraw: Option<Redraw>,
    replaces: &str,
) -> Candidate {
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
        replaces: replaces.to_string(),
    }
}

/// What the dialog is missing: art for a new place (or the same place at another
/// time of day) and a portrait for every tracked character that has none.
fn plan_missing(
    world: &World,
    assets: &DialogVisualAssets,
    ids: &[String],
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
                replaces: String::new(),
            });
        }
    }

    for id in ids {
        let Some(look) = look_of(world, id) else {
            continue;
        };
        if !assets.characters.contains_key(id) {
            candidates.push(character_candidate(&look, &world.story_title, None, ""));
        }
    }
    candidates
}

/// The portraits that no longer show their character, at most
/// [`MAX_REDRAWS_PER_TURN`], each as an edit of the old picture when that was
/// drawn in the current art style and from the description otherwise.
fn plan_redraws(
    world: &World,
    assets: &DialogVisualAssets,
    ids: &[String],
    turn: i64,
    min_turns: i64,
    style: &str,
) -> Vec<Candidate> {
    let mut redraws = Vec::new();
    for id in ids {
        let Some(look) = look_of(world, id) else {
            continue;
        };
        let Some(asset) = assets.characters.get(id) else {
            continue;
        };
        if !needs_redraw(asset, &look, turn, min_turns) {
            continue;
        }
        // An edit keeps the face, but only within one art style: a picture
        // drawn in another style is no reference for this one.
        let redraw = asset.drawn_in(style).then(|| Redraw {
            reference_url: asset.identity_url().to_string(),
            prompt: look.portrait_update_prompt(&world.story_title),
        });
        redraws.push(character_candidate(
            &look,
            &world.story_title,
            redraw,
            &asset.url,
        ));
    }
    redraws.truncate(MAX_REDRAWS_PER_TURN);
    redraws
}

/// The portraits of this chat that should be drawn again now, judged on the
/// saved state.
pub(super) fn redraw_candidates(
    runtime: &DialogRuntime,
    style: &str,
    min_turns: i64,
) -> Vec<Candidate> {
    let turn = runtime.turn_count;
    // Everyone with a portrait counts, not only who is on the scene now: a card
    // can change while its owner is elsewhere.
    let mut ids = tracked_characters(
        &runtime.session.world,
        speakers_of_turn(&runtime.transcript, turn),
    );
    for key in runtime.visual_assets.characters.keys() {
        if !ids.contains(key) {
            ids.push(key.clone());
        }
    }
    plan_redraws(
        &runtime.session.world,
        &runtime.visual_assets,
        &ids,
        turn,
        min_turns,
        style,
    )
}

/// Put a redrawn portrait into the assets, unless the character's picture is no
/// longer the one the redraw was made from (it was drawn again by hand, or a
/// newer redraw got there first). Returns whether it was merged.
pub(super) fn merge_redraw(
    assets: &mut DialogVisualAssets,
    candidate: &Candidate,
    mut asset: DialogVisualAsset,
    turn: i64,
) -> bool {
    match assets.characters.get(&candidate.key) {
        Some(current) if current.url == candidate.replaces => {
            asset.look = candidate.look.clone();
            asset.turn = turn;
            let asset = asset.replacing(Some(current), candidate.redraw.is_none());
            assets.characters.insert(candidate.key.clone(), asset);
            true
        }
        _ => false,
    }
}

/// Draw one candidate. The scene artist is only needed for a location.
pub(super) async fn draw(
    state: &AppState,
    artist: &dyn gml_llm::Backend,
    mut candidate: Candidate,
) -> (Candidate, Result<Value, ImageServiceError>) {
    if let Some(input) = candidate.art_input.take() {
        if let Some(art) = compose_scene_art(artist, &input).await {
            candidate.prompt = art.prompt;
        }
    }
    let generated = generate_picture(
        state,
        artist,
        match candidate.kind {
            Kind::Character => "a portrait of a game character",
            Kind::Location => "an empty location background without people",
        },
        &candidate.prompt,
        candidate
            .redraw
            .as_ref()
            .map(|redraw| (redraw.reference_url.as_str(), redraw.prompt.as_str())),
        candidate.width,
        candidate.height,
    )
    .await;
    (candidate, generated)
}

/// Draw what the dialog is missing after a completed turn: art for a new place
/// (or the same place at another time of day) and portraits of characters that
/// have none. Portraits that went out of date are left to the background job.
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
    let candidates = plan_missing(
        &runtime.session.world,
        &runtime.visual_assets,
        &ids,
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
        apply_candidate(runtime, candidate, result, turn_no);
    }
}

/// Put a finished picture into the dialog, or log why there is none.
fn apply_candidate(
    runtime: &mut DialogRuntime,
    candidate: Candidate,
    result: Result<Value, ImageServiceError>,
    turn_no: i64,
) {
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
            return;
        }
    };
    match candidate.kind {
        Kind::Character => {
            asset.look = candidate.look;
            asset.turn = turn_no;
            let asset = asset.replacing(runtime.visual_assets.characters.get(&candidate.key), true);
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

/// What a turn's pictures need, worked out the moment the turn has settled.
pub(crate) struct Settled {
    candidates: Vec<Candidate>,
    pictures: Vec<PictureJob>,
}

struct PictureJob {
    request: PictureRequest,
    prompt: String,
    portrait: Option<DialogVisualAsset>,
}

enum Finished {
    Candidate(Candidate, Result<Value, ImageServiceError>),
    Picture(PictureJob, Result<DialogVisualAsset, ImageServiceError>),
}

/// Whether pictures can be drawn here right now.
fn capable(state: &AppState) -> bool {
    image_generation_enabled(state)
        && !(state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none())
}

/// The hook that tells the host what to draw as soon as a turn has settled, so
/// drawing overlaps the memory upkeep the turn still does. `None` when no
/// pictures can be drawn.
pub(crate) fn settle_hook(
    state: &AppState,
    assets: &DialogVisualAssets,
    sender: tokio::sync::mpsc::UnboundedSender<Settled>,
) -> Option<Box<dyn FnOnce(&mut Session) + Send>> {
    if !capable(state) {
        return None;
    }
    let assets = assets.clone();
    let image_model = state
        .settings
        .get()
        .get("image_model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let style = state.settings.image_style(None);
    Some(Box::new(move |session: &mut Session| {
        let world = &session.world;
        let ids = tracked_characters(world, BTreeSet::new());
        let candidates = plan_missing(world, &assets, &ids, &image_model, &style);
        let requests = session.take_pending_pictures();
        let world = &session.world;
        let pictures = requests
            .into_iter()
            .filter_map(|request| {
                let look = look_of(world, &request.character_id)?;
                let prompt =
                    look.illustration_prompt(&request.view, &request.details, &world.story_title);
                let portrait = assets.characters.get(&request.character_id).cloned();
                Some(PictureJob {
                    request,
                    prompt,
                    portrait,
                })
            })
            .collect();
        let _ = sender.send(Settled {
            candidates,
            pictures,
        });
    }))
}

/// The pictures of one turn, drawing while the rest of the turn finishes.
#[derive(Default)]
pub(crate) struct TurnVisuals {
    set: tokio::task::JoinSet<Finished>,
    started: bool,
}

impl TurnVisuals {
    pub(crate) fn started(&self) -> bool {
        self.started
    }

    pub(crate) fn start(
        &mut self,
        state: &AppState,
        client: Arc<dyn gml_llm::Backend>,
        settled: Settled,
    ) {
        self.started = true;
        for candidate in settled.candidates {
            let (state, client) = (state.clone(), client.clone());
            self.set.spawn(async move {
                let (candidate, result) = draw(&state, client.as_ref(), candidate).await;
                Finished::Candidate(candidate, result)
            });
        }
        for job in settled.pictures {
            let (state, client) = (state.clone(), client.clone());
            self.set.spawn(async move {
                let result = illustrations::draw(
                    &state,
                    client.as_ref(),
                    &job.prompt,
                    job.portrait.as_ref(),
                )
                .await;
                Finished::Picture(job, result)
            });
        }
    }

    /// Wait for what is still drawing and put each result into the dialog; the
    /// chat's pictures of a picture that could not be drawn are simply absent.
    pub(crate) async fn finish(
        mut self,
        runtime: &mut DialogRuntime,
        control: &TurnControl,
        turn_no: i64,
    ) {
        if let Some(key) = scene_visual_key(&runtime.session.world.scene) {
            runtime.visual_assets.last_location = key;
        }
        while let Some(joined) = self.set.join_next().await {
            match joined {
                Ok(Finished::Candidate(candidate, result)) => {
                    apply_candidate(runtime, candidate, result, turn_no)
                }
                Ok(Finished::Picture(job, result)) => match result {
                    Ok(asset) => illustrations::publish(
                        runtime,
                        control,
                        &job.request,
                        &job.prompt,
                        &asset,
                        turn_no,
                    ),
                    Err(error) => tracing::warn!(
                        picture = job.request.id,
                        status = %error.status,
                        error = %error.message,
                        "character picture generation failed"
                    ),
                },
                Err(error) => tracing::warn!(%error, "a picture task failed"),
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

    /// What the hero needs drawn: a first portrait before the turn is saved, a
    /// changed look in the background.
    fn hero_plan(
        world: &World,
        assets: &DialogVisualAssets,
        turn: i64,
        style: &str,
    ) -> Vec<Candidate> {
        let ids = tracked_characters(world, BTreeSet::new());
        let mut candidates: Vec<Candidate> = plan_missing(world, assets, &ids, "", style)
            .into_iter()
            .filter(|candidate| candidate.kind == Kind::Character)
            .collect();
        candidates.extend(plan_redraws(world, assets, &ids, turn, 2, style));
        candidates
    }

    #[test]
    fn a_hero_without_a_portrait_gets_one_that_remembers_the_look_it_shows() {
        let world = world_with_hero();
        let candidates = hero_plan(&world, &DialogVisualAssets::default(), 3, "anime");
        assert_eq!(candidates.len(), 1);
        let signature = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assert_eq!(candidates[0].look, signature);
        assert!(candidates[0].redraw.is_none());
        assert!(candidates[0]
            .prompt
            .starts_with("portrait of one character"));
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
    fn a_changed_look_is_left_to_the_background_job_not_the_turn() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&old_look, 1));
        world.player_character.current_appearance = "soaked through".to_string();

        let ids = tracked_characters(&world, BTreeSet::new());
        let before_the_turn_is_saved: Vec<_> = plan_missing(&world, &assets, &ids, "", "")
            .into_iter()
            .filter(|candidate| candidate.kind == Kind::Character)
            .collect();
        assert!(
            before_the_turn_is_saved.is_empty(),
            "the turn does not wait for a redraw"
        );

        let later = plan_redraws(&world, &assets, &ids, 5, 2, "");
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].key, PLAYER_VISUAL_ID);
        assert_eq!(
            later[0].replaces, "/image-files/run/ada.png",
            "the redraw remembers which picture it replaces"
        );
    }

    #[test]
    fn a_finished_redraw_is_merged_only_into_the_picture_it_was_made_from() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&old_look, 1));
        world.player_character.condition = "bleeding from the cheek".to_string();
        let ids = tracked_characters(&world, BTreeSet::new());
        let candidate = plan_redraws(&world, &assets, &ids, 5, 2, "").remove(0);
        let fresh = |url: &str| DialogVisualAsset {
            url: url.to_string(),
            ..DialogVisualAsset::default()
        };

        let mut by_hand = assets.clone();
        by_hand.characters.insert(
            PLAYER_VISUAL_ID.to_string(),
            portrait("drawn by the regenerate button", 4),
        );
        by_hand.characters.get_mut(PLAYER_VISUAL_ID).unwrap().url =
            "/image-files/run/by-hand.png".to_string();
        assert!(
            !merge_redraw(
                &mut by_hand,
                &candidate,
                fresh("/image-files/run/new.png"),
                6
            ),
            "someone drew a newer portrait meanwhile"
        );
        assert_eq!(
            by_hand.characters[PLAYER_VISUAL_ID].url,
            "/image-files/run/by-hand.png"
        );

        assert!(merge_redraw(
            &mut assets,
            &candidate,
            fresh("/image-files/run/new.png"),
            6
        ));
        let merged = &assets.characters[PLAYER_VISUAL_ID];
        assert_eq!(merged.url, "/image-files/run/new.png");
        assert_eq!(merged.look, candidate.look, "it now shows the new look");
        assert_eq!(merged.turn, 6);

        let mut gone = DialogVisualAssets::default();
        assert!(!merge_redraw(
            &mut gone,
            &candidate,
            fresh("/image-files/run/new.png"),
            6
        ));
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
