//! Contract tests for GM + NPC history compaction, ported from the compaction
//! blocks of `gm-lab/test_contracts.py`:
//!   - the query-cache-reset-after-GM-compaction block (Python ≈ 1369-1396),
//!   - the GM `_msg_text_for_summary` PLAYER-ACTION strip vs NPC plain `_msg_text`
//!     asymmetry (Python `_msg_text_for_summary` usage ≈ 337-341),
//!   - the trigger conditions (token gate AND boundary gate) for both GM and NPC,
//!   - keep-last-N verbatim + old/prior-summary summarized,
//!   - COMPACT_INPUT_CHARS batch sizes in Unicode scalars,
//!   - reset_world_query_cache fires AFTER GM compaction only (not NPC).
//!
//! The project owner explicitly requires that compaction/compression never break,
//! so these are the load-bearing tests.
//!
//! Python forces the thresholds by monkeypatching `config.GM_HISTORY_TOKENS = 1`
//! / `config.GM_KEEP_TURNS = 1` (and NPC equivalents). The Rust home for those
//! call-time globals is `session.compaction` (a `CompactionThresholds`, defaulting
//! to the production `config` defaults). Lowering them on a test session is the
//! exact equivalent of the Python monkeypatch — production `Config` defaults are
//! never touched.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use gml_llm::backend::{
    Backend, BackendError, ChatOutput, ChatStreamOutput, DeltaSink, JsonStreamOutput,
};
use gml_mock::{mock_stats, MockClient};
use gml_orchestrator::compact::{maybe_compact, maybe_compact_npc, msg_text, msg_text_for_summary};
use gml_orchestrator::worldstate::{apply_world_state_batch, query_world_state};
use gml_orchestrator::Session;

/// A backend whose `summarize` returns a fixed marker and whose NPC-history
/// compaction `chat` returns a fixed marker — the analogue of Python's
/// `QueryCacheCompactClient` (and the NPC compaction client).
struct MarkerCompactClient {
    summary: String,
    npc_summary: String,
    npc_inputs: std::sync::Mutex<Vec<Value>>,
}

impl MarkerCompactClient {
    fn new() -> Self {
        MarkerCompactClient {
            summary: "compact summary".to_string(),
            npc_summary: "npc compact summary".to_string(),
            npc_inputs: Default::default(),
        }
    }
}

#[async_trait]
impl Backend for MarkerCompactClient {
    fn model(&self) -> String {
        "mock".to_string()
    }
    fn set_model(&self, _model: &str) {}
    async fn list_models(&self) -> Vec<Value> {
        vec![]
    }
    async fn chat(
        &self,
        _messages: &Value,
        _tools: Option<&Value>,
        _think: Option<bool>,
        _reasoning_role: &str,
    ) -> Result<ChatOutput, BackendError> {
        self.npc_inputs.lock().unwrap().push(_messages.clone());
        Ok(ChatOutput {
            thinking: String::new(),
            content: self.npc_summary.clone(),
            calls: Vec::new(),
            assistant_msg: json!({"role": "assistant", "content": self.npc_summary}),
        })
    }
    async fn chat_json(
        &self,
        _messages: &Value,
        _think: Option<bool>,
        _reasoning_role: &str,
    ) -> Result<Map<String, Value>, BackendError> {
        Ok(Map::new())
    }
    async fn summarize(
        &self,
        _text: &str,
        _proper_nouns: &[String],
    ) -> Result<String, BackendError> {
        Ok(self.summary.clone())
    }
    async fn chat_stream(
        &self,
        _messages: &Value,
        _tools: Option<&Value>,
        _think: Option<bool>,
        _reasoning_role: &str,
        _sink: &mut (dyn DeltaSink + Send),
    ) -> Result<ChatStreamOutput, BackendError> {
        Ok(ChatStreamOutput {
            thinking: String::new(),
            content: String::new(),
            calls: Vec::new(),
            assistant_msg: json!({"role": "assistant", "content": ""}),
            stats: mock_stats(),
        })
    }
    async fn chat_json_stream(
        &self,
        _messages: &Value,
        _think: Option<bool>,
        _reasoning_role: &str,
        _sink: &mut (dyn DeltaSink + Send),
    ) -> Result<JsonStreamOutput, BackendError> {
        Ok(JsonStreamOutput {
            data: Map::new(),
            stats: mock_stats(),
        })
    }
}

