use super::{blocking, check_scope, invalid, list, parse, AppState, Error};
use crate::ok_json;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use bytes::Bytes;
use gml_persistence::bestiary::BestiaryError;
use gml_world::bestiary::{
    BestiaryCollection, BestiaryPack, BestiaryQuery, CollectionPack, CreatureTemplate,
    COLLECTION_FORMAT, MAX_COLLECTION_BYTES,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::json;
use uuid::Uuid;

pub(super) fn routes() -> Router<AppState> {
    let archive_limit = DefaultBodyLimit::max(MAX_COLLECTION_BYTES * 2);
    let card_limit = DefaultBodyLimit::max(3 * 1024 * 1024);
    Router::new()
        .route("/bestiaries", get(index).post(create))
        .route(
            "/bestiaries/import",
            post(restore).layer(archive_limit.clone()),
        )
        .route("/bestiaries/{id}", get(detail).put(update).delete(remove))
        .route(
            "/bestiaries/{id}/creatures",
            get(members).post(create_member).layer(card_limit.clone()),
        )
        .route(
            "/bestiaries/{id}/creatures/{species}",
            get(member)
                .put(update_member)
                .delete(remove_member)
                .layer(card_limit),
        )
        .route("/bestiaries/{id}/members", post(add_members))
        .route("/bestiaries/{id}/export", get(export))
        .route("/bestiaries/{id}/import", post(import).layer(archive_limit))
        .route("/bestiaries/{id}/assign", post(assign))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    style_override: String,
}

impl Metadata {
    fn identify(self, id: String) -> BestiaryCollection {
        BestiaryCollection {
            id,
            name: self.name.trim().to_owned(),
            description: self.description.trim().to_owned(),
            style_override: self.style_override.trim().to_owned(),
        }
    }
}

async fn index(State(app): State<AppState>) -> Result<Response, Error> {
    let books = blocking(move || app.store.bestiary_collections()).await?;
    Ok(ok_json(&json!({"ok":true,"collections":books})))
}

async fn create(State(app): State<AppState>, body: Bytes) -> Result<Response, Error> {
    let metadata: Metadata = parse(&body)?;
    let book = metadata.identify(Uuid::new_v4().simple().to_string());
    let book = blocking(move || {
        app.store.create_bestiary_collection(&book)?;
        Ok(book)
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"collection":book})))
}

async fn detail(State(app): State<AppState>, Path(id): Path<String>) -> Result<Response, Error> {
    let book = blocking(move || app.store.bestiary_collection(&id)).await?;
    Ok(ok_json(&json!({"ok":true,"collection":book})))
}

async fn update(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, Error> {
    let metadata: Metadata = parse(&body)?;
    let book = metadata.identify(id);
    let book = blocking(move || {
        app.store.update_bestiary_collection(&book)?;
        Ok(book)
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"collection":book})))
}

async fn remove(State(app): State<AppState>, Path(id): Path<String>) -> Result<Response, Error> {
    blocking(move || app.store.delete_bestiary_collection(&id)).await?;
    Ok(ok_json(&json!({"ok":true})))
}

async fn members(
    state: State<AppState>,
    Path(id): Path<String>,
    Query(mut query): Query<BestiaryQuery>,
) -> Result<Response, Error> {
    if query.collection_id.as_ref().is_some_and(|book| book != &id) {
        return Err(invalid("conflicting bestiary collection ids"));
    }
    query.collection_id = Some(id);
    list(state, Query(query)).await
}

async fn member(
    State(app): State<AppState>,
    Path((id, species)): Path<(String, String)>,
) -> Result<Response, Error> {
    let card = blocking(move || app.store.bestiary_member(&id, &species)).await?;
    Ok(ok_json(&json!({"ok":true,"creature":card})))
}

async fn create_member(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, Error> {
    let card: CreatureTemplate = parse(&body)?;
    let species = blocking(move || {
        app.store.create_bestiary_member(&id, &card)?;
        Ok(card.id)
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"id":species})))
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum MemberEdit {
    Compared {
        creature: CreatureTemplate,
        expected: Box<CreatureTemplate>,
    },
    Legacy(CreatureTemplate),
}

