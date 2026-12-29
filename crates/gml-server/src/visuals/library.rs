use axum::http::StatusCode;
use gml_llm::{GeneratedImage, ImageReference};
use gml_persistence::{CharacterBaseRef, CharacterStore, StoreError, CHARACTER_ASSETS_DIR};
use serde_json::{json, Value};

use super::super::{
    character_package_portrait_filename, character_prompt_field, dialog_visual_asset,
    fetch_generated_image_bytes, generate_image_once, image_extension_from_bytes,
    validate_asset_filename, AppState, ImageServiceError,
};

fn portrait_filename(bytes: &[u8]) -> Result<String, StoreError> {
    let extension = image_extension_from_bytes(bytes)
        .ok_or_else(|| StoreError::Payload("unsupported character image".into()))?;
    Ok(format!(
        "portrait_{}.{extension}",
        uuid::Uuid::new_v4().simple()
    ))
}

fn save_portrait(
    store: &mut CharacterStore,
    id: &str,
    mut player: Value,
    bytes: &[u8],
) -> Result<Value, StoreError> {
    let filename = portrait_filename(bytes)?;
    let path = format!("{CHARACTER_ASSETS_DIR}/{filename}");
    store.write_asset(id, &filename, bytes)?;
    player["portrait_url"] = json!(path);
    let result = store.snapshot_character_with_reference(id, player, Some(&path));
    if result.is_err() {
        let _ = std::fs::remove_file(store.asset_path(id, &filename));
    }
    result
}

pub(crate) fn update_snapshot(
    store: &mut CharacterStore,
    id: &str,
    player: Value,
    reference: Option<ImageReference>,
) -> Result<Value, StoreError> {
    if let Some(image) = reference {
        if store
            .get_character(id)?
            .pointer("/payload/portrait_reference")
            .is_none()
        {
            return save_portrait(store, id, player, &image.bytes);
        }
    }
    store.snapshot_character(id, player)
}

pub(crate) fn create_snapshot(
    store: &mut CharacterStore,
    title: String,
    player: Value,
    world: Option<CharacterBaseRef>,
    story: Option<CharacterBaseRef>,
    reference: Option<ImageReference>,
) -> Result<Value, StoreError> {
    let mut payload = json!({"player_character": player});
    let Some(image) = reference else {
        return store.create_character(&title, payload, world, story);
    };
    let filename = portrait_filename(&image.bytes)?;
    let path = format!("{CHARACTER_ASSETS_DIR}/{filename}");
    payload["portrait_reference"] = json!(path);
    payload["player_character"]["portrait_url"] = json!(path);
    let created = store.create_character(&title, payload, world, story)?;
    let id = created["id"].as_str().expect("new character id");
    if let Err(error) = store.write_asset(id, &filename, &image.bytes) {
        store.delete_character(id)?;
        return Err(error);
    }
    Ok(created)
}

pub(crate) fn read_portrait(
    store: &CharacterStore,
    id: &str,
    character: &Value,
) -> Result<Option<(GeneratedImage, bool)>, StoreError> {
    let reference = character
        .pointer("/payload/portrait_reference")
        .and_then(Value::as_str);
    let filename = match reference {
        Some(path) => path
            .strip_prefix("assets/")
            .filter(|name| validate_asset_filename(name).is_some())
            .ok_or_else(|| StoreError::Payload("invalid character reference path".into()))?,
        None => match character
            .pointer("/payload/player_character")
            .and_then(character_package_portrait_filename)
        {
            Some(name) => name,
            None => return Ok(None),
        },
    };
    let Some(bytes) = store
        .read_asset(id, filename)?
        .filter(|bytes| !bytes.is_empty())
    else {
        return if reference.is_some() {
            Err(StoreError::Payload(
                "the character's saved identity reference is missing".into(),
            ))
        } else {
            Ok(None)
        };
    };
    let media_type = validate_asset_filename(filename)
        .ok_or_else(|| StoreError::Payload("invalid character image".into()))?;
    Ok(Some((
        GeneratedImage {
            bytes,
            media_type: media_type.into(),
        },
        reference.is_some(),
    )))
}

pub(crate) async fn draw_portrait(
    state: &AppState,
    id: &str,
    character: &Value,
    binding: &gml_llm::ModelBinding,
    setting: &str,
) -> Result<Value, ImageServiceError> {
    crate::image_debug::track(state, "portrait", id, async {
        prepare_portrait(state, id, character, binding, setting)
            .await?
            .save(state, id)
            .await
    })
    .await
}

pub(crate) struct PreparedPortrait {
    bytes: Vec<u8>,
    expected_reference: Option<Value>,
}