fn tokio_block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(fut)
}

fn session() -> Session {
    let client: Arc<dyn Backend> = Arc::new(MockClient::new());
    Session::new(client)
}

fn umsg(content: &str) -> Value {
    json!({"role": "user", "content": content})
}
fn amsg(content: &str) -> Value {
    json!({"role": "assistant", "content": content})
}

// =========================================================================
// GM compaction: query-cache reset AFTER GM compaction (Python ≈ 1369-1396)
// =========================================================================

#[test]
fn gm_compaction_resets_world_query_cache_and_keeps_records() {
    let mut s = session();

    // Store a gm-scope record and deliver it once so the world-query cache is
    // populated (Python primes `world_query_seen` via a query before compacting).
    let _ = apply_world_state_batch(
        &mut s,
        &json!({"items": [{
            "type": "fact",
            "text": "QUERY_CACHE_SENTINEL первая улика для проверки выдачи.",
            "scope": "gm",
        }]}),
    );
    let first = query_world_state(
        &mut s,
        &json!({"scope": "gm", "query": "QUERY_CACHE_SENTINEL"}),
    );
    assert_eq!(first["status"], "known");
    assert!(
        !s.world_query_seen.is_empty(),
        "world_query_seen should be primed"
    );

    // Force the GM compaction thresholds down (Python: config.GM_HISTORY_TOKENS=1,
    // config.GM_KEEP_TURNS=1) and stuff the GM history with >1 user boundary.
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 1;
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    s.client = client.clone();
    s.gm_messages = vec![
        umsg(&"старый ход ".repeat(20)),
        amsg(&"старый ответ ".repeat(20)),
        umsg(&"новый ход ".repeat(20)),
    ];

    assert!(!s.world_query_seen.is_empty());
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));
    // reset_world_query_cache fires AFTER GM compaction.
    assert!(
        s.world_query_seen.is_empty(),
        "GM compaction must reset world_query_seen"
    );

    // Summary applied; retained history STARTS with a FRESH snapshot (snapshot-
    // once, GM_CONTEXT_TZ §2) followed by the last GM_KEEP_TURNS=1 user boundary.
    assert_eq!(s.gm_summary, "compact summary");
    assert_eq!(
        s.gm_messages.len(),
        2,
        "fresh snapshot + keep-last-1 verbatim"
    );
    assert!(
        s.gm_messages[0]["content"]
            .as_str()
            .unwrap()
            .starts_with("WORLD SNAPSHOT"),
        "post-compaction history must open with a fresh WORLD SNAPSHOT"
    );
    assert_eq!(
        s.gm_messages[1]["content"].as_str().unwrap(),
        "новый ход ".repeat(20)
    );

    // The stored gm record survives compaction and is deliverable again.
    let after = query_world_state(
        &mut s,
        &json!({"scope": "gm", "query": "QUERY_CACHE_SENTINEL"}),
    );
    assert_eq!(after["status"], "known");
    assert!(serde_json::to_string(&after)
        .unwrap()
        .contains("QUERY_CACHE_SENTINEL первая"));
}

// =========================================================================
// GM compaction trigger conditions: BOTH gates required
// =========================================================================

