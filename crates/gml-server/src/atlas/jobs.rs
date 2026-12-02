use crate::{image_generation_enabled, AppState};
use gml_llm::ModelBinding;
use gml_persistence::world_store::atlas::SavedAtlas;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

struct Job {
    revision: String,
    ticket: uuid::Uuid,
    direction: Value,
    previous_art: String,
    status: &'static str,
    error: Option<String>,
}

#[derive(Default)]
pub struct AtlasArtJobs {
    jobs: Mutex<HashMap<String, Job>>,
}

pub(crate) fn status(state: &AppState, id: &str, saved: &SavedAtlas) -> Value {
    let jobs = state
        .atlas_jobs
        .jobs
        .lock()
        .expect("atlas jobs lock poisoned");
    if let Some(job) = jobs.get(id).filter(|j| j.revision == saved.revision()) {
        if job.status != "failed" || job.previous_art == saved.art {
            return json!({"status":job.status,"error":job.error});
        }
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
    let revision = saved.revision();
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
        if jobs.get(id).is_some_and(|j| {
            j.revision == revision && j.direction == direction && j.status != "failed"
        }) {
            return;
        }
        jobs.insert(
            id.into(),
            Job {
                revision: revision.clone(),
                ticket,
                direction,
                previous_art:saved.art.clone(),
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
            let Some(job) = jobs.get_mut(&id).filter(|j| j.ticket == ticket) else {
                return;
            };
            job.status = "generating";
        }
        let store = state.world_store.clone();
        let source_id = id.clone();
        let result = async {
            let (source, world) = tokio::task::spawn_blocking(move || {
                let source = store.world_atlas(&source_id)?;
                let row = match world {
                    Some(row) => row,
                    None => store.get_world(&source_id)?,
                };
                Ok::<_, gml_persistence::StoreError>((source, row))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            if source.revision() != revision {
                return Ok(());
            }
            super::art::render(&state, &id, source, &world, &binding)
                .await
                .map(|_| ())
                .map_err(|e| e.message)
        }
        .await;
        let mut jobs = state
            .atlas_jobs
            .jobs
            .lock()
            .expect("atlas jobs lock poisoned");
        if let Some(job) = jobs.get_mut(&id).filter(|j| j.ticket == ticket) {
            if let Err(message) = result {
                job.status = "failed";
                job.error = Some(message);
            } else {
                jobs.remove(&id);
            }
        }
    });
}
