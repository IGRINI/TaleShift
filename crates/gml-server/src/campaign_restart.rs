use crate::{build_story_world, package_rules, resolve_story_launch, AppState};
use gml_world::World;

pub(crate) fn restart(app: &AppState, previous: &World) -> Result<World, String> {
    let story_id = previous
        .story_ref
        .as_ref()
        .map_or(previous.story_id.as_str(), |story| story.id.as_str());
    let locale = previous.world_canon.content_locale;
    let mut references = serde_json::Map::new();
    references.insert("story_id".into(), serde_json::json!(story_id));
    if let Some(hero) = &previous.char_ref {
        references.insert("character_id".into(), serde_json::json!(hero.id));
    }
    if let Some(world) = &previous.world_ref {
        references.insert("world_id".into(), serde_json::json!(world.id));
    }
    package_rules::check_refs(app, previous.ruleset(), &references)?;
    let launch = {
        let store = app.story_store.lock().expect("story store lock poisoned");
        resolve_story_launch(&store, story_id, locale)?
    };
    let seed = launch.plot.clone();
    let (mut world, _, package_atlas) = build_story_world(app, launch, locale, previous.dice_seed)?;
    let selected = previous
        .char_ref
        .as_ref()
        .map(|hero| package_rules::character(app, &hero.id).ok_or("original hero is unavailable"))
        .transpose()?;
    let hero = selected
        .as_ref()
        .and_then(|row| row.pointer("/payload/player_character"));
    if previous.ruleset() == gml_types::Ruleset::DndLegacy && hero.is_some() {
        world.seed_player_character(hero);
    }
    package_rules::start_campaign(app, previous.ruleset(), &mut world, &seed, hero)?;
    package_rules::scope_hero_origin(
        &mut world,
        selected
            .as_ref()
            .and_then(|row| row.pointer("/world_ref/id"))
            .and_then(serde_json::Value::as_str),
    );
    if let Some(atlas) = previous.world_canon.atlas.clone().or(package_atlas) {
        package_rules::install_story_atlas(&mut world, atlas, &seed)?;
    }
    world.char_ref = previous.char_ref.clone();
    Ok(world)
}
