use super::{activity, blocking, AppState, Error};
use crate::architect::ArchitectBinding;
use axum::http::StatusCode;
use gml_agents::bestiary_generator::{review, roster_context, Assignment, ProposalError};
use gml_llm::Backend;
use gml_world::bestiary::{BestiarySpeciesSummary, CreatureTemplate};
use serde_json::{json, Value};

fn proposal_error(stage: &str, error: ProposalError) -> Error {
    match error {
        ProposalError::Backend(reason) => {
            Error(StatusCode::BAD_GATEWAY, format!("{stage}: {reason}"))
        }
        ProposalError::Invalid(reason) => Error(StatusCode::UNPROCESSABLE_ENTITY, reason),
    }
}

async fn collection_context(
    app: &AppState,
    collection: Option<&str>,
    brief: &str,
) -> Result<(Option<Value>, Vec<BestiarySpeciesSummary>), Error> {
    let Some(id) = collection.map(str::to_owned) else {
        return Ok((None, Vec::new()));
    };
    let store = app.store.clone();
    let brief = brief.to_owned();
    blocking(move || {
        let book = store.bestiary_collection(&id)?;
        let roster = store.bestiary_generation_roster(&id)?;
        let context = json!({
            "name": book.name,
            "setting": book.description,
            "roster": roster_context(&brief, &roster),
        });
        Ok((Some(context), roster))
    })
    .await
}

pub(super) async fn populate(
    app: &AppState,
    client: &dyn Backend,
    job: Assignment<'_>,
    collection: Option<&str>,
    world: Option<&str>,
    binding: &ArchitectBinding,
    run: &mut activity::Generation,
    published: &mut Vec<CreatureTemplate>,
) -> Result<(), Error> {
    let count = job.count;
    let limit = if collection.is_some() { 3 } else { 2 };
    let effort = binding
        .reasoning_effort
        .clone()
        .unwrap_or_else(|| app.settings.role_settings("gm", None).effort);
    tracing::info!(
        collection,
        world,
        model = binding.model.model_id(),
        count,
        "starting bestiary generation"
    );
    while published.len() < count && !run.stopped() {
        let current = published.len() + 1;
        let mut feedback = Vec::new();
        loop {
            let attempt = feedback.len() + 1;
            let (context, roster) = collection_context(app, collection, job.brief).await?;
            let prepare = async {
                let report = |received| {
                    activity::report(|| {
                        json!({
                            "stage":"draft", "first":current, "last":current, "received":received, "total":count,
                            "attempt":attempt, "limit":limit, "model":binding.model.model_id(), "effort":effort,
                        })
                    })
                };
                let (card, note) = job
                    .propose_one(
                        client,
                        context.as_ref(),
                        published,
                        &feedback,
                        activity::enabled().then_some(&report),
                    )
                    .await
                    .map_err(|error| proposal_error("Drafting species", error))?;
                activity::report(|| json!({"stage":"drafted","names":[card.name],"note":note}));
                if !roster.is_empty() {
                    activity::report(
                        || json!({"stage":"review","existing":roster.len(),"name":card.name}),
                    );
                    review(client, &job, std::slice::from_ref(&card), &roster)
                        .await
                        .map_err(|error| proposal_error("Reviewing species", error))?;
                }
                Ok(card)
            };
            let Some(draft) = run.until_cancelled(prepare).await else {
                return Ok(());
            };
            let result = match draft {
                Ok(card) => {
                    activity::report(|| json!({"stage":"save","name":card.name}));
                    let store = app.store.clone();
                    let art = crate::image_generation_enabled(app).then(|| binding.model.clone());
                    let book = collection.map(str::to_owned);
                    let world = world.map(str::to_owned);
                    let cancelled = run.cancelled.clone();
                    blocking(move || {
                        if *cancelled.borrow() {
                            return Ok(None);
                        }
                        let mut pack = gml_world::bestiary::BestiaryPack::new(vec![card]);
                        if let Some(id) = book {
                            store.store_new_bestiary_members(
                                &id,
                                world.as_deref(),
                                1,
                                &pack.creatures,
                                Some(&roster),
                                art.as_ref(),
                            )?;
                        } else {
                            store.publish_bestiary(world.as_deref(), &pack, art.as_ref())?;
                        }
                        Ok(pack.creatures.pop())
                    })
                    .await
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(Some(card)) => {
                    super::portraits::schedule(app);
                    tracing::info!(species = %card.id, current, count, attempt, "published bestiary species");
                    activity::report(
                        || json!({"stage":"published","id":card.id,"name":card.name,"current":current,"total":count}),
                    );
                    published.push(card);
                    break;
                }
                Ok(None) => return Ok(()),
                Err(Error(code, reason))
                    if code == StatusCode::UNPROCESSABLE_ENTITY
                        || (collection.is_some()
                            && matches!(code, StatusCode::CONFLICT | StatusCode::BAD_REQUEST)) =>
                {
                    tracing::info!(attempt, current, %code, "bestiary draft rejected: {reason}");
                    if attempt == limit {
                        let status = if code == StatusCode::BAD_REQUEST {
                            StatusCode::UNPROCESSABLE_ENTITY
                        } else {
                            code
                        };
                        return Err(Error(status, format!("Could not create species {current} of {count} after {limit} attempts. {reason}")));
                    }
                    activity::report(
                        || json!({"stage":"retry","current":current,"attempt":attempt+1,"limit":limit,"reason":reason}),
                    );
                    feedback.push(reason);
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}
