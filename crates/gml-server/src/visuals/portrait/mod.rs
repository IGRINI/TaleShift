use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use image::{codecs::jpeg::JpegEncoder, ImageReader};
use sha2::{Digest, Sha256};
use std::{collections::VecDeque, io::Cursor};
use tokio::sync::Mutex;

mod detector;
use detector::Face;

type CacheEntry = ([u8; 32], Option<Bytes>);
static PREVIEWS: Mutex<VecDeque<CacheEntry>> = Mutex::const_new(VecDeque::new());

#[derive(serde::Deserialize)]
pub(crate) struct Preview {
    portrait: Option<String>,
}

impl Preview {
    pub(crate) async fn response(&self, bytes: impl Into<Bytes>, mime: &str) -> Response {
        let bytes = bytes.into();
        if self.portrait.as_deref() == Some("1") {
            if let Some(preview) = cached(bytes.clone()).await {
                return ([(axum::http::header::CONTENT_TYPE, "image/jpeg")], preview)
                    .into_response();
            }
        }
        ([(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response()
    }
}

async fn cached(source: Bytes) -> Option<Bytes> {
    let key = tokio::task::spawn_blocking({
        let source = source.clone();
        move || <[u8; 32]>::from(Sha256::digest(&source))
    })
    .await
    .ok()?;
    let mut entries = PREVIEWS.lock().await;
    if let Some((_, preview)) = entries.iter().find(|(hash, _)| hash == &key) {
        return preview.clone();
    }
    let preview = tokio::task::spawn_blocking(move || render(&source))
        .await
        .ok()?;
    if entries.len() >= 64 {
        entries.pop_front();
    }
    entries.push_back((key, preview.clone()));
    preview
}

fn render(source: &[u8]) -> Option<Bytes> {
    let reader = || {
        ImageReader::new(Cursor::new(source))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    if height < 32
        || u64::from(width) * 4 <= u64::from(height) * 3
        || u64::from(width) * u64::from(height) > 20_000_000
    {
        return None;
    }
    let image = reader()?.decode().ok()?;
    let faces = detector::detect(&image).ok()?;
    let (left, span) = window(width, height, &faces)?;
    let crop = image.crop_imm(left, 0, span, height);
    let preview = if height > 1024 {
        crop.thumbnail(768, 1024)
    } else {
        crop
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode_image(&preview.into_rgb8())
        .ok()?;
    Some(jpeg.into())
}

fn window(width: u32, height: u32, faces: &[Face]) -> Option<(u32, u32)> {
    let area = |face: &Face| face.width * face.height;
    let main = faces.iter().max_by(|a, b| area(a).total_cmp(&area(b)))?;
    if faces
        .iter()
        .filter(|face| area(face) >= area(main) * 0.5)
        .count()
        != 1
    {
        return None;
    }
    let center = main.x * width as f32;
    let head = (main.width * width as f32).max(main.height * height as f32 * 0.75);
    let margin = head * 1.8;
    for ratio in [9.0 / 16.0, 3.0 / 4.0] {
        let span = (height as f32 * ratio).round();
        let left = (center - span / 2.0)
            .clamp(0.0, width as f32 - span)
            .round();
        if left <= (center - margin).max(0.0) && left + span >= (center + margin).min(width as f32)
        {
            return Some((left as u32, span as u32));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f32, width: f32) -> Face {
        Face {
            x,
            y: 0.3,
            width,
            height: width * 1.5,
            score: 0.95,
        }
    }

    #[test]
    fn widens_for_shoulders_and_preserves_ambiguous_frames() {
        assert_eq!(window(1280, 960, &[face(0.5, 0.1)]), Some((370, 540)));
        assert_eq!(window(1280, 960, &[face(0.5, 0.13)]), Some((280, 720)));
        assert_eq!(window(1280, 960, &[face(0.5, 0.3)]), None);
        assert_eq!(window(1280, 960, &[]), None);
        assert_eq!(window(1280, 960, &[face(0.2, 0.1), face(0.8, 0.1)]), None);
        assert_eq!(
            window(1280, 960, &[face(0.2, 0.04), face(0.9, 0.1)]),
            Some((740, 540))
        );
    }
}