#[test]
fn gm_compaction_requires_token_gate_and_boundary_gate() {
    // (a) Token gate not met -> no compaction even with many boundaries.
    let mut s = session();
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    s.client = client.clone();
    s.compaction.gm_history_tokens = 1_000_000; // unreachable
    s.compaction.gm_keep_turns = 1;
    s.gm_messages = vec![umsg("a"), umsg("b"), umsg("c")];
    let before = s.gm_messages.clone();
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));
    assert_eq!(
        s.gm_messages, before,
        "no compaction when token gate not met"
    );
    assert_eq!(s.gm_summary, "");

    // (b) Boundary gate not met -> no compaction even past the token threshold.
    // Python: `if len(starts) <= GM_KEEP_TURNS: return`. With keep_turns=3 and
    // only 3 user-boundaries, the gate is NOT exceeded.
    let mut s = session();
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    s.client = client.clone();
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 3;
    s.gm_messages = vec![
        umsg(&"x ".repeat(50)),
        umsg(&"y ".repeat(50)),
        umsg(&"z ".repeat(50)),
    ];
    let before = s.gm_messages.clone();
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));
    assert_eq!(
        s.gm_messages, before,
        "no compaction when boundaries <= keep_turns"
    );
    assert_eq!(s.gm_summary, "");
}

// =========================================================================
// GM compaction folds old + prior summary, keeps last N user-boundaries
// =========================================================================

#[test]
fn gm_compaction_keeps_last_n_and_folds_old_plus_prior_summary() {
    let mut s = session();
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    s.client = client.clone();
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 2;
    s.gm_summary = "PRIOR_SUMMARY".to_string();
    // 4 user-boundaries; keep the last 2 verbatim.
    s.gm_messages = vec![
        umsg("U1 first old"),
        amsg("A1 old reply"),
        umsg("U2 second old"),
        amsg("A2 old reply"),
        umsg("U3 keep me"),
        amsg("A3 keep me"),
        umsg("U4 keep me too"),
    ];
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));
    // The prior summary was folded into the base; summary replaced with marker.
    assert_eq!(s.gm_summary, "compact summary");
    // Retained history opens with a fresh snapshot (snapshot-once, §2), then the
    // kept tail starting at the (len-keep_turns)=2nd-from-last user boundary (U3).
    assert!(
        s.gm_messages[0]["content"]
            .as_str()
            .unwrap()
            .starts_with("WORLD SNAPSHOT"),
        "post-compaction history must open with a fresh WORLD SNAPSHOT"
    );
    let kept: Vec<&str> = s
        .gm_messages
        .iter()
        .skip(1)
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(kept, vec!["U3 keep me", "A3 keep me", "U4 keep me too"]);
}

// =========================================================================
// GM uses PLAYER-ACTION-stripped msg_text_for_summary; NPC uses plain msg_text
// (Python asymmetry: `_msg_text_for_summary` vs `_msg_text`)
// =========================================================================

#[test]
fn summary_text_asymmetry_gm_strips_player_action_npc_does_not() {
    // Snapshot-once (GM_CONTEXT_TZ §1): the bare per-turn header is "PLAYER ACTION:".
    let marker = "PLAYER ACTION:";
    let user = json!({
        "role": "user",
        "content": format!("CONTEXT PREAMBLE\n{marker}\nЯ осматриваюсь."),
    });

    // GM summary strips everything up to and including the PLAYER ACTION marker.
    let gm = msg_text_for_summary(&user);
    assert!(gm.contains("Я осматриваюсь."));
    assert!(
        !gm.contains("CONTEXT PREAMBLE"),
        "GM summary must strip preamble: {gm}"
    );
    assert!(
        !gm.contains("PLAYER ACTION"),
        "GM summary must strip marker: {gm}"
    );

    // NPC summary uses the plain msg_text — preamble and marker are preserved.
    let npc = msg_text(&user);
    assert!(npc.contains("CONTEXT PREAMBLE"));
    assert!(npc.contains("PLAYER ACTION"));
    assert!(npc.contains("Я осматриваюсь."));

    // Transient state messages (WORLD SNAPSHOT, player-options toggle notice) are
    // dropped entirely from the GM summary base so they never bloat the summary.
    let snapshot = json!({
        "role": "user",
        "content": "WORLD SNAPSHOT (актуальное состояние на момент снимка; дальше следи за дельтами из результатов тулов)\nTIME STATE:\n...",
    });
    assert_eq!(msg_text_for_summary(&snapshot), "");
    let toggle = json!({"role": "user", "content": "PLAYER OPTION SUGGESTIONS: enabled"});
    assert_eq!(msg_text_for_summary(&toggle), "");
    for prefix in [
        gml_agents::CONDITIONS,
        "CURRENT PLAYER resources ",
        "CURRENT NARRATIVE ACTIONS ",
        "CURRENT PLAYER wallet ",
        "CURRENT PLAYER skill_progress ",
        "CURRENT ENCOUNTER at ",
    ] {
        let body = format!("{prefix}large snapshot");
        assert!(msg_text_for_summary(&umsg(&body)).is_empty());
        assert!(msg_text_for_summary(&gml_agents::gm_user_message(&body)).contains(&body));
        assert!(msg_text_for_summary(&amsg(&body)).contains(&body));
    }
}

