use std::collections::BTreeSet;

use axum::http::StatusCode;
use gml_orchestrator::session::{AppearanceMark, PortraitReference};
use gml_orchestrator::Session;
use gml_persistence::{DialogRuntime, DialogVisualAsset, DialogVisualAssets};
use gml_world::World;
use serde_json::Value;
use std::collections::BTreeMap;

use super::super::{
    dialog_visual_asset, image_generation_enabled, scene_visual_key, AppState, ImageServiceError,
    IMAGE_PROVIDER_LOCAL, PLAYER_VISUAL_ID,
};
use super::director::{compose_scene_art, SceneArtInput};
use super::english::Shot;
use super::prompts::{location_prompt, CharacterLook, PortraitPlace, TimePhase};
use super::references::{generate_picture, Picture};
use super::scene::{art_input, needs_art};

/// Portraits redrawn for a changed look in one pass; the rest wait for the next.
const MAX_REDRAWS_PER_TURN: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Kind {
    CharacterBase,
    Character,
    Location,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Candidate {
    pub kind: Kind,
    pub key: String,
    pub prompt: String,
    /// Time-of-day phase a location was painted for.
    pub variant: String,
    /// What the scene artist is told for a location; `None` keeps `prompt`.
    pub art_input: Option<SceneArtInput>,
    /// What a character picture shows, kept beside it to spot a later change.
    pub look: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait_location: Option<String>,
    #[serde(skip)]
    pub backdrop_url: Option<String>,
    pub references: Vec<String>,
    /// The picture a redraw replaces, so a result is merged only if that one is
    /// still the character's current picture; empty for a new picture.
    pub replaces: String,
}

impl Candidate {
    pub(super) fn matches_character(&self, world: &World) -> bool {
        look_of(world, &self.key).is_some_and(|look| {
            look.signature() == self.look
                && match self.kind {
                    Kind::Character => {
                        self.portrait_location == portrait_location(world, &self.key)
                    }
                    Kind::CharacterBase => look.card_fields().to_string() == self.prompt,
                    Kind::Location => false,
                }
        })
    }

    pub(super) fn attach_backdrop(&mut self, assets: &DialogVisualAssets) {
        self.backdrop_url = self
            .portrait_location
            .as_ref()
            .and_then(|key| assets.locations.get(key))
            .map(|location| location.url.clone());
    }

    fn reference_inputs(&self, limit: usize) -> (&[String], Option<&str>) {
        let backdrop = self.backdrop_url.as_deref().filter(|_| limit >= 2);
        let identity_slots = limit.saturating_sub(usize::from(backdrop.is_some())).max(1);
        let start = self.references.len().saturating_sub(identity_slots);
        (&self.references[start..], backdrop)
    }
}

pub(super) fn portrait_location(world: &World, key: &str) -> Option<String> {
    PortraitPlace::of(world, key).map(|place| place.key)
}

pub(crate) fn look_of(world: &World, key: &str) -> Option<CharacterLook> {
    let mut look = if key == PLAYER_VISUAL_ID {
        CharacterLook::from_player(key, &world.player_character)
    } else {
        CharacterLook::from_npc(world.npcs.get(key)?)
    };
    look.current_appearance = world.visual_appearance(key, &look.current_appearance);
    Some(look)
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
            if asset.has_scene_portrait() && asset.portrait_location.is_none() {
                asset.portrait_location = portrait_location(world, id);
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
        let Some(id) = data.get("npc_id").and_then(Value::as_str) else {
            continue;
        };
        let pending_location = assets
            .pending
            .contains_key(&format!("character/{id}"))
            .then(|| portrait_location(&runtime.session.world, id));
        let url = assets
            .characters
            .get(id)
            .and_then(|asset| super::super::safe_dialog_visual_url(&asset.url));
        if let Some(url) = url {
            data.insert("portrait_url".to_string(), Value::String(url));
        }
        if let Some(location) = pending_location {
            row["portrait_location"] = serde_json::json!(location);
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

#[derive(Clone, Copy)]
pub(super) enum PortraitTarget {
    NewBase,
    Scene(PortraitReference),
}

pub(super) fn character_candidate(
    world: &World,
    assets: &DialogVisualAssets,
    key: &str,
    target: PortraitTarget,
) -> Option<Candidate> {
    let look = look_of(world, key)?;
    let old = assets.characters.get(key);
    let reference = match target {
        PortraitTarget::NewBase => None,
        PortraitTarget::Scene(source) => old.map(|asset| (asset, source)),
    };
    let (kind, prompt, references) = match reference {
        Some((asset, source)) if asset.has_neutral_base() => (
            Kind::Character,
            look.scene_prompt(world),
            portrait_references(asset, source),
        ),
        _ => (
            Kind::CharacterBase,
            look.card_fields().to_string(),
            reference
                .map(|(asset, _)| asset.identity_url().to_string())
                .into_iter()
                .collect(),
        ),
    };
    let mut candidate = Candidate {
        kind,
        key: key.to_string(),
        prompt,
        references,
        variant: String::new(),
        art_input: None,
        look: look.signature(),
        portrait_location: None,
        backdrop_url: None,
        replaces: old.map(|asset| asset.url.clone()).unwrap_or_default(),
    };
    if kind == Kind::Character {
        candidate.portrait_location = portrait_location(world, key);
        candidate.attach_backdrop(assets);
    }
    Some(candidate)
}

pub(super) fn portrait_references(
    asset: &DialogVisualAsset,
    source: PortraitReference,
) -> Vec<String> {
    let mut urls = Vec::new();
    if source == PortraitReference::Current && asset.has_scene_portrait() {
        urls.push(asset.url.clone());
    }
    urls.push(asset.base.clone());
    urls
}

pub(super) fn source_for(session: &Session, key: &str) -> PortraitReference {
    session
        .appearance_marks
        .get(key)
        .map(|mark| mark.portrait_reference)
        .unwrap_or_default()
}

/// What the dialog is missing: art for a new place (or the same place at another
/// time of day) and a portrait for every tracked character that has none.
fn plan_missing(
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
        let version = super::scene::variant(world, &key, phase);
        if needs_art(assets, &key, phase) || super::scene::changed_features(assets, &key, &version)
        {
            candidates.push(Candidate {
                kind: Kind::Location,
                key: key.clone(),
                prompt: location_prompt(world, phase),
                variant: version,
                art_input: Some(art_input(world, phase, image_model, style)),
                look: String::new(),
                portrait_location: None,
                backdrop_url: None,
                references: Vec::new(),
                replaces: assets
                    .locations
                    .get(&key)
                    .map(|a| a.url.clone())
                    .unwrap_or_default(),
            });
        }
    }

    let mut needed: BTreeSet<_> = ids.iter().collect();
    for event in &world.world_canon.event_log.events {
        if event.kind == "generate_npc" && event.provenance.created_turn == turn {
            needed.extend(event.actors.iter());
        }
    }
    needed.extend(
        assets
            .characters
            .iter()
            .filter(|(_, asset)| asset.has_neutral_base() && !asset.has_scene_portrait())
            .map(|(id, _)| id),
    );
    for id in needed {
        if !assets
            .characters
            .get(id)
            .is_some_and(DialogVisualAsset::has_scene_portrait)
        {
            candidates.extend(character_candidate(
                world,
                assets,
                id,
                PortraitTarget::Scene(PortraitReference::Base),
            ));
        }
    }
    candidates
}

fn plan_redraws(
    world: &World,
    assets: &DialogVisualAssets,
    ids: &[String],
    turn: i64,
    min_turns: i64,
    marks: &BTreeMap<String, AppearanceMark>,
) -> Vec<Candidate> {
    let mut redraws = Vec::new();
    let mut appearance_redraws = 0;
    for id in ids {
        let Some(look) = look_of(world, id) else {
            continue;
        };
        let Some(asset) = assets.characters.get(id) else {
            continue;
        };
        if !asset.has_scene_portrait() {
            continue;
        }
        let location = portrait_location(world, id);
        let moved = location.is_some() && location != asset.portrait_location;
        if !moved {
            if appearance_redraws >= MAX_REDRAWS_PER_TURN
                || !needs_redraw(asset, &look, turn, min_turns)
            {
                continue;
            }
            appearance_redraws += 1;
        }
        let source = if moved && asset.look == look.signature() {
            PortraitReference::Current
        } else {
            marks
                .get(id)
                .map(|mark| mark.portrait_reference)
                .unwrap_or_default()
        };
        redraws.extend(character_candidate(
            world,
            assets,
            id,
            PortraitTarget::Scene(source),
        ));
    }
    redraws
}

/// The portraits of this chat that should be drawn again now, judged on the
/// saved state.
pub(super) fn redraw_candidates(runtime: &DialogRuntime, min_turns: i64) -> Vec<Candidate> {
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
        &runtime.session.appearance_marks,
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
    let old = assets.characters.get(&candidate.key);
    if old.map(|asset| asset.url.as_str()).unwrap_or_default() != candidate.replaces {
        return false;
    }
    if candidate.kind == Kind::Character && !old.is_some_and(DialogVisualAsset::has_neutral_base) {
        return false;
    }
    asset.look = candidate.look.clone();
    if candidate.kind == Kind::Character {
        asset
            .portrait_location
            .clone_from(&candidate.portrait_location);
    }
    asset.turn = turn;
    let mut asset = asset.replacing(old);
    if candidate.kind == Kind::CharacterBase {
        asset.base.clone_from(&asset.url);
    }
    assets.characters.insert(candidate.key.clone(), asset);
    true
}

/// Draw one candidate. The scene artist is only needed for a location.
pub(super) async fn draw(
    state: &AppState,
    writer: &super::prompt_model::PromptModel<'_>,
    mut candidate: Candidate,
    setting: &str,
) -> (Candidate, Result<DialogVisualAsset, ImageServiceError>) {
    if let Some(input) = candidate.art_input.take() {
        let artist = match writer.client() {
            Ok(client) => client,
            Err(error) => return (candidate, Err(error)),
        };
        if let Some(art) = compose_scene_art(artist, &input, setting).await {
            candidate.prompt = art.prompt;
        }
    }
    let limit = match (candidate.kind, &state.sidecar) {
        (Kind::Character, Some(sidecar))
            if state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL =>
        {
            sidecar
                .health_payload(Some((&state.settings.get()).into()))
                .await
                .ok()
                .and_then(|health| health.pointer("/image/max_references")?.as_u64())
                .and_then(|limit| usize::try_from(limit).ok())
                .unwrap_or(usize::MAX)
        }
        _ => usize::MAX,
    };
    let (references, backdrop_url) = candidate.reference_inputs(limit);
    let generated = generate_picture(
        state,
        writer,
        match candidate.kind {
            Kind::CharacterBase => Shot::Neutral,
            Kind::Character => Shot::Scene(super::prompts::portrait_instruction(
                references.len(),
                false,
            )),
            Kind::Location => Shot::Scene("an empty location background without people"),
        },
        &candidate.prompt,
        setting,
        references,
        backdrop_url,
        match candidate.kind {
            Kind::CharacterBase => Picture::BasePortrait,
            Kind::Character => Picture::ScenePortrait,
            Kind::Location => Picture::Location,
        },
    )
    .await;
    (
        candidate,
        generated.and_then(|value| {
            dialog_visual_asset(&value)
                .map_err(|why| ImageServiceError::new(StatusCode::BAD_GATEWAY, why))
        }),
    )
}

pub(super) fn missing(
    state: &AppState,
    runtime: &DialogRuntime,
    extra: BTreeSet<String>,
) -> Vec<Candidate> {
    let mut speakers = speakers_of_turn(&runtime.transcript, runtime.turn_count);
    speakers.extend(extra);
    let ids = tracked_characters(&runtime.session.world, speakers);
    let settings = state.settings.get();
    plan_missing(
        &runtime.session.world,
        &runtime.visual_assets,
        &ids,
        runtime.session.turn,
        super::image_model(&state.settings.image_provider(Some(&settings)), &settings),
        &state.settings.image_style(Some(&settings)),
    )
}

pub(super) fn capable(state: &AppState) -> bool {
    image_generation_enabled(state)
        && !(state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none())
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

    fn portrait(world: &World, look: &str, turn: i64) -> DialogVisualAsset {
        DialogVisualAsset {
            url: "/image-files/run/ada.png".to_string(),
            base: "/image-files/run/base.png".into(),
            neutral_base: true,
            look: look.to_string(),
            portrait_location: scene_visual_key(&world.scene),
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
        let mut candidates: Vec<Candidate> = plan_missing(world, assets, &ids, turn, "", style)
            .into_iter()
            .filter(|candidate| candidate.kind != Kind::Location)
            .collect();
        candidates.extend(plan_redraws(world, assets, &ids, turn, 2, &BTreeMap::new()));
        candidates
    }

    #[test]
    fn worn_gear_changes_the_portrait_and_stowed_items_stay_out_of_the_prompt() {
        let mut world = world_with_hero();
        let initial = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        let mut assets = DialogVisualAssets::default();
        assets.characters.insert(PLAYER_VISUAL_ID.into(), portrait(&world, &initial, 1));
        world.player_character.inventory.push("Helmet — blue plume".into());
        assert!(hero_plan(&world, &assets, 5, "").is_empty());
        world.economy_action(&serde_json::json!({"op":"equip","name":"Helmet","request_id":"on"})).unwrap();
        let plan = hero_plan(&world, &assets, 5, "");
        assert_eq!(plan.len(), 1);
        assert!(plan[0].prompt.contains("blue plume"));
        assert!(!plan[0].prompt.contains("notebook"));
        world.economy_action(&serde_json::json!({"op":"unequip","name":"Helmet","request_id":"off"})).unwrap();
        assert!(!plan[0].matches_character(&world));
        assert_eq!(look_of(&world, PLAYER_VISUAL_ID).unwrap().signature(), initial);
    }

    #[test]
    fn a_hero_without_a_portrait_gets_one_that_remembers_the_look_it_shows() {
        let world = world_with_hero();
        let candidates = hero_plan(&world, &DialogVisualAssets::default(), 3, "anime");
        assert_eq!(candidates.len(), 1);
        let signature = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assert_eq!(candidates[0].look, signature);
        assert_eq!(candidates[0].kind, Kind::CharacterBase);
        assert!(candidates[0].references.is_empty());
    }

    #[test]
    fn narrative_npc_portraits_follow_visible_appearance_facts_and_revert_to_the_card() {
        let mut world = world_with_hero();
        world.activate_narrative(&serde_json::json!({
            "player_character":{"name":"Ada"}, "npcs":{"guide":{"name":"Guide"}}
        })).unwrap();
        let guide = serde_json::json!({"npc_id":"guide","name":"Guide","persona":"","voice":"",
            "goals":"","knowledge":"","secret":"","current_appearance":"A wool coat"});
        world.npcs.insert("guide".into(), serde_json::from_value(guide).unwrap());
        let ids = ["guide".to_string()];
        let original = look_of(&world, "guide").unwrap().signature();
        let mut assets = DialogVisualAssets::default();
        assets.characters.insert("guide".into(), portrait(&world, &original, 3));
        let candidates = |world: &World, assets: &DialogVisualAssets| {
            plan_redraws(world, assets, &ids, 5, 0, &BTreeMap::new())
        };
        let fact = serde_json::json!({"subject":"guide","key":"appearance","text":"A linen shirt","readers":[]});
        world.narrative_action("record_fact", "private", &serde_json::json!({
            "fact":fact,"reason":"The guide changes behind a screen"
        }), 4).unwrap();
        assert!(candidates(&world, &assets).is_empty());
        let mut revealed = fact;
        revealed["readers"] = serde_json::json!(["public"]);
        world.narrative_action("record_fact", "visible", &serde_json::json!({
            "fact":revealed,"replaces":"A linen shirt","reason":"The guide returns"
        }), 5).unwrap();
        let redraws = candidates(&world, &assets);
        assert_eq!(redraws.len(), 1);
        assert!(redraws[0].prompt.contains("A linen shirt"));
        assets.characters.get_mut("guide").unwrap().look = redraws[0].look.clone();
        world.narrative_action("close_fact", "coat", &serde_json::json!({
            "subject":"guide","key":"appearance","reason":"The guide puts the coat back on"
        }), 6).unwrap();
        assert_eq!(candidates(&world, &assets)[0].look, original);
    }

    #[test]
    fn a_generated_npc_keeps_the_first_base_through_scene_retries_and_current_edits() {
        let mut world = world_with_hero();
        world.scene.title = "Station platform".into();
        let npc = serde_json::from_value(serde_json::json!({"npc_id":"guard","name":"Ina","persona":"",
            "voice":"","goals":"","knowledge":"","secret":"","current_appearance":"a blue uniform"})).unwrap();
        world.npcs.insert("guard".into(), npc);
        world
            .world_canon
            .event_log
            .events
            .push(gml_world::canon::CanonEvent {
                kind: "generate_npc".into(),
                actors: vec!["guard".into()],
                ..Default::default()
            });
        let mut assets = DialogVisualAssets::default();
        let picture = |url: &str| DialogVisualAsset {
            url: url.into(),
            ..Default::default()
        };
        let next = |assets: &DialogVisualAssets| {
            plan_missing(&world, assets, &[], 0, "", "")
                .into_iter()
                .find(|candidate| candidate.key == "guard")
                .unwrap()
        };
        let first = next(&assets);
        assert_eq!(first.kind, Kind::CharacterBase);
        assert!(first.references.is_empty());
        assert!(merge_redraw(&mut assets, &first, picture("/base"), 1));
        assert!(!merge_redraw(
            &mut assets,
            &first,
            picture("/racing-base"),
            1
        ));
        let scene = next(&assets);
        assert_eq!(scene.kind, Kind::Character);
        assert_eq!(scene.references, ["/base"]);
        assert!(scene.prompt.contains("a blue uniform"));
        let mut restored: DialogVisualAssets =
            serde_json::from_value(serde_json::to_value(&assets).unwrap()).unwrap();
        assert_eq!(next(&restored).references, ["/base"]);
        assert!(merge_redraw(&mut restored, &scene, picture("/scene"), 2));
        let current = character_candidate(
            &world,
            &restored,
            "guard",
            PortraitTarget::Scene(PortraitReference::Current),
        )
        .unwrap();
        assert_eq!(current.references, ["/scene", "/base"]);
        assert!(merge_redraw(
            &mut restored,
            &current,
            picture("/changed"),
            3
        ));
        let reset = character_candidate(
            &world,
            &restored,
            "guard",
            PortraitTarget::Scene(PortraitReference::Base),
        )
        .unwrap();
        assert_eq!(reset.references, ["/base"]);
        assert_eq!(restored.characters["guard"].base, "/base");
    }

    #[test]
    fn a_legacy_portrait_guides_the_first_neutral_reference() {
        let world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let mut old = portrait(&world, "old", 2);
        old.neutral_base = false;
        assets.characters.insert(PLAYER_VISUAL_ID.into(), old);
        let first = character_candidate(
            &world,
            &assets,
            PLAYER_VISUAL_ID,
            PortraitTarget::Scene(PortraitReference::Current),
        )
        .unwrap();
        assert_eq!(first.kind, Kind::CharacterBase);
        assert_eq!(first.references, ["/image-files/run/base.png"]);
        assert!(merge_redraw(
            &mut assets,
            &first,
            DialogVisualAsset {
                url: "/neutral".into(),
                ..Default::default()
            },
            3
        ));
        assert_eq!(assets.characters[PLAYER_VISUAL_ID].base, "/neutral");
        assert_eq!(
            assets.characters[PLAYER_VISUAL_ID].previous,
            ["/image-files/run/ada.png"]
        );
    }

    #[test]
    fn an_absent_npc_uses_their_own_destination_and_reference_budget() {
        let mut world = world_with_hero();
        let id = "courier";
        let npc = serde_json::json!({"npc_id":id, "name":"Ada", "persona":"", "voice":"",
            "goals":"", "knowledge":"", "secret":"", "current_appearance":"a blue uniform"});
        world
            .npcs
            .insert(id.into(), serde_json::from_value(npc).unwrap());
        world
            .set_npc_presence(id, true, "", true, true, "", "")
            .unwrap();
        let ids = [id.to_owned()];
        let mut assets = DialogVisualAssets::default();
        assets.characters.insert(
            id.into(),
            portrait(&world, &look_of(&world, id).unwrap().signature(), 4),
        );
        let old = character_candidate(
            &world,
            &assets,
            id,
            PortraitTarget::Scene(PortraitReference::Current),
        )
        .unwrap();
        world
            .set_npc_presence(id, false, "South Jetty", false, false, "", "")
            .unwrap();
        let key = world.npc_whereabouts[id].location_id.clone();
        assets.locations.insert(
            key.clone(),
            DialogVisualAsset {
                url: "/jetty".into(),
                ..Default::default()
            },
        );
        let redraws = plan_redraws(&world, &assets, &ids, 5, 50, &BTreeMap::new());
        assert_eq!(redraws.len(), 1);
        let shot = &redraws[0];
        assert_eq!(shot.portrait_location.as_ref(), Some(&key));
        assert!(shot.prompt.contains("South Jetty"));
        assert!(!old.matches_character(&world));
        let base = assets.characters[id].base.clone();
        assert_eq!(
            shot.reference_inputs(1),
            (std::slice::from_ref(&base), None)
        );
        assert_eq!(
            shot.reference_inputs(2),
            (std::slice::from_ref(&base), Some("/jetty"))
        );
        assert_eq!(
            shot.reference_inputs(3),
            (shot.references.as_slice(), Some("/jetty"))
        );
        world
            .set_npc_presence(id, false, "", false, false, "", "")
            .unwrap();
        assert!(portrait_location(&world, id).is_none());
        assert!(plan_redraws(&world, &assets, &ids, 6, 50, &BTreeMap::new()).is_empty());
        assert!(!look_of(&world, id)
            .unwrap()
            .scene_context(&world)
            .contains(&world.scene.title));
    }

    #[test]
    fn a_changed_look_redraws_the_portrait_as_an_edit_of_the_old_one() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        let mut asset = portrait(&world, &old_look, 1);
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
        assert_eq!(candidates[0].references, ["/image-files/run/base.png"]);
        assert!(candidates[0].prompt.contains("soaked through"));
        let marks = BTreeMap::from([(
            PLAYER_VISUAL_ID.to_string(),
            AppearanceMark {
                portrait_reference: PortraitReference::Current,
                ..Default::default()
            },
        )]);
        let continued = plan_redraws(
            &world,
            &assets,
            &[PLAYER_VISUAL_ID.to_string()],
            5,
            2,
            &marks,
        );
        assert_eq!(
            continued[0].references,
            ["/image-files/run/ada.png", "/image-files/run/base.png"]
        );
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
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&world, &old_look, 1));
        world.player_character.current_appearance = "soaked through".to_string();

        let ids = tracked_characters(&world, BTreeSet::new());
        let before_the_turn_is_saved: Vec<_> = plan_missing(&world, &assets, &ids, 5, "", "")
            .into_iter()
            .filter(|candidate| candidate.kind != Kind::Location)
            .collect();
        assert!(
            before_the_turn_is_saved.is_empty(),
            "the turn does not wait for a redraw"
        );

        let later = plan_redraws(&world, &assets, &ids, 5, 2, &BTreeMap::new());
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
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&world, &old_look, 1));
        world.player_character.condition = "bleeding from the cheek".to_string();
        let ids = tracked_characters(&world, BTreeSet::new());
        let candidate = plan_redraws(&world, &assets, &ids, 5, 2, &BTreeMap::new()).remove(0);
        let fresh = |url: &str| DialogVisualAsset {
            url: url.to_string(),
            ..DialogVisualAsset::default()
        };

        let mut by_hand = assets.clone();
        by_hand.characters.insert(
            PLAYER_VISUAL_ID.to_string(),
            portrait(&world, "drawn by the regenerate button", 4),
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
    fn changing_art_style_keeps_the_canonical_reference() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        let mut asset = portrait(&world, &old_look, 1);
        asset.style = "anime".to_string();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), asset);
        world.player_character.condition = "bleeding from a cut on the cheek".to_string();

        let candidates = hero_plan(&world, &assets, 5, "photorealistic");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].references, ["/image-files/run/base.png"]);
    }

    #[test]
    fn a_picture_is_left_alone_for_a_couple_of_turns_and_old_ones_are_adopted() {
        let mut world = world_with_hero();
        let mut assets = DialogVisualAssets::default();
        let old_look = look_of(&world, PLAYER_VISUAL_ID).unwrap().signature();
        assets
            .characters
            .insert(PLAYER_VISUAL_ID.to_string(), portrait(&world, &old_look, 4));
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
        let mut old = portrait(&world, "", 0);
        old.portrait_location = None;
        legacy.characters.insert(PLAYER_VISUAL_ID.to_string(), old);
        let ids = tracked_characters(&world, BTreeSet::new());
        adopt_current_looks(&world, &mut legacy, &ids, 9);
        let adopted = &legacy.characters[PLAYER_VISUAL_ID];
        assert_eq!(
            adopted.look,
            look_of(&world, PLAYER_VISUAL_ID).unwrap().signature()
        );
        assert_eq!(adopted.turn, 9);
        assert_eq!(adopted.portrait_location, scene_visual_key(&world.scene));
        assert!(
            hero_plan(&world, &legacy, 12, "").is_empty(),
            "an old picture is not redrawn just because looks are tracked now"
        );
    }
}
