use crate::{
    json_response, ok_json, resolve_architect_binding, validate_world_id_segment, AppState,
};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use bytes::Bytes;
use gml_persistence::bestiary::BestiaryError;
use gml_world::bestiary::{
    image_bytes, BestiaryPack, BestiaryQuery, CreatureTemplate, MAX_PACK_BYTES,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};

pub(crate) mod activity;
mod collections;
mod generation;
pub(crate) mod portraits;
mod revisions;

impl From<BestiaryError> for crate::share::ShareError {
    fn from(error: BestiaryError) -> Self {
        match error {
            BestiaryError::Invalid(_) | BestiaryError::Conflict(_) | BestiaryError::Missing(_) => {
                Self::Unrecognized(error.to_string())
            }
            _ => Self::Io(error.to_string()),
        }
    }
}

pub(super) fn take_world_assignment(
    archive: &mut crate::share::Archive,
    kind: crate::share::PackageKind,
) -> Result<Option<WorldAssignment>, crate::share::ShareError> {
    use crate::share::{PackageKind, ShareError};
    let (manifest, prefix) = match kind {
        PackageKind::World => (archive.manifest(PackageKind::World), ""),
        PackageKind::Story if archive.has_baked_world() => (
            archive.subtree("world/").manifest(PackageKind::World),
            "world/",
        ),
        _ => return Ok(None),
    };
    let cards = archive.take_creature_cards(prefix)?;
    let id = manifest
        .as_ref()
        .and_then(|m| m["id"].as_str())
        .map(str::trim)
        .map(str::to_owned);
    let book_ids: Vec<String> = manifest
        .as_ref()
        .and_then(|m| m.pointer("/payload/bestiary_collection_ids"))
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(|why| ShareError::Unrecognized(format!("invalid linked bestiaries: {why}")))?
        .unwrap_or_default();
    let books = archive.take_linked_books(prefix, &book_ids)?;
    match id.filter(|id| validate_world_id_segment(id)) {
        Some(world_id) => Ok(Some(WorldAssignment {
            world_id,
            cards,
            book_ids,
            books,
        })),
        None if cards.is_empty() && book_ids.is_empty() => Ok(None),
        None => Err(ShareError::Unrecognized(
            "an embedded bestiary requires a valid world id".into(),
        )),
    }
}

pub(super) struct WorldAssignment {
    pub world_id: String,
    pub cards: Vec<CreatureTemplate>,
    pub book_ids: Vec<String>,
    pub books: Vec<gml_world::bestiary::CollectionPack>,
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .merge(collections::routes())
        .merge(revisions::routes())
        .route("/bestiary", get(list))
        .route(
            "/bestiary/import",
            post(import).layer(DefaultBodyLimit::max(MAX_PACK_BYTES * 2)),
        )
        .route("/bestiary/export", get(export_query).post(export_selected))
        .route("/bestiary/generate", post(generate))
        .route("/bestiary/generate/{job}/cancel", post(cancel_job))
        .route("/bestiary/jobs/{job}/cancel", post(cancel_job))
        .route("/bestiary/{id}", get(detail))
        .route(
            "/bestiary/{id}/image",
            post(set_image).layer(DefaultBodyLimit::max(3 * 1024 * 1024)),
        )
}

pub(super) fn image_routes() -> Router<AppState> {
    Router::new()
        .route("/encounter-art/{digest}", get(encounter_image))
        .route("/bestiary/{id}/image", get(image))
}

pub(super) fn check_scene(app: &AppState, world: &str, seed: &Value) -> Result<(), String> {
    let Some(rows) = seed.pointer("/scene/creatures") else {
        return Ok(());
    };
    let rows = rows.as_array().ok_or("scene.creatures must be an array")?;
    let mut ids = std::collections::BTreeSet::new();
    let mut species = std::collections::BTreeSet::new();
    for row in rows {
        let id = row["id"].as_str().ok_or("a scene creature needs an id")?;
        if !ids.insert(id) || !gml_world::encounters::valid_instance_id(id) {
            return Err(format!("invalid or duplicate scene creature id: {id}"));
        }
        let template = row["template_id"]
            .as_str()
            .ok_or("a scene creature needs a template_id")?;
        if species.insert(template)
            && app
                .store
                .bestiary_creature(Some(world), template)
                .map_err(|e| e.to_string())?
                .is_none()
        {
            return Err(format!(
                "unknown bestiary template in this world: {template}"
            ));
        }
    }
    Ok(())
}