// =========================================================================
// COMPACT_INPUT_CHARS limits each batch without dropping the rest.
// =========================================================================

#[test]
fn batch_size_obeys_the_compact_model_window_and_the_configured_cap() {
    let mut limits = session().compaction;
    assert_eq!(limits.batch_chars(), 96_000);
    limits.model_window = Some(32_000);
    assert_eq!(limits.batch_chars(), 48_000);
    limits.compact_window = Some(2048);
    assert_eq!(limits.batch_chars(), 2048);
    limits.compact_window = Some(100_000);
    assert_eq!(limits.batch_chars(), 96_000);
    limits.compact_input_chars = 12_000;
    assert_eq!(limits.batch_chars(), 12_000);
    limits.compact_input_chars = 0;
    assert_eq!(limits.batch_chars(), 0);
}

#[test]
fn gm_compaction_passes_every_character_in_bounded_batches() {
    use std::sync::Mutex;

    struct LenRecorder {
        inputs: Mutex<Vec<String>>,
        active: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
    }
    #[async_trait]
    impl Backend for LenRecorder {
        fn model(&self) -> String {
            "mock".to_string()
        }
        fn set_model(&self, _m: &str) {}
        async fn list_models(&self) -> Vec<Value> {
            vec![]
        }
        async fn chat(
            &self,
            _m: &Value,
            _t: Option<&Value>,
            _th: Option<bool>,
            _r: &str,
        ) -> Result<ChatOutput, BackendError> {
            Ok(ChatOutput {
                thinking: String::new(),
                content: String::new(),
                calls: vec![],
                assistant_msg: json!({"role": "assistant", "content": ""}),
            })
        }
        async fn chat_json(
            &self,
            _m: &Value,
            _th: Option<bool>,
            _r: &str,
        ) -> Result<Map<String, Value>, BackendError> {
            Ok(Map::new())
        }
        async fn summarize(&self, text: &str, _pn: &[String]) -> Result<String, BackendError> {
            use std::sync::atomic::Ordering::SeqCst;
            let index = {
                let mut inputs = self.inputs.lock().unwrap();
                inputs.push(text.to_owned());
                inputs.len()
            };
            let active = self.active.fetch_add(1, SeqCst) + 1;
            self.peak.fetch_max(active, SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(if index == 1 {
                30
            } else {
                1
            }))
            .await;
            self.active.fetch_sub(1, SeqCst);
            if text.contains("FAIL") {
                return Err(BackendError::new("batch failed"));
            }
            Ok(if text.starts_with("part") {
                "ok".to_string()
            } else {
                format!("part{index}")
            })
        }
        async fn chat_stream(
            &self,
            _m: &Value,
            _t: Option<&Value>,
            _th: Option<bool>,
            _r: &str,
            _s: &mut (dyn DeltaSink + Send),
        ) -> Result<ChatStreamOutput, BackendError> {
            Ok(ChatStreamOutput {
                thinking: String::new(),
                content: String::new(),
                calls: vec![],
                assistant_msg: json!({"role": "assistant", "content": ""}),
                stats: mock_stats(),
            })
        }
        async fn chat_json_stream(
            &self,
            _m: &Value,
            _th: Option<bool>,
            _r: &str,
            _sink: &mut (dyn DeltaSink + Send),
        ) -> Result<JsonStreamOutput, BackendError> {
            Ok(JsonStreamOutput {
                data: Map::new(),
                stats: mock_stats(),
            })
        }
    }

    let mut s = session();
    let recorder = Arc::new(LenRecorder {
        inputs: Mutex::default(),
        active: Default::default(),
        peak: Default::default(),
    });
    let client: Arc<dyn Backend> = recorder.clone();
    s.client = client.clone();
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 1;
    s.compaction.compact_input_chars = 100;

    let old_user = "ё".repeat(400);
    s.gm_messages = vec![umsg(&old_user), amsg("a"), umsg("keep")];
    let updates = Arc::new(Mutex::new(Vec::new()));
    let progress = updates.clone();
    tokio_block_on(gml_orchestrator::compact::with_progress(
        move |event| progress.lock().unwrap().push(event),
        maybe_compact(&mut s, client.as_ref()),
    ));
    assert_eq!(recorder.peak.load(std::sync::atomic::Ordering::SeqCst), 3);
    let updates = updates.lock().unwrap();
    assert_eq!(updates[0]["total"], 6);
    assert_eq!(updates[0]["scope"], "gm");
    for (i, u) in updates[..7].iter().enumerate() {
        assert_eq!(u["completed"], i);
    }
    assert!(updates[1]["eta_seconds"].as_u64().unwrap() > 0);
    assert!(updates.last().unwrap().is_null());
    let seen = recorder.inputs.lock().unwrap().clone();
    assert_eq!(seen.last().unwrap(), "part1\npart2\npart3\npart4\npart5");
    assert_eq!(seen[0].chars().count(), 100);
    assert!(seen.iter().all(|s| s.chars().count() <= 100));
    assert_eq!(
        seen[..seen.len() - 1].concat(),
        format!("user: {old_user}\nassistant: a")
    );
    assert_eq!(s.gm_summary, "ok");
    s.compaction.gm_keep_turns = 0;
    s.gm_messages = vec![umsg(&old_user), amsg("FAIL"), umsg("keep")];
    let before = s.gm_messages.clone();
    s.gm_summary = "previous".into();
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));
    assert_eq!(s.gm_messages, before);
    assert_eq!(s.gm_summary, "previous");
    let mut empty = MarkerCompactClient::new();
    empty.summary = "  ".into();
    tokio_block_on(maybe_compact(&mut s, &empty));
    assert_eq!(s.gm_messages, before);
    assert_eq!(s.gm_summary, "previous");
}

