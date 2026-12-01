use crate::{image_generation_enabled, AppState, ImageServiceError};
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine};
use gml_llm::ModelBinding;
use gml_persistence::bestiary::portraits::{NextPortrait, PortraitJob, PortraitOutcome};
use gml_world::bestiary::{
    BestiaryCatalog, BestiaryPack, BestiaryQuery, CreatureTemplate, MAX_IMAGE_BYTES,
};
use serde_json::json;
use std::{io::Cursor, sync::Arc, time::Duration};

struct AuthorCatalog {
    app: AppState,
    binding: ModelBinding,
}

pub(crate) fn author_catalog(app: &AppState, binding: &ModelBinding) -> Arc<dyn BestiaryCatalog> {
    Arc::new(AuthorCatalog {
        app: app.clone(),
        binding: binding.clone(),
    })
}

impl BestiaryCatalog for AuthorCatalog {
    fn creature_types(&self) -> Result<Vec<String>, String> {
        self.app.store.creature_types()
    }

    fn get(&self, world: Option<&str>, id: &str) -> Result<Option<CreatureTemplate>, String> {
        BestiaryCatalog::get(self.app.store.as_ref(), world, id)
    }

    fn search(&self, query: &BestiaryQuery) -> Result<Vec<CreatureTemplate>, String> {
        self.app.store.search(query)
    }

    fn import(&self, world: Option<&str>, pack: &BestiaryPack) -> Result<(), String> {
        self.app.store.import(world, pack)
    }

    fn publish(&self, world: Option<&str>, pack: &BestiaryPack) -> Result<(), String> {
        let binding = image_generation_enabled(&self.app).then_some(&self.binding);
        self.app
            .store
            .publish_bestiary(world, pack, binding)
            .map_err(|e| e.to_string())?;
        schedule(&self.app);
        Ok(())
    }

    fn for_encounter(
        &self,
        world: &str,
        species: &str,
    ) -> Result<Option<(CreatureTemplate, bool)>, String> {
        self.app.store.for_encounter(world, species)
    }
}

pub(crate) fn schedule(app: &AppState) {
    if !image_generation_enabled(app) {
        return;
    }
    let Ok(wake) = app
        .resource_lock("bestiary/portrait-wake".into())
        .try_lock_owned()
    else {
        return;
    };
    let app = app.clone();
    let lock = app.resource_lock("bestiary/portrait-worker".to_owned());
    tokio::spawn(async move {
        let _worker = lock.lock().await;
        drop(wake);
        if let Err(error) = drain(&app).await {
            tracing::warn!("bestiary illustration queue: {error}");
        }
    });
}

async fn drain(app: &AppState) -> Result<(), String> {
    while image_generation_enabled(app) {
        let store = app.store.clone();
        let next = tokio::task::spawn_blocking(move || store.next_bestiary_portrait())
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        match next {
            NextPortrait::Idle => return Ok(()),
            NextPortrait::Wait(seconds) => tokio::time::sleep(Duration::from_secs(seconds)).await,
            NextPortrait::Draw(job) => draw(app, job).await?,
        }
    }
    Ok(())
}

async fn draw(app: &AppState, job: PortraitJob) -> Result<(), String> {
    let inherited_style = app.settings.image_style(None);
    let result = {
        let rendering = crate::image_debug::track(app, "bestiary", &job.species, render(app, &job));
        tokio::pin!(rendering);
        loop {
            tokio::select! {
                result=&mut rendering => break result,
                _=tokio::time::sleep(Duration::from_secs(20)) => {
                    if !app.store.renew_bestiary_portrait(&job).map_err(|e|e.to_string())? {return Ok(())}
                }
            }
        }
    };
    let store = app.store.clone();
    let style_changed =
        job.brief.style.is_empty() && inherited_style != app.settings.image_style(None);
    tokio::task::spawn_blocking(move || {
        let outcome = match &result {
            Ok(image) => PortraitOutcome::Drawn(image),
            Err(error) => {
                tracing::warn!(species=%job.species,"bestiary illustration: {}",error.message);
                PortraitOutcome::Failed {
                    retryable: error.status.is_server_error()
                        || error.status == StatusCode::TOO_MANY_REQUESTS,
                }
            }
        };
        store.finish_bestiary_portrait(&job, outcome, style_changed)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

async fn render(app: &AppState, job: &PortraitJob) -> Result<String, ImageServiceError> {
    let mut body = json!({"width":768,"height":768});
    let result = crate::visuals::references::render_request(
        app,
        std::mem::take(body.as_object_mut().unwrap()),
        &[],
        &job.binding,
        Some((
            job.brief.style.clone(),
            job.brief.description.clone(),
            job.brief.size,
        )),
    )
    .await?;
    let url = result
        .pointer("/images/0/url")
        .and_then(|v| v.as_str())
        .and_then(crate::sidecar_image_path)
        .ok_or_else(|| failed("image provider returned no saved illustration"))?;
    crate::image_debug::stage("save_portrait");
    let bytes = crate::fetch_generated_image_bytes(app, &url)
        .await
        .map_err(failed)?;
    tokio::task::spawn_blocking(move || portable_image(bytes))
        .await
        .map_err(|e| failed(e.to_string()))?
}

fn failed(message: impl Into<String>) -> ImageServiceError {
    ImageServiceError::new(StatusCode::BAD_GATEWAY, message)
}

fn portable_image(mut bytes: Vec<u8>) -> Result<String, ImageServiceError> {
    let mut extension = crate::image_extension_from_bytes(&bytes)
        .ok_or_else(|| failed("unsupported illustration format"))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        let mut reader = image::ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|e| failed(e.to_string()))?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        reader.limits(limits);
        let thumbnail = reader
            .decode()
            .map_err(|e| failed(e.to_string()))?
            .thumbnail(640, 640);
        let mut output = Cursor::new(Vec::new());
        thumbnail
            .write_to(&mut output, image::ImageFormat::WebP)
            .map_err(|e| failed(e.to_string()))?;
        bytes = output.into_inner();
        extension = "webp";
    }
    let mime = if extension == "jpg" {
        "jpeg"
    } else {
        extension
    };
    Ok(format!(
        "data:image/{mime};base64,{}",
        STANDARD.encode(bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_fit_in_exportable_cards_and_keep_transparency() {
        let input = image::RgbaImage::from_pixel(1200, 900, image::Rgba([1, 2, 3, 100]));
        let mut png = Cursor::new(Vec::new());
        input.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut bytes = png.into_inner();
        bytes.resize(MAX_IMAGE_BYTES + 1, 0);
        let uri = portable_image(bytes).unwrap();
        let (mime, bytes) = gml_world::bestiary::image_bytes(&uri).unwrap();
        assert_eq!(mime, "image/webp");
        let saved = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(saved.dimensions(), (640, 480));
        assert_eq!(saved.get_pixel(0, 0)[3], 100);
    }
}
