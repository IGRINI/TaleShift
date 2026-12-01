use std::io::Cursor;
use std::path::PathBuf;

use axum::body::Bytes;
use axum::extract::{rejection::BytesRejection, Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use gml_llm::GeneratedImage;
use image::{ImageFormat, ImageReader};
use serde_json::json;

use super::dialog::PortraitTarget;
use super::regen::PortraitPlan;
use crate::{
    dialog_visual_asset, json_response, ok_json, persist_generated_images, state_value_for_chat,
    with_chat, AppState,
};

fn uploaded_image(bytes: Bytes) -> Option<GeneratedImage> {
    let format = image::guess_format(&bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return None;
    }
    ImageReader::with_format(Cursor::new(&bytes), format)
        .decode()
        .ok()?;
    Some(GeneratedImage {
        bytes: bytes.to_vec(),
        media_type: format.to_mime_type().into(),
    })
}

fn error(status: StatusCode, message: impl ToString) -> Response {
    json_response(status, &json!({"ok": false, "error": message.to_string()}))
}

pub(crate) async fn put_portrait_base(
    State(state): State<AppState>,
    Path((chat_id, key)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let bytes = match body {
        Ok(bytes) => bytes,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return json_response(
                rejection.status(),
                &json!({"ok":false, "code":"portrait_file_too_large",
                "params":{"mib":crate::share::MAX_ENTRY_UNCOMPRESSED_BYTES / (1024 * 1024)}}),
            );
        }
        Err(rejection) => return error(rejection.status(), rejection),
    };
    let plan = match with_chat(&state, chat_id.clone(), move |rt| {
        PortraitPlan::new(rt, &key, PortraitTarget::NewBase)
    })
    .await
    {
        Ok(Some(plan)) => plan,
        Ok(None) => return error(StatusCode::NOT_FOUND, "no such character"),
        Err(response) => return response,
    };
    let image = match tokio::task::spawn_blocking(move || uploaded_image(bytes)).await {
        Ok(Some(image)) => image,
        Ok(None) => {
            return json_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!({
                    "ok": false, "code": "invalid_portrait_file"
                }),
            )
        }
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (run, images) = match persist_generated_images(&state, vec![image]).await {
        Ok(saved) => saved,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let failure = match dialog_visual_asset(&json!({"images":images,"provider":"upload"})) {
        Ok(asset) => plan
            .publish(&state, &chat_id, asset)
            .await
            .err()
            .map(|e| error(e.status, e.message)),
        Err(e) => Some(error(StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    if let Some(response) = failure {
        let run_dir = PathBuf::from(&state.config.image_output_dir).join(run);
        if let Err(e) = tokio::fs::remove_dir_all(run_dir).await {
            tracing::warn!(error=%e, "could not remove unpublished portrait upload");
        }
        return response;
    }
    match state_value_for_chat(&state, chat_id).await {
        Ok(value) => ok_json(&json!({"ok": true, "state": value})),
        Err(response) => response,
    }
}