pub(crate) async fn prepare_portrait(
    state: &AppState,
    id: &str,
    character: &Value,
    binding: &gml_llm::ModelBinding,
    setting: &str,
) -> Result<PreparedPortrait, ImageServiceError> {
    let failed = |message: String| ImageServiceError::new(StatusCode::BAD_GATEWAY, message);
    let player = character
        .pointer("/payload/player_character")
        .filter(|player| !character_prompt_field(player, "name").is_empty())
        .ok_or_else(|| {
            ImageServiceError::new(
                StatusCode::BAD_REQUEST,
                "the character needs a name before a portrait can be drawn",
            )
        })?;
    crate::image_debug::stage("references");
    let (stored, expected_reference) = {
        let store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        let latest = store
            .get_character(id)
            .map_err(|error| failed(error.to_string()))?;
        (
            read_portrait(&store, id, &latest).map_err(|error| failed(error.to_string()))?,
            latest.pointer("/payload/portrait_reference").cloned(),
        )
    };
    let references: Vec<_> = stored
        .into_iter()
        .map(|(image, _)| gml_llm::ImageReference {
            bytes: image.bytes,
            media_type: image.media_type,
        })
        .collect();
    let field = |key| character_prompt_field(player, key);
    let source = super::prompts::portrait_source(
        field("pronouns"),
        field("class_role"),
        &gml_world::helpers::as_str(&player["age"]),
        field("physical_type"),
        field("distinctive_features"),
        field("current_appearance"),
        &gml_orchestrator::session_payload::player_character_from_value(Some(player)).worn_appearance(),
    );
    let writer = super::prompt_model::PromptModel::new(state, binding);
    let setting = if setting.trim().is_empty() {
        field("background")
    } else {
        setting
    };
    let prompt = super::english::prepared_shot(
        state,
        &writer,
        super::english::Shot::Neutral,
        super::references::Picture::BasePortrait,
        &source.to_string(),
        setting,
        &expected_reference,
    )
    .await?
    .directed();
    let request = super::references::Picture::BasePortrait.request(!references.is_empty());
    let generated = generate_image_once(
        state,
        request.as_object().unwrap(),
        &references,
        &writer,
        &prompt,
        None,
    )
    .await?;
    let asset = dialog_visual_asset(&generated).map_err(failed)?;
    let bytes = fetch_generated_image_bytes(state, &asset.url)
        .await
        .map_err(failed)?;
    Ok(PreparedPortrait {
        bytes,
        expected_reference,
    })
}

impl PreparedPortrait {
    pub(crate) async fn save(self, state: &AppState, id: &str) -> Result<Value, ImageServiceError> {
        crate::image_debug::stage("save_portrait");
        let failed = |message: String| ImageServiceError::new(StatusCode::BAD_GATEWAY, message);
        let store = state.character_store.clone();
        let id = id.to_string();
        tokio::task::spawn_blocking(move || {
            let mut store = store.lock().expect("character store lock poisoned");
            let latest = store.get_character(&id)?;
            if latest.pointer("/payload/portrait_reference") != self.expected_reference.as_ref() {
                return Err(StoreError::Payload(
                    "the character reference changed during generation".into(),
                ));
            }
            let player = latest["payload"]["player_character"].clone();
            save_portrait(&mut store, &id, player, &self.bytes)
        })
        .await
        .map_err(|error| failed(error.to_string()))?
        .map_err(|error| failed(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_preview_and_full_sheet_snapshots_preserve_the_portable_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = CharacterStore::new(dir.path()).unwrap();
        let first = b"\x89PNG\r\n\x1a\nfirst".to_vec();
        let pc = json!({"name":"Ina"});
        let character = create_snapshot(
            &mut store,
            "Ina".into(),
            pc.clone(),
            None,
            None,
            Some(ImageReference {
                bytes: first.clone(),
                media_type: "image/png".into(),
            }),
        )
        .unwrap();
        let id = character["id"].as_str().unwrap();
        let reference = &character["payload"]["portrait_reference"];
        assert_eq!(
            reference,
            &character["payload"]["player_character"]["portrait_url"]
        );
        let variant =
            save_portrait(&mut store, id, pc.clone(), b"\x89PNG\r\n\x1a\nsecond").unwrap();
        assert_ne!(
            &variant["payload"]["player_character"]["portrait_url"],
            reference
        );
        assert_eq!(&variant["payload"]["portrait_reference"], reference);
        let saved = update_snapshot(&mut store, id, pc, None).unwrap();
        let (source, neutral) = read_portrait(&store, id, &saved).unwrap().unwrap();
        assert!(neutral);
        assert_eq!(source.bytes, first);
        let reopened = CharacterStore::new(dir.path()).unwrap();
        assert_eq!(
            &reopened.get_character(id).unwrap()["payload"]["portrait_reference"],
            reference
        );
    }
}
