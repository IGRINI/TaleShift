use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct Artist {
    pub hold_second_species: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    pub gm_calls: Mutex<VecDeque<gml_types::ParsedCall>>,
    pub replies: Mutex<VecDeque<Value>>,
    pub atlas_translations: Mutex<HashMap<String, String>>,
    pub requests: Mutex<Vec<Value>>,
    pub prompt_calls: Mutex<Vec<(String, String, Option<bool>)>>,
    pub hold_write: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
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
        Ok(vec![
            ModelDescriptor::new("artist", "Artist")?,
            ModelDescriptor::new("prompt-editor", "Prompt editor")?,
        ])
    }

    fn create_backend(&self, model: &str) -> Arc<dyn Backend> {
        Arc::new(ArtistBackend {
            model: model.to_owned(),
            artist: self.0.clone(),
            gm: MockClient::new(),
        })
    }
}

struct ArtistBackend {
    model: String,
    artist: Arc<Artist>,
    gm: MockClient,
}

pub(super) fn profile(details: &str) -> Value {
    json!({"setting":"cyberpunk", "sex":"female", "species":"elf", "age":"adult", "height":"tall", "build":"slender", "prompt":details})
}

#[async_trait::async_trait]
impl Backend for ArtistBackend {
    fn model(&self) -> String {
        self.model.clone()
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
        let reply = if system.starts_with("Translate the supplied map terms into English.") {
            self.artist.requests.lock().unwrap().push(messages.clone());
            if self.model == "offline" {
                return Err(BackendError::new("prompt server connection refused"));
            }
            let request: Value = serde_json::from_str(input).unwrap();
            let dictionary = self.artist.atlas_translations.lock().unwrap();
            let translations: Map<_, _> = request["terms"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| {
                    let source = value.as_str().unwrap();
                    let translated = dictionary
                        .get(source)
                        .cloned()
                        .unwrap_or_else(|| format!("Translated term {key}"));
                    (key.clone(), json!(translated))
                })
                .collect();
            json!({"translations":translations})
        } else if system.starts_with("Check the language") {
            let checked = serde_json::from_str::<Value>(input).ok();
            let candidate = checked
                .as_ref()
                .and_then(|v| v["candidate"].as_str())
                .unwrap_or(input);
            json!({"english_only": !candidate.contains("cheveux") && !candidate.contains("mujer"),
                "fits_shot":!candidate.contains("hidden antlers"), "correction":"Omit hidden antlers from the ordinary form."})
        } else if system.starts_with("Write the English text") {
            let gate = self.artist.hold_write.lock().unwrap().take();
            if let Some((started, release)) = gate {
                let _ = started.send(());
                let _ = release.await;
            }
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
        self.artist
            .prompt_calls
            .lock()
            .unwrap()
            .push((self.model(), role.to_owned(), think));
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
        if role == "gm" && t.is_some() {
            if let Some(call) = self.artist.gm_calls.lock().unwrap().pop_front() {
                let assistant_msg = json!({"role":"assistant", "tool_calls":[{
                    "id":call.id, "type":"function",
                    "function":{"name":call.name, "arguments":json!(call.arguments).to_string()}
                }]});
                return Ok(ChatStreamOutput {
                    thinking: String::new(),
                    content: String::new(),
                    assistant_msg,
                    calls: vec![call],
                    stats: Map::new(),
                });
            }
        }
        self.gm.chat_stream(m, t, think, role, sink).await
    }

    async fn chat_json_stream(
        &self,
        m: &Value,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        let input = m
            .as_array()
            .unwrap()
            .iter()
            .find(|msg| msg["role"] == "user")
            .and_then(|msg| serde_json::from_str::<Value>(msg["content"].as_str()?).ok());
        if input.is_some_and(|body| body["batch"]["offset"] == 1) {
            assert_eq!((think, role), (Some(true), "gm"));
            let gate = self.artist.hold_second_species.lock().unwrap().take();
            if let Some(wait) = gate {
                let _ = wait.await;
            }
        }
        self.gm.chat_json_stream(m, think, role, sink).await
    }
}
