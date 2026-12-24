use super::{json_response, ok_json, with_owned_chat, AppState, ModelBinding};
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
    let result = with_owned_chat(&state, id, move |store, mut rt| {
        if rt.turn_count != batch.turn_count {
            return Ok(Err("Chat changed; reload before registering".to_owned()));
        }
        let mut items = Vec::with_capacity(batch.items.len());
        for item in batch.items {
            match rt.session.world.register_good(&item.name, item.spec) {
                Ok(registered) => items.push(registered),
                Err(error) => return Ok(Err(error)),
            }
        }
        let result = json!({
            "ok": true, "preview": batch.preview, "items": items,
            "turn_count": rt.turn_count, "wallet": rt.session.world.player_character.wallet
        });
        if !batch.preview {
            rt.session.world.player_character.card_revision += 1;
            store.save_owned(rt)?;
        }
        Ok(Ok(result))
    })
    .await;
    match result {
        Ok(Ok(value)) => ok_json(&value),
        Ok(Err(why)) => json_response(StatusCode::CONFLICT, &json!({"ok":false,"error":why})),
        Err(response) => response,
    }
}
