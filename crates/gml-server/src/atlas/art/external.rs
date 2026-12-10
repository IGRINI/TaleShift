use std::io::{Cursor, Write};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use gml_persistence::StoreError;
use serde::Deserialize;
use serde_json::json;
use zip::write::SimpleFileOptions;

use super::{brief::MapBrief, error, reference, render_error, revision_conflict, stored};
use crate::{visuals::prompt_model::PromptModel, zip_attachment_response, AppState};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::atlas) struct ExportRequest {
    base_revision: String,
    art_direction: Option<String>,
    connector_id: Option<String>,
    model_id: Option<String>,
}

pub(in crate::atlas) async fn export(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExportRequest>,
) -> Result<Response, Response> {
    let selection = json!({"connector_id":request.connector_id, "model_id":request.model_id});
    let binding = crate::requested_binding(
        &state,
        selection.as_object().unwrap(),
        &state.store.new_history_binding(),
    )
    .map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
    let style = state.settings.image_style(None);
    let world_id = id.clone();
    let (brief, image) = stored(&state, move |store| {
        let (saved, world) = store.atlas_art_source(&world_id)?;
        if saved.revision() != request.base_revision {
            return Ok(None);
        }
        let (image, width, height) = reference::reference(&saved.map).map_err(StoreError::Other)?;
        let brief = MapBrief::new(
            &saved.map,
            &world,
            request.art_direction.as_deref(),
            style,
            (width, height),
        );
        Ok(Some((brief, image.bytes)))
    })
    .await?
    .ok_or_else(revision_conflict)?;
    let writer = PromptModel::new(&state, &binding);
    let prompt = brief.prepare(&state, &writer).await.map_err(render_error)?;
    let data = json!({"prompt":prompt.as_str()});
    let data = crate::image_content::prepare_request(
        data.as_object().unwrap(),
        state.settings.image_content_rating(None),
    )
    .map_err(render_error)?;
    let bytes =
        tokio::task::spawn_blocking(move || archive(data["prompt"].as_str().unwrap(), &image))
            .await
            .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
            .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(zip_attachment_response(bytes, &format!("atlas-{id}.zip")))
}

fn archive(prompt: &str, image: &[u8]) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let file = SimpleFileOptions::default();
    zip.start_file(
        "map-prompt.txt",
        file.compression_method(zip::CompressionMethod::Deflated),
    )?;
    zip.write_all(prompt.as_bytes())?;
    zip.start_file(
        "map-reference.png",
        file.compression_method(zip::CompressionMethod::Stored),
    )?;
    zip.write_all(image)?;
    Ok(zip.finish()?.into_inner())
}
