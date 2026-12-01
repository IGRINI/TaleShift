use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use gml_agents::fate_architect::{fate_architect_turn, FateAuthor};
use gml_agents::{self as agents, NullArchitectStream};
use gml_config::{Config, RuntimeSettings};
use gml_llm::{
    Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput, NullSink,
    ResponseLanguageBackend, ResponseSettingsSource,
};
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, session::default_client_factory, Session};
use gml_stories::StoryStore;
use gml_world::World;
use serde_json::{json, Map, Value};

const CUSTOM: &str = "Use the vocabulary of a river pilot.";

struct Settings(RuntimeSettings);

impl ResponseSettingsSource for Settings {
    fn response_language(&self) -> String {
        self.0.response_language(None)
    }

    fn narration_style_prompt(&self) -> String {
        self.0.narration_style_prompt()
    }
}

#[derive(Default)]
struct Recorder {
    mock: MockClient,
    requests: Mutex<Vec<Value>>,
}

impl Recorder {
    fn record(&self, messages: &Value) -> &MockClient {
        self.requests.lock().unwrap().push(messages.clone());
        &self.mock
    }

    fn assert_style(&self, instruction: &str, enabled: bool) {
        let requests = std::mem::take(&mut *self.requests.lock().unwrap());
        assert!(!requests.is_empty(), "expected a request to the model");
        let header = instruction.split_once(CUSTOM).unwrap().0;
        for request in requests {
            let messages = request.as_array().unwrap();
            let author = messages[0]["content"]
                .as_str()
                .unwrap()
                .lines()
                .next()
                .unwrap();
            let style_blocks: Vec<_> = messages
                .iter()
                .filter(|message| {
                    message["content"]
                        .as_str()
                        .is_some_and(|text| text.starts_with(header))
                })
                .collect();
            assert_eq!(style_blocks.len(), usize::from(enabled), "{author}");
            if enabled {
                assert_eq!(style_blocks[0]["role"], "system", "{author}");
                assert_eq!(style_blocks[0]["content"], instruction, "{author}");
            }
        }
    }
}

#[async_trait]
impl Backend for Recorder {
    fn model(&self) -> String {
        self.mock.model()
    }
    fn set_model(&self, model: &str) {
        self.mock.set_model(model);
    }
    async fn list_models(&self) -> Vec<Value> {
        self.mock.list_models().await
    }

    async fn chat(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think: Option<bool>,
        role: &str,
    ) -> Result<ChatOutput, BackendError> {
        self.record(messages)
            .chat(messages, tools, think, role)
            .await
    }

    async fn chat_json(
        &self,
        messages: &Value,
        think: Option<bool>,
        role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        self.record(messages).chat_json(messages, think, role).await
    }

    async fn chat_stream(
        &self,
        messages: &Value,
        tools: Option<&Value>,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        self.record(messages)
            .chat_stream(messages, tools, think, role, sink)
            .await
    }

    async fn chat_json_stream(
        &self,
        messages: &Value,
        think: Option<bool>,
        role: &str,
        sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        self.record(messages)
            .chat_json_stream(messages, think, role, sink)
            .await
    }

    async fn summarize(&self, text: &str, names: &[String]) -> Result<String, BackendError> {
        self.mock.summarize(text, names).await
    }
}

async fn request_roleplay_content(session: &mut Session, fate: &mut World) {
    let client = session.client.clone();
    let client = client.as_ref();
    let input = "Describe the river crossing.";
    let history = [agents::gm_user_message(input)];
    let draft = json!({});
    for world in [&mut session.world, fate] {
        agents::gm_turn(client, world, &history, "", None, false)
            .await
            .unwrap();
        agents::gm_turn_stream(
            client,
            world,
            &history,
            "",
            None,
            false,
            Default::default(),
            &mut NullSink,
        )
        .await
        .unwrap();
        agents::generate_character(client, world, &draft, &[], &[])
            .await
            .unwrap();
        agents::generate_location(client, world, &draft, &[], &[])
            .await
            .unwrap();
    }
    agents::gm_prelude_stream(
        client,
        &mut session.world,
        input,
        &[],
        4000,
        Default::default(),
        &mut NullSink,
    )
    .await
    .unwrap();
    let (_, reply) = run_tool_collect(
        session,
        "ask_npc",
        &json!({"npc_id":"borin", "situation":input}),
    )
    .await;
    assert!(serde_json::from_str::<Value>(&reply.full)
        .unwrap()
        .get("gm_instruction")
        .is_some());

    let mut stream = NullArchitectStream;
    agents::world_architect_turn(client, &[], &draft, input, &mut stream)
        .await
        .unwrap();
    agents::story_architect_turn(client, &[], "", &draft, input, &mut stream)
        .await
        .unwrap();
    agents::character_architect_turn(client, &[], &[], &draft, input, &mut stream)
        .await
        .unwrap();
    for author in [
        FateAuthor::World(Default::default()),
        FateAuthor::Story(Default::default()),
        FateAuthor::Character(Default::default()),
    ] {
        fate_architect_turn(author, client, &[], &[], &draft, input, &mut stream)
            .await
            .unwrap();
    }
    agents::build_world_seed(client, input).await.unwrap();
}

#[tokio::test]
async fn existing_clients_apply_live_style_to_authored_content_only() {
    let dir = tempfile::tempdir().unwrap();
    let settings = Arc::new(Settings(RuntimeSettings::new(
        &Config::from_env(),
        dir.path().join("settings.json"),
    )));
    let recorder = Arc::new(Recorder::default());
    let client: Arc<dyn Backend> = Arc::new(ResponseLanguageBackend::new(
        recorder.clone(),
        settings.clone(),
    ));
    let seed = StoryStore::new(dir.path().join("stories"))
        .unwrap()
        .default_seed();
    let mut fate = World::from_seed(&seed);
    fate.activate_fate(&json!({})).unwrap();
    let mut session = Session::with_world(
        client.clone(),
        World::from_seed(&seed),
        default_client_factory(client.clone()),
    );
    let instruction = gml_prompts::narration_style_instruction(CUSTOM).unwrap();
    for selection in ["custom", "none"] {
        settings.0.update(
            json!({"narration_style":selection, "narration_style_prompt":CUSTOM}).as_object(),
        );
        request_roleplay_content(&mut session, &mut fate).await;
        recorder.assert_style(&instruction, selection == "custom");
        agents::extract_scene_delta(client.as_ref(), &mut session.world, "The ferryman left.")
            .await
            .unwrap();
        recorder.assert_style(&instruction, false);
    }
}
