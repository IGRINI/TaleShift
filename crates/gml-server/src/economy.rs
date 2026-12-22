use super::{chat_scope_id, json_response, ok_json, AppState, ModelBinding};
use axum::{
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Extension, Json,
};
use gml_world::economy::Spec;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn model(state: &AppState, chat: &ModelBinding) -> Option<(String, String)> {
    let settings = state.settings.get();
    if settings.get("loot_enabled") == Some(&Value::Bool(false)) {
        return None;
    }
    let binding = settings
        .get("loot_binding")
        .and_then(|v| serde_json::from_value::<ModelBinding>(v.clone()).ok());
    let selected = binding
        .as_ref()
        .filter(|b| b.connector_id() == chat.connector_id());
    let effort = if binding.is_some() && selected.is_none() {
        "default"
    } else {
        settings
            .get("loot_reasoning_effort")
            .and_then(Value::as_str)
            .unwrap_or("default")
    };
    Some((
        selected.unwrap_or(chat).model_id().to_string(),
        effort.to_string(),
    ))
}

pub(super) async fn catalog() -> Response {
    ok_json(&gml_world::economy::catalog(""))
}

pub(super) async fn estimate(Json(spec): Json<Spec>) -> Response {
    match spec.quote(gml_world::bestiary::LootQuality::Common, None, None) {
        Ok(value) => ok_json(&json!({"ok":true,"estimate":value})),
        Err(error) => json_response(StatusCode::BAD_REQUEST, &json!({"ok":false,"error":error})),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registration {
    turn_count: i64,
    items: Vec<Entry>,
    #[serde(default)]
    preview: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    spec: Spec,
}

pub(super) async fn register(
    State(state): State<AppState>,
    Path(id): Path<String>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(batch): Json<Registration>,
) -> Response {
    if !super::voice_studio::local_editor(peer.map(|Extension(info)| info.0), &headers) {
        return json_response(
            StatusCode::FORBIDDEN,
            &json!({"ok":false,"code":"local_only"}),
        );
    }
    if batch.items.is_empty() || batch.items.len() > 100 {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false,"error":"Provide 1 to 100 existing items"}),
        );
    }
    let lock = state.chat_lock(&id);
    let guard = lock.lock_owned().await;
    let store = state.store.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        store.with_runtime(&chat_scope_id(), &id, |rt| -> Result<Value, String> {
            if rt.turn_count != batch.turn_count {
                return Err("Chat changed; reload before registering".into());
            }
            let prior = rt.session.world.economy.clone();
            let revision = rt.session.world.player_character.card_revision;
            let registered = batch.items.into_iter()
                .map(|item| rt.session.world.register_good(&item.name, item.spec))
                .collect::<Result<Vec<_>, _>>();
            let outcome = registered.and_then(|items| {
                if !batch.preview {
                    rt.session.world.player_character.card_revision += 1;
                    store.save(rt).map_err(|why| why.to_string())?;
                }
                Ok(json!({
                    "ok": true, "preview": batch.preview, "items": items,
                    "turn_count":rt.turn_count, "wallet": rt.session.world.player_character.wallet
                }))
            });
            if batch.preview || outcome.is_err() {
                rt.session.world.economy = prior;
                rt.session.world.player_character.card_revision = revision;
            }
            outcome
        })
    }).await;
    match result {
        Ok(Ok(Some(Ok(value)))) => ok_json(&value),
        Ok(Ok(Some(Err(why)))) => {
            json_response(StatusCode::CONFLICT, &json!({"ok":false,"error":why}))
        }
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok":false,"error":"Unknown chat"}),
        ),
        _ => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok":false,"error":"Failed to register goods"}),
        ),
    }
}
