use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gml_persistence::{visual_assets::SceneMoment, DialogRuntime, DialogVisualAsset};
use serde::Deserialize;
use serde_json::json;

use super::english::{prepared_shot, Shot};
use super::prompt_model::PromptModel;
use super::prompts::{LOCATION_HEIGHT, LOCATION_WIDTH};
use super::references::render_prepared;
use crate::{image_debug, json_response, ok_json, with_chat, AppState, ImageServiceError};

mod input;
mod references;
use input::MomentInput;
pub(crate) use input::{background, displayed};
use references::References;

const COMPOSITION: &str = "Edit image 1, the location. Keep its layout and compose one wide scene within it. \
    Show each listed figure once. Figure 1 is the player. Describe each figure by number, showing their \
    position and visible action at the end of the latest narrated events. Preserve the likeness from each \
    assigned portrait and use the current character description for clothing, condition and figures without \
    portraits. Stage them together in the location's light and perspective. One illustration, no panels or labels.";

#[derive(Deserialize)]
pub(crate) struct Request {
    location: String,
    scene_id: String,
    turn: i64,
}

fn changed() -> ImageServiceError {
    ImageServiceError::new(StatusCode::CONFLICT, "The scene changed during generation.")
        .with_code("scene_moment_changed")
}

fn chat_error(response: Response) -> ImageServiceError {
    ImageServiceError::new(response.status(), "Could not access the requested chat.")
}

pub(crate) fn retain_current(runtime: &mut DialogRuntime) {
    if runtime.visual_assets.scene_moment.is_none() {
        return;
    }
    let scene = runtime.session.world.scene_export();
    let matches = scene.as_object().is_some_and(|scene| {
        background(scene, &runtime.visual_assets)
            .and_then(|url| displayed(scene, &runtime.visual_assets, &url))
            .is_some()
    });
    if !matches {
        runtime.visual_assets.scene_moment = None;
    }
}

async fn draw(
    state: &AppState,
    input: &MomentInput,
) -> Result<DialogVisualAsset, ImageServiceError> {
    image_debug::stage("references");
    let refs = References::new(input, references::provider_limit(state).await?)?;
    let images = refs.load(state).await?;
    let source = json!({"situation":input.situation, "cast":refs.cast}).to_string();
    let writer = PromptModel::new(state, &input.binding);
    let mut prompt = prepared_shot(
        state,
        &writer,
        Shot::Scene(COMPOSITION),
        &source,
        &input.setting,
        refs.urls(),
    )
    .await?;
    prompt.direction.push_str(&refs.legend);
    let generated = render_prepared(
        state,
        &writer,
        prompt,
        &images,
        true,
        LOCATION_WIDTH,
        LOCATION_HEIGHT,
    )
    .await?;
    crate::dialog_visual_asset(&generated)
        .map_err(|why| ImageServiceError::new(StatusCode::BAD_GATEWAY, why))
}

async fn generate(
    state: &AppState,
    chat_id: &str,
    request: Request,
) -> Result<(), ImageServiceError> {
    if !crate::image_generation_enabled(state) {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Image generation disabled.",
        ));
    }
    let lock = state.resource_lock(format!("scene-moment/{chat_id}"));
    let _guard = lock.try_lock().map_err(|_| {
        ImageServiceError::new(
            StatusCode::CONFLICT,
            "A moment is already being illustrated for this chat.",
        )
        .with_code("scene_moment_busy")
    })?;
    let input = with_chat(state, chat_id.into(), MomentInput::capture)
        .await
        .map_err(chat_error)?
        .ok_or_else(|| {
            ImageServiceError::new(StatusCode::CONFLICT, "The location picture is not ready.")
                .with_code("scene_moment_no_background")
        })?;
    if request.location != input.location
        || request.scene_id != input.scene_id
        || request.turn != input.turn
    {
        return Err(changed());
    }
    let image = draw(state, &input).await?;
    image_debug::stage("save_visual");
    let store = state.store.clone();
    with_chat(state, chat_id.into(), move |runtime| {
        if !input.still_current(runtime) {
            return Err(changed());
        }
        let previous = runtime.visual_assets.scene_moment.replace(SceneMoment {
            location: input.location,
            scene_id: input.scene_id,
            background: input.background,
            cast: input.subjects.into_iter().map(|s| s.id).collect(),
            image,
        });
        if let Err(error) = store.save(runtime) {
            runtime.visual_assets.scene_moment = previous;
            return Err(ImageServiceError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                error.to_string(),
            ));
        }
        Ok(())
    })
    .await
    .map_err(chat_error)?
}

pub(crate) async fn post(
    State(state): State<AppState>,
    Path(chat): Path<String>,
    Json(request): Json<Request>,
) -> Response {
    let location = request.location.clone();
    match image_debug::track(
        &state,
        "scene_moment",
        &location,
        generate(&state, &chat, request),
    )
    .await
    {
        Ok(()) => match crate::state_value_for_chat(&state, chat).await {
            Ok(value) => ok_json(&json!({"ok":true, "state":value})),
            Err(error) => error,
        },
        Err(error) => json_response(
            error.status,
            &json!({"ok":false, "error":error.message, "code":error.code}),
        ),
    }
}
