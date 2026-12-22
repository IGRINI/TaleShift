use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use gml_orchestrator::chapters::{prepare, public_text, request_tokens};
use gml_orchestrator::compact::estimate_tokens;
use gml_persistence::{ChapterCommit, ChapterSource, DialogRuntime, StoreError};
use serde_json::json;

use crate::{
    canonical_chat_bundle, chat_scope_id, history_mutation_error, json_response, ok_json, payload,
    visuals, AbortTaskOnDrop, AppState, TurnControl,
};

fn playable(rt: &DialogRuntime) -> bool {
    rt.turn_count > 0
        && rt
            .transcript
            .iter()
            .any(|row| row["event"]["kind"] == "player")
}

pub(super) fn estimate(rt: &DialogRuntime, settings: &gml_config::RuntimeSettings) -> i64 {
    let usage = rt
        .transcript
        .iter()
        .rev()
        .take_while(|row| row["turn"].as_i64() == Some(rt.turn_count))
        .map(|row| &row["event"])
        .find(|event| event["kind"] == "meta" && event["data"]["scope"] == "gm")
        .map(|event| &event["data"]);
    let Some(input) = usage.and_then(|m| m["in"].as_i64()).filter(|n| *n > 0) else {
        return request_tokens(&rt.session, settings);
    };
    let output = usage
        .and_then(|m| m["out"].as_i64())
        .unwrap_or_default()
        .max(0);
    let trailing = rt
        .session
        .gm_messages
        .iter()
        .rev()
        .take_while(|m| m["role"] == "tool")
        .map(|m| estimate_tokens(&m.to_string()))
        .sum::<i64>();
    input.saturating_add(output).saturating_add(trailing)
}

pub(super) async fn automatic(
    state: &AppState,
    mut rt: DialogRuntime,
    source: ChapterSource,
    input: &str,
    control: &TurnControl,
) -> Result<(DialogRuntime, Option<ChapterCommit>), String> {
    if !playable(&rt) {
        return Ok((rt, None));
    }
    rt.session.compaction.request_checked = true;
    let limit = rt.session.compaction.gm_history_tokens;
    let usage = estimate(&rt, &state.settings)
        .saturating_add(estimate_tokens(input))
        .saturating_mul(100)
        / limit.max(1);
    if usage < 75 && rt.session.chapter_pending_limit.is_none() {
        return Ok((rt, None));
    }
    control.publish(gml_types::Event::new(
        "chapter_check",
        None,
        json!({}),
        None,
    ));
    let language = state.settings.response_language(None);
    let store = state.store.clone();
    let task = tokio::spawn(async move {
        let visible = public_text(&payload::replay_events(&mut rt));
        let result = prepare(&rt.session, visible, &language, false).await;
        let commit = match result {
            Ok(Some(handoff)) => Some(
                store
                    .stage_chapter(&mut rt, source, handoff)
                    .map_err(|e| e.to_string())?,
            ),
            other => {
                if usage >= 90 {
                    rt.session.compact_scene(limit).await?;
                    rt.session.chapter_pending_limit = Some(limit);
                }
                if let Err(error) = other {
                    eprintln!("Chapter deferred: {error}");
                }
                None
            }
        };
        Ok((rt, commit))
    });
    let _abort = AbortTaskOnDrop::new(&task);
    control.attach_model_task(task.abort_handle());
    let result = task.await;
    control.detach_model_task();
    result.map_err(|e| e.to_string())?
}

pub(super) async fn post(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let scope = chat_scope_id();
    let guard = state.chat_lock(&id).lock_owned().await;
    let store = state.store.clone();
    let guest = scope.clone();
    let loaded = tokio::task::spawn_blocking(move || {
        if store.active_chat_id(&guest)?.as_deref() != Some(&id) {
            return Err(StoreError::HistoryChanged { chat_id: id });
        }
        store.load_chapter_source(&guest, &id)
    })
    .await;
    let (mut rt, source) = match loaded {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return history_mutation_error(error),
        Err(error) => return history_mutation_error(StoreError::Other(error.to_string())),
    };
    if !playable(&rt) {
        return json_response(
            StatusCode::CONFLICT,
            &json!({"ok":false,"code":"chapter_empty","error":"Finish a turn first."}),
        );
    }
    let visible = public_text(&payload::replay_events(&mut rt));
    let language = state.settings.response_language(None);
    let Ok(Some(handoff)) = prepare(&rt.session, visible, &language, true).await else {
        return json_response(
            StatusCode::BAD_GATEWAY,
            &json!({"ok":false,"code":"chapter_failed","error":"Could not summarize the chapter."}),
        );
    };
    let app = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let commit = app.store.stage_chapter(&mut rt, source, handoff)?;
        let destination = rt.chat_id.clone();
        app.store.commit_chapter(rt, commit, None)?;
        canonical_chat_bundle(&app.store, &scope, &destination, &app.config, &app.settings)
    })
    .await;
    match result {
        Ok(Ok(bundle)) => {
            if bundle["state"]["visuals"]["pending"] == true {
                if let Some(id) = bundle["chat"]["id"].as_str() {
                    visuals::deferred::schedule(&state, id);
                }
            }
            ok_json(&bundle)
        }
        Ok(Err(error)) => history_mutation_error(error),
        Err(error) => history_mutation_error(StoreError::Other(error.to_string())),
    }
}
