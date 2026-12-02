use super::{make_book, ok};
use crate::{build_router, get, mock_state, post, sse_payloads, AppState};
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use gml_llm::{Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput};
use gml_persistence::DialogStore;
use http_body_util::BodyExt;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio::time::{timeout, Duration};
use tower::ServiceExt;

struct Script {
    responses: Mutex<VecDeque<Value>>,
    requests: Mutex<Vec<Value>>,
    hold: Mutex<Option<oneshot::Receiver<()>>>,
}

#[async_trait::async_trait]
impl Backend for Script {
    fn model(&self) -> String {
        "mock".into()
    }
    fn set_model(&self, _: &str) {}
    async fn list_models(&self) -> Vec<Value> {
        vec![json!({"id":"mock"})]
    }
    async fn chat_json(
        &self,
        messages: &Value,
        think: Option<bool>,
        role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        let body = messages
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "user")
            .find_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
            .unwrap();
        let expected_think = if body.get("prompt").is_some() {
            None
        } else {
            Some(true)
        };
        assert_eq!((think, role), (expected_think, "gm"));
        self.requests.lock().unwrap().push(body);
        let response = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected generation request");
        if response.is_null() {
            return std::future::pending().await;
        }
        if let Some(message) = response.as_str() {
            return Err(BackendError::new(message));
        }
        Ok(response.as_object().unwrap().clone())
    }
    async fn chat(
        &self,
        _: &Value,
        _: Option<&Value>,
        _: Option<bool>,
        _: &str,
    ) -> Result<ChatOutput, BackendError> {
        unreachable!()
    }
    async fn summarize(&self, _: &str, _: &[String]) -> Result<String, BackendError> {
        unreachable!()
    }
    async fn chat_stream(
        &self,
        _: &Value,
        _: Option<&Value>,
        _: Option<bool>,
        _: &str,
        _: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        unreachable!()
    }
    async fn chat_json_stream(
        &self,
        messages: &Value,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        let data = self.chat_json(messages, think, role).await?;
        sink.emit("content", "{");
        let wait = self.hold.lock().unwrap().take();
        if let Some(wait) = wait {
            wait.await.unwrap();
        }
        Ok(JsonStreamOutput {
            data,
            stats: Map::new(),
        })
    }
}

fn script(app: &mut AppState, steps: Vec<Value>) -> Arc<Script> {
    app.settings
        .update(json!({"image_enabled":false}).as_object());
    let provider = Arc::new(Script {
        responses: Mutex::new(steps.into()),
        requests: Mutex::new(Vec::new()),
        hold: Mutex::new(None),
    });
    let client = provider.clone();
    let factory: gml_orchestrator::ClientFactory = Arc::new(move || client.clone());
    app.store = Arc::new(
        DialogStore::new(app.store.db_path().to_owned(), factory, app.config.clone()).unwrap(),
    );
    provider
}