// =========================================================================
// NPC compaction: trigger gates + does NOT reset world-query cache
// =========================================================================

#[test]
fn npc_compaction_requires_both_gates_and_does_not_reset_world_query_cache() {
    let mut s = session();
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());

    // Prime the world-query cache; NPC compaction must NOT touch it.
    s.world_query_seen
        .entry("gm".to_string())
        .or_default()
        .insert("primed".to_string());

    // (a) token gate not met -> no NPC compaction.
    s.compaction.npc_history_tokens = 1_000_000;
    s.compaction.npc_keep_exchanges = 1;
    s.npc_messages.insert(
        "borin".to_string(),
        vec![umsg("a"), amsg("b"), umsg("c"), amsg("d")],
    );
    let before = s.npc_messages.get("borin").cloned().unwrap();
    tokio_block_on(maybe_compact_npc(&mut s, "borin", client.as_ref()));
    assert_eq!(s.npc_messages.get("borin").cloned().unwrap(), before);
    assert!(!s.npc_summaries.contains_key("borin"));

    // (b) boundary gate not met -> no NPC compaction.
    s.compaction.npc_history_tokens = 1;
    s.compaction.npc_keep_exchanges = 6;
    let before = s.npc_messages.get("borin").cloned().unwrap();
    tokio_block_on(maybe_compact_npc(&mut s, "borin", client.as_ref()));
    assert_eq!(s.npc_messages.get("borin").cloned().unwrap(), before);

    // (c) both gates met -> NPC compaction fires, keeps last N, summarizes, and
    // STILL does not reset the world-query cache.
    s.compaction.npc_history_tokens = 1;
    s.compaction.npc_keep_exchanges = 1;
    s.npc_messages.insert(
        "borin".to_string(),
        vec![
            umsg(&"u1 ".repeat(20)),
            amsg(&"a1 ".repeat(20)),
            umsg(&"u2 keep ".repeat(20)),
        ],
    );
    tokio_block_on(maybe_compact_npc(&mut s, "borin", client.as_ref()));
    assert_eq!(
        s.npc_summaries.get("borin").map(|x| x.as_str()),
        Some("npc compact summary")
    );
    let kept = s.npc_messages.get("borin").cloned().unwrap();
    assert_eq!(kept.len(), 1, "NPC keep-last-1 verbatim");
    assert_eq!(kept[0]["content"].as_str().unwrap(), "u2 keep ".repeat(20));
    // World-query cache untouched by NPC compaction.
    assert!(
        s.world_query_seen
            .get("gm")
            .map(|x| x.contains("primed"))
            .unwrap_or(false),
        "NPC compaction must NOT reset world_query_seen"
    );
}