pub(super) fn story_archive_cards(
    store: &gml_persistence::DialogStore,
    world_id: &str,
    manifest: &Value,
) -> Result<Vec<CreatureTemplate>, crate::share::ShareError> {
    let limit = crate::share::MAX_TOTAL_UNCOMPRESSED_BYTES as usize;
    let mut cards = store.assigned_bestiary(world_id, limit)?;
    let mut bytes = 0;
    for card in &cards {
        bytes += serde_json::to_vec(card)
            .map_err(|e| crate::share::ShareError::Io(e.to_string()))?
            .len();
    }
    for instance in manifest
        .pointer("/seed/scene/creatures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = instance["template_id"].as_str().ok_or_else(|| {
            crate::share::ShareError::Unrecognized("missing scene creature template_id".into())
        })?;
        if cards.iter().any(|card| card.id == id) {
            continue;
        }
        let card = store
            .bestiary_creature(Some(world_id), id)?
            .ok_or_else(|| {
                crate::share::ShareError::Unrecognized(format!(
                    "scene creature template is unavailable: {id}"
                ))
            })?;
        bytes += serde_json::to_vec(&card)
            .map_err(|e| crate::share::ShareError::Io(e.to_string()))?
            .len();
        if bytes > limit {
            return Err(crate::share::ShareError::Unrecognized(
                "bestiary exceeds archive size limit".into(),
            ));
        }
        cards.push(card);
    }
    Ok(cards)
}

struct Error(StatusCode, String);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        json_response(self.0, &json!({"ok":false,"error":self.1}))
    }
}

impl From<BestiaryError> for Error {
    fn from(error: BestiaryError) -> Self {
        let status = match &error {
            BestiaryError::Invalid(_) => StatusCode::BAD_REQUEST,
            BestiaryError::Conflict(_) => StatusCode::CONFLICT,
            BestiaryError::Missing(_) => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self(status, error.to_string())
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error(StatusCode::BAD_REQUEST, message.into())
}

fn parse<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|e| invalid(e.to_string()))
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, BestiaryError> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(Error::from)
}

fn check_scope(app: &AppState, id: Option<&str>) -> Result<(), Error> {
    if let Some(id) = id {
        if !validate_world_id_segment(id) {
            return Err(invalid("invalid world_id"));
        }
        let world = crate::package_rules::world(app, id)
            .ok_or_else(|| Error(StatusCode::NOT_FOUND, "world not found".into()))?;
        crate::package_rules::row(&world).map_err(invalid)?;
    }
    Ok(())
}

#[derive(Default, Deserialize)]
struct Scope {
    world_id: Option<String>,
}

async fn list(
    State(app): State<AppState>,
    Query(query): Query<BestiaryQuery>,
) -> Result<Response, Error> {
    check_scope(&app, query.world_id.as_deref())?;
    let collection = query.collection_id.clone();
    let world = query.world_id.clone();
    let store = app.store.clone();
    let (page, has_more, prompts, statuses) = blocking(move || {
        let (page, more, statuses) = store.bestiary_display_page(&query)?;
        let prompts = match query.collection_id.as_deref() {
            Some(book) if !page.is_empty() => {
                let ids = page
                    .iter()
                    .map(|(card, _)| card.id.clone())
                    .collect::<Vec<_>>();
                store.bestiary_member_prompts(book, &ids)?
            }
            _ => Default::default(),
        };
        Ok((page, more, prompts, statuses))
    })
    .await?;
    if statuses.values().any(|status| status == "pending") {
        portraits::schedule(&app);
    }
    let creatures: Vec<_> = page
        .into_iter()
        .map(|(mut entry, has_image)| {
            if has_image {
                entry.image = portrait_url(&entry.id, collection.as_deref(), world.as_deref());
            }
            let prompt = prompts.get(&entry.id);
            let mut card = json!(entry);
            if let Some(status) = statuses.get(&entry.id) {
                card["image_status"] = json!(status);
            }
            if let Some(prompt) = prompt {
                card["image_prompt"] = json!(prompt);
            }
            card
        })
        .collect();
    Ok(ok_json(
        &json!({"ok":true,"creatures":creatures,"has_more":has_more}),
    ))
}

async fn fetch(app: AppState, id: String, scope: Scope) -> Result<CreatureTemplate, Error> {
    check_scope(&app, scope.world_id.as_deref())?;
    blocking(move || {
        app.store
            .bestiary_creature(scope.world_id.as_deref(), &id)?
            .ok_or(BestiaryError::Missing(id))
    })
    .await
}

