use axum::extract::{Json, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use serde_json::json;

use crate::{chat_scope_id, history_mutation_error, json_response, ok_json, AppState};

#[derive(Deserialize)]
pub(super) struct Edit {
    text: String,
    revision: i64,
}

pub(super) async fn get(State(state): State<AppState>, Path(chat): Path<String>) -> Response {
    notes(state, chat, None).await
}

pub(super) async fn save(
    State(state): State<AppState>,
    Path(chat): Path<String>,
    Json(edit): Json<Edit>,
) -> Response {
    notes(state, chat, Some(edit)).await
}

async fn notes(state: AppState, chat: String, edit: Option<Edit>) -> Response {
    let scope = chat_scope_id();
    let result = tokio::task::spawn_blocking(move || {
        if let Some(edit) = edit {
            return state
                .store
                .save_character_notes(&scope, &chat, &edit.text, edit.revision)
                .map(|saved| match saved {
                    Some(revision) => ok_json(&json!({"ok":true, "revision":revision})),
                    None => json_response(
                        StatusCode::CONFLICT,
                        &json!({"ok":false, "code":"notes_changed"}),
                    ),
                });
        }
        let (text, revision) = state.store.character_notes(&scope, &chat)?;
        Ok(ok_json(
            &json!({"ok":true, "text":text, "revision":revision}),
        ))
    })
    .await;
    let mut response = match result {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => history_mutation_error(error),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok":false, "error":error.to_string()}),
        ),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
