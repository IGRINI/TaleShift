use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Artist {
    pub replies: Mutex<VecDeque<Value>>,
    pub requests: Mutex<Vec<Value>>,
    pub language_checks: AtomicUsize,
}

pub(super) struct ArtistConnector(pub Arc<Artist>);

#[async_trait::async_trait]
impl ModelConnector for ArtistConnector {
    fn descriptor(&self) -> ConnectorDescriptor {
        ConnectorDescriptor::new(ConnectorId::new("artist").unwrap(), "Test artist").unwrap()
    }

    fn default_model_id(&self) -> String {
        "artist".into()
    }

    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ConnectorError> {
        Ok(vec![ModelDescriptor::new("artist", "Artist")?])
    }

    fn create_backend(&self, _: &str) -> Arc<dyn Backend> {
        Arc::new(ArtistBackend {
            artist: self.0.clone(),
            gm: MockClient::new(),
        })
    }
}

struct ArtistBackend {
    artist: Arc<Artist>,
    gm: MockClient,
}

pub(super) fn profile(details: &str) -> Value {
    json!({"setting":"cyberpunk", "sex":"female", "species":"elf", "age":"adult", "height":"tall", "build":"slender", "prompt":details})
}

#[async_trait::async_trait]
impl Backend for ArtistBackend {
    fn model(&self) -> String {
        "artist".into()
    }
    fn set_model(&self, _: &str) {}
    async fn list_models(&self) -> Vec<Value> {
        self.gm.list_models().await
    }

    async fn chat_json(
        &self,
        messages: &Value,
        think: Option<bool>,
        role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        let system = messages[0]["content"].as_str().unwrap_or_default();
        let input = messages
            .as_array()
            .unwrap()
            .iter()
            .find(|msg| msg["role"] == "user")
            .and_then(|msg| msg["content"].as_str())
            .unwrap_or_default();
        let reply = if system.starts_with("Check the language") {
            self.artist.language_checks.fetch_add(1, Ordering::SeqCst);
            let checked = serde_json::from_str::<Value>(input).ok();
            let candidate = checked
                .as_ref()
                .and_then(|v| v["candidate"].as_str())
                .unwrap_or(input);
            json!({"english_only": !candidate.contains("cheveux") && !candidate.contains("mujer"),
                "fits_shot":!candidate.contains("hidden antlers"), "correction":"Omit hidden antlers from the ordinary form."})
        } else if system.starts_with("Write the English text") {
            self.artist.requests.lock().unwrap().push(messages.clone());
            self.artist
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| {
                    if input.contains("indigo scarf") {
                        profile("An indigo scarf around the neck.")
                    } else {
                        profile("A plain grey coat.")
                    }
                })
        } else {
            return self.gm.chat_json(messages, think, role).await;
        };
        Ok(reply.as_object().unwrap().clone())
    }

    async fn chat(
        &self,
        m: &Value,
        t: Option<&Value>,
        think: Option<bool>,
        role: &str,
    ) -> Result<ChatOutput, BackendError> {
        self.gm.chat(m, t, think, role).await
    }

    async fn summarize(&self, text: &str, nouns: &[String]) -> Result<String, BackendError> {
        self.gm.summarize(text, nouns).await
    }

    async fn chat_stream(
        &self,
        m: &Value,
        t: Option<&Value>,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        self.gm.chat_stream(m, t, think, role, sink).await
    }

    async fn chat_json_stream(
        &self,
        m: &Value,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        self.gm.chat_json_stream(m, think, role, sink).await
    }
}
