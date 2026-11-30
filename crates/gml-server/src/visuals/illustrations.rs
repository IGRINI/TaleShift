//! Pictures of a character the player asked to see.
//!
//! The game master queues one with `show_character_picture` while it narrates a
//! close look. The picture is drawn here, after the turn, from the character's
//! recorded look with their portrait as the likeness reference, and joins the
//! chat as an `illustration` event. It can be drawn again from its stored prompt.

use axum::http::StatusCode;
use gml_orchestrator::PictureRequest;
use gml_persistence::{DialogRuntime, DialogVisualAsset};
use gml_types::Event;
use serde_json::{json, Map, Value};

use super::super::{
    dialog_visual_asset, image_generation_enabled, AppState, ImageServiceError, TurnControl,
    IMAGE_PROVIDER_LOCAL,
};
use super::dialog::{look_of, portrait_references, source_for};
use super::prompts::{identity_instruction, PORTRAIT_HEIGHT, PORTRAIT_WIDTH};
use super::references::{chat_client, generate_picture};
use gml_orchestrator::session::PortraitReference;

pub(crate) const ILLUSTRATION_EVENT: &str = "illustration";

/// Draw the stored prompt, as an edit of the character's portrait when there is
/// one and the style has not changed since it was drawn.
pub(crate) async fn draw(
    state: &AppState,
    client: &dyn gml_llm::Backend,
    prompt: &str,
    portrait: Option<&DialogVisualAsset>,
    source: PortraitReference,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let portrait = portrait
        .filter(|asset| asset.has_scene_portrait())
        .ok_or_else(|| {
            ImageServiceError::new(
                StatusCode::CONFLICT,
                "the character's scene portrait is not ready",
            )
        })?;
    let references = portrait_references(portrait, source);
    let generated = generate_picture(
        state,
        client,
        identity_instruction(references.len()),
        prompt,
        &references,
        true,
        PORTRAIT_WIDTH,
        PORTRAIT_HEIGHT,
    )
    .await?;
    dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
}

fn event_data(request: &PictureRequest, prompt: &str, asset: &DialogVisualAsset) -> Value {
    let mut data = Map::new();
    data.insert("id".into(), json!(request.id));
    data.insert("character_id".into(), json!(request.character_id));
    data.insert("name".into(), json!(request.name));
    data.insert("view".into(), json!(request.view));
    data.insert("prompt".into(), json!(prompt));
    data.insert("image_url".into(), json!(asset.url));
    if !asset.provider.is_empty() {
        data.insert("provider".into(), json!(asset.provider));
    }
    if !asset.model.is_empty() {
        data.insert("model".into(), json!(asset.model));
    }
    Value::Object(data)
}

/// Draw the pictures the game master asked for this turn and add each to the
/// chat. A picture that cannot be drawn is skipped: the narration already
/// described what the player sees.
pub(crate) async fn draw_requested(
    state: &AppState,
    runtime: &mut DialogRuntime,
    control: &TurnControl,
    requests: Vec<PictureRequest>,
    turn_no: i64,
) {
    if requests.is_empty() || !image_generation_enabled(state) {
        return;
    }
    if state.settings.image_provider(None) == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none() {
        return;
    }
    let client = chat_client(runtime);
    for request in requests {
        let world = &runtime.session.world;
        let Some(look) = look_of(world, &request.character_id) else {
            continue;
        };
        let prompt =
            look.illustration_prompt(&request.view, &request.details, &look.scene_context(world));
        let portrait = runtime
            .visual_assets
            .characters
            .get(&request.character_id)
            .cloned();
        let source = if portrait
            .as_ref()
            .is_some_and(|p| p.look == look.signature())
        {
            PortraitReference::Current
        } else {
            source_for(&runtime.session, &request.character_id)
        };
        match draw(state, client.as_ref(), &prompt, portrait.as_ref(), source).await {
            Ok(asset) => publish(runtime, control, &request, &prompt, &asset, turn_no),
            Err(error) => tracing::warn!(
                picture = request.id,
                status = %error.status,
                error = %error.message,
                "character picture generation failed"
            ),
        }
    }
}

/// Add a finished picture to the chat and tell the live stream.
pub(crate) fn publish(
    runtime: &mut DialogRuntime,
    control: &TurnControl,
    request: &PictureRequest,
    prompt: &str,
    asset: &DialogVisualAsset,
    turn_no: i64,
) {
    let event = Event::new(
        ILLUSTRATION_EVENT,
        Some("GM".to_string()),
        event_data(request, prompt, asset),
        None,
    );
    runtime
        .transcript
        .push(json!({"turn": turn_no, "event": &event}));
    control.publish(event);
}

/// The stored illustration event with this id, as `(row index, data)`.
pub(crate) fn find(runtime: &DialogRuntime, id: &str) -> Option<(usize, Value)> {
    runtime
        .transcript
        .iter()
        .enumerate()
        .filter_map(|(index, row)| Some((index, row.get("event")?)))
        .filter(|(_, event)| event.get("kind").and_then(Value::as_str) == Some(ILLUSTRATION_EVENT))
        .filter_map(|(index, event)| Some((index, event.get("data")?)))
        .find(|(_, data)| data.get("id").and_then(Value::as_str) == Some(id))
        .map(|(index, data)| (index, data.clone()))
}

/// Swap the picture of a stored illustration for a freshly drawn one and return
/// the updated event data.
pub(crate) fn replace_picture(
    runtime: &mut DialogRuntime,
    id: &str,
    asset: &DialogVisualAsset,
) -> Option<Value> {
    let (index, _) = find(runtime, id)?;
    let data = runtime
        .transcript
        .get_mut(index)?
        .get_mut("event")?
        .get_mut("data")?
        .as_object_mut()?;
    data.insert("image_url".into(), json!(asset.url));
    for (key, value) in [("provider", &asset.provider), ("model", &asset.model)] {
        if value.is_empty() {
            data.remove(key);
        } else {
            data.insert(key.into(), json!(value));
        }
    }
    Some(Value::Object(data.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_event_carries_what_the_chat_shows_and_what_a_redraw_needs() {
        let request = PictureRequest {
            id: "pic-3-1".into(),
            character_id: "mira".into(),
            name: "Mira".into(),
            view: "full body".into(),
            details: "soot on the cheek".into(),
        };
        let asset = DialogVisualAsset {
            url: "/image-files/run/a.png".into(),
            provider: "local".into(),
            ..DialogVisualAsset::default()
        };
        let data = event_data(&request, "the stored prompt", &asset);
        assert_eq!(data["id"], "pic-3-1");
        assert_eq!(data["character_id"], "mira");
        assert_eq!(data["name"], "Mira");
        assert_eq!(data["prompt"], "the stored prompt");
        assert_eq!(data["image_url"], "/image-files/run/a.png");
        assert_eq!(data["provider"], "local");
        assert!(data.get("model").is_none());
        assert!(
            data.get("details").is_none(),
            "the raw GM details stay out of the transcript row"
        );
    }
}
