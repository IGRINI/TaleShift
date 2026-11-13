//! Sprites and the stage as the interface sees them in the game state.

use gml_persistence::{DialogVisualAssets, StageActor};
use serde_json::{json, Map, Value};

use super::super::PLAYER_VISUAL_ID;
use super::layout::{self, LayoutActor};

fn text<'a>(object: &'a Map<String, Value>, key: &str) -> &'a str {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn sprite_list(assets: &DialogVisualAssets, id: &str) -> Option<Value> {
    let sprites = assets.sprites_of(id);
    (!sprites.is_empty()).then(|| {
        Value::Array(
            sprites
                .iter()
                .map(|sprite| json!({"id": sprite.id, "label": sprite.label, "url": sprite.url}))
                .collect(),
        )
    })
}

fn display_name(entity: &Map<String, Value>, fallback: &str) -> String {
    ["label", "name", "public_label", "id"]
        .iter()
        .map(|key| text(entity, key))
        .find(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn scene_key(scene: &Map<String, Value>) -> String {
    ["location_id", "scene_id", "title"]
        .iter()
        .map(|key| text(scene, key))
        .find(|value| !value.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn actor_json(assets: &DialogVisualAssets, actor: &StageActor, name: &str) -> Option<Value> {
    let sprite = assets
        .sprite(&actor.id, &actor.sprite)
        .or_else(|| assets.sprites_of(&actor.id).first())?;
    let aspect = if sprite.width > 0 && sprite.height > 0 {
        (f64::from(sprite.width) / f64::from(sprite.height) * 1000.0).round() / 1000.0
    } else {
        0.0
    };
    Some(json!({
        "id": actor.id,
        "name": name,
        "sprite_id": sprite.id,
        "sprite_label": sprite.label,
        "url": sprite.url,
        "aspect": aspect,
        "x": actor.x,
        "y": actor.y,
        "scale": actor.scale,
        "flip": actor.flip,
    }))
}

/// Add each character's sprite list and the current `stage` (background plus
/// the sprites of everyone present) to the player-visible state.
pub(crate) fn decorate(state: &mut Map<String, Value>, assets: &DialogVisualAssets) {
    if let Some(npcs) = state.get_mut("npcs").and_then(Value::as_array_mut) {
        for npc in npcs {
            let Some(npc) = npc.as_object_mut() else {
                continue;
            };
            let Some(list) = npc
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| sprite_list(assets, id))
            else {
                continue;
            };
            npc.insert("sprites".to_string(), list);
        }
    }
    if let Some(player) = state
        .get_mut("player_character")
        .and_then(Value::as_object_mut)
    {
        if let Some(list) = sprite_list(assets, PLAYER_VISUAL_ID) {
            player.insert("sprites".to_string(), list);
        }
    }

    let Some(scene) = state.get("scene").and_then(Value::as_object) else {
        return;
    };
    let Some(background) = Some(text(scene, "image_url")).filter(|url| !url.is_empty()) else {
        return;
    };
    let key = scene_key(scene);
    let present: Vec<String> = scene
        .get("present_npcs")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut names: Vec<(String, String)> = Vec::new();
    if let Some(player) = state.get("player_character").and_then(Value::as_object) {
        names.push((
            PLAYER_VISUAL_ID.to_string(),
            display_name(player, PLAYER_VISUAL_ID),
        ));
    }
    for npc in state
        .get("npcs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        let id = text(npc, "id");
        if !id.is_empty() && present.iter().any(|present| present == id) {
            names.push((id.to_string(), display_name(npc, id)));
        }
    }

    let cast: Vec<LayoutActor> = names
        .iter()
        .filter(|(id, _)| !assets.sprites_of(id).is_empty())
        .map(|(id, _)| LayoutActor {
            id: id.clone(),
            sprites: assets
                .sprites_of(id)
                .iter()
                .map(|sprite| sprite.id.clone())
                .collect(),
        })
        .collect();
    if cast.is_empty() {
        return;
    }
    let stored = assets
        .stage
        .as_ref()
        .filter(|stage| stage.location_key == key)
        .map(|stage| stage.actors.as_slice())
        .unwrap_or(&[]);
    let actors: Vec<Value> = layout::arrange(stored, &cast)
        .iter()
        .filter_map(|actor| {
            let name = names
                .iter()
                .find(|(id, _)| *id == actor.id)
                .map(|(_, name)| name.as_str())
                .unwrap_or_default();
            actor_json(assets, actor, name)
        })
        .collect();
    if actors.is_empty() {
        return;
    }
    state.insert(
        "stage".to_string(),
        json!({
            "location_key": key,
            "background_url": background,
            "turn": assets.stage.as_ref().map(|stage| stage.turn).unwrap_or(0),
            "note": assets.stage.as_ref().map(|stage| stage.note.as_str()).unwrap_or_default(),
            "actors": actors,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gml_persistence::{DialogSprite, DialogStage};

    fn sprite(id: &str, label: &str) -> DialogSprite {
        DialogSprite {
            id: id.into(),
            label: label.into(),
            url: format!("/image-files/run/{id}.png"),
            width: 400,
            height: 1000,
            ..DialogSprite::default()
        }
    }

    fn state() -> Map<String, Value> {
        json!({
            "scene": {
                "location_id": "mill", "title": "Old Mill", "image_url": "/image-files/run/bg.png",
                "present_npcs": ["mira", "ghost"]
            },
            "player_character": {"name": "Kay"},
            "npcs": [
                {"id": "mira", "label": "Mira", "name": "Mira Voss"},
                {"id": "brann", "name": "Brann"},
                {"id": "ghost", "name": "Ghost"}
            ]
        })
        .as_object()
        .cloned()
        .unwrap()
    }

    #[test]
    fn present_characters_with_sprites_make_a_stage() {
        let mut assets = DialogVisualAssets::default();
        assets.upsert_sprite("mira", sprite("base", ""));
        assets.upsert_sprite("mira", sprite("armor", "Plate"));
        assets.upsert_sprite("player", sprite("base", ""));
        assets.upsert_sprite("brann", sprite("base", ""));
        assets.stage = Some(DialogStage {
            location_key: "mill".into(),
            turn: 7,
            actors: vec![layout::place("mira", "armor", 0.7, 0.88, None, true)],
            note: "Mira guards the door.".into(),
        });
        let mut state = state();
        decorate(&mut state, &assets);

        assert_eq!(state["npcs"][0]["sprites"].as_array().unwrap().len(), 2);
        assert!(state["npcs"][2].get("sprites").is_none());
        assert_eq!(state["player_character"]["sprites"][0]["id"], "base");

        let stage = &state["stage"];
        assert_eq!(stage["background_url"], "/image-files/run/bg.png");
        assert_eq!(stage["turn"], 7);
        let actors = stage["actors"].as_array().unwrap();
        let ids: Vec<_> = actors
            .iter()
            .map(|actor| actor["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["player", "mira"],
            "brann is not present and ghost has no sprite"
        );
        let mira = &actors[1];
        assert_eq!(
            (mira["name"].as_str(), mira["sprite_id"].as_str()),
            (Some("Mira"), Some("armor"))
        );
        assert_eq!(
            (mira["x"].as_f64(), mira["flip"].as_bool()),
            (Some(0.7), Some(true))
        );
        assert_eq!(mira["aspect"].as_f64(), Some(0.4));
        assert_eq!(actors[0]["name"], "Kay");
    }

    #[test]
    fn a_stage_from_another_place_is_ignored_and_no_sprites_means_no_stage() {
        let mut assets = DialogVisualAssets::default();
        assets.upsert_sprite("mira", sprite("base", ""));
        assets.stage = Some(DialogStage {
            location_key: "elsewhere".into(),
            turn: 1,
            actors: vec![layout::place("mira", "base", 0.9, 0.7, None, false)],
            note: String::new(),
        });
        let mut shown = state();
        decorate(&mut shown, &assets);
        let mira = &shown["stage"]["actors"][0];
        assert_ne!(
            mira["x"].as_f64(),
            Some(0.9),
            "default row, not the stale stage"
        );

        let mut bare = state();
        decorate(&mut bare, &DialogVisualAssets::default());
        assert!(bare.get("stage").is_none());

        let mut without_background = state();
        without_background["scene"]["image_url"] = Value::String(String::new());
        decorate(&mut without_background, &assets);
        assert!(without_background.get("stage").is_none());
    }
}
