use super::{activity, blocking, check_scope, invalid, parse, AppState, Error};
use crate::{
    architect_state_parts, load_world_architect_state, ok_json, resolve_architect_binding,
    ArchitectStateParts,
};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use bytes::Bytes;
use gml_agents::bestiary_generator::ProposalError;
use gml_world::bestiary::CreatureTemplate;
use serde::Deserialize;
use serde_json::{json, Map, Value};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/bestiary/taxonomy/types", get(types))
        .route("/bestiary/actions/revise", post(revise))
}

async fn types(State(app): State<AppState>) -> Result<Response, Error> {
    let types = blocking(move || app.store.bestiary_creature_types()).await?;
    Ok(ok_json(&json!({"ok":true,"creature_types":types})))
}

pub(super) async fn architect_context(
    app: &AppState,
    world: Option<&str>,
) -> Result<(Value, ArchitectStateParts), Error> {
    let Some(id) = world else {
        return Ok((Value::Null, architect_state_parts(None).map_err(invalid)?));
    };
    let world = app
        .world_store
        .get_world(id)
        .map_err(|why| Error(StatusCode::INTERNAL_SERVER_ERROR, why.to_string()))?;
    let mut lore = world["world_lore"].clone();
    if let Some(fields) = lore.as_object_mut() {
        for key in [
            "world_image_url",
            "world_map_url",
            "world_image_prompt_en",
            "world_map_prompt_en",
        ] {
            fields.remove(key);
        }
    }
    let setting =
        json!({"name":world["title"], "public_premise":world["public_premise"], "lore":lore});
    let stored = load_world_architect_state(app, id)
        .await
        .map_err(|why| Error(StatusCode::INTERNAL_SERVER_ERROR, why))?;
    Ok((setting, stored))
}

#[derive(Deserialize)]
struct Revision {
    prompt: String,
    ids: Vec<String>,
    world_id: Option<String>,
    collection_id: Option<String>,
    response_language: Option<String>,
    #[serde(flatten)]
    binding: Map<String, Value>,
}

async fn revise(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Error> {
    let request: Revision = parse(&body)?;
    let prompt = request.prompt.trim();
    if prompt.is_empty() || prompt.chars().count() > 8000 {
        return Err(invalid(
            "expected an editing instruction of 1–8000 characters",
        ));
    }
    check_scope(&app, request.world_id.as_deref())?;
    let state = app.clone();
    Ok(
        activity::respond(activity::requested(&headers), async move {
            revise_cards(state, request)
                .await
                .map_err(|Error(status, reason)| (status, json!({"ok":false,"error":reason})))
        })
        .await,
    )
}

async fn revise_cards(app: AppState, request: Revision) -> Result<Value, Error> {
    let world = request.world_id.clone();
    let collection = request.collection_id.clone();
    let mut run = app.bestiary_generations.begin();
    activity::report(
        || json!({"stage":"revising","job":run.id.to_string(),"total":request.ids.len()}),
    );
    let cancelled = || json!({"ok":true,"cancelled":true,"ids":[],"changed_count":0});
    let Some(prepared) = run.until_cancelled(prepare_edits(&app, request)).await else {
        return Ok(cancelled());
    };
    let changes = prepared?;
    let registry = app.bestiary_generations.clone();
    let id = run.id;
    let save = blocking(move || {
        let changed_count = app.store.revise_bestiary_selection_if(
            world.as_deref(),
            collection.as_deref(),
            &changes,
            || registry.claim_commit(id),
        )?;
        Ok(changed_count.map(|count| {
            let ids: Vec<_> = changes.into_iter().map(|(_, card)| card.id).collect();
            json!({"ok":true,"ids":ids,"changed_count":count})
        }))
    });
    match run.until_cancelled(save).await {
        Some(result) => Ok(result?.unwrap_or_else(cancelled)),
        None => Ok(cancelled()),
    }
}

async fn prepare_edits(
    app: &AppState,
    request: Revision,
) -> Result<Vec<(CreatureTemplate, CreatureTemplate)>, Error> {
    let world = request.world_id;
    let collection = request.collection_id;
    let (cards, types, book) = {
        let store = app.store.clone();
        let world = world.clone();
        let collection = collection.clone();
        let ids = request.ids;
        blocking(move || {
            let cards =
                store.bestiary_revision_selection(world.as_deref(), collection.as_deref(), &ids)?;
            let book = collection
                .as_deref()
                .map(|id| store.bestiary_collection(id))
                .transpose()?;
            Ok((cards, store.bestiary_creature_types()?, book))
        })
        .await?
    };
    let (world_context, stored) = architect_context(app, world.as_deref()).await?;
    let binding = resolve_architect_binding(app, &request.binding, &stored)
        .await
        .map_err(invalid)?;
    let (client, _, _) = app
        .store
        .clients_for_binding(&binding.model)
        .map_err(|why| Error(StatusCode::BAD_GATEWAY, why.to_string()))?;
    if let Some(level) = &binding.reasoning_effort {
        client.set_reasoning_effort(level);
    }
    let setting = json!({"world":world_context,"collection":book.map(|b| json!({"name":b.name,"description":b.description}))});
    let language = request
        .response_language
        .unwrap_or_else(|| app.settings.response_language(None));
    gml_agents::bestiary_revision::revise(
        client.as_ref(),
        request.prompt.trim(),
        cards,
        &setting,
        types,
        &language,
    )
    .await
    .map_err(|why| match why {
        ProposalError::Backend(reason) => Error(StatusCode::BAD_GATEWAY, reason),
        ProposalError::Invalid(reason) => Error(StatusCode::UNPROCESSABLE_ENTITY, reason),
    })
}
