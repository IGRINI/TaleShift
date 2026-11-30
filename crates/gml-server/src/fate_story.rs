use crate::{build_story_world, package_rules, resolve_story_launch, AppState};
use gml_world::World;

pub(crate) fn restart(app: &AppState, previous: &World) -> Result<World, String> {
    let story_id = previous
        .story_ref
        .as_ref()
        .map_or(previous.story_id.as_str(), |story| story.id.as_str());
    let locale = previous.world_canon.content_locale;
    let launch = {
        let store = app.story_store.lock().expect("story store lock poisoned");
        resolve_story_launch(&store, story_id, locale)?
    };
    let seed = launch.plot.clone();
    let (mut world, _) = build_story_world(app, launch, locale, previous.dice_seed)?;
    let selected = previous
        .char_ref
        .as_ref()
        .map(|hero| {
            package_rules::character(app, &hero.id).ok_or("original Fate hero is unavailable")
        })
        .transpose()?;
    package_rules::activate(
        &mut world,
        &seed,
        selected
            .as_ref()
            .and_then(|hero| hero.pointer("/payload/player_character")),
    )?;
    world.char_ref = previous.char_ref.clone();
    Ok(world)
}