// =========================================================================
// NPC compaction folds prior NPC summary into the base
// =========================================================================

#[test]
fn npc_compaction_folds_prior_npc_summary() {
    let mut s = session();
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    s.compaction.npc_history_tokens = 1;
    s.compaction.npc_keep_exchanges = 1;
    s.npc_summaries
        .insert("borin".to_string(), "PRIOR_NPC_SUMMARY".to_string());
    s.npc_messages.insert(
        "borin".to_string(),
        vec![umsg("old u"), amsg("old a"), umsg("keep u")],
    );
    tokio_block_on(maybe_compact_npc(&mut s, "borin", client.as_ref()));
    // Prior summary folded; replaced with the compaction marker.
    assert_eq!(
        s.npc_summaries.get("borin").map(|x| x.as_str()),
        Some("npc compact summary")
    );
    let kept = s.npc_messages.get("borin").cloned().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["content"].as_str().unwrap(), "keep u");
}

#[tokio::test]
async fn npc_compact_skips_repeated_scenes_and_keeps_each_private_history_separate() {
    let mut s = session();
    let client = MarkerCompactClient::new();
    s.compaction.npc_keep_exchanges = 1;
    let shared = format!(
        "You are in: Port\n{}\nEntity refs for visible text:\nLOOKUP\nNarrative: {}",
        "x".repeat(5000),
        json!({"known_facts":[{"key":"origin","subject":"a","text":"birthmark"}]})
    );
    let exchange = |situation: &str| {
        gml_agents::npc_user_message(situation, "A knock", "", None, &[], &shared)
    };
    let kept = exchange("last exchange");
    let history = vec![
        umsg("CURRENT NPC CARD:\nCARD_SENTINEL"),
        exchange("yesterday"),
        amsg("I promised to return."),
        exchange("today"),
        amsg("My key"),
        kept.clone(),
        amsg("Later"),
    ];
    s.npc_messages.insert("a".into(), history.clone());
    s.npc_summaries.insert("a".into(), "Private memory".into());
    s.npc_messages
        .insert("b".into(), vec![umsg("UNRELATED_SECRET")]);
    s.npc_summaries
        .insert("b".into(), "UNRELATED_SECRET".into());
    s.compaction.npc_history_tokens = 4000;
    maybe_compact_npc(&mut s, "a", &client).await;
    assert_eq!(s.npc_messages["a"], history);
    assert!(client.npc_inputs.lock().unwrap().is_empty());
    s.compaction.npc_history_tokens = 1;
    let updates = Arc::new(std::sync::Mutex::new(Vec::new()));
    let capture = updates.clone();
    gml_orchestrator::compact::with_progress(
        move |v| capture.lock().unwrap().push(v),
        maybe_compact_npc(&mut s, "a", &client),
    )
    .await;
    let inputs = client.npc_inputs.lock().unwrap();
    assert_eq!(inputs.len(), 1);
    let prompt = inputs[0].to_string();
    assert_eq!(prompt.matches("birthmark").count(), 1);
    assert_eq!(prompt.matches("You are in: Port").count(), 1);
    for hidden in [
        "UNRELATED_SECRET",
        "CARD_SENTINEL",
        "last exchange",
        "NPC PERCEPTION BRIEF RULES",
        "LOOKUP",
    ] {
        assert!(!prompt.contains(hidden));
    }
    for fact in [
        "A knock",
        "yesterday",
        "today",
        "I promised to return.",
        "Private memory",
    ] {
        assert!(prompt.contains(fact));
    }
    assert_eq!(s.npc_messages["a"], [kept, amsg("Later")]);
    assert_eq!(s.npc_summaries["b"], "UNRELATED_SECRET");
    let updates = updates.lock().unwrap();
    assert_eq!(updates[0]["scope"], "npc");
    assert!(!json!(&*updates).to_string().contains("Private memory"));
}