async fn detail(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<Scope>,
) -> Result<Response, Error> {
    let entry = fetch(app, id, scope).await?;
    Ok(ok_json(&json!({"ok":true,"creature":entry})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageUpdate {
    image: String,
}

#[derive(Default, Deserialize)]
struct ImageScope {
    world_id: Option<String>,
    bestiary_id: Option<String>,
}

fn portrait_url(id: &str, collection: Option<&str>, world: Option<&str>) -> String {
    match (collection, world) {
        (Some(collection), _) => format!(
            "/bestiary/{id}/image?bestiary_id={}",
            urlencoding::encode(collection)
        ),
        (None, Some(world)) => format!(
            "/bestiary/{id}/image?world_id={}",
            urlencoding::encode(world)
        ),
        _ => format!("/bestiary/{id}/image"),
    }
}

async fn set_image(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ImageScope>,
    body: Bytes,
) -> Result<Response, Error> {
    if scope.world_id.is_some() && scope.bestiary_id.is_some() {
        return Err(invalid("select one portrait scope"));
    }
    check_scope(&app, scope.world_id.as_deref())?;
    let update: ImageUpdate = parse(&body)?;
    let image = if update.image.is_empty() {
        String::new()
    } else {
        portrait_url(&id, scope.bestiary_id.as_deref(), scope.world_id.as_deref())
    };
    blocking(move || match scope.bestiary_id {
        Some(collection) => app
            .store
            .set_bestiary_member_image(&collection, &id, &update.image),
        None => match scope.world_id {
            Some(world) => app
                .store
                .set_world_bestiary_image(&world, &id, &update.image),
            None => app.store.set_bestiary_image(&id, &update.image),
        },
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"image":image})))
}

async fn image(
    State(app): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ImageScope>,
) -> Result<Response, Error> {
    let entry = match scope.bestiary_id {
        Some(collection) if scope.world_id.is_none() => {
            blocking(move || app.store.bestiary_member(&collection, &id)).await?
        }
        Some(_) => return Err(invalid("select one portrait scope")),
        None => {
            fetch(
                app,
                id,
                Scope {
                    world_id: scope.world_id,
                },
            )
            .await?
        }
    };
    if entry.image.is_empty() {
        return Err(Error(StatusCode::NOT_FOUND, "creature has no image".into()));
    }
    let (mime, bytes) =
        image_bytes(&entry.image).map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(bytes),
    )
        .into_response())
}

