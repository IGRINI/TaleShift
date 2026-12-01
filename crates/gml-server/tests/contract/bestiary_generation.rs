use super::{make_book, ok};
use crate::{get, mock_state, post, AppState};
use axum::http::StatusCode;
use gml_llm::{Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput};
use gml_persistence::DialogStore;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

struct Script {
    responses: Mutex<VecDeque<Value>>,
    requests: Mutex<Vec<Value>>,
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
        _: Option<bool>,
        _: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        let body = messages
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "user")
            .find_map(|m| serde_json::from_str::<Value>(m["content"].as_str()?).ok())
            .unwrap();
        self.requests.lock().unwrap().push(body);
        Ok(self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected generation request")
            .as_object()
            .unwrap()
            .clone())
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
        _: &Value,
        _: Option<bool>,
        _: &str,
        _: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        unreachable!()
    }
}

fn script(app: &mut AppState, steps: Vec<Value>) -> Arc<Script> {
    app.settings.update(json!({"image_enabled":false}).as_object());
    let provider = Arc::new(Script {
        responses: Mutex::new(steps.into()),
        requests: Mutex::new(Vec::new()),
    });
    let client = provider.clone();
    let factory: gml_orchestrator::ClientFactory = Arc::new(move || client.clone());
    app.store = Arc::new(
        DialogStore::new(app.store.db_path().to_owned(), factory, app.config.clone()).unwrap(),
    );
    provider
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
async fn paraphrased_species_are_rejected_then_replaced_as_a_single_batch() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = mock_state(&dir);
    let book = make_book(&app, "Floodplain", "").await;
    let base = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    let hound = species(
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
    let moth = species(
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
    ok(post(&app, &format!("/bestiaries/{book}/creatures"), hound).await);
    let provider = script(
        &mut app,
        vec![
            json!({"creatures":[moth]}),
            json!({"creatures":[dog,moth]}),
            json!({"reviewed_ids":["mire_dog","silk_moth"],"distinct":false,"duplicates":[{"candidate_id":"mire_dog","matches_id":"marsh_hound","reason":"Both are the same wetland coursing canine."}]}),
            json!({"creatures":[skate,moth]}),
            json!({"reviewed_ids":["bog_skate","silk_moth"],"distinct":true,"duplicates":[]}),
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
    assert_eq!(requests.len(), 5);
    assert_eq!(
        requests[0]["collection"]["roster"]["examples"][0]["id"],
        "marsh_hound"
    );
    assert_eq!(requests[2]["roster"][0]["id"], "marsh_hound");
    assert!(requests[3]["rejected_attempts"]
        .to_string()
        .contains("wetland coursing canine"));
}

#[tokio::test]
async fn an_incomplete_review_never_commits_partial_results() {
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
    let steps = (0..3)
        .flat_map(|_| {
            [
                json!({"creatures":[a,b]}),
                json!({"reviewed_ids":["rift_seal"],"distinct":true,"duplicates":[]}),
            ]
        })
        .collect();
    let provider = script(&mut app, steps);
    let failure = post(
        &app,
        "/bestiary/generate",
        json!({"count":2,"brief":"An icy abyss","collection_id":book}),
    )
    .await;
    assert_eq!(failure.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(provider.requests.lock().unwrap().len(), 6);
    assert_eq!(
        ok(get(&app, &format!("/bestiaries/{book}/creatures")).await)["creatures"],
        json!([])
    );
    assert_eq!(
        get(&app, "/bestiary/rift_seal").await.0,
        StatusCode::NOT_FOUND
    );
}
