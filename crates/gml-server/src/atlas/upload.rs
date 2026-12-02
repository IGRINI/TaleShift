use std::io::Cursor;

use axum::body::Bytes;
use axum::extract::{rejection::BytesRejection, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader};
use serde::Deserialize;
use serde_json::json;

use super::{error, revision_conflict, stored, studio_response, MapQuery};
use crate::{json_response, ok_json, AppState};

pub(super) const MAX_BYTES: usize = crate::share::MAX_ENTRY_UNCOMPRESSED_BYTES as usize;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_DECODE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
pub(super) enum DecodeError {
    Invalid,
    Dimensions,
}

impl From<ImageError> for DecodeError {
    fn from(error: ImageError) -> Self {
        match error {
            ImageError::Limits(_) => Self::Dimensions,
            _ => Self::Invalid,
        }
    }
}

impl From<DecodeError> for String {
    fn from(error: DecodeError) -> Self {
        match error {
            DecodeError::Invalid => "Choose a readable PNG, JPEG or WebP atlas image".into(),
            DecodeError::Dimensions => {
                "Atlas image exceeds the supported dimensions or decoder memory budget".into()
            }
        }
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<(ImageFormat, DynamicImage), DecodeError> {
    let format = image::guess_format(bytes)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(DecodeError::Invalid);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(DecodeError::Dimensions);
    }
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok((format, image))
}

fn invalid_image(problem: DecodeError) -> Response {
    let (code, params) = match problem {
        DecodeError::Invalid => ("invalid_atlas_image", json!({})),
        DecodeError::Dimensions => (
            "atlas_image_dimensions",
            json!({"max_side":MAX_SIDE, "max_megapixels":MAX_PIXELS / (1024 * 1024)}),
        ),
    };
    json_response(
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({
            "ok":false, "code":code, "params":params, "error":String::from(problem)
        }),
    )
}

#[derive(Deserialize)]
pub(super) struct UploadQuery {
    base_revision: String,
}

pub(super) async fn put(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<UploadQuery>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    let bytes = body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            json_response(rejection.status(), &json!({
                "ok":false, "code":"atlas_file_too_large", "params":{"mib":MAX_BYTES / (1024*1024)},
                "error":"Atlas image exceeds the package file size limit"
            }))
        } else {
            error(rejection.status(), rejection)
        }
    })?;
    let decoding = state
        .resource_lock("atlas-upload".into())
        .lock_owned()
        .await;
    let (extension, bytes) = tokio::task::spawn_blocking(move || {
        let _guard = decoding;
        decode(&bytes).map(|(format, _)| (format.extensions_str()[0], bytes))
    })
    .await
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?
    .map_err(invalid_image)?;
    let world = id.clone();
    let saved = stored(&state, move |store| {
        store.save_uploaded_atlas_art(&world, &query.base_revision, extension, &bytes)
    })
    .await?
    .ok_or_else(revision_conflict)?;
    let view = studio_response(&state, &id, &saved, &MapQuery::default())
        .map_err(|why| error(StatusCode::BAD_REQUEST, why))?;
    Ok(ok_json(&view))
}