async fn encounter_image(
    State(app): State<AppState>,
    Path(digest): Path<String>,
) -> Result<Response, Error> {
    let scope = super::chat_scope_id();
    let art =
        tokio::task::spawn_blocking(move || app.store.observed_encounter_image(&scope, &digest))
            .await
            .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let (mime, bytes) =
        art.ok_or_else(|| Error(StatusCode::NOT_FOUND, "Unknown encounter image".into()))?;
    Ok((
        [
            (header::CONTENT_TYPE, mime.as_str()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        Body::from(bytes),
    )
        .into_response())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportRequest {
    world_id: Option<String>,
    pack: Option<BestiaryPack>,
    creature: Option<CreatureTemplate>,
}

async fn import(
    State(app): State<AppState>,
    Query(scope): Query<Scope>,
    body: Bytes,
) -> Result<Response, Error> {
    let raw: Value = parse(&body)?;
    let (target, pack) = if raw.get("format").is_some() {
        (
            None,
            serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?,
        )
    } else if raw.get("id").is_some() {
        (
            None,
            BestiaryPack::new(vec![
                serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?
            ]),
        )
    } else {
        let request: ImportRequest =
            serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?;
        let pack = match (request.pack, request.creature) {
            (Some(pack), None) => pack,
            (None, Some(creature)) => BestiaryPack::new(vec![creature]),
            _ => return Err(invalid("supply exactly one pack or creature")),
        };
        (request.world_id, pack)
    };
    if target.is_some() && scope.world_id.is_some() && target != scope.world_id {
        return Err(invalid("conflicting destination worlds"));
    }
    let target = target.or(scope.world_id);
    check_scope(&app, target.as_deref())?;
    let ids: Vec<_> = pack.creatures.iter().map(|c| c.id.clone()).collect();
    blocking(move || app.store.import_bestiary(target.as_deref(), &pack)).await?;
    Ok(ok_json(&json!({"ok":true,"ids":ids,"count":ids.len()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportQuery {
    id: Option<String>,
    world_id: Option<String>,
    group: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportSelection {
    ids: Vec<String>,
    world_id: Option<String>,
}

async fn export_query(
    State(app): State<AppState>,
    Query(selection): Query<ExportQuery>,
) -> Result<Response, Error> {
    if selection.group.is_some() && selection.id.is_some() {
        return Err(invalid("select either a group or an id"));
    }
    let query = BestiaryQuery {
        world_id: selection.world_id,
        group: selection.group,
        ..Default::default()
    };
    export(app, query, selection.id.map(|id| vec![id])).await
}

async fn export_selected(State(app): State<AppState>, body: Bytes) -> Result<Response, Error> {
    let selection: ExportSelection = parse(&body)?;
    let query = BestiaryQuery {
        world_id: selection.world_id,
        ..Default::default()
    };
    export(app, query, Some(selection.ids)).await
}

async fn export(
    app: AppState,
    query: BestiaryQuery,
    ids: Option<Vec<String>>,
) -> Result<Response, Error> {
    check_scope(&app, query.world_id.as_deref())?;
    let pack = blocking(move || app.store.export_bestiary(&query, ids.as_deref())).await?;
    let mut response = axum::Json(pack).into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("attachment; filename=\"bestiary.json\""),
    );
    Ok(response)
}

async fn generate(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Error> {
    let data: Map<String, Value> = parse(&body)?;
    let state = app.clone();
    Ok(
        activity::respond(activity::requested(&headers), async move {
            let mut published = Vec::new();
            generate_cards(state, data, &mut published)
                .await
                .map_err(|Error(status, reason)| {
                    tracing::warn!(%status, "bestiary generation failed: {reason}");
                    let code = match status {
                        StatusCode::UNPROCESSABLE_ENTITY => "bestiary_cards_rejected",
                        StatusCode::BAD_GATEWAY => "model_call_failed",
                        StatusCode::CONFLICT => "bestiary_generation_conflict",
                        _ => "",
                    };
                    (status, json!({"ok":false,"error":reason,"code":code,"published":published.iter().map(|card| &card.id).collect::<Vec<_>>()}))
                })
        })
        .await,
    )
}

async fn cancel_job(
    State(app): State<AppState>,
    Path(job): Path<String>,
) -> Result<Response, Error> {
    let id = uuid::Uuid::parse_str(&job).map_err(|_| invalid("invalid bestiary job id"))?;
    Ok(ok_json(
        &json!({"ok":true,"active":app.bestiary_generations.cancel(id)}),
    ))
}

async fn generate_cards(
    app: AppState,
    data: Map<String, Value>,
    published: &mut Vec<CreatureTemplate>,
) -> Result<Value, Error> {
    let brief = data
        .get("brief")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("missing brief"))?;
    let count = match data.get("count") {
        None => 1,
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=20).contains(n))
            .ok_or_else(|| invalid("expected count 1–20"))? as usize,
    };
    if brief.trim().is_empty() || brief.chars().count() > 8000 {
        return Err(invalid("expected a brief of 1–8000 characters"));
    }
    let world_id: Option<String> = data
        .get("world_id")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| invalid("invalid world_id"))?
        .flatten();
    check_scope(&app, world_id.as_deref())?;
    let collection_id: Option<String> = data
        .get("collection_id")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| invalid("invalid collection_id"))?
        .flatten();
    let mut run = app.bestiary_generations.begin();
    activity::report(|| json!({"stage":"context","total":count,"job":run.id.to_string()}));
    let (world_context, stored) = revisions::architect_context(&app, world_id.as_deref()).await?;
    let Some(binding) = run
        .until_cancelled(resolve_architect_binding(&app, &data, &stored))
        .await
    else {
        return Ok(json!({"ok":true,"cancelled":true,"creatures":published}));
    };
    let binding = binding.map_err(invalid)?;
    let (client, _, _) = app
        .store
        .clients_for_binding(&binding.model)
        .map_err(|e| Error(StatusCode::BAD_GATEWAY, e.to_string()))?;
    if let Some(level) = &binding.reasoning_effort {
        client.set_reasoning_effort(level);
    }
    let language = data
        .get("response_language")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| app.settings.response_language(None));
    let job = gml_agents::bestiary_generator::Assignment {
        brief,
        count,
        world: &world_context,
        creature_types: {
            let store = app.store.clone();
            blocking(move || store.bestiary_creature_types()).await?
        },
        language: &language,
    };
    generation::populate(
        &app,
        client.as_ref(),
        job,
        collection_id.as_deref(),
        world_id.as_deref(),
        &binding,
        &mut run,
        published,
    )
    .await?;
    Ok(
        json!({"ok":true,"creatures":published,"model_binding":binding,"cancelled":published.len() < count}),
    )
}
