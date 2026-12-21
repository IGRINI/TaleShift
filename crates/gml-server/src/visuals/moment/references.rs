use std::io::Cursor;

use axum::http::StatusCode;
use gml_llm::ImageReference;
use image::{imageops, ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};

use super::super::references::reference_image;
use super::input::MomentInput;
use crate::{AppState, ImageServiceError, IMAGE_PROVIDER_LOCAL};

const GROK_LIMIT: usize = 3;
const SHEET_SIDE: u32 = 1024;

pub(super) async fn provider_limit(state: &AppState) -> Result<usize, ImageServiceError> {
    match state.settings.image_provider(None).as_str() {
        provider @ (gml_config::IMAGE_PROVIDER_CODEX | gml_config::IMAGE_PROVIDER_OPENAI) => {
            return Ok(super::super::remote_reference_limit(provider));
        }
        IMAGE_PROVIDER_LOCAL => {}
        _ => return Ok(GROK_LIMIT),
    }
    let sidecar = crate::ready_image_sidecar(state).await?;
    let target = gml_config::comfy::ComfyTarget::from(&state.settings.get());
    let limit = target.family.max_references();
    let health = sidecar.health_payload(Some(target)).await.ok();
    Ok(health
        .and_then(|health| health.pointer("/image/max_references")?.as_u64())
        .map_or(limit, |reported| reported.min(limit as u64) as usize))
}

pub(super) struct References<'a> {
    urls: Vec<&'a str>,
    sheet_start: Option<usize>,
    columns: usize,
    pub cast: Vec<Value>,
    pub legend: String,
}

impl<'a> References<'a> {
    pub fn new(input: &'a MomentInput, limit: usize) -> Result<Self, ImageServiceError> {
        let mut urls = vec![input.background.as_str()];
        let mut indices = Vec::new();
        for subject in &input.subjects {
            let index = subject.portrait.as_deref().map(|url| {
                if let Some(position) = urls.iter().position(|saved| *saved == url) {
                    position
                } else {
                    urls.push(url);
                    urls.len() - 1
                }
            });
            indices.push(index);
        }
        if limit == 0 || (limit == 1 && urls.len() > 1) {
            return Err(ImageServiceError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "The image provider needs more reference slots for this scene.",
            )
            .with_code("scene_moment_reference_limit"));
        }
        let sheet_start = (urls.len() > limit).then_some(limit - 1);
        let columns = sheet_start.map_or(1, |start| {
            let count = urls.len() - start;
            let side = count.isqrt();
            if side * side < count {
                side + 1
            } else {
                side
            }
        });
        let mut cast = Vec::new();
        let mut legend = String::new();
        for (index, (subject, reference)) in input.subjects.iter().zip(indices).enumerate() {
            let figure = format!("Figure {}", index + 1);
            let source = reference.map(|index| match sheet_start {
                Some(start) if index >= start => {
                    let cell = index - start;
                    format!(
                        "image {}, row {}, column {}",
                        start + 1,
                        cell / columns + 1,
                        cell % columns + 1
                    )
                }
                _ => format!("image {}", index + 1),
            });
            if let Some(source) = &source {
                legend.push_str(&format!(" {figure} uses {source} for likeness."));
            }
            cast.push(
                json!({"figure":figure, "portrait_reference":source, "character":subject.facts}),
            );
        }
        Ok(Self {
            urls,
            sheet_start,
            columns,
            cast,
            legend,
        })
    }

    pub fn urls(&self) -> &[&str] {
        &self.urls
    }

    pub async fn load(&self, state: &AppState) -> Result<Vec<ImageReference>, ImageServiceError> {
        let mut images = Vec::new();
        let mut sheet = self
            .sheet_start
            .map(|_| RgbaImage::from_pixel(SHEET_SIDE, SHEET_SIDE, Rgba([245, 245, 245, 255])));
        for (i, url) in self.urls.iter().enumerate() {
            let image = reference_image(state, url).await.ok_or_else(|| {
                ImageServiceError::new(
                    StatusCode::BAD_GATEWAY,
                    "A saved scene reference could not be read.",
                )
                .with_code("scene_moment_reference_unavailable")
            })?;
            if let Some(start) = self.sheet_start.filter(|start| i >= *start) {
                let mut canvas = sheet.take().expect("portrait sheet initialized");
                let columns = self.columns as u32;
                let rows = (self.urls.len() - start).div_ceil(self.columns) as u32;
                let cell = (i - start) as u32;
                sheet = Some(
                    tokio::task::spawn_blocking(move || {
                        let (width, height) = (SHEET_SIDE / columns, SHEET_SIDE / rows);
                        let tile = image::load_from_memory(&image.bytes)?
                            .thumbnail(width, height)
                            .into_rgba8();
                        let x = cell % columns * width + (width - tile.width()) / 2;
                        let y = cell / columns * height + (height - tile.height()) / 2;
                        imageops::overlay(&mut canvas, &tile, i64::from(x), i64::from(y));
                        Ok::<_, image::ImageError>(canvas)
                    })
                    .await
                    .map_err(sheet_error)?
                    .map_err(sheet_error)?,
                );
            } else {
                images.push(image);
            }
        }
        if let Some(sheet) = sheet {
            let bytes = tokio::task::spawn_blocking(move || {
                let mut encoded = Cursor::new(Vec::new());
                sheet.write_to(&mut encoded, ImageFormat::Png)?;
                Ok::<_, image::ImageError>(encoded.into_inner())
            })
            .await
            .map_err(sheet_error)?
            .map_err(sheet_error)?;
            images.push(ImageReference {
                bytes,
                media_type: "image/png".into(),
            });
        }
        Ok(images)
    }
}

fn sheet_error(error: impl std::fmt::Display) -> ImageServiceError {
    ImageServiceError::new(
        StatusCode::BAD_GATEWAY,
        format!("Could not assemble portrait references: {error}"),
    )
    .with_code("scene_moment_reference_unavailable")
}