#[test]
fn npc_card_updates_do_not_displace_recent_exchanges() {
    let mut s = session();
    s.compaction.npc_history_tokens = 1;
    s.compaction.npc_keep_exchanges = 2;
    let recent = [
        umsg("Who has the key?"),
        amsg("I do."),
        umsg("NPC CARD UPDATED:\nThe innkeeper now wears a hat."),
        umsg("Will you lend it to me?"),
        amsg("Until tomorrow."),
    ];
    let mut history = vec![umsg("Previous visit"), amsg("The inn is full.")];
    history.extend_from_slice(&recent);
    s.npc_messages.insert("borin".to_string(), history);
    tokio_block_on(maybe_compact_npc(
        &mut s,
        "borin",
        &MarkerCompactClient::new(),
    ));
    assert_eq!(s.npc_messages["borin"], recent);
    assert_eq!(s.npc_summaries["borin"], "npc compact summary");
}

#[test]
fn npc_compaction_with_zero_retention_requires_a_nonempty_summary() {
    let mut s = session();
    s.compaction.npc_history_tokens = 1;
    s.compaction.npc_keep_exchanges = 0;
    let history = vec![umsg("Who has the key?"), amsg("I do.")];
    s.npc_messages.insert("borin".to_string(), history.clone());
    s.npc_summaries
        .insert("borin".to_string(), "Previous visit".to_string());
    let mut client = MarkerCompactClient::new();
    client.npc_summary.clear();
    tokio_block_on(maybe_compact_npc(&mut s, "borin", &client));
    assert_eq!(s.npc_messages["borin"], history);
    assert_eq!(s.npc_summaries["borin"], "Previous visit");
    tokio_block_on(maybe_compact_npc(
        &mut s,
        "borin",
        &MarkerCompactClient::new(),
    ));
    assert!(s.npc_messages["borin"].is_empty());
    assert_eq!(s.npc_summaries["borin"], "npc compact summary");
}