#[tokio::test]
async fn cancelling_a_revision_discards_prepared_batches_and_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let ids = ["deer", "dragon", "orc_sentry", "salt_hare", "signal_raven"].map(str::to_owned);
    let before = app
        .store
        .bestiary_revision_selection(None, None, &ids)
        .unwrap();
    let edits = |ids: &[String]| {
        json!({"edits": ids.iter().map(|id|
        json!({"id": id, "changes": {"loot_notes": "A new trophy."}})
    ).collect::<Vec<_>>()})
    };
    let provider = script(
        &mut app,
        vec![
            edits(&ids[..4]),
            Value::Null,
            edits(&ids[..4]),
            edits(&ids[4..]),
        ],
    );
    let request = json!({"ids":ids, "prompt":"Update their trophies"});
    let route = "/bestiary/actions/revise";
    let response = build_router(app.clone())
        .oneshot(
            Request::post(route)
                .header("Accept", "text/event-stream")
                .body(Body::from(request.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let mut body = response.into_body();
    let job = timeout(Duration::from_secs(5), async {
        loop {
            let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
            if let Some(id) = sse_payloads(std::str::from_utf8(&frame).unwrap())
                .into_iter()
                .find_map(|e| e["data"]["job"].as_str().map(str::to_owned))
            {
                break id;
            }
        }
    })
    .await
    .unwrap();
    timeout(Duration::from_secs(5), async {
        while provider.requests.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let cancel = format!("/bestiary/jobs/{job}/cancel");
    assert_eq!(ok(post(&app, &cancel, json!({})).await)["active"], true);
    let bytes = timeout(Duration::from_secs(5), body.collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    let events = sse_payloads(std::str::from_utf8(&bytes).unwrap());
    let result = events.iter().find(|e| e["kind"] == "result").unwrap();
    assert_eq!(
        result["data"],
        json!({"ok":true,"ids":[],"changed_count":0,"cancelled":true})
    );
    assert_eq!(
        app.store
            .bestiary_revision_selection(None, None, &ids)
            .unwrap(),
        before
    );
    assert_eq!(ok(post(&app, &cancel, json!({})).await)["active"], false);
    assert_eq!(ok(post(&app, route, request).await)["changed_count"], 5);
}

#[tokio::test]
async fn live_draft_reports_model_output_before_any_species_is_published() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let book = make_book(&app, "Floodplain", "").await;
    let base = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    let card = species(
        &base,
        "silver_hare",
        "Silver hare",
        "Shelters underneath ice.",
    );
    let provider = script(
        &mut app,
        vec![
            json!({"creatures":[]}),
            json!({"creatures":[card],"design_note":"A small grazer for icy meadows."}),
        ],
    );
    let (release, hold) = oneshot::channel();
    *provider.hold.lock().unwrap() = Some(hold);
    let response = build_router(app.clone())
        .oneshot(
            Request::post("/bestiary/generate")
                .header("Accept", "text/event-stream")
                .body(Body::from(
                    json!({"brief":"Winter","collection_id":book}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()["content-type"],
        "text/event-stream; charset=utf-8"
    );
    let mut body = response.into_body();
    timeout(Duration::from_secs(3), async {
        loop {
            let frame = body.frame().await.unwrap().unwrap().into_data().unwrap();
            if sse_payloads(std::str::from_utf8(&frame).unwrap())
                .iter()
                .any(|e| e["data"]["received"] == 1)
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        get(&app, "/bestiary/silver_hare").await.0,
        StatusCode::NOT_FOUND
    );
    release.send(()).unwrap();
    let bytes = body.collect().await.unwrap().to_bytes();
    let events = sse_payloads(std::str::from_utf8(&bytes).unwrap());
    let progress = |stage: &str| events.iter().find(|e| e["data"]["stage"] == stage).unwrap();
    assert!(progress("retry")["data"]["reason"]
        .as_str()
        .unwrap()
        .contains("expected 1"));
    assert_eq!(progress("drafted")["data"]["names"], json!(["Silver hare"]));
    assert_eq!(
        progress("drafted")["data"]["note"],
        "A small grazer for icy meadows."
    );
    assert_eq!(progress("published")["data"]["current"], 1);
    assert_eq!(
        events[events.len() - 2]["data"]["creatures"][0]["id"],
        "silver_hare"
    );
    assert_eq!(get(&app, "/bestiary/silver_hare").await.0, StatusCode::OK);
}

#[tokio::test]
async fn validation_exhaustion_and_provider_failure_have_distinct_statuses() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let book = make_book(&app, "Floodplain", "").await;
    script(
        &mut app,
        vec![
            json!({}),
            json!({}),
            json!({}),
            json!("provider unavailable"),
        ],
    );
    let body = json!({"brief":"Winter","collection_id":book});
    for (status, code) in [
        (StatusCode::UNPROCESSABLE_ENTITY, "bestiary_cards_rejected"),
        (StatusCode::BAD_GATEWAY, "model_call_failed"),
    ] {
        let (actual, bytes) = post(&app, "/bestiary/generate", body.clone()).await;
        assert_eq!(actual, status);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["code"],
            code
        );
    }
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{book}/creatures")).await)["creatures"],
        json!([])
    );
}

#[tokio::test]
async fn twenty_species_are_published_individually_in_the_requested_book() {
    let dir = tempfile::tempdir().unwrap();
    let app = mock_state(&dir);
    app.settings
        .update(json!({"image_enabled":false}).as_object());
    let book = make_book(&app, "Marsh", "").await;
    let result = ok(post(
        &app,
        "/bestiary/generate",
        json!({"brief":"Wetland fauna","count":20,"collection_id":book}),
    )
    .await);
    assert_eq!(result["creatures"].as_array().unwrap().len(), 20);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{book}/creatures")).await)["creatures"]
            .as_array()
            .unwrap()
            .len(),
        20
    );
}

fn species(base: &Value, id: &str, name: &str, description: &str) -> Value {
    let mut card = base.clone();
    card["id"] = json!(id);
    card["name"] = json!(name);
    card["description"] = json!(description);
    card.as_object_mut().unwrap().remove("image");
    card
}

#[tokio::test]
async fn a_duplicate_is_replaced_without_redrafting_an_already_published_species() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let book = make_book(&app, "Floodplain", "").await;
    let base = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    let mut hound = species(
        &base,
        "marsh_hound",
        "Marsh hound",
        "A long-legged canine follows its prey across flooded meadows.",
    );
    let dog = species(
        &base,
        "mire_dog",
        "Mire dog",
        "The swamp pack runs its quarry down through deep water.",
    );
    let mut moth = species(
        &base,
        "silk_moth",
        "Silk moth",
        "A nocturnal moth spins rafts for its glittering chrysalis.",
    );
    let skate = species(
        &base,
        "bog_skate",
        "Bog skate",
        "A broad floating ray filters algae with feathery gills.",
    );
    hound["creature_type"] = json!("peat_spirit");
    moth["creature_type"] = json!("silk_elemental");
    ok(post(&app, &format!("/bestiaries/{book}/creatures"), hound).await);
    let provider = script(
        &mut app,
        vec![
            json!({"creatures":[moth]}),
            json!({"reviewed_ids":["silk_moth"],"distinct":true,"duplicates":[]}),
            json!({"creatures":[dog]}),
            json!({"reviewed_ids":["mire_dog"],"distinct":false,"duplicates":[{"candidate_id":"mire_dog","matches_id":"marsh_hound","reason":"Both are the same wetland coursing canine."}]}),
            json!({"creatures":[skate]}),
            json!({"reviewed_ids":["bog_skate"],"distinct":true,"duplicates":[]}),
        ],
    );
    let generated = ok(post(
        &app,
        "/bestiary/generate",
        json!({"count":2,"brief":"A flooded plain","collection_id":book}),
    )
    .await);
    assert_eq!(generated["creatures"].as_array().unwrap().len(), 2);
    assert_eq!(
        get(&app, "/bestiary/mire_dog").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{book}/creatures")).await)["creatures"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 6);
    assert!(requests[0]["creature_types"]
        .as_array()
        .unwrap()
        .contains(&json!("peat_spirit")));
    assert!(requests[2]["creature_types"]
        .as_array()
        .unwrap()
        .contains(&json!("silk_elemental")));
    assert_eq!(
        requests[0]["collection"]["roster"]["examples"][0]["id"],
        "marsh_hound"
    );
    assert_eq!(requests[2]["batch"]["drafted"][0]["id"], "silk_moth");
    assert_eq!(requests[3]["roster"][0]["id"], "marsh_hound");
    assert!(requests[4]["rejected_attempts"]
        .to_string()
        .contains("wetland coursing canine"));
}

#[tokio::test]
async fn an_incomplete_review_leaves_only_the_previously_accepted_species() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let book = make_book(&app, "Sea", "").await;
    let base = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    let a = species(
        &base,
        "mantis_shrimp",
        "Mantis shrimp",
        "A cavern dweller with luminous eyes.",
    );
    let b = species(
        &base,
        "rift_seal",
        "Rift seal",
        "Warm fur protects a hunter in frigid currents.",
    );
    let steps = std::iter::once(json!({"creatures":[a]}))
        .chain((0..3).flat_map(|_| {
            [
                json!({"creatures":[b]}),
                json!({"reviewed_ids":[],"distinct":true,"duplicates":[]}),
            ]
        }))
        .collect();
    let provider = script(&mut app, steps);
    let failure = post(
        &app,
        "/bestiary/generate",
        json!({"count":2,"brief":"An icy abyss","collection_id":book}),
    )
    .await;
    assert_eq!(failure.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(provider.requests.lock().unwrap().len(), 7);
    assert_eq!(
        serde_json::from_slice::<Value>(&failure.1).unwrap()["published"],
        json!(["mantis_shrimp"])
    );
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{book}/creatures")).await)["creatures"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        get(&app, "/bestiary/rift_seal").await.0,
        StatusCode::NOT_FOUND
    );
}
