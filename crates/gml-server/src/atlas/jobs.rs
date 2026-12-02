use crate::{image_generation_enabled, AppState, ImageServiceError};
use axum::http::StatusCode;
use gml_llm::ModelBinding;
use gml_persistence::world_store::atlas::SavedAtlas;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Source {
    world: String,
    revision: String,
    upload_revision: String,
}

impl Source {
    fn new(world: &str, map: &SavedAtlas) -> Self {
        Self {
            world: world.into(),
            revision: map.revision(),
            upload_revision: map.upload_revision.clone(),
        }
    }

    fn matches(&self, map: &SavedAtlas) -> bool {
        self.upload_revision == map.upload_revision && self.revision == map.revision()
    }
}

struct Job {
    ticket: uuid::Uuid,
    previous_art: String,
    direction: Value,
    status: &'static str,
    error: Option<ImageServiceError>,
}

#[derive(Default)]
pub struct AtlasArtJobs {
    jobs: Mutex<HashMap<Source, Job>>,
}

pub(crate) fn status(state: &AppState, id: &str, saved: &SavedAtlas) -> Value {
    let source = Source::new(id, saved);
    let jobs = state
        .atlas_jobs
        .jobs
        .lock()
        .expect("atlas jobs lock poisoned");
    if let Some(job) = jobs
        .get(&source)
        .filter(|j| j.status != "failed" || j.previous_art == saved.art)
    {
        let mut status = json!({"status":job.status});
        if let Some(error) = &job.error {
            status["error"] = json!(error.message);
            if let Some(code) = error.code {
                status["code"] = json!(code);
            }
        }
        return status;
    }
    let status = if !saved.art.is_empty() {
        "ready"
    } else if !image_generation_enabled(state) {
        "disabled"
    } else {
        "none"
    };
    json!({"status":status})
}

pub(crate) fn schedule(
    state: &AppState,
    id: &str,
    saved: &SavedAtlas,
    binding: &ModelBinding,
    world: Option<Value>,
) {
    if !image_generation_enabled(state) {
        return;
    }
    let source = Source::new(id, saved);
    let ticket = uuid::Uuid::new_v4();
    let direction = json!([
        binding,
        world.as_ref().map(|w| json!([
            w["title"],
            w["world_lore"]["genre"],
            w["world_lore"]["tone"],
            w["world_lore"]["public_premise"],
            w["world_lore"]["world_map_prompt_en"],
            super::art::settlement_lore(&w["world_lore"])
        ]))
    ]);
    {
        let mut jobs = state
            .atlas_jobs
            .jobs
            .lock()
            .expect("atlas jobs lock poisoned");
        jobs.retain(|key, job| key.world != id || job.status != "failed" || key == &source);
        if jobs
            .get(&source)
            .is_some_and(|j| j.direction == direction && j.status != "failed")
        {
            return;
        }
        jobs.insert(
            source.clone(),
            Job {
                ticket,
                previous_art: saved.art.clone(),
                direction,
                status: "queued",
                error: None,
            },
        );
    }
    let state = state.clone();
    let id = id.to_owned();
    let binding = binding.clone();
    tokio::spawn(async move {
        let _guard = state
            .resource_lock(format!("atlas-art/{id}"))
            .lock_owned()
            .await;
        {
            let mut jobs = state
                .atlas_jobs
                .jobs
                .lock()
                .expect("atlas jobs lock poisoned");
            let Some(job) = jobs.get_mut(&source).filter(|j| j.ticket == ticket) else {
                return;
            };
            job.status = "generating";
        }
        let store = state.world_store.clone();
        let source_id = id.clone();
        let result = async {
            let (saved, world) = tokio::task::spawn_blocking(move || match world {
                Some(row) => store.world_atlas(&source_id).map(|map| (map, row)),
                None => store.atlas_art_source(&source_id),
            })
            .await
            .map_err(|e| ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| {
                ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
            })?;
            if !source.matches(&saved) {
                return Ok(());
            }
            super::art::render(&state, &id, saved, &world, &binding)
                .await
                .map(|_| ())
        }
        .await;
        let mut jobs = state
            .atlas_jobs
            .jobs
            .lock()
            .expect("atlas jobs lock poisoned");
        if let Some(job) = jobs.get_mut(&source).filter(|j| j.ticket == ticket) {
            if let Err(error) = result {
                job.status = "failed";
                job.error = Some(error);
            } else {
                jobs.remove(&source);
            }
        }
    });
}
