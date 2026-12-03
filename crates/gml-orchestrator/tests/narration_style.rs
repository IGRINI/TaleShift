use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use gml_agents::narrative_architect::{self, NativeStudio};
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

    fn assert_writing_instructions(&self, base: &str, expected: Option<&str>) {
        let requests = std::mem::take(&mut *self.requests.lock().unwrap());
        assert!(!requests.is_empty(), "expected a request to the model");
        for request in requests {
            let messages = request.as_array().unwrap();
            let author = messages[0]["content"]
                .as_str()
                .unwrap()
                .lines()
                .next()
                .unwrap();
            let instructions: Vec<_> = messages
                .iter()
                .take_while(|message| message["role"] == "system")
                .filter_map(|message| message["content"].as_str())
                .filter(|text| text.starts_with(base))
                .collect();
            assert_eq!(instructions.as_slice(), expected.as_slice(), "{author}");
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

async fn request_roleplay_content(session: &mut Session, narrative: &mut World) {
    let client = session.client.clone();
    let client = client.as_ref();
    let input = "Describe the river crossing.";
    let history = [agents::gm_user_message(input)];
    let draft = json!({});
    for world in [&mut session.world, narrative] {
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
    for author in [NativeStudio::Story, NativeStudio::Character] {
        narrative_architect::turn(author, client, &[], &[], &draft, input, true, &mut stream)
            .await
            .unwrap();
    }
    agents::build_world_seed(client, input).await.unwrap();
    narrative_architect::build_seed(client, input)
        .await
        .unwrap();
    let creatures = agents::bestiary_generator::generate(client, input, 1, &draft, "en")
        .await
        .unwrap()
        .creatures;
    assert!(
        agents::bestiary_revision::revise(client, input, creatures, &draft, vec![], "en")
            .await
            .is_ok()
    );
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
        .seed("turnvale-murder")
        .expect("Turnvale D&D fixture");
    let mut narrative = World::new_campaign_for_locale(gml_types::ContentLocale::English);
    let mut session = Session::with_world(
        client.clone(),
        World::from_seed(&seed),
        default_client_factory(client.clone()),
    );
    let base = gml_prompts::narration_instructions("");
    for (selection, style) in gml_prompts::NARRATION_STYLE_PRESETS
        .into_iter()
        .chain([("custom", CUSTOM), ("none", "")])
    {
        let expected = gml_prompts::narration_instructions(style);
        settings.0.update(
            json!({"narration_style":selection, "narration_style_prompt":CUSTOM}).as_object(),
        );
        request_roleplay_content(&mut session, &mut narrative).await;
        recorder.assert_writing_instructions(&base, Some(&expected));
        agents::extract_scene_delta(client.as_ref(), &mut session.world, "The ferryman left.")
            .await
            .unwrap();
        recorder.assert_writing_instructions(&base, None);
    }
}