/// Review fix (major): a snapshot sitting INSIDE the retained keep-window (the
/// legacy-save lazy injection lands at the END of the loaded history) must be
/// STRIPPED by compaction — exactly one WORLD SNAPSHOT survives, at index 0.
#[test]
fn gm_compaction_strips_stale_snapshot_from_retained_tail() {
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    let mut s = session();
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 3;
    // Legacy-shaped history: old dialogue, then the lazily-injected snapshot at
    // the tail, then the newest action — the keep-3 window straddles the snapshot.
    s.gm_messages = vec![
        umsg("PLAYER ACTION:\nстарый ход один"),
        amsg("ответ один"),
        umsg("PLAYER ACTION:\nстарый ход два"),
        amsg("ответ два"),
        gml_agents::gm_snapshot_message("WORLD SNAPSHOT (лениво встроенный, уже устаревший)"),
        umsg("PLAYER ACTION:\nновый ход"),
    ];
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));

    let snapshots: Vec<usize> = s
        .gm_messages
        .iter()
        .enumerate()
        .filter(|(_, m)| gml_agents::is_snapshot_message(m))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        snapshots,
        vec![0],
        "exactly one snapshot, at the head: {:?}",
        s.gm_messages
            .iter()
            .map(|m| msg_text(m).chars().take(40).collect::<String>())
            .collect::<Vec<_>>()
    );
    assert!(
        msg_text(&s.gm_messages[0]).contains("DYNAMIC NPC ROSTER")
            || !msg_text(&s.gm_messages[0]).contains("устаревший"),
        "the surviving snapshot must be the FRESH one, not the stale tail copy"
    );
}

// =========================================================================
// GM compaction prunes stale SEARCHED/loaded tools (keeps initial + recent +
// no-record legacy tools untouched)
// =========================================================================

#[test]
fn gm_compaction_prunes_only_stale_searched_tools() {
    let client: Arc<dyn Backend> = Arc::new(MarkerCompactClient::new());
    let world = gml_world::World::from_worldgen(&gml_world::WorldSpec::default());
    let factory = gml_orchestrator::session::default_client_factory(client.clone());
    let mut s = Session::with_world(client.clone(), world, factory);
    s.compaction.gm_history_tokens = 1;
    s.compaction.gm_keep_turns = 2;
    s.turn = 10; // oldest_retained_turn = 10 - 2 + 1 = 9

    // Start from the initial default tool set, then simulate several searched
    // tools admitted into the visible set over the run.
    s.ensure_initial_tools(false);
    for extra in ["world_debug", "get_npc_profile", "set_scene"] {
        s.loaded_gm_tools.insert(extra.to_string());
    }

    // STALE: both signals predate the retained window (turn 5 < 9) -> pruned.
    s.tool_last_used.insert("world_debug".to_string(), 5);
    s.tool_loaded_turn.insert("world_debug".to_string(), 5);
    // RECENT: last used inside the retained window (turn 9 >= 9) -> kept.
    s.tool_loaded_turn.insert("get_npc_profile".to_string(), 4);
    s.tool_last_used.insert("get_npc_profile".to_string(), 9);
    // set_scene has NO record at all -> legacy/native, kept.
    // An INITIAL tool with a stale record must still never be pruned.
    s.tool_last_used.insert("advance_time".to_string(), 1);

    // Enough user boundaries to clear the boundary gate and actually compact.
    s.gm_messages = vec![
        umsg(&"ход один ".repeat(20)),
        amsg(&"ответ один ".repeat(20)),
        umsg(&"ход два ".repeat(20)),
        amsg(&"ответ два ".repeat(20)),
        umsg(&"ход три ".repeat(20)),
    ];
    tokio_block_on(maybe_compact(&mut s, client.as_ref()));

    assert!(
        !s.loaded_gm_tools.contains("world_debug"),
        "a stale searched tool must be pruned at compaction"
    );
    assert!(
        s.loaded_gm_tools.contains("get_npc_profile"),
        "a recently used searched tool must be kept"
    );
    assert!(
        s.loaded_gm_tools.contains("set_scene"),
        "a searched tool with no staleness record must be kept (legacy/native load)"
    );
    assert!(
        s.loaded_gm_tools.contains("advance_time"),
        "an INITIAL tool must never be pruned, even with a stale record"
    );
    // The pruned tool's staleness records are cleaned up too.
    assert!(!s.tool_last_used.contains_key("world_debug"));
    assert!(!s.tool_loaded_turn.contains_key("world_debug"));
}