async fn update_member(
    State(app): State<AppState>,
    Path((id, species)): Path<(String, String)>,
    body: Bytes,
) -> Result<Response, Error> {
    let (mut card, expected) = match parse::<MemberEdit>(&body)? {
        MemberEdit::Compared { creature, expected } => (creature, Some(expected)),
        MemberEdit::Legacy(creature) => (creature, None),
    };
    if card.id != species || expected.as_ref().is_some_and(|before| before.id != species) {
        return Err(invalid("the creature id must match the addressed species"));
    }
    card.image.clear();
    blocking(move || {
        app.store
            .update_bestiary_member_if_current(&id, &card, expected.as_deref())
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"id":species})))
}

async fn remove_member(
    State(app): State<AppState>,
    Path((id, species)): Path<(String, String)>,
) -> Result<Response, Error> {
    blocking(move || app.store.remove_bestiary_members(&id, &[species])).await?;
    Ok(ok_json(&json!({"ok":true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    ids: Vec<String>,
    source_bestiary_id: Option<String>,
}

async fn add_members(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, Error> {
    let selection: Selection = parse(&body)?;
    let count = selection.ids.len();
    blocking(move || match selection.source_bestiary_id {
        Some(source) => app
            .store
            .copy_bestiary_members(&source, &id, &selection.ids),
        None => app.store.add_bestiary_members(&id, &selection.ids),
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"count":count})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    world_id: String,
    ids: Vec<String>,
}

async fn assign(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, Error> {
    let assignment: Assignment = parse(&body)?;
    check_scope(&app, Some(&assignment.world_id))?;
    let count = assignment.ids.len();
    blocking(move || {
        app.store
            .assign_bestiary_members(&id, &assignment.world_id, &assignment.ids)
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"count":count})))
}

async fn export(State(app): State<AppState>, Path(id): Path<String>) -> Result<Response, Error> {
    let mut response = blocking(move || {
        let archive = app.store.export_bestiary_collection(&id)?;
        Ok(axum::Json(archive).into_response())
    })
    .await?;
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("attachment; filename=\"bestiary-collection.json\""),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct Format {
    format: Option<String>,
}

fn read_archive<T: DeserializeOwned>(body: &Bytes) -> Result<T, BestiaryError> {
    serde_json::from_slice(body).map_err(|error| BestiaryError::Invalid(error.to_string()))
}

fn import_cards(
    store: &gml_persistence::DialogStore,
    id: &str,
    body: &Bytes,
) -> Result<usize, BestiaryError> {
    let format: Format = read_archive(body)?;
    let cards = match format.format.as_deref() {
        Some(COLLECTION_FORMAT) => {
            let pack: CollectionPack = read_archive(body)?;
            pack.validate().map_err(BestiaryError::Invalid)?;
            store.import_archived_bestiary_members(id, &pack.creatures)?;
            return Ok(pack.creatures.len());
        }
        Some(_) => {
            let pack: BestiaryPack = read_archive(body)?;
            pack.validate().map_err(BestiaryError::Invalid)?;
            pack.creatures
        }
        None => vec![read_archive(body)?],
    };
    store.import_bestiary_members(id, &cards)?;
    Ok(cards.len())
}

async fn import(
    State(app): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Response, Error> {
    let count = blocking(move || import_cards(&app.store, &id, &body)).await?;
    Ok(ok_json(&json!({"ok":true,"count":count})))
}

async fn restore(State(app): State<AppState>, body: Bytes) -> Result<Response, Error> {
    let book = blocking(move || {
        let mut pack: CollectionPack = read_archive(&body)?;
        pack.validate().map_err(BestiaryError::Invalid)?;
        pack.collection.id = Uuid::new_v4().simple().to_string();
        app.store
            .restore_bestiary_collection(&pack.collection, &pack.creatures)?;
        Ok(pack.collection)
    })
    .await?;
    Ok(ok_json(&json!({"ok":true,"collection":book})))
}
