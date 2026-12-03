use std::{future::Future, pin::Pin};

use gml_agents::{
    architect_map::{ArchitectMap, MapScope},
    narrative_architect::{self, NativeStudio},
    ArchitectStream,
};
use gml_llm::Backend;
use gml_prompts::{render_prompt, PromptId};
use gml_types::{ContentLocale, Ruleset};
use gml_world::{
    atlas::{default_biomes, factions_for_lore, WorldAtlas},
    World, WorldLore, WorldSpec,
};
use serde_json::{json, Map, Value};

use super::architect::sites::{edited_site, plan, SiteResult};
use crate::{AppState, PackageRef};

struct BriefMap {
    map: WorldAtlas,
}

impl ArchitectStream for BriefMap {
    fn world_map(&mut self) -> Option<&mut (dyn ArchitectMap + '_)> {
        Some(self)
    }

    fn delta(&mut self, _: &str, _: &str, _: &str) {}
    fn tool(&mut self, _: &Value, _: &str) {}
}

impl ArchitectMap for BriefMap {
    fn scope(&self) -> MapScope {
        MapScope::Story
    }

    fn images_enabled(&self) -> bool {
        false
    }

    fn validate_sites<'a>(
        &'a mut self,
        ids: &'a [&'a str],
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            for id in ids {
                if self.map.site(id).is_none() {
                    return Err(format!(
                        "Unknown mapped place {id}. Search or create it first."
                    ));
                }
            }
            Ok(())
        })
    }

    fn execute<'a>(
        &'a mut self,
        args: &'a Map<String, Value>,
        _: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            match plan(args, &self.map, MapScope::Story, None)? {
                SiteResult::Read(result) => Ok(result),
                SiteResult::Edit { edits, place_id } => {
                    self.map = self.map.edited(edits)?;
                    edited_site(&self.map, MapScope::Story, &place_id)
                }
            }
        })
    }
}

pub(crate) async fn build(
    app: &AppState,
    client: &dyn Backend,
    brief: &str,
    mode: Ruleset,
    locale: ContentLocale,
    world_id: &str,
    hero: Option<(&Value, Option<&str>)>,
) -> Result<(World, Value, WorldAtlas), String> {
    let dice_seed = World::new_dice_seed();
    let spec = WorldSpec {
        seed: dice_seed.to_string(),
        ..Default::default()
    };
    let (source, atlas) = if world_id.is_empty() {
        let atlas = WorldAtlas::generate_with_factions(
            dice_seed as u32,
            Default::default(),
            default_biomes(),
            factions_for_lore(&WorldLore::default(), locale),
        )?;
        (None, atlas)
    } else {
        let (lore, version, atlas) = crate::resolve_saved_world_lore(app, world_id, &spec)?;
        (Some((lore, version)), atlas)
    };
    let lore = source
        .as_ref()
        .map(|(lore, _)| gml_agents::story_architect_world_lore_block(&json!(lore)));
    let mut map = BriefMap { map: atlas };
    let hero = hero.map(|(sheet, home_world)| {
        let origin = sheet["origin_site_id"]
            .as_str()
            .filter(|_| home_world.is_none_or(|id| id == world_id))
            .and_then(|id| map.map.site(id));
        json!({"name":sheet["name"], "background":sheet["background"],
            "mapped_origin":origin.map(|site| json!({"place_id":site.place_id,"name":site.name}))})
        .to_string()
    });
    let prompt = render_prompt(
        PromptId::StoryArchitectLaunchBrief,
        json!({"brief":brief, "hero":hero}),
    )
    .map_err(|why| why.to_string())?;
    let draft = json!({});
    let output = match mode {
        Ruleset::Narrative => {
            narrative_architect::turn(
                NativeStudio::Story,
                client,
                &[],
                lore.as_slice(),
                &draft,
                &prompt,
                false,
                &mut map,
            )
            .await
        }
        Ruleset::DndLegacy => {
            gml_agents::story_architect_turn(
                client,
                &[],
                lore.as_deref().unwrap_or_default(),
                &draft,
                &prompt,
                &mut map,
            )
            .await
        }
    }
    .map_err(|why| why.to_string())?;
    let mut seed = output
        .draft
        .ok_or("The story architect did not save a playable opening.")?;
    if mode == Ruleset::DndLegacy {
        seed = gml_agents::seed::apply_brief_display_names(seed, brief);
    }
    let scene = seed
        .get_mut("scene")
        .and_then(Value::as_object_mut)
        .ok_or("The story architect did not save an opening scene.")?;
    scene.entry("items").or_insert_with(|| json!([]));
    scene.entry("exits").or_insert_with(|| json!([]));
    if seed.get("npcs").is_none() {
        seed["npcs"] = json!([]);
    }
    crate::package_rules::stamp(&mut seed, mode);
    let world = if let Some((lore, version)) = source {
        let mut world = World::compose_authored_for_locale(&spec, lore, &seed, locale);
        world.world_ref = Some(PackageRef {
            id: world_id.into(),
            version,
        });
        world
    } else {
        World::from_seed_with_dice_seed_for_locale(&seed, dice_seed, locale)
    };
    Ok((world, seed, map.map))
}
