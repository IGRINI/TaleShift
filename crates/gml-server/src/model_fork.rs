use axum::extract::{Json, Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use gml_llm::ModelBinding;
use serde_json::json;

use crate::{
    canonical_chat_bundle, chat_scope_id, history_mutation_error, json_response, ok_json,
    validate_binding_for_use, AppState,
};

pub(super) async fn post(
    State(state): State<AppState>,
    Path(source): Path<String>,
    Json(binding): Json<ModelBinding>,
) -> Response {
    if let Err(message) = validate_binding_for_use(&state, &binding).await {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false,"error":message}),
        );
    }
    let guard = state.chat_lock(&source).lock_owned().await;
    let scope = chat_scope_id();
    let app = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let id = app.store.fork_chat_with_model(&scope, &source, &binding)?;
        canonical_chat_bundle(&app.store, &scope, &id, &app.config, &app.settings)
    })
    .await;
    match result {
        Ok(Ok(bundle)) => {
            if bundle
                .pointer("/state/visuals/pending")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                if let Some(id) = bundle
                    .pointer("/state/visuals/chat_id")
                    .and_then(serde_json::Value::as_str)
                {
                    crate::visuals::deferred::schedule(&state, id);
                }
            }
            ok_json(&bundle)
        }
        Ok(Err(error)) => history_mutation_error(error),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok":false,"error":error.to_string()}),
        ),
    }
}
