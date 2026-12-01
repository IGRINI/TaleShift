use super::{blocking, AppState, Error};
use axum::http::StatusCode;
use gml_agents::bestiary_generator::{review, roster_context, Assignment, ProposalError};
use gml_llm::Backend;
use gml_world::bestiary::CreatureTemplate;
use serde_json::json;

pub(super) async fn populate(
    app: &AppState,
    client: &dyn Backend,
    job: Assignment<'_>,
    collection: &str,
    world: Option<&str>,
    binding: &gml_llm::ModelBinding,
) -> Result<Vec<CreatureTemplate>, Error> {
    let mut feedback = Vec::new();
    let mut status = StatusCode::BAD_GATEWAY;
    for _ in 0..3 {
        let store = app.store.clone();
        let id = collection.to_owned();
        let brief = job.brief.to_owned();
        let (context,roster)=blocking(move || {
            let book=store.bestiary_collection(&id)?;
            let roster=store.bestiary_generation_roster(&id)?;
            Ok((json!({"name":book.name,"setting":book.description,"roster":roster_context(&brief,&roster)}),roster))
        }).await?;
        let pack = match job.propose(client, Some(&context), &feedback).await {
            Ok(candidate) => candidate,
            Err(ProposalError::Backend(error)) => {
                return Err(Error(StatusCode::BAD_GATEWAY, error))
            }
            Err(ProposalError::Invalid(error)) => {
                status = StatusCode::BAD_GATEWAY;
                feedback.push(error);
                continue;
            }
        };
        match review(client, &job, &pack.creatures, &roster).await {
            Ok(()) => {}
            Err(ProposalError::Backend(error)) => {
                return Err(Error(StatusCode::BAD_GATEWAY, error))
            }
            Err(ProposalError::Invalid(error)) => {
                status = StatusCode::UNPROCESSABLE_ENTITY;
                feedback.push(error);
                continue;
            }
        }
        let store = app.store.clone();
        let id = collection.to_owned();
        let world = world.map(str::to_owned);
        let count = job.count;
        let art_binding = crate::image_generation_enabled(app).then(|| binding.clone());
        match blocking(move || {
            store.store_new_bestiary_members(
                &id,
                world.as_deref(),
                count,
                &pack.creatures,
                Some(&roster),
                art_binding.as_ref(),
            )?;
            Ok(pack.creatures)
        })
        .await
        {
            Ok(cards) => return Ok(cards),
            Err(Error(code, reason))
                if code == StatusCode::CONFLICT || code == StatusCode::BAD_REQUEST =>
            {
                status = code;
                feedback.push(reason);
            }
            Err(error) => return Err(error),
        }
    }
    Err(Error(status,format!("Could not create {} distinct new species after 3 attempts. {}. Try different creature roles or a smaller batch.",job.count,feedback.last().map(String::as_str).unwrap_or_default())))
}
