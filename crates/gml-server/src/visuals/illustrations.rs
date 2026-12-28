use axum::http::StatusCode;
use gml_orchestrator::{HandoutKind, PictureRequest, PictureSubject};
use gml_persistence::{DialogRuntime, DialogVisualAsset};
use serde_json::{json, Value};

use super::super::{dialog_visual_asset, AppState, ImageServiceError};
use super::dialog::portrait_references;
use super::english::Shot;
use super::prompts::identity_instruction;
use super::references::{generate_picture, Picture};
use gml_orchestrator::session::PortraitReference;

pub(crate) const ILLUSTRATION_EVENT: &str = "illustration";

/// Draw the stored prompt, as an edit of the character's portrait when there is
/// one and the style has not changed since it was drawn.
pub(crate) async fn draw(
    state: &AppState,
    writer: &super::prompt_model::PromptModel<'_>,
    prompt: &str,
    setting: &str,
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
        writer,
        Shot::Scene(identity_instruction(references.len())),
        prompt,
        setting,
        &references,
        None,
        Picture::Illustration,
    )
    .await?;
    dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
}

pub(super) async fn draw_handout(
    state: &AppState,
    writer: &super::prompt_model::PromptModel<'_>,
    kind: HandoutKind,
    prompt: &str,
) -> Result<DialogVisualAsset, ImageServiceError> {
    let generated = generate_picture(
        state,
        writer,
        Shot::Handout(kind),
        prompt,
        "",
        &[],
        None,
        Picture::Handout(kind),
    )
    .await?;
    dialog_visual_asset(&generated)
        .map_err(|message| ImageServiceError::new(StatusCode::BAD_GATEWAY, message))
}

pub(super) fn pending_data(request: &PictureRequest, prompt: &str) -> Value {
    let mut data = json!({
        "id": request.id,
        "name": request.name,
        "prompt": prompt,
        "image_url": "",
        "status": "pending",
    });
    match &request.subject {
        PictureSubject::Character { character_id, view } => {
            data["character_id"] = json!(character_id);
            data["view"] = json!(view);
        }
        PictureSubject::Handout(kind) => data["handout_kind"] = json!(kind),
    }
    data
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
    if data.contains_key("status") {
        data.insert("status".into(), json!("ready"));
    }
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
            subject: PictureSubject::Character {
                character_id: "mira".into(),
                view: "full body".into(),
            },
            name: "Mira".into(),
            details: "soot on the cheek".into(),
        };
        let data = pending_data(&request, "the stored prompt");
        assert_eq!(data["id"], "pic-3-1");
        assert_eq!(data["character_id"], "mira");
        assert_eq!(data["name"], "Mira");
        assert_eq!(data["prompt"], "the stored prompt");
        assert_eq!(data["view"], "full body");
        assert_eq!(data["image_url"], "");
        assert_eq!(data["status"], "pending");
        assert!(data.get("handout_kind").is_none());
        assert!(data.get("model").is_none());
        assert!(
            data.get("details").is_none(),
            "the raw GM details stay out of the transcript row"
        );
    }
}
