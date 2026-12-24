//! gml-server — the TaleShift HTTP/SSE server (axum).
//!
//! Port of `gm-lab/server.py` (PORT_PLAN §3 cross-platform, §5 HTTP/SSE
//! contract, §6 persistence). The exact SSE frame format
//! (`data: {json}\n\n`, terminal `data: {"kind":"done"}`) matches the React
//! frontend in `web/src`.
//!
//! The crate is a LIBRARY exposing [`build_router`] + [`run_http`] /
//! [`run_https`] so both `gml-app` modes (Tauri loopback + headless `--server`)
//! call in. [`AppState`] owns the connector-aware [`DialogStore`], shared
//! [`RuntimeSettings`] + [`Config`], the sidecar HTTP client, and a per-chat
//! `tokio::sync::Mutex` held across a streamed `/turn`.

mod architect;
mod atlas;
mod background;
mod bestiary;
pub use bestiary::activity::BestiaryGenerations;
mod campaign_restart;
mod chapters;
mod character_notes;
mod connector_endpoint;
mod economy;
mod image_content;
mod image_debug;
mod model_fork;
pub mod openai_key;
mod openai_tts;
mod role_tts;
mod voice_studio;
mod rag_api;
mod package_rules;
pub mod payload;
pub mod search;
pub mod share;
pub mod sys_tokens;
pub mod tls;
mod visuals;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use architect::ArchitectBinding;
use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use bytes::Bytes;
use serde_json::{json, Map, Value};
use tokio::sync::Mutex;

use gml_audio::{cache_lookup, cache_store, compress_audio, tts_format, tts_synth, Sidecar};
use gml_config::{
    Config, RuntimeSettings, SettingsMap, IMAGE_PROVIDER_CODEX, IMAGE_PROVIDER_LOCAL, IMAGE_PROVIDER_OPENAI,
};
use gml_llm::{
    Backend, ConnectorAuthStatus, ConnectorId, GeneratedImage, ImageGenerationRequest, ModelBinding,
};
use gml_orchestrator::{resume_turn_into, run_turn_into, CompactionThresholds, Session};
use gml_persistence::{
    CharacterStore, DialogRuntime, DialogStore, DialogVisualAsset, DialogVisualAssets,
    HistoryTurnKind, HistoryTurnReceiptKind, TurnCheckpoint, WorldStore, CHARACTER_ASSETS_DIR,
};
use gml_stories::{StoryStore, StoryStoreError, StoryWorldRef};
use gml_types::{ContentLocale, Ruleset};
use gml_world::{PackageRef, World, WorldLore, WorldSpec};

/// Reserved `story_id` that routes campaign creation through the living-world
/// canon generator (`World::from_worldgen`) instead of the static story
/// catalog. Optional `seed`/`genre`/`tone`/`scale` body fields tune the
/// [`gml_world::WorldSpec`]; everything else is derived from the canon.
pub const PROCEDURAL_STORY_ID: &str = "procedural";

/// Stable key for the player portrait inside dialog-scoped visual assets.
pub(crate) const PLAYER_VISUAL_ID: &str = "player";

/// `CHAT_SCOPE_ID` — the single shared chat scope (`GM_CHAT_SCOPE_ID`, default
/// `"shared"`). All chats live under this guest id.
pub fn chat_scope_id() -> String {
    match std::env::var("GM_CHAT_SCOPE_ID") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => "shared".to_string(),
    }
}

fn response_content_locale(state: &AppState) -> ContentLocale {
    ContentLocale::from_language_tag(&state.settings.response_language(None))
}

/// Presentation language requested by the HTTP client. This is deliberately
/// separate from [`ContentLocale`]: `Accept-Language` controls server-owned UI
/// copy and errors, while the runtime response language controls authored game
/// content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UiLocale {
    English,
    Russian,
}

impl UiLocale {
    fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Russian => "ru",
        }
    }
}

/// Pick the supported language with the highest Accept-Language quality.
/// Returning `None` lets callers use the English baseline when the client does
/// not send the header; browsers normally send it.
fn request_ui_locale(headers: &HeaderMap) -> Option<UiLocale> {
    let raw = headers.get(header::ACCEPT_LANGUAGE)?.to_str().ok()?;
    raw.split(',')
        .enumerate()
        .filter_map(|(position, item)| {
            let mut parts = item.trim().split(';');
            let tag = parts.next()?.trim();
            let language = tag.split('-').next()?.trim();
            let locale = if language.eq_ignore_ascii_case("en") {
                UiLocale::English
            } else if language.eq_ignore_ascii_case("ru") {
                UiLocale::Russian
            } else {
                return None;
            };
            let quality = parts
                .find_map(|part| {
                    let (name, value) = part.trim().split_once('=')?;
                    name.trim()
                        .eq_ignore_ascii_case("q")
                        .then(|| value.trim().parse::<f32>().ok())
                        .flatten()
                })
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            (quality > 0.0).then_some((quality, std::cmp::Reverse(position), locale))
        })
        .max_by(|left, right| {
            left.0
                .total_cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
        })
        .map(|(_, _, locale)| locale)
}

fn content_fallback(
    locale: ContentLocale,
    russian: &'static str,
    english: &'static str,
) -> &'static str {
    match locale {
        ContentLocale::Russian => russian,
        ContentLocale::English => english,
    }
}

/// Shared application state, cloned into every handler.
#[derive(Clone)]
pub struct AppState {
    /// SQLite-backed dialog persistence (the shared chat scope).
    pub store: Arc<DialogStore>,
    /// Filesystem-backed world package store (source of truth for worlds).
    pub world_store: Arc<WorldStore>,
    /// Filesystem-backed story package store (source of truth for stories).
    /// Behind a `Mutex` because Phase-4 creation/deletion mutate the in-memory
    /// scan list; reads (`list_stories`/`seed`/`world_ref`) take the lock briefly.
    pub story_store: Arc<std::sync::Mutex<StoryStore>>,
    /// Filesystem-backed CHARACTER package store (K1). Behind a `Mutex` because
    /// creation/snapshot/metadata/delete/import all mutate the in-memory scan
    /// list; reads (`list_characters`/`get_character`/`version`) take the lock
    /// briefly. Mirrors `story_store`.
    pub character_store: Arc<std::sync::Mutex<CharacterStore>>,
    /// Immutable startup config.
    pub config: Arc<Config>,
    /// Dynamic, atomic-persisted UI settings.
    pub settings: Arc<RuntimeSettings>,
    /// HTTP client for the TTS sidecar proxy.
    pub http: reqwest::Client,
    pub voice_studio: gml_audio::voice_studio::VoiceStudio,
    pub image_api: Option<Arc<dyn gml_llm::image_api::ImageApi>>,
    /// Unified inference sidecar manager (RAG embeddings + rerank + optional TTS).
    pub sidecar: Option<Arc<Sidecar>>,
    /// Per-resource async locks — held across streamed turns and architect edits.
    /// The outer map guard is a plain `std::sync::Mutex` (held briefly to
    /// get-or-create a lock). Weak values let completed resource ids disappear
    /// from the registry instead of accumulating for the process lifetime.
    pub locks: Arc<std::sync::Mutex<HashMap<String, Weak<Mutex<()>>>>>,
    /// In-flight player turns, keyed by scope/chat/request. This registry is
    /// separate from the per-chat serialization locks: cancellation must be
    /// able to reach a model call while that call owns the chat lock.
    pub turn_registry: Arc<TurnRegistry>,
    pub architect_registry: Arc<ArchitectRegistry>,
    pub bestiary_generations: Arc<BestiaryGenerations>,
    pub atlas_jobs: Arc<atlas::jobs::AtlasArtJobs>,
    /// Resolved path to the built SPA `index.html` (`web/dist/index.html`).
    pub index_html: Arc<Option<std::path::PathBuf>>,
}

/// Process-local registry for cancellation of in-flight turns.
///
/// Values are weak so completed request ids do not accumulate. Durable
/// idempotency is provided by the transcript receipt, not by this registry.
#[derive(Default)]
pub struct TurnRegistry {
    controls: std::sync::Mutex<HashMap<TurnRequestKey, Weak<TurnControl>>>,
    /// Monotonic registration order, so "the" active turn of a chat is the
    /// most recently started one when several are live.
    next_seq: std::sync::atomic::AtomicU64,
    /// Chats with a delete in progress. A new turn may not register for such
    /// a chat: without this, a POST racing the delete could register after
    /// the delete's cancel sweep and later re-insert the deleted row on
    /// commit.
    deleting: std::sync::Mutex<std::collections::HashSet<(String, String)>>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TurnRequestKey {
    scope: String,
    chat_id: String,
    request_id: String,
}

impl TurnRequestKey {
    fn new(scope: &str, chat_id: &str, request_id: &str) -> Self {
        Self {
            scope: scope.to_string(),
            chat_id: chat_id.to_string(),
            request_id: request_id.to_string(),
        }
    }
}

/// The request parameters a turn was started with. A duplicate POST for a live
/// request id may only attach to the running turn when it asks for the exact
/// same work; anything else is a conflicting reuse of the id.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TurnFingerprint {
    movement_mode: String,
    text: String,
    legacy_resume: bool,
    history: Option<TurnHistoryMutation>,
}

/// Events and the terminal receipt of one turn, buffered for late subscribers.
#[derive(Default)]
struct TurnFeed {
    events: Vec<gml_types::Event>,
    terminal: Option<TurnDone>,
}

/// Coordinates model cancellation with the non-cancellable blocking SQLite
/// commit. A cancel request sets the flag before waiting on `commit_fence`.
/// Therefore a save that has not started observes cancellation and is skipped;
/// a save already holding the fence finishes first and wins deterministically.
///
/// The control also carries the turn's event feed: the server owns the model
/// stream, so events are buffered here and every SSE response (the original
/// one or a later re-attach) is just a subscriber. Dropping all subscribers
/// never cancels the turn — only an explicit `/turn/{id}/cancel` does.
struct TurnControl {
    cancel_requested: AtomicBool,
    model_abort: std::sync::Mutex<Option<tokio::task::AbortHandle>>,
    commit_target: std::sync::Mutex<Option<String>>,
    commit_fence: std::sync::Mutex<()>,
    fingerprint: TurnFingerprint,
    /// Registration order within the process; see [`TurnRegistry::next_seq`].
    seq: u64,
    feed: std::sync::Mutex<TurnFeed>,
    progress: tokio::sync::watch::Sender<u64>,
}

impl TurnControl {
    fn new(fingerprint: TurnFingerprint, seq: u64) -> Self {
        let (progress, _) = tokio::sync::watch::channel(0u64);
        Self {
            cancel_requested: AtomicBool::new(false),
            model_abort: std::sync::Mutex::new(None),
            commit_target: std::sync::Mutex::new(None),
            commit_fence: std::sync::Mutex::new(()),
            fingerprint,
            seq,
            feed: std::sync::Mutex::new(TurnFeed::default()),
            progress,
        }
    }

    fn fingerprint(&self) -> &TurnFingerprint {
        &self.fingerprint
    }

    /// Append one event to the feed and wake subscribers. Events arriving
    /// after the terminal receipt are dropped so the SSE contract ("nothing
    /// after `done`") holds for every subscriber.
    fn publish(&self, event: gml_types::Event) {
        {
            let mut feed = self
                .feed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if feed.terminal.is_some() {
                return;
            }
            feed.events.push(event);
        }
        self.progress.send_modify(|version| *version += 1);
    }

    /// Publish the terminal receipt exactly once.
    fn finish(&self, done: TurnDone) {
        {
            let mut feed = self
                .feed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if feed.terminal.is_some() {
                return;
            }
            feed.terminal = Some(done);
        }
        self.progress.send_modify(|version| *version += 1);
    }

    fn is_finished(&self) -> bool {
        self.feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .terminal
            .is_some()
    }

    /// Copy events starting at `from` plus the terminal receipt if present.
    fn feed_snapshot(&self, from: usize) -> (Vec<gml_types::Event>, Option<TurnDone>) {
        let feed = self
            .feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let from = from.min(feed.events.len());
        (feed.events[from..].to_vec(), feed.terminal.clone())
    }

    fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.progress.subscribe()
    }

    fn cancellation_requested(&self) -> bool {
        self.cancel_requested.load(Ordering::Acquire)
    }

    fn attach_model_task(&self, handle: tokio::task::AbortHandle) {
        let mut current = self
            .model_abort
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.cancellation_requested() {
            handle.abort();
        } else {
            *current = Some(handle);
            // Close the flag-vs-handle installation race. A concurrent
            // canceller either obtains this mutex next or is observed here.
            if self.cancellation_requested() {
                if let Some(handle) = current.take() {
                    handle.abort();
                }
            }
        }
    }

    fn detach_model_task(&self) {
        self.model_abort
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    fn request_cancellation(&self) {
        self.cancel_requested.store(true, Ordering::Release);
        if let Some(handle) = self
            .model_abort
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            handle.abort();
        }
    }

    fn set_commit_target(&self, chat_id: &str) {
        *self
            .commit_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(chat_id.to_string());
    }

    fn commit_target(&self) -> Option<String> {
        self.commit_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Run the only durable turn commit behind the cancellation fence.
    fn commit<T>(&self, save: impl FnOnce() -> T) -> Result<T, TurnCommitCancelled> {
        let _fence = self
            .commit_fence
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.cancellation_requested() {
            return Err(TurnCommitCancelled);
        }
        Ok(save())
    }

    fn wait_for_commit(&self) {
        drop(
            self.commit_fence
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
}

#[derive(Debug)]
struct TurnCommitCancelled;

/// Outcome of registering a turn request: a fresh control (this call must
/// execute the turn), the still-live control of the same request id (this
/// call may only attach to it), or a refusal because the chat's delete is in
/// progress.
enum TurnRegistration {
    New(Arc<TurnControl>),
    InFlight(Arc<TurnControl>),
    ChatDeleting,
}

impl TurnRegistry {
    fn register(&self, key: TurnRequestKey, fingerprint: TurnFingerprint) -> TurnRegistration {
        const STALE_CONTROL_CLEANUP_INTERVAL: usize = 64;

        let mut controls = self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Checked under the controls lock: the delete sweep sets the tombstone
        // first and scans the controls map second (also under this lock), so a
        // registration that does not see the tombstone is guaranteed to be
        // seen by the sweep — no window for a turn to slip past the delete.
        if self.chat_delete_pending(&key.scope, &key.chat_id) {
            return TurnRegistration::ChatDeleting;
        }
        if let Some(existing) = controls.get(&key).and_then(Weak::upgrade) {
            // A finished control may stay upgradeable while a slow subscriber
            // holds its Arc. Attaching a retry to it would replay a stale
            // failed/cancelled receipt forever instead of re-executing;
            // durable idempotency for committed turns is provided by the
            // transcript receipt, not by this registry.
            if !existing.is_finished() {
                return TurnRegistration::InFlight(existing);
            }
        }
        if controls.len() >= STALE_CONTROL_CLEANUP_INTERVAL
            && controls
                .len()
                .is_multiple_of(STALE_CONTROL_CLEANUP_INTERVAL)
        {
            controls.retain(|_, control| control.strong_count() > 0);
        }
        let seq = self
            .next_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let control = Arc::new(TurnControl::new(fingerprint, seq));
        controls.insert(key, Arc::downgrade(&control));
        TurnRegistration::New(control)
    }

    fn get(&self, key: &TurnRequestKey) -> Option<Arc<TurnControl>> {
        let mut controls = self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let control = controls.get(key).and_then(Weak::upgrade);
        if control.is_none() {
            controls.remove(key);
        }
        control
    }

    /// The request id (and fingerprint) of a still-running turn started from
    /// this chat, if any. Finished controls (terminal receipt published) are
    /// not "active" even while a subscriber keeps their `Arc` alive. With
    /// several live turns the most recently registered one wins — HashMap
    /// iteration order must not leak into the API.
    fn active_for_chat(&self, scope: &str, chat_id: &str) -> Option<(String, TurnFingerprint)> {
        let controls = self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        controls
            .iter()
            .filter(|(key, _)| key.scope == scope && key.chat_id == chat_id)
            .filter_map(|(key, weak)| weak.upgrade().map(|control| (key, control)))
            .filter(|(_, control)| !control.is_finished())
            .max_by_key(|(_, control)| control.seq)
            .map(|(key, control)| (key.request_id.clone(), control.fingerprint().clone()))
    }

    /// Refuse new turn registrations for a chat while its delete runs; the
    /// returned guard lifts the bar when dropped.
    fn begin_chat_delete(self: &Arc<Self>, scope: &str, chat_id: &str) -> ChatDeleteGuard {
        self.deleting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((scope.to_string(), chat_id.to_string()));
        ChatDeleteGuard {
            registry: self.clone(),
            scope: scope.to_string(),
            chat_id: chat_id.to_string(),
        }
    }

    fn chat_delete_pending(&self, scope: &str, chat_id: &str) -> bool {
        self.deleting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&(scope.to_string(), chat_id.to_string()))
    }

    fn end_chat_delete(&self, scope: &str, chat_id: &str) {
        self.deleting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(scope.to_string(), chat_id.to_string()));
    }

    /// Live controls whose source chat or commit destination matches
    /// `chat_id`. Used to fence off in-flight turns before a chat delete.
    fn live_for_chat(&self, scope: &str, chat_id: &str) -> Vec<Arc<TurnControl>> {
        let controls = self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        controls
            .iter()
            .filter(|(key, _)| key.scope == scope)
            .filter_map(|(key, weak)| weak.upgrade().map(|control| (key, control)))
            .filter(|(key, control)| {
                !control.is_finished()
                    && (key.chat_id == chat_id
                        || control.commit_target().as_deref() == Some(chat_id))
            })
            .map(|(_, control)| control)
            .collect()
    }
}

/// Buffered frame feed of one architect turn. The architect task itself is
/// already detached (it survives client disconnects); this feed adds replay,
/// so a reopened panel can re-attach to the live stream instead of guessing
/// whether the model is still thinking.
struct ArchitectFeed {
    frames: std::sync::Mutex<(Vec<Value>, bool)>,
    progress: tokio::sync::watch::Sender<u64>,
    phase: tokio::sync::watch::Sender<architect::Phase>,
}

impl ArchitectFeed {
    fn new() -> Self {
        let (progress, _) = tokio::sync::watch::channel(0u64);
        Self {
            frames: std::sync::Mutex::new((Vec::new(), false)),
            progress,
            phase: tokio::sync::watch::channel(architect::Phase::Generating).0,
        }
    }

    fn publish(&self, frame: Value) {
        {
            let mut frames = self
                .frames
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if frames.1 {
                return;
            }
            frames.0.push(frame);
        }
        self.progress.send_modify(|version| *version += 1);
    }

    fn finish(&self) {
        {
            let mut frames = self
                .frames
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            frames.1 = true;
        }
        self.progress.send_modify(|version| *version += 1);
    }

    fn is_finished(&self) -> bool {
        self.frames
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .1
    }

    fn snapshot(&self, from: usize) -> (Vec<Value>, bool) {
        let frames = self
            .frames
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let from = from.min(frames.0.len());
        (frames.0[from..].to_vec(), frames.1)
    }

    fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.progress.subscribe()
    }
}

#[derive(Default)]
pub struct ArchitectRegistry {
    feeds: std::sync::Mutex<HashMap<architect::Target, Weak<ArchitectFeed>>>,
}

impl ArchitectRegistry {
    fn register(&self, target: architect::Target, feed: &Arc<ArchitectFeed>) {
        const STALE_FEED_CLEANUP_INTERVAL: usize = 64;

        let mut feeds = self
            .feeds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if feeds.len() >= STALE_FEED_CLEANUP_INTERVAL
            && feeds.len().is_multiple_of(STALE_FEED_CLEANUP_INTERVAL)
        {
            feeds.retain(|_, feed| feed.strong_count() > 0);
        }
        feeds.insert(target, Arc::downgrade(feed));
    }

    fn get(&self, target: architect::Target) -> Option<Arc<ArchitectFeed>> {
        let mut feeds = self
            .feeds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let feed = feeds.get(&target).and_then(Weak::upgrade);
        if feed.is_none() {
            feeds.remove(&target);
        }
        feed
    }
}

/// Lifts the delete bar for a chat when the delete handler exits (any path).
struct ChatDeleteGuard {
    registry: Arc<TurnRegistry>,
    scope: String,
    chat_id: String,
}

impl Drop for ChatDeleteGuard {
    fn drop(&mut self) {
        self.registry.end_chat_delete(&self.scope, &self.chat_id);
    }
}

impl AppState {
    pub fn resume_bestiary_illustrations(&self) {
        bestiary::portraits::schedule(self);
    }

    fn resource_lock(&self, key: String) -> Arc<Mutex<()>> {
        const STALE_LOCK_CLEANUP_INTERVAL: usize = 64;

        let mut locks = self.locks.lock().expect("locks mutex poisoned");
        if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
            return lock;
        }

        // Prune in batches so lookup stays O(1) in the common case while the
        // registry remains bounded by live resources plus one small batch.
        if locks.len() >= STALE_LOCK_CLEANUP_INTERVAL
            && locks.len().is_multiple_of(STALE_LOCK_CLEANUP_INTERVAL)
        {
            locks.retain(|_, lock| lock.strong_count() > 0);
        }

        let lock = Arc::new(Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }

    /// Get-or-create the per-chat lock for `chat_id`. The outer map mutex is
    /// held only for the brief get-or-create.
    fn chat_lock(&self, chat_id: &str) -> Arc<Mutex<()>> {
        self.resource_lock(format!("chat:{chat_id}"))
    }

    /// Serialize one architect history, including its package draft and
    /// connector binding, for the complete model turn.
    fn architect_lock(&self, kind: &str, package_id: &str) -> Arc<Mutex<()>> {
        self.resource_lock(format!("architect:{kind}:{package_id}"))
    }
}

// =========================================================================
// router
// =========================================================================

/// `build_router(state)` — every route from `server.py` + the §5 contract.
pub fn build_router(state: AppState) -> Router {
    Router::new()
        // GET
        .route("/", get(get_index))
        .route("/state", get(get_state))
        .route("/debug", get(get_debug))
        .route("/models", get(get_models))
        .route("/connectors", get(get_connectors))
        .route("/connectors/{id}/models", get(get_connector_models))
        .route("/connectors/{id}/endpoint", put(connector_endpoint::put))
        .route(
            "/connectors/{id}/auth/status",
            get(get_connector_auth_status),
        )
        .route("/settings", get(get_settings).post(post_settings))
        .route("/search", get(search::get_search))
        .merge(bestiary::routes())
        .merge(atlas::routes())
        .route("/transcript", get(get_transcript))
        .route("/stories", get(get_stories).post(post_create_story))
        .route("/stories/{id}/draft", get(get_story_draft))
        .route("/stories/{id}/delete", post(post_delete_story))
        .route(
            "/stories/{id}/save-protagonist",
            post(post_save_protagonist),
        )
        .route("/story-architect/chat", post(post_story_architect_chat))
        .route(
            "/character-architect/chat",
            post(post_character_architect_chat),
        )
        .route("/chats", get(get_chats).post(post_create_chat))
        .route(
            "/characters",
            get(get_characters).post(post_create_character),
        )
        .route("/characters/{id}/architect", get(get_character_architect))
        .route("/characters/{id}/architect/turns/{request_id}", get(architect::character_result))
        .route("/worlds", get(get_worlds).post(post_create_world))
        .route("/worlds/{id}/architect", get(get_world_architect))
        .route("/world-architect/chat", post(post_world_architect_chat))
        .route("/export", get(get_export))
        .route("/codex/status", get(get_codex_status))
        .route("/sidecar/status", get(get_sidecar_status))
        .route("/images/catalog/{family}", get(visuals::catalog::get))
        .route(
            "/rag/openai/key",
            get(rag_api::status).put(rag_api::update)
                .layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        .route(
            "/images/openai/key",
            get(visuals::api_key::status).put(visuals::api_key::update)
                .layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        .route(
            "/images/generate",
            post(post_generate_image).layer(axum::extract::DefaultBodyLimit::max(
                32 * 1024 * 1024 + 128 * 1024,
            )),
        )
        .route("/images/debug", get(image_debug::list))
        .route("/images/debug/references/{digest}", get(image_debug::inputs::get))
        .route("/images/debug/clear", post(image_debug::clear))
        .route("/visuals/regenerate", post(visuals::regen::post_regenerate))
        .route(
            "/chats/{id}/visuals/scene-moment",
            post(visuals::moment::post),
        )
        .route(
            "/chats/{id}/visuals/portraits/{key}/base",
            put(visuals::upload::put_portrait_base).layer(axum::extract::DefaultBodyLimit::max(
                share::MAX_ENTRY_UNCOMPRESSED_BYTES as usize,
            )),
        )
        .route("/image-files/{run_id}/{filename}", get(get_generated_image))
        .route("/images/{run_id}/{filename}", get(get_generated_image))
        .route(
            "/character-assets/{character_id}/{filename}",
            get(get_character_asset),
        )
        // Static world-package assets — served straight from disk, independent
        // of the image-generation flag and the sidecar lifecycle.
        .route("/world-assets/{world_id}/{filename}", get(get_world_asset))
        // Phase-5 share UX (docs/MODS_PACKAGES_TZ.md §"Фаза 5"): open the
        // library folder in the OS file manager, export a package to zip, and
        // import a dropped zip into the library.
        .route("/library/reveal", post(post_library_reveal))
        .route(
            "/library/import",
            post(post_library_import)
                // Ceiling on the COMPRESSED upload (axum's default is 2 MiB,
                // too small for legit packages with images). The uncompressed
                // zip-bomb caps live in `share::Archive::from_zip_bytes`.
                .layer(axum::extract::DefaultBodyLimit::max(
                    LIBRARY_IMPORT_BODY_LIMIT,
                )),
        )
        .route("/worlds/{id}/export", get(get_world_export))
        .route("/stories/{id}/export", get(get_story_export))
        .route("/characters/{id}/export", get(get_character_export))
        // POST
        .route("/chats/{id}/activate", post(post_activate_chat))
        .route("/chats/{id}/fork", post(model_fork::post))
        .route("/chats/{id}/chapter", post(chapters::post))
        .route("/chats/{id}/delete", post(post_delete_chat))
        .route("/chats/{id}/save-character", post(post_save_character))
        .route("/chats/{id}/notes", get(character_notes::get).post(character_notes::save))
        .route("/economy/catalog", get(economy::catalog))
        .route("/economy/quote", post(economy::estimate))
        .route("/chats/{id}/economy/register", post(economy::register))
        .route("/stories/{id}", post(post_update_story))
        .route("/characters/{id}", post(post_update_character))
        .route("/characters/{id}/draft", post(post_character_draft))
        .route(
            "/characters/{id}/portrait/regenerate",
            post(post_regenerate_character_portrait),
        )
        .route("/characters/{id}/delete", post(post_delete_character))
        .route("/worlds/{id}", post(post_update_world))
        .route("/worlds/{id}/delete", post(post_delete_world))
        .route("/model", post(post_model))
        .route("/cmd", post(post_cmd))
        .route("/architect/active", get(get_architect_active))
        .route("/architect/turns/{request_id}/cancel", post(architect::cancel))
        .route("/architect/stream", get(get_architect_stream))
        .route("/turn", post(post_turn))
        .route("/turn/active", get(get_active_turn))
        .route("/turn/{request_id}/stream", get(get_turn_stream))
        .route("/turn/{request_id}/cancel", post(post_cancel_turn))
        .route(
            "/transcribe",
            post(post_transcribe)
                .layer(axum::extract::DefaultBodyLimit::max(TRANSCRIBE_BODY_LIMIT)),
        )
        .route("/tts", post(post_tts))
        .route("/tts/playback-error", post(role_tts::playback_error))
        .route("/tts/openai/voice", post(openai_tts::prepare))
        .route(
            "/tts/omnivoice/voice",
            post(voice_studio::prepare)
                .layer(axum::extract::DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/tts/omnivoice/test", post(voice_studio::test_voice))
        .route("/tts/omnivoice/unload", post(voice_studio::unload))
        .route(
            "/tts/omnivoice/narrator",
            get(voice_studio::narrator::list)
                .post(voice_studio::narrator::action)
                .layer(axum::extract::DefaultBodyLimit::max(6 * 1024 * 1024)),
        )
        .route("/tts/voicestudio/voice", post(voice_studio::prepare))
        .route("/tts/voicestudio/test", post(voice_studio::test_voice))
        .route(
            "/tts/voicestudio/narrator",
            get(voice_studio::narrator::list).post(voice_studio::narrator::action),
        )
        .route(
            "/tts/openai/key",
            get(openai_tts::status).put(openai_tts::update)
                .layer(axum::extract::DefaultBodyLimit::max(8192)),
        )
        .route("/codex/login", post(post_codex_login))
        .route("/codex/logout", post(post_codex_logout))
        .route(
            "/connectors/{id}/auth/start",
            post(post_connector_auth_start),
        )
        .route(
            "/connectors/{id}/auth/cancel",
            post(post_connector_auth_cancel),
        )
        .route(
            "/connectors/{id}/auth/logout",
            post(post_connector_auth_logout),
        )
        .route("/debug/roll", post(post_debug_roll))
        .route("/debug/fact", post(post_debug_fact))
        .route("/debug/fact_delete", post(post_debug_fact_delete))
        .route("/debug/player", post(post_debug_player))
        .route("/debug/npc", post(post_debug_npc))
        .route("/debug/story", post(post_debug_story))
        .route("/debug/scene", post(post_debug_scene))
        .route("/debug/state_record", post(post_debug_state_record))
        .route("/debug/rumor", post(post_debug_rumor))
        // dev token counter (OpenAI /v1/responses/input_tokens) + key storage
        .route(
            "/debug/openai_key",
            get(get_openai_key).post(post_openai_key),
        )
        .route("/debug/openai_key/delete", post(post_openai_key_delete))
        .route("/debug/tokenize", post(post_debug_tokenize))
        // /index* -> index.html; everything else -> 404 {error:"not found"}.
        .fallback(fallback_handler)
        .layer(axum::middleware::from_fn(localize_http_error_response))
        .with_state(state)
}

// =========================================================================
// helpers
// =========================================================================

/// `self._json(obj, code)` — JSON response with `application/json; charset=utf-8`
/// and Python-identical compact-but-non-ASCII body (serde_json default).
fn json_response(code: StatusCode, value: &Value) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_default();
    let can_localize = body.len() <= 4 * 1024 * 1024;
    let mut resp = Response::new(Body::from(body));
    *resp.status_mut() = code;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    if can_localize
        && value.get("error").is_some_and(Value::is_string)
        && (!code.is_success() || value.get("ok") == Some(&Value::Bool(false)))
    {
        resp.headers_mut().insert(
            HeaderName::from_static("x-gml-localize-error"),
            HeaderValue::from_static("1"),
        );
    }
    if can_localize
        && ["chat", "chats", "world", "worlds", "items"]
            .iter()
            .any(|key| value.get(*key).is_some())
    {
        resp.headers_mut().insert(
            HeaderName::from_static("x-gml-localize-presentation"),
            HeaderValue::from_static("1"),
        );
    }
    resp
}

/// Localize every top-level JSON error in one place. Handlers keep their
/// stable/internal English detail strings, while browser-facing `error` is
/// always safe UI copy in the requested language. The raw detail remains
/// explicit for the developer-only diagnostics path.
async fn localize_http_error_response(request: axum::extract::Request, next: Next) -> Response {
    let locale = request_ui_locale(request.headers());
    let mut response = next.run(request).await;
    let localize_error = response
        .headers_mut()
        .remove(HeaderName::from_static("x-gml-localize-error"))
        .is_some();
    let localize_presentation = response
        .headers_mut()
        .remove(HeaderName::from_static("x-gml-localize-presentation"))
        .is_some();
    let Some(locale) = locale.filter(|_| localize_error || localize_presentation) else {
        return response;
    };

    let status = response.status();
    let (mut parts, body) = response.into_parts();
    let bytes = match axum::body::to_bytes(body, 4 * 1024 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => return localized_response_body(parts, status, locale, None),
    };
    let mut value = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => value,
        Err(_) => return Response::from_parts(parts, Body::from(bytes)),
    };
    if localize_error {
        localize_error_value(&mut value, status, locale);
    }
    if localize_presentation {
        localize_presentation_value(&mut value, locale);
    }
    parts.headers.insert(
        header::CONTENT_LANGUAGE,
        HeaderValue::from_static(locale.code()),
    );
    parts
        .headers
        .insert(header::VARY, HeaderValue::from_static("Accept-Language"));
    let body = serde_json::to_vec(&value).unwrap_or_default();
    Response::from_parts(parts, Body::from(body))
}

fn localized_response_body(
    mut parts: axum::http::response::Parts,
    status: StatusCode,
    locale: UiLocale,
    detail: Option<&str>,
) -> Response {
    let mut value = json!({
        "ok": false,
        "error": localized_http_error(locale, None, "", status),
    });
    if let Some(detail) = detail {
        value["detail"] = Value::String(detail.to_string());
    }
    parts.headers.insert(
        header::CONTENT_LANGUAGE,
        HeaderValue::from_static(locale.code()),
    );
    parts
        .headers
        .insert(header::VARY, HeaderValue::from_static("Accept-Language"));
    Response::from_parts(
        parts,
        Body::from(serde_json::to_vec(&value).unwrap_or_default()),
    )
}

fn localize_error_value(value: &mut Value, status: StatusCode, locale: UiLocale) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let Some(raw) = object
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return;
    };
    let code = object.get("code").and_then(Value::as_str);
    let localized = localized_http_error(locale, code, &raw, status);
    if status.is_client_error() && code.is_none() && !raw.is_empty() && raw != localized {
        object.entry("reason").or_insert_with(|| json!(raw));
    }
    if !raw.is_empty() && raw != localized && !object.contains_key("detail") {
        object.insert("detail".to_string(), Value::String(raw));
    }
    object.insert("error".to_string(), Value::String(localized));
}

fn localize_presentation_value(value: &mut Value, locale: UiLocale) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if let Some(chats) = object.get_mut("chats").and_then(Value::as_array_mut) {
        for chat in chats {
            localize_chat_title(chat, locale);
        }
    }
    if let Some(chat) = object.get_mut("chat") {
        localize_chat_title(chat, locale);
    }
    if let Some(worlds) = object.get_mut("worlds").and_then(Value::as_array_mut) {
        for world in worlds {
            localize_world_title(world, locale);
        }
    }
    if let Some(world) = object.get_mut("world") {
        localize_world_title(world, locale);
    }
    if let Some(items) = object.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            if item.get("type").and_then(Value::as_str) == Some("chat") {
                localize_chat_title(item, locale);
            }
        }
    }
}

fn localize_chat_title(chat: &mut Value, locale: UiLocale) {
    let Some(title) = chat
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return;
    };
    let (source_default, target_default, source_suffix, target_suffix) = match locale {
        UiLocale::English => ("Новый чат", "New Chat", " — ветка", " — branch"),
        UiLocale::Russian => ("New Chat", "Новый чат", " — branch", " — ветка"),
    };
    let localized = if title == source_default {
        target_default.to_string()
    } else if let Some(base) = title.strip_suffix(source_suffix) {
        let base = if base == source_default {
            target_default
        } else {
            base
        };
        format!("{base}{target_suffix}")
    } else {
        return;
    };
    chat["title"] = Value::String(localized);
}

fn localize_world_title(world: &mut Value, locale: UiLocale) {
    let Some(title) = world.get("title").and_then(Value::as_str) else {
        return;
    };
    let localized = match (locale, title) {
        (UiLocale::English, "Новый мир") => Some("New World"),
        (UiLocale::Russian, "New World") => Some("Новый мир"),
        _ => None,
    };
    if let Some(localized) = localized {
        world["title"] = Value::String(localized.to_string());
    }
}

fn localized_http_error(
    locale: UiLocale,
    code: Option<&str>,
    raw: &str,
    status: StatusCode,
) -> String {
    let code = code.unwrap_or_default().to_ascii_lowercase();
    let raw_lower = raw.to_lowercase();
    let contains = |english: &str, russian: &str| {
        raw_lower.contains(english) || (!russian.is_empty() && raw_lower.contains(russian))
    };
    let pair = if contains("xai is not available in your region", "") {
        (
            "xAI отклонил запрос из-за региона подключения.",
            "xAI rejected the request because of the connection region.",
        )
    } else if code == "bestiary_cards_rejected" {
        (
            "Предложенные виды не прошли проверку. Попробуйте уменьшить группу или уточнить роли существ.",
            "The proposed species did not pass validation. Try a smaller group or describe different encounter roles.",
        )
    } else if code == "bestiary_generation_conflict" {
        (
            "Каталог изменился или такой вид уже существует. Проверьте список и повторите создание.",
            "The catalog changed or a species already exists. Review the current list and try again.",
        )
    } else if code == "image_prompt_timeout" {
        (
            "Истекло время ожидания модели при подготовке промпта.",
            "The model took too long to prepare the image prompt.",
        )
    } else if code == "image_prompt_provider_failed" {
        ("Модель для подготовки промпта не ответила.", "The prompt model did not return a response.")
    } else if code == "model_call_failed" || contains("model call", "ошибка вызова модели")
    {
        (
            "Не удалось получить ответ от модели.",
            "The model did not return a response.",
        )
    } else if code == "architect_not_running"
        || contains(
            "architect turn is not running",
            "ход архитектора уже не выполняется",
        )
        || contains("no architect turn is running", "")
    {
        (
            "Ход архитектора уже не выполняется.",
            "The architect turn is no longer running.",
        )
    } else if code.starts_with("architect_") || contains("architect", "архитектор") {
        (
            "Архитектор не смог выполнить запрос.",
            "The architect could not complete the request.",
        )
    } else if code == "world_lore_required"
        || contains("world lore", "библи")
        || contains("world_lore", "лор мира")
    {
        (
            "Сначала создайте описание мира.",
            "Create the world description first.",
        )
    } else if code == "protagonist_required"
        || contains("no protagonist", "нет протагониста")
        || contains("protagonist to save", "нужен персонаж")
    {
        (
            "Для запуска нужен главный герой. Создайте его или выберите персонажа из библиотеки.",
            "A protagonist is required. Create one or choose a character from the library.",
        )
    } else if code == "turn_not_running"
        || contains("turn is not running", "ход уже не выполняется")
        || contains("request is not running", "")
    {
        (
            "Ход уже не выполняется на сервере.",
            "The turn is no longer running on the server.",
        )
    } else if code == "api_key_required"
        || contains("api key", "api-ключ")
        || contains("api-key", "api ключ")
    {
        (
            "Для этой модели нужен API-ключ.",
            "This model requires an API key.",
        )
    } else if code == "tts_unavailable" || contains("tts", "озвуч") {
        (
            "Озвучивание сейчас недоступно.",
            "Text-to-speech is currently unavailable.",
        )
    } else if contains("empty audio", "пустое аудио") {
        (
            "Запишите аудио перед отправкой.",
            "Record some audio before sending it.",
        )
    } else if code == "empty_text" || contains("empty text", "пустой текст") {
        ("Введите текст.", "Enter some text.")
    } else if contains("could not prepare an english image prompt", "") {
        (
            "После трёх попыток не удалось составить английский промт для этого изображения. Проверьте описание и попробуйте снова.",
            "The model could not prepare an English prompt for this image after three attempts. Check the description and try again.",
        )
    } else if code == "image_prompt_requires_adult" {
        (
            "В промпте есть теги, доступные в режиме Adult.",
            "The image prompt contains tags restricted to Adult mode.",
        )
    } else if contains("message is required", "") {
        ("Введите сообщение.", "Enter a message.")
    } else if contains("title is required", "") {
        ("Укажите название.", "Enter a title.")
    } else if contains("model is required", "") {
        ("Выберите модель.", "Select a model.")
    } else if contains("world_id is required", "") {
        ("Выберите мир.", "Select a world.")
    } else if code == "chat_not_found"
        || contains("not found", "не найден")
        || contains("no such", "нет такого")
        || contains("unknown ", "неизвест")
    {
        (
            "Запрошенный объект не найден.",
            "The requested item was not found.",
        )
    } else if status == StatusCode::CONFLICT
        || contains("already in progress", "уже недоступен")
        || contains("changed during", "изменилась во время")
        || contains("being deleted", "")
    {
        (
            "Данные изменились. Обновите экран и повторите действие.",
            "The data changed. Refresh the page and try again.",
        )
    } else if status == StatusCode::BAD_REQUEST
        || status == StatusCode::UNPROCESSABLE_ENTITY
        || contains("invalid", "некоррект")
        || contains("required", "обязател")
        || contains("must be", "должен")
    {
        ("Проверьте введённые данные.", "Check the entered data.")
    } else if status == StatusCode::SERVICE_UNAVAILABLE
        || status == StatusCode::BAD_GATEWAY
        || status == StatusCode::GATEWAY_TIMEOUT
        || contains("unavailable", "недоступ")
        || contains("not initialized", "не инициализирован")
    {
        (
            "Сервис временно недоступен.",
            "The service is temporarily unavailable.",
        )
    } else if status.is_server_error() {
        ("Внутренняя ошибка сервера.", "Internal server error.")
    } else {
        (
            "Не удалось выполнить действие.",
            "The action could not be completed.",
        )
    };
    match locale {
        UiLocale::Russian => pair.0,
        UiLocale::English => pair.1,
    }
    .to_string()
}

fn ok_json(value: &Value) -> Response {
    json_response(StatusCode::OK, value)
}

fn not_found() -> Response {
    json_response(StatusCode::NOT_FOUND, &json!({"error": "not found"}))
}

/// Parse a JSON request body into a `Map` (`self._body()` — `{}` on empty /
/// invalid, matching Python's tolerant parser).
fn parse_body(bytes: &Bytes) -> Map<String, Value> {
    if bytes.is_empty() {
        return Map::new();
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// `_bool_from_body(value, default)`.
fn bool_from_body(value: Option<&Value>, default: bool) -> bool {
    match value {
        None | Some(Value::Null) => default,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !matches!(
            s.trim().to_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        ),
        Some(other) => gml_orchestrator::truthy(other),
    }
}

fn body_str(map: &Map<String, Value>, key: &str) -> String {
    map.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn requested_binding(
    state: &AppState,
    body: &Map<String, Value>,
    fallback: &ModelBinding,
) -> Result<ModelBinding, String> {
    let connector_raw = body_str(body, "connector_id");
    let connector_id = if connector_raw.is_empty() {
        fallback.connector_id().clone()
    } else {
        ConnectorId::new(connector_raw).map_err(|e| e.to_string())?
    };
    let model_raw = body_str(body, "model_id");
    let model_id = if model_raw.is_empty() {
        if connector_id == *fallback.connector_id() {
            fallback.model_id().to_string()
        } else {
            return Err("model_id is required when selecting another connector".to_string());
        }
    } else {
        model_raw
    };
    let binding = ModelBinding::new(connector_id, model_id).map_err(|e| e.to_string())?;
    if let Some(registry) = state.store.connector_registry() {
        if registry.connector(binding.connector_id()).is_none() {
            return Err(format!(
                "unknown connector: {}",
                binding.connector_id().as_str()
            ));
        }
    } else if binding.connector_id() != state.store.default_binding().connector_id() {
        return Err(format!(
            "unknown connector: {}",
            binding.connector_id().as_str()
        ));
    }
    Ok(binding)
}

fn active_model_binding(state: &AppState) -> ModelBinding {
    let scope = chat_scope_id();
    let store = state.store.clone();
    match store.active_chat_id(&scope) {
        Ok(Some(chat_id)) => store
            .with_runtime(&scope, &chat_id, |rt| rt.session.model_binding().clone())
            .ok()
            .flatten()
            .unwrap_or_else(|| store.new_history_binding()),
        _ => store.new_history_binding(),
    }
}

#[allow(clippy::result_large_err)]
async fn checked_requested_binding(
    state: &AppState,
    body: &Map<String, Value>,
    fallback: &ModelBinding,
) -> Result<ModelBinding, Response> {
    let binding = requested_binding(state, body, fallback).map_err(|error| {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error}),
        )
    })?;
    validate_binding_for_use(state, &binding)
        .await
        .map_err(|error| {
            json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            )
        })?;
    Ok(binding)
}

async fn validate_binding_for_use(
    state: &AppState,
    binding: &ModelBinding,
) -> Result<Option<gml_llm::ModelDescriptor>, String> {
    let Some(registry) = state.store.connector_registry() else {
        return Ok(None);
    };
    match registry
        .auth_status(binding.connector_id())
        .await
        .map_err(|error| error.to_string())?
    {
        ConnectorAuthStatus::NotRequired | ConnectorAuthStatus::SignedIn { .. } => {}
        ConnectorAuthStatus::SignedOut => {
            return Err(format!(
                "connector '{}' is not connected",
                binding.connector_id().as_str()
            ))
        }
        ConnectorAuthStatus::Pending { .. } => {
            return Err(format!(
                "connector '{}' authorization is still pending",
                binding.connector_id().as_str()
            ))
        }
        ConnectorAuthStatus::Expired { message } => {
            return Err(message.unwrap_or_else(|| {
                format!(
                    "connector '{}' authorization expired",
                    binding.connector_id().as_str()
                )
            }))
        }
    }
    registry
        .validate_binding(binding)
        .await
        .map(Some)
        .map_err(|error| error.to_string())
}

fn normalize_cache_id(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let id: String = trimmed
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
        .take(128)
        .collect();
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

/// Build a [`WorldSpec`] for the procedural campaign route from optional body
/// fields. A blank/absent field falls back to the spec default; the seed
/// defaults to a fresh non-zero value so two procedural campaigns differ unless
/// the caller pins a seed.
fn worldspec_from_body(map: &Map<String, Value>) -> WorldSpec {
    let mut spec = WorldSpec::default();
    let seed = body_str(map, "seed");
    spec.seed = if seed.is_empty() {
        // A fresh dice seed gives a distinct, reproducible-by-value spec seed.
        World::new_dice_seed().to_string()
    } else {
        seed
    };
    let genre = body_str(map, "genre");
    if !genre.is_empty() {
        spec.genre = genre;
    }
    let tone = body_str(map, "tone");
    if !tone.is_empty() {
        spec.tone = tone;
    }
    let scale = body_str(map, "scale");
    if !scale.is_empty() {
        spec.scale = scale;
    }
    spec
}

fn required_world_lore_from_body(
    map: &Map<String, Value>,
    spec: &WorldSpec,
) -> Result<WorldLore, String> {
    let Some(raw) = map.get("world_lore") else {
        return Err("world_lore is required for procedural worlds".to_string());
    };
    if raw.is_null() {
        return Err("world_lore is required for procedural worlds".to_string());
    }
    if !raw.is_object() {
        return Err("world_lore must be an object".to_string());
    }
    let mut lore: WorldLore =
        serde_json::from_value(raw.clone()).map_err(|e| format!("invalid world_lore: {e}"))?;
    // Reject an empty world_lore on the FRESHLY-DESERIALIZED value, BEFORE
    // normalize_for_worldgen populates lore_id/genre/tone/scale (after which
    // is_empty() can never be true). No-fallback: never launch a blank world.
    if lore.is_empty() {
        return Err("world_lore must not be empty".to_string());
    }
    lore.normalize_for_worldgen(&spec.seed, &spec.genre, &spec.tone, &spec.scale);
    Ok(lore)
}

/// Resolve a SAVED world package's `WorldLore` for a Phase-4 launch
/// (`docs/MODS_PACKAGES_TZ.md`). HARD RULE: a `world_id` that does not resolve
/// to an existing package is an ERROR — never a default/empty world. Returns the
/// normalized lore plus the world `version` for `world_ref` provenance.
fn resolve_saved_world_lore(
    state: &AppState,
    world_id: &str,
    spec: &WorldSpec,
) -> Result<(WorldLore, u64, gml_world::atlas::WorldAtlas), String> {
    let world_id = world_id.trim();
    if world_id.is_empty() {
        return Err("world_id is required".to_string());
    }
    let (mut world, version, atlas) = state
        .world_store
        .launch_content(world_id)
        .map_err(|error| error.to_string())?;
    if package_rules::row(&world)? != Ruleset::DndLegacy {
        gml_world::canon::authoring::normalize_world_draft(&mut world)?;
    }
    let raw = world
        .get("world_lore")
        .cloned()
        .filter(|v| v.is_object())
        .ok_or_else(|| format!("world {world_id} has no world_lore"))?;
    let mut lore: WorldLore =
        serde_json::from_value(raw).map_err(|e| format!("world {world_id} lore invalid: {e}"))?;
    // Reject empty lore on the FRESHLY-DESERIALIZED value, BEFORE
    // normalize_for_worldgen populates lore_id/genre/tone/scale (after which
    // is_empty() can never be true). No-fallback: never launch a blank world.
    if lore.is_empty() {
        return Err(format!("world {world_id} lore is empty"));
    }
    lore.normalize_for_worldgen(&spec.seed, &spec.genre, &spec.tone, &spec.scale);
    Ok((lore, version, atlas))
}

fn reusable_world_payload_from_body(
    map: &Map<String, Value>,
    mode: Ruleset,
) -> Result<Value, String> {
    let draft = bool_from_body(map.get("draft"), false)
        || body_str(map, "status").eq_ignore_ascii_case("draft");
    if mode != Ruleset::DndLegacy {
        let mut candidate = Value::Object(map.clone());
        gml_world::canon::authoring::normalize_world_draft(&mut candidate)?;
        let mut payload = world_payload_from_body(candidate.as_object().unwrap(), true)?;
        payload["status"] = json!(if draft { "draft" } else { "ready" });
        return Ok(payload);
    }
    world_payload_from_body(map, draft)
}

fn world_payload_from_body(map: &Map<String, Value>, draft_mode: bool) -> Result<Value, String> {
    for key in [
        "activate",
        "seed",
        "story_id",
        "story_title",
        "story_brief",
        "storyBrief",
        "public_intro",
        "publicIntro",
        "scale",
    ] {
        if map.contains_key(key) {
            return Err(format!(
                "{key} belongs to story creation, not world creation"
            ));
        }
    }

    let title = body_str_any(map, &["title"]);
    let genre = body_str_any(map, &["genre"]);
    let tone = body_str_any(map, &["tone"]);
    let world_size = body_str_any(map, &["world_size", "worldSize"]);
    let population = body_str_any(map, &["population"]);
    if !draft_mode && title.is_empty() {
        return Err("title is required".to_string());
    }
    if !draft_mode && genre.is_empty() {
        return Err("genre is required".to_string());
    }
    if !draft_mode && tone.is_empty() {
        return Err("tone is required".to_string());
    }
    if !draft_mode && world_size.is_empty() {
        return Err("world_size is required".to_string());
    }
    if !draft_mode && population.is_empty() {
        return Err("population is required".to_string());
    }

    let world_lore = map
        .get("world_lore")
        .or_else(|| map.get("worldLore"))
        .unwrap_or(&Value::Null);
    if !draft_mode && world_lore.is_null() {
        return Err("world_lore is required".to_string());
    }
    if !world_lore.is_null() && !world_lore.is_object() {
        return Err("world_lore must be an object".to_string());
    }
    if !draft_mode && !value_has_text(world_lore) {
        return Err("world_lore must not be empty".to_string());
    }

    let mut payload = Map::new();
    insert_string_field(&mut payload, "title", title);
    insert_string_field(&mut payload, "genre", genre);
    insert_string_field(&mut payload, "tone", tone);
    insert_string_field(&mut payload, "world_size", world_size);
    insert_string_field(&mut payload, "population", population);
    insert_string_field(
        &mut payload,
        "public_premise",
        body_str_any(map, &["public_premise", "publicPremise"]),
    );
    if world_lore.is_object() {
        payload.insert("world_lore".to_string(), world_lore.clone());
    }
    if let Some(books) = map.get("bestiary_collection_ids") {
        payload.insert("bestiary_collection_ids".into(), books.clone());
    }
    let status = body_str(map, "status");
    if status.eq_ignore_ascii_case("draft") || draft_mode {
        payload.insert("status".to_string(), Value::String("draft".to_string()));
    } else if status.eq_ignore_ascii_case("ready") {
        payload.insert("status".to_string(), Value::String("ready".to_string()));
    }
    insert_architect_persistence_fields(&mut payload, map);
    if let Some(generation) = map.get("atlas_generation") {
        payload.insert("atlas_generation".into(), generation.clone());
        if let Some(revision) = map.get("base_revision").and_then(Value::as_str) {
            payload.insert("_atlas_base_revision".into(), json!(revision));
        }
    }
    Ok(Value::Object(payload))
}

fn body_str_any(map: &Map<String, Value>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| map.get(*key).and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string()
}

fn insert_string_field(payload: &mut Map<String, Value>, key: &str, value: String) {
    if !value.trim().is_empty() {
        payload.insert(key.to_string(), Value::String(value.trim().to_string()));
    }
}

fn insert_architect_persistence_fields(payload: &mut Map<String, Value>, map: &Map<String, Value>) {
    if let Some(messages) = clean_architect_visible_messages(map.get("architect_messages")) {
        payload.insert("architect_messages".to_string(), Value::Array(messages));
    }
    if let Some(history) = clean_architect_model_history(map.get("architect_model_history")) {
        payload.insert("architect_model_history".to_string(), Value::Array(history));
    }
    for (key, source) in [
        ("architect_cache_session_id", "architect_cache_session_id"),
        ("architect_cache_thread_id", "architect_cache_thread_id"),
    ] {
        let value = body_str(map, source);
        if !value.is_empty() {
            payload.insert(key.to_string(), Value::String(value));
        }
    }
}

fn clean_architect_visible_messages(value: Option<&Value>) -> Option<Vec<Value>> {
    let array = value?.as_array()?;
    let mut out = Vec::new();
    for message in array {
        let Some(object) = message.as_object() else {
            continue;
        };
        let role = object
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match role {
            "user" | "assistant" | "think" => {
                let content = object
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                if !content.is_empty() {
                    out.push(json!({"role": role, "content": content}));
                }
            }
            "tool" => {
                let name = object
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                if !name.is_empty() {
                    out.push(json!({
                        "role": "tool",
                        "name": name,
                        "args": object.get("args").cloned().unwrap_or_else(|| json!({})),
                    }));
                }
            }
            _ => {}
        }
    }
    Some(out)
}

fn clean_architect_model_history(value: Option<&Value>) -> Option<Vec<Value>> {
    let array = value?.as_array()?;
    let mut out = Vec::new();
    for message in array {
        let Some(object) = message.as_object() else {
            continue;
        };
        let role = object
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if role != "user" && role != "assistant" {
            continue;
        }
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if !content.is_empty() {
            out.push(json!({"role": role, "content": content}));
        }
    }
    Some(out)
}

fn persisted_architect_model_history(messages: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for message in messages {
        let Some(object) = message.as_object() else {
            continue;
        };
        let role = object
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let content = object
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        match role {
            "user" if !content.is_empty() => {
                out.push(json!({"role": "user", "content": content}));
            }
            "assistant" => {
                let has_connector_state = object
                    .keys()
                    .any(|key| !matches!(key.as_str(), "role" | "content"));
                if !content.is_empty() || has_connector_state {
                    // This history is produced by a trusted backend, not by the
                    // public payload sanitizer above. Connector-owned fields
                    // must remain opaque and byte-stable across persistence.
                    out.push(message.clone());
                }
            }
            _ => {}
        }
    }
    out
}

fn value_has_text(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => items.iter().any(value_has_text),
        Value::Object(map) => map.values().any(value_has_text),
        _ => false,
    }
}

/// Resolve the active chat id, self-healing/creating as needed (`get_active`).
// The `Err` is an axum `Response` (the established error channel in this crate);
// boxing it would ripple through every handler for no real benefit.
#[allow(clippy::result_large_err)]
fn active_chat(state: &AppState) -> Result<String, Response> {
    let scope = chat_scope_id();
    state
        .store
        .get_active_for_locale(&scope, response_content_locale(state))
        .map_err(|e| {
            json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": e.to_string()}),
            )
        })
}

/// Run `f` against the active chat runtime under its per-chat lock, on a
/// blocking thread (rusqlite + World are sync). Returns the `f` result.
async fn with_active<T, F>(state: &AppState, f: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> T + Send + 'static,
{
    let chat_id = active_chat(state)?;
    with_chat(state, chat_id, f).await
}

/// Run `f` against one specific chat. Keeping the id explicit prevents a
/// concurrent active-chat switch from redirecting a validated mutation.
async fn with_chat<T, F>(state: &AppState, chat_id: String, f: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> T + Send + 'static,
{
    let lock = state.chat_lock(&chat_id);
    let _guard = lock.lock().await;
    with_cached_chat(state, chat_id, f).await
}

async fn with_cached_chat<T, F>(state: &AppState, chat_id: String, f: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> T + Send + 'static,
{
    let scope = chat_scope_id();
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || store.with_runtime(&scope, &chat_id, f))
        .await
        .map_err(|e| {
            json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("join error: {e}")}),
            )
        })?;
    match res {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Err(json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "chat not found"}),
        )),
        Err(e) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        )),
    }
}

async fn with_owned_chat<T, F>(state: &AppState, chat_id: String, f: F) -> Result<T, Response>
where
    T: Send + 'static,
    F: FnOnce(&DialogStore, DialogRuntime) -> Result<T, gml_persistence::StoreError> + Send + 'static,
{
    let scope = chat_scope_id();
    let guard = state.chat_lock(&chat_id).lock_owned().await;
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let runtime = store.take_for_update(&scope, &chat_id)?;
        f(&store, runtime)
    })
    .await
    .map_err(|error| {
        json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {error}")}),
        )
    })?
    .map_err(history_mutation_error)
}

async fn with_chat_saved<T, E, F>(
    state: &AppState,
    chat_id: String,
    f: F,
) -> Result<Result<T, E>, Response>
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&mut DialogRuntime) -> Result<T, E> + Send + 'static,
{
    with_owned_chat(state, chat_id, move |store, mut runtime| {
        let result = f(&mut runtime);
        if result.is_ok() {
            store.save_owned(runtime)?;
        }
        Ok(result)
    })
    .await
}

/// `ensure_client(dialog)` — lazily attach a live client to the session.
fn ensure_client(runtime: &mut DialogRuntime, _state: &AppState) {
    let session = &mut runtime.session;
    let client = session.client.clone();
    client.set_model(session.model_binding().model_id());
    client.set_session_identity(
        Some(session.client_session_id.as_str()),
        Some(session.client_thread_id.as_str()),
    );
    session.client_session_id = client.session_id();
    session.client_thread_id = client.thread_id();
}

// =========================================================================
// GET handlers
// =========================================================================

async fn get_index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Ensure an active chat exists (`self._dialog()` side-effect).
    let _ = active_chat(&state);
    serve_index(
        &state,
        request_ui_locale(&headers).unwrap_or(UiLocale::English),
    )
}

fn serve_index(state: &AppState, locale: UiLocale) -> Response {
    let body = match state.index_html.as_ref() {
        Some(path) => std::fs::read(path).unwrap_or_else(|_| placeholder_html(locale).into_bytes()),
        None => placeholder_html(locale).into_bytes(),
    };
    let mut resp = Response::new(Body::from(body));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, must-revalidate"),
    );
    resp.headers_mut().insert(
        header::CONTENT_LANGUAGE,
        HeaderValue::from_static(locale.code()),
    );
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept-Language"));
    resp
}

fn placeholder_html(locale: UiLocale) -> String {
    let (intro, outro) = match locale {
        UiLocale::Russian => (
            "Фронтенд не собран. Соберите его:",
            "После сборки <code>web/dist/index.html</code> появится, и сервер начнёт отдавать его.",
        ),
        UiLocale::English => (
            "The frontend has not been built. Build it with:",
            "After the build, <code>web/dist/index.html</code> will appear and the server will serve it.",
        ),
    };
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
<title>TaleShift</title></head><body style=\"font-family:system-ui;padding:2rem\">\
<h1>TaleShift</h1><p>{intro}</p>\
<pre>cd web &amp;&amp; npm install &amp;&amp; npm run build</pre>\
<p>{outro}</p>\
</body></html>",
        locale.code()
    )
}

async fn get_state(State(state): State<AppState>) -> Response {
    // Best-effort, once per process: sharpen the system-prompt token baseline via
    // OpenAI's input-token counter when a dev key is configured (else no-op).
    sys_tokens::ensure(&state.http);
    match state_value(&state).await {
        Ok(v) => ok_json(&v),
        Err(resp) => resp,
    }
}

/// The active chat's player-visible state, with whether a portrait is being
/// drawn again in the background so the interface knows to keep refreshing it.
async fn state_value(state: &AppState) -> Result<Value, Response> {
    state_value_for_chat(state, active_chat(state)?).await
}

async fn state_value_for_chat(state: &AppState, chat_id: String) -> Result<Value, Response> {
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let (value, pending) = with_cached_chat(state, chat_id.clone(), move |rt| {
        (
            payload::state(rt, &cfg, &settings),
            !rt.visual_assets.pending.is_empty(),
        )
    })
    .await?;
    if pending {
        visuals::deferred::schedule(state, &chat_id);
    }
    Ok(value)
}

async fn get_debug(State(state): State<AppState>) -> Result<Response, Response> {
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let value = with_cached_chat(&state, active_chat(&state)?, move |rt| {
        payload::debug_data(rt, &cfg, &settings)
    })
    .await?;
    Ok(ok_json(&value))
}

async fn get_transcript(State(state): State<AppState>) -> Result<Response, Response> {
    let events = with_cached_chat(&state, active_chat(&state)?, payload::replay_events).await?;
    Ok(ok_json(&json!({"events": events})))
}

async fn get_stories(
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let mode = match package_rules::query(&query) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    // Surface the living-world generator as a selectable "story" so the UI can
    // offer a brief-less procedural campaign (locked decision #4).
    let locale = response_content_locale(&state);
    let mut stories = {
        let store = state.story_store.lock().expect("story store lock poisoned");
        store.list_stories_for_locale(locale)
    };
    let mut procedural = Map::new();
    procedural.insert("id".into(), json!(PROCEDURAL_STORY_ID));
    let (title, description, story_brief) = match locale {
        ContentLocale::Russian => (
            "Процедурный мир",
            "Сгенерированный живой мир: место, люди рядом и ближайший конфликт. Канон — источник истины.",
            "Ты начинаешь в живом, сгенерированном мире: рядом уже есть место, люди и первый источник напряжения. Осмотрись, выбери, кому верить, и реши, за какую нитку потянуть первым.",
        ),
        ContentLocale::English => (
            "Procedural World",
            "A generated living world: a place, nearby people, and the nearest conflict. Canon is the source of truth.",
            "You begin in a living generated world: there is already a place, people nearby, and a first source of tension. Look around, decide whom to trust, and choose which thread to follow first.",
        ),
    };
    procedural.insert("title".into(), json!(title));
    procedural.insert("description".into(), json!(description));
    procedural.insert("story_brief".into(), json!(story_brief));
    procedural.insert("procedural".into(), json!(true));
    stories.retain(|row| package_rules::stored_ruleset(row.get("ruleset_id")) == Ok(mode));
    procedural.insert("ruleset_id".into(), json!(mode.id()));
    for row in &mut stories {
        row.insert("ruleset_id".into(), json!(mode.id()));
    }
    stories.push(procedural);
    ok_json(&json!({
        "ok": true,
        "default_story_id": match mode {Ruleset::Narrative => gml_stories::DEFAULT_STORY_ID, Ruleset::DndLegacy => PROCEDURAL_STORY_ID},
        "stories": stories,
    }))
}

/// `GET /stories/{id}/draft` — the GM-scoped plot DRAFT row for the story
/// architect (`§С1.3`). Unlike the PLAYER-facing `GET /stories` catalog (which
/// carries NO `seed`/`architect_*` so the mystery solutions never leak), this
/// returns `{ok, story:{id, version, title, description, kind, world_ref, seed,
/// architect_messages, architect_model_history, architect_cache_session_id,
/// architect_cache_thread_id}}` so the panel can restore the plot + conversation
/// on reopen.
///
/// Guards MIRROR `resolve_story_architect_world`: an unknown id -> 404; a
/// self-contained builtin (no `world_ref`) or a non-`authored` (procedural) story
/// -> 400 (only world-bound authored stories are draftable).
async fn get_story_draft(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let default_binding = state.store.default_binding().clone();
    let result = {
        let store = state.story_store.lock().expect("story store lock poisoned");
        store.draft_row(&id).and_then(|row| {
            // The conversation lives in the dialogs SQLite (package artifacts
            // are the pre-migration fallback — row-NOT-PRESENT only; a read
            // error is a 500, never a silently-empty conversation). Only the
            // VISIBLE messages leave the server.
            let chat = match state.store.get_architect_chat("story", &id) {
                Ok(Some(v)) => Some(v),
                Ok(None) => store.get_architect_state(&id)?,
                Err(e) => {
                    return Err(StoryStoreError::Io(format!(
                        "read architect chat from the dialogs DB: {e}"
                    )))
                }
            };
            let (messages, model_binding) = architect_public_state(chat, &default_binding)
                .map_err(|error| StoryStoreError::Io(format!("read architect state: {error}")))?;
            Ok((row, messages, model_binding))
        })
    };
    match result {
        Ok((row, messages, model_binding)) => ok_json(&json!({
            "ok": true,
            "story": Value::Object(row),
            "architect": {"messages": messages, "model_binding": model_binding},
        })),
        Err(StoryStoreError::StoryNotFound(_)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": format!("story not found: {id}")}),
        ),
        Err(StoryStoreError::Invalid(msg)) => {
            json_response(StatusCode::BAD_REQUEST, &json!({"ok": false, "error": msg}))
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `POST /stories` — create a story package bound to a world
/// (`docs/MODS_PACKAGES_TZ.md` Phase 4).
///
/// Body: `{title, kind:"procedural"|"authored", world_id, description?,
/// plot{...}? (for authored), world_version?}`. HARD RULE: `world_id` MUST
/// resolve to an existing world package — a dangling reference is a 400 and NO
/// package is written. Returns `{ok, story:{id, title, description,
/// story_brief}}`.
async fn post_create_story(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let title = body_str(&data, "title");
    let kind = {
        let k = body_str(&data, "kind");
        if k.is_empty() {
            "authored".to_string()
        } else {
            k
        }
    };
    let description = body_str(&data, "description");
    let world_id = body_str(&data, "world_id");

    if title.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "title is required"}),
        );
    }
    if kind != "procedural" && kind != "authored" {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "kind must be \"procedural\" or \"authored\""}),
        );
    }
    if world_id.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "world_id is required"}),
        );
    }

    // No-fallback existence check: the referenced world MUST exist (and gives the
    // version we pin into world_ref). A missing world -> 400, nothing written.
    let world_version = match state.world_store.world_version(&world_id) {
        Ok(v) => v,
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": format!("world not found: {world_id}")}),
            )
        }
    };

    // The authored plot overlay (object, optional for procedural).
    let mut plot = match data.get("plot") {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        Some(Value::Null) | None => Value::Object(Map::new()),
        Some(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": "plot must be an object"}),
            )
        }
    };

    if let Err(error) = package_rules::validate_content(&plot, mode).and_then(|_| bestiary::check_scene(&state,&world_id,&plot)) {
        return package_rules::bad(error);
    }
    if let Err(error) = architect::validate_story_sites(&state, Some(&world_id), None, &plot).await {
        return package_rules::bad(error);
    }
    package_rules::stamp(&mut plot, mode);
    let world_ref = StoryWorldRef {
        id: world_id.clone(),
        version: world_version,
    };

    let result = {
        let mut store = state.story_store.lock().expect("story store lock poisoned");
        store.create_bound_story(&title, &description, &kind, world_ref, plot)
    };
    match result {
        Ok(meta) => ok_json(&json!({"ok": true, "story": Value::Object(meta)})),
        Err(StoryStoreError::Invalid(error)) => package_rules::bad(error),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `POST /stories/{id}/delete` — remove a story package. Returns
/// `{ok, deleted:bool}` (`deleted:false` when no such story existed).
async fn post_delete_story(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let story_id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("story", &story_id).lock_owned().await;
    let result = {
        let mut store = state.story_store.lock().expect("story store lock poisoned");
        store.delete_story(&story_id)
    };
    match result {
        Ok(deleted) => {
            if deleted {
                // Best-effort: the story's architect conversation goes with it.
                let _ = state.store.delete_architect_chat("story", &story_id);
            }
            ok_json(&json!({"ok": true, "deleted": deleted}))
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `POST /stories/{id}` — shallow-merge a patch into an existing world-bound
/// authored story (`§С1.1`, the plain update route + `persist_story_payload`
/// draft-first seam). Body `{title?, description?, seed?, meta?}`; `seed` and
/// `meta` shallow-merge (null-drop). Bumps version. Returns `{ok, story:{...}}`.
///
/// Errors map like the character update route: unknown id / self-contained
/// builtin / bad patch -> 400 (no-fallback).
async fn post_update_story(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    body: Bytes,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("story", &id).lock_owned().await;
    let patch = match serde_json::from_slice::<Value>(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => Value::Object(Map::new()),
    };
    let mode = match package_rules::immutable(
        package_rules::story(&state, &id),
        patch.as_object().unwrap(),
    ) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    if let Some(seed) = patch.get("seed") {
        if let Err(error) = package_rules::validate_content(seed, mode) {
            return package_rules::bad(error);
        }
        if let Err(error) = architect::validate_story_sites(&state, None, Some(&id), seed).await {
            return package_rules::bad(error);
        }
        if seed.pointer("/scene/creatures").is_some() {
            let row = package_rules::story(&state, &id);
            let world_id = row.as_ref().and_then(|r| r.pointer("/world_ref/id")).and_then(Value::as_str).unwrap_or("");
            if let Err(error) = bestiary::check_scene(&state, world_id, seed) { return package_rules::bad(error); }
        }
    }
    let result = {
        let mut store = state.story_store.lock().expect("story store lock poisoned");
        store.update_story(&id, patch)
    };
    match result {
        Ok(story) => ok_json(&json!({"ok": true, "story": Value::Object(story)})),
        Err(StoryStoreError::StoryNotFound(_)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": format!("story not found: {id}")}),
        ),
        Err(StoryStoreError::Invalid(msg)) => {
            json_response(StatusCode::BAD_REQUEST, &json!({"ok": false, "error": msg}))
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

// =========================================================================
// K1 characters (docs/CHARACTERS_AND_STORY_TZ.md §К1.1–К1.4)
// =========================================================================

/// `GET /characters` — list every character package
/// (`{id, version, title, preview, created_at, updated_at, world_ref?,
/// story_ref?, payload}` — the optional refs are the base packages the hero
/// was authored for), newest first. Returns `{ok, characters:[...]}`.
async fn get_characters(
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let mode = match package_rules::query(&query) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let mut characters = {
        let store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.list_characters()
    };
    package_rules::list(&mut characters, mode);
    rewrite_character_asset_urls(&mut characters);
    ok_json(&json!({"ok": true, "characters": characters}))
}

/// `POST /characters` — create a character package. Body
/// `{title, payload, world_id?, story_id?}`. `payload` is REQUIRED (a
/// `player_character` object; no default hero, design §8) and `title` is
/// required (non-empty after trim). The optional `world_id`/`story_id` pin the
/// BASE packages the hero was authored for into `world_ref`/`story_ref`
/// (provenance; a story's own `world_ref` overrides an explicit `world_id`); a
/// dangling id — and a procedural story, which has no authored plot to base a
/// hero on — is a 400 and nothing is written. Returns `{ok, character:{...}}`.
async fn post_create_character(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let title = body_str(&data, "title");
    if title.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "title is required"}),
        );
    }
    // payload is required: no default hero is ever synthesized. Absent/null is a
    // 400 "payload is required"; a non-object explicit payload is a 400 (the
    // store also validates, but we reject early with a clear message).
    let mut payload = match data.get("payload") {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        None | Some(Value::Null) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": "payload is required"}),
            )
        }
        Some(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": "payload must be an object"}),
            )
        }
    };
    if let Err(error) = package_rules::validate_content(&payload, mode) {
        return package_rules::bad(error);
    }
    package_rules::stamp(&mut payload, mode);
    // Resolve the optional base refs BEFORE writing anything (dangling = 400).
    let world_id = body_str(&data, "world_id");
    let story_id = body_str(&data, "story_id");
    let base = match resolve_character_architect_base(
        &state,
        None,
        if world_id.is_empty() {
            None
        } else {
            Some(&world_id)
        },
        if story_id.is_empty() {
            None
        } else {
            Some(&story_id)
        },
        response_content_locale(&state),
    ) {
        Ok(base) => base,
        Err(resp) => return resp,
    };

    if let Err(error) = architect::validate_character_sites(&state, base.map_world_id.as_deref(), None, &payload["player_character"]).await {
        return package_rules::bad(error);
    }
    let result = {
        let mut store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.create_character(&title, payload, base.world_ref, base.story_ref)
    };
    match result {
        Ok(mut character) => {
            rewrite_character_asset_url(&mut character);
            ok_json(&json!({"ok": true, "character": character}))
        }
        Err(e) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `POST /characters/{id}` — shallow-merge metadata (`title`/`preview`, null-drop)
/// into an existing character (`§К1.1`). Bumps version. Returns
/// `{ok, character:{...}}`. Missing id -> 400.
async fn post_update_character(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    body: Bytes,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("character", &id).lock_owned().await;
    let patch = match serde_json::from_slice::<Value>(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => Value::Object(Map::new()),
    };
    if let Err(resp) = package_rules::immutable(
        package_rules::character(&state, &id),
        patch.as_object().unwrap(),
    ) {
        return resp;
    }
    let result = {
        let mut store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.update_metadata(&id, patch)
    };
    match result {
        Ok(mut character) => {
            rewrite_character_asset_url(&mut character);
            ok_json(&json!({"ok": true, "character": character}))
        }
        Err(gml_persistence::StoreError::CharacterNotFound(_)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": format!("character not found: {id}")}),
        ),
        Err(e) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `POST /characters/{id}/delete` — remove a character package. NEVER touches
/// saves (a `char_ref` may dangle; the save's snapshot is self-sufficient).
/// Returns `{ok, deleted:bool}`.
async fn post_delete_character(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("character", &id).lock_owned().await;
    let result = {
        let mut store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.delete_character(&id)
    };
    match result {
        Ok(deleted) => {
            if deleted {
                // Best-effort: the character's architect conversation goes with it.
                let _ = state.store.delete_architect_chat("character", &id);
            }
            ok_json(&json!({"ok": true, "deleted": deleted}))
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// `GET /characters/{id}/export` — stream a `{id}.gmchar.zip` of the character
/// package. 404 when the character is absent.
async fn get_character_export(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    if !validate_world_id_segment(&id) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid character id"}),
        );
    }
    let (exists, dir) = {
        let store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        (store.character_exists(&id), store.character_dir(&id))
    };
    if !exists {
        return json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "character not found"}),
        );
    }
    let id_for_file = id.clone();
    let zipped = tokio::task::spawn_blocking(move || share::zip_dir(&dir, "")).await;
    match zipped {
        Ok(Ok(bytes)) => zip_attachment_response(bytes, &format!("{id_for_file}.gmchar.zip")),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("export failed: {e}")}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// `POST /chats/{chat_id}/save-character`, body `{character_id?}` (§К1.4):
/// export the chat's CURRENT player-character snapshot back into the library.
/// Without `character_id` -> create a NEW character (title = the hero's name,
/// fallback "Персонаж"). With `character_id` -> `snapshot_character` (REPLACE +
/// version bump); an unknown id is a 400 (the front offers "create new").
///
/// The PC is read UNIFORMLY THROUGH THE CACHE (`ensure_cached` + `with_runtime`)
/// under the per-chat lock — a bare `load_chat` of the ACTIVE chat would return
/// the stale DB row. The snapshot's `card_revision` travels into the package
/// verbatim (the canonical serializer preserves it).
struct LiveCharacterSnapshot {
    mode: Ruleset,
    player_character: Value,
    reference_url: Option<String>,
    world_ref: Option<gml_persistence::CharacterBaseRef>,
    story_ref: Option<gml_persistence::CharacterBaseRef>,
}

async fn post_save_character(
    State(state): State<AppState>,
    AxPath(chat_id): AxPath<String>,
    body: Bytes,
) -> Response {
    let content_locale = response_content_locale(&state);
    let chat_id = urlencoding::decode(&chat_id)
        .map(|c| c.into_owned())
        .unwrap_or(chat_id);
    let data = parse_body(&body);
    let target_id = body_str(&data, "character_id");

    // Read the live PC through the cache, under the per-chat lock. Returns the
    // canonical PC payload object.
    let scope = chat_scope_id();
    let lock = state.chat_lock(&chat_id);
    let _guard = lock.lock().await;
    let store = state.store.clone();
    let scope2 = scope.clone();
    let chat_id2 = chat_id.clone();
    let read = tokio::task::spawn_blocking(
        move || -> Result<Option<LiveCharacterSnapshot>, gml_persistence::StoreError> {
            store.with_runtime(&scope2, &chat_id2, |rt| {
                let mode = rt.session.world.ruleset();
                let mut pc = match mode {
                    Ruleset::Narrative => rt.session.world.narrative_character_package(),
                    Ruleset::DndLegacy => gml_orchestrator::session_payload::player_character_payload(
                        &rt.session.world.player_character,
                    ),
                };
                pc["inventory"] = json!(rt.session.world.inventory_for_character_package());
                // The session's launch provenance becomes the saved character's base
                // refs: the world/story this hero was actually played in.
                let to_base = |r: &Option<gml_world::PackageRef>| {
                    r.as_ref().map(|r| gml_persistence::CharacterBaseRef {
                        id: r.id.clone(),
                        version: r.version,
                    })
                };
                LiveCharacterSnapshot {
                    mode,
                    player_character: pc,
                    reference_url: rt
                        .visual_assets
                        .characters
                        .get(PLAYER_VISUAL_ID)
                        .filter(|asset| asset.has_neutral_base())
                        .map(|asset| asset.base.clone()),
                    world_ref: to_base(&rt.session.world.world_ref),
                    story_ref: to_base(&rt.session.world.story_ref),
                }
            })
        },
    )
    .await;
    let LiveCharacterSnapshot {
        mode,
        player_character: mut pc,
        mut reference_url,
        world_ref,
        story_ref,
    } = match read {
        Ok(Ok(Some(snapshot))) => snapshot,
        Ok(Ok(None)) => {
            return json_response(
                StatusCode::NOT_FOUND,
                &json!({"ok": false, "error": "chat not found"}),
            )
        }
        Ok(Err(e)) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": e.to_string()}),
            )
        }
        Err(e) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("join error: {e}")}),
            )
        }
    };
    if let Err(error) = package_rules::check_refs(&state, mode, &data) {
        return package_rules::bad(error);
    }
    // A live World does not own presentation assets, so its canonical player
    // payload intentionally has no `portrait_url`. Preserve the package-local
    // reference when saving back over an existing character; otherwise a normal
    // in-game snapshot would silently detach the architect-generated portrait.
    if !target_id.is_empty() {
        let stored_portrait = {
            let store = state
                .character_store
                .lock()
                .expect("character store lock poisoned");
            store.get_character(&target_id).ok().and_then(|character| {
                if character.pointer("/payload/portrait_reference").is_some() {
                    reference_url = None;
                }
                let portrait = character_portrait_ref(&character);
                (!portrait.is_empty()).then(|| portrait.to_string())
            })
        };
        if let (Some(player), Some(portrait)) = (pc.as_object_mut(), stored_portrait) {
            player.insert("portrait_url".to_string(), Value::String(portrait));
        }
    }
    let reference = match reference_url {
        Some(url) => match visuals::references::reference_image(&state, &url).await {
            Some(image) => Some(image),
            None => {
                return json_response(
                    StatusCode::BAD_GATEWAY,
                    &json!({"ok":false, "error":"could not copy the character's identity reference"}),
                )
            }
        },
        None => None,
    };
    // Align the pins with every other creation path (CharacterBaseRef contract:
    // "version at character creation"): re-pin LIVE package versions, keeping
    // the session's launch-time version only when the package is gone. And a
    // story_ref must point at a real AUTHORED story: the synthetic "procedural"
    // pseudo-id and procedural-kind stories carry no plot to base a hero on —
    // the resolver 400s exactly such refs, so never mint them here.
    let world_ref = world_ref.map(|r| gml_persistence::CharacterBaseRef {
        version: state.world_store.world_version(&r.id).unwrap_or(r.version),
        id: r.id,
    });
    let story_ref = story_ref
        .filter(|r| r.id != PROCEDURAL_STORY_ID)
        .and_then(|r| {
            let store = state.story_store.lock().expect("story store lock poisoned");
            match store.kind(&r.id) {
                Ok(kind) if kind == "procedural" => None,
                Ok(_) => Some(gml_persistence::CharacterBaseRef {
                    version: store.version(&r.id).unwrap_or(r.version),
                    id: r.id,
                }),
                // Story deleted since launch: keep the launch-time pin (refs may
                // dangle; kind unknown, so give it the benefit of the doubt).
                Err(_) => Some(r),
            }
        });

    let result = {
        let mut cstore = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        if target_id.is_empty() {
            // Create a new character. The fallback follows the model/content
            // language, not the interface language.
            // The session's world/story refs ride along as base provenance.
            let name = pc.get("name").and_then(Value::as_str).unwrap_or("").trim();
            let title = if name.is_empty() {
                content_fallback(content_locale, "Персонаж", "Character")
            } else {
                name
            };
            let title = title.to_string();
            package_rules::stamp(&mut pc, mode);
            visuals::library::create_snapshot(
                &mut cstore,
                title,
                pc,
                world_ref,
                story_ref,
                reference,
            )
        } else {
            // Snapshot an existing character (FULL REPLACE + version bump).
            if mode == Ruleset::Narrative {
                let result = cstore.get_character(&target_id).and_then(|current|
                    gml_agents::narrative_architect::merge_character(&current["payload"]["player_character"], None, &pc)
                        .map_err(gml_persistence::StoreError::Payload));
                result.and_then(|sheet| visuals::library::update_snapshot(&mut cstore, &target_id, sheet, reference))
            } else {
                visuals::library::update_snapshot(&mut cstore, &target_id, pc, reference)
            }
        }
    };
    match result {
        Ok(character) => ok_json(&json!({
            "ok": true,
            "character": {
                "id": character.get("id").cloned().unwrap_or(Value::Null),
                "version": character.get("version").cloned().unwrap_or(Value::Null),
                "title": character.get("title").cloned().unwrap_or(Value::Null),
            }
        })),
        Err(gml_persistence::StoreError::CharacterNotFound(_)) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": format!("character not found: {target_id}")}),
        ),
        Err(e) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// Forwards the architect agent loop's segments into the SSE channel so the chat
/// renders live like the main GM turn: `architect_delta` carries per-hop
/// content/thinking deltas (tagged with a `sid`), `architect_tool` surfaces each
/// tool call as it happens. The UI groups by `sid` into separate reasoning
/// spoilers and reply bubbles, interleaved with the tool cards.
struct ArchitectStreamSink {
    tx: tokio::sync::mpsc::UnboundedSender<Value>,
    bestiary: Option<gml_agents::bestiary_tools::ArchitectBestiary>,
    world_map: Option<atlas::architect::WorldMapTools>,
}

impl ArchitectStreamSink {
    fn for_world(
        tx: &tokio::sync::mpsc::UnboundedSender<Value>, app: &AppState, world_id: &str,
        child: gml_orchestrator::ClientFactory, lore: Value, binding: &ModelBinding,
    ) -> Self {
        Self {
            tx: tx.clone(),
            world_map: None,
            bestiary: Some(gml_agents::bestiary_tools::ArchitectBestiary {
                catalog: bestiary::portraits::author_catalog(app, binding),
                world_id: world_id.to_owned(),
                child,
                language: app.settings.response_language(None),
                lore,
            }),
        }
    }
}

impl gml_agents::ArchitectStream for ArchitectStreamSink {
    fn world_map(&mut self) -> Option<&mut (dyn gml_agents::architect_map::ArchitectMap + '_)> {
        self.world_map.as_mut().map(|map| map as &mut dyn gml_agents::architect_map::ArchitectMap)
    }
    fn bestiary(&self) -> Option<&gml_agents::bestiary_tools::ArchitectBestiary> {
        self.bestiary.as_ref()
    }
    fn delta(&mut self, channel: &str, text: &str, sid: &str) {
        if text.is_empty() {
            return;
        }
        let chan = if channel == gml_llm::channel::THINKING {
            "thinking"
        } else {
            "content"
        };
        let _ = self.tx.send(json!({
            "kind": "architect_delta",
            "data": { "channel": chan, "text": text, "sid": sid },
        }));
    }

    fn tool(&mut self, call: &Value, sid: &str) {
        let mut data = call.as_object().cloned().unwrap_or_default();
        data.insert("sid".to_string(), Value::String(sid.to_string()));
        let _ = self
            .tx
            .send(json!({ "kind": "architect_tool", "data": Value::Object(data) }));
    }
}

fn architect_feed_response(
    feed: Arc<ArchitectFeed>,
    kind: &'static str,
    rx: tokio::sync::mpsc::UnboundedReceiver<Value>,
) -> Response {
    let writer = feed.clone();
    tokio::spawn(async move {
        let mut rx = rx;
        while let Some(mut frame) = rx.recv().await {
            if kind == "character" {
                redact_studio_characters(&mut frame);
                if let Some(data) = frame.get_mut("data") { redact_studio_characters(data); }
            }
            writer.publish(frame);
        }
        writer.finish();
    });
    architect_feed_subscribe(feed)
}

/// SSE subscriber over an architect feed: replay the buffer, tail live frames,
/// close with the synthetic `{"kind":"done"}` frame the panels already expect.
fn architect_feed_subscribe(feed: Arc<ArchitectFeed>) -> Response {
    const ARCHITECT_FEED_PING_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

    let stream = async_stream::stream! {
        let mut progress = feed.subscribe();
        let mut cursor = 0usize;
        loop {
            let (frames, finished) = feed.snapshot(cursor);
            cursor += frames.len();
            for frame in frames {
                let line = format!("data: {}\n\n", serde_json::to_string(&frame).unwrap_or_default());
                yield Ok::<Bytes, std::io::Error>(Bytes::from(line));
            }
            if finished {
                yield Ok(Bytes::from("data: {\"kind\": \"done\"}\n\n"));
                break;
            }
            match tokio::time::timeout(ARCHITECT_FEED_PING_INTERVAL, progress.changed()).await {
                Ok(Ok(())) => {}
                // The sender lives inside `feed`, which this stream holds an
                // Arc to; treat the impossible closure as a clean end.
                Ok(Err(_)) => {
                    yield Ok(Bytes::from("data: {\"kind\": \"done\"}\n\n"));
                    break;
                }
                Err(_) => yield Ok(Bytes::from(": ping\n\n")),
            }
        }
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    (headers, Body::from_stream(stream)).into_response()
}

/// Validated (kind, id) pair for the architect discovery/attach endpoints.
fn architect_query_target(
    params: &HashMap<String, String>,
) -> Result<(&'static str, String), Response> {
    let kind = match params.get("kind").map(String::as_str) {
        Some("world") => "world",
        Some("story") => "story",
        Some("character") => "character",
        _ => {
            return Err(json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": "kind must be world, story or character"}),
            ));
        }
    };
    let id = params
        .get("id")
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    if id.is_empty() {
        return Err(json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "id is required"}),
        ));
    }
    Ok((kind, id))
}

/// `GET /architect/active?kind=&id=` — is an architect turn still generating
/// for this package? Lets a reopened panel distinguish "model is thinking"
/// from "the last call failed".
async fn get_architect_active(
    State(state): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let (kind, id) = match architect_query_target(&params) {
        Ok(target) => target,
        Err(response) => return response,
    };
    let active = state
        .architect_registry
        .get(architect::Target::Package(kind, id.clone()))
        .is_some_and(|feed| !feed.is_finished());
    json_response(
        StatusCode::OK,
        &json!({"ok": true, "kind": kind, "id": id, "active": active}),
    )
}

/// `GET /architect/stream?kind=&id=` — re-attach to a live (or just-finished,
/// still-pinned) architect turn: full replay + live tail + `done`. 404
/// `architect_not_running` when nothing is buffered — the stored architect
/// state is then the whole truth.
async fn get_architect_stream(
    State(state): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let (kind, id) = match architect_query_target(&params) {
        Ok(target) => target,
        Err(response) => return response,
    };
    match state.architect_registry.get(architect::Target::Package(kind, id)) {
        Some(feed) => architect_feed_subscribe(feed),
        None => json_response(
            StatusCode::NOT_FOUND,
            &json!({
                "ok": false,
                "code": "architect_not_running",
                "error": "no architect turn is running for this package",
            }),
        ),
    }
}

/// `POST /world-architect/chat` — Server-Sent Events. Streams the architect's
/// reply as it generates (`architect_delta`), surfaces each tool call
/// (`architect_tool`), then sends the full result (`architect_done`) carrying the
/// draft, usage, debug info and the persisted world. Terminates with `done`.
/// `POST /world-architect/chat` — SERVER-AUTHORITATIVE architect turn. Body:
/// `{message, world_id?, draft?}`. The conversation state (visible messages,
/// model history, prompt-cache ids) is loaded from and saved to the world
/// package's `architect.json` — the client sends only its message. An optional
/// `draft` is the panel's hand-edited CONTENT, applied as a normal world update
/// BEFORE the turn (so manual field edits are never lost); client-sent
/// history/cache ids are ignored.
async fn post_world_architect_chat(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let message = body_str(&data, "message");
    if message.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "message is required"}),
        );
    }
    let client_draft = match data.get("draft") {
        Some(v @ Value::Object(_)) => Some(v.clone()),
        _ => None,
    };
    let world_id = body_str(&data, "world_id");
    let world_id = if world_id.is_empty() {
        None
    } else {
        Some(world_id)
    };

    let (turn, tx, response) = architect::Turn::start(&state, "world");
    let app = state.clone();
    tokio::spawn(async move {
        // Existing packages are locked before any content/chat mutation. A new
        // package has no shared id yet, so it is locked immediately after its
        // unique id is allocated and before the architect state is loaded.
        let Ok(mut _architect_guard) = turn.lock(&app, world_id.as_deref(), &message, &tx).await else {
            return;
        };
        // Content first: create the package (applying any client draft) on the
        // first turn; apply the client draft as a plain update otherwise. With
        // no client draft and an existing world, the content is NOT rewritten.
        let creating = world_id.is_none();
        let map_recipe = data.get("atlas_generation").or_else(|| client_draft.as_ref()?.get("atlas_generation"));
        let draw_after_creation = (creating || map_recipe.is_some())
            && map_recipe.and_then(|recipe| recipe.get("illustrate")).and_then(Value::as_bool) != Some(false);
        let content_result = if creating || client_draft.is_some() || map_recipe.is_some() {
            let mut payload =
                architect_world_payload(client_draft.as_ref().unwrap_or(&Value::Null));
            if let Some(recipe) = map_recipe {
                payload["atlas_generation"] = recipe.clone();
                if let Some(revision) = data.get("base_revision").and_then(Value::as_str) {
                    payload["_atlas_base_revision"] = json!(revision);
                }
            }
            package_rules::stamp(&mut payload, mode);
            persist_world_payload(&app, world_id.clone(), payload).await
        } else {
            fetch_world_and_list(&app, world_id.as_deref().unwrap_or_default()).await
        };
        let (mut world, mut worlds) = match content_result {
            Ok(saved) => saved,
            Err(resp) => {
                let _ = tx.send(architect::save_error(resp, "architect_world_save_failed", json!({})).await);
                return;
            }
        };
        let persisted_world_id = world
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if _architect_guard.is_none() {
            _architect_guard = Some(
                app.architect_lock("world", &persisted_world_id)
                    .lock_owned()
                    .await,
            );
        }
        turn.bind(&app, &persisted_world_id);

        // Conversation state is server-side (the dialogs SQLite). Any load
        // error aborts the turn LOUDLY — running on a silently-empty history
        // would erase the real conversation on the next save.
        let stored = match load_world_architect_state(&app, &persisted_world_id).await {
            Ok(stored) => stored,
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": format!("Failed to load the architect conversation: {e}"),
                    "world": world,
                    "worlds": worlds,
                    "world_id": persisted_world_id,
                }));
                return;
            }
        };
        let binding = match resolve_architect_binding(&app, &data, &stored).await {
            Ok(binding) => binding,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error,
                    "world": world,
                    "worlds": worlds,
                    "world_id": persisted_world_id,
                    "model_binding": stored.model_binding,
                }));
                return;
            }
        };
        let (cache_session_id, cache_thread_id) = architect_cache_ids(&stored, &binding.model);
        let history = stored.model_history.clone();
        let visible_with_user = visible_with_user_message(stored.messages.clone(), &message);
        // Draft-first for the CHAT: persist the user message now so a failed
        // model call never loses it. A failed write aborts BEFORE the model
        // call — cheaper than losing the whole turn afterwards.
        if let Err(e) = save_world_architect_state(
            &app,
            &persisted_world_id,
            visible_with_user.clone(),
            history.clone(),
            cache_session_id.as_deref(),
            cache_thread_id.as_deref(),
            &binding,
        )
        .await
        {
            let _ = tx.send(json!({
                "kind": "architect_error",
                "data": format!("Failed to save the architect conversation: {e}"),
                "world": world,
                "worlds": worlds,
                "world_id": persisted_world_id,
            }));
            return;
        }

        // The model's draft source is the STORED world content (the response row
        // carries the payload fields flattened — exactly the architect draft shape).
        let draft = world.clone();

        let (client, child) = match binding.clients(&app) {
            Ok(bundle) => bundle,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error.to_string(),
                    "world": world,
                    "worlds": worlds,
                    "world_id": persisted_world_id,
                    "model_binding": binding,
                }));
                return;
            }
        };
        client.set_session_identity(cache_session_id.as_deref(), cache_thread_id.as_deref());
        let mut sink = ArchitectStreamSink::for_world(
            &tx,
            &app,
            &persisted_world_id,
            child,
            Value::Null,
            &binding.model,
        );
        sink.world_map = Some(atlas::architect::WorldMapTools::new(
            &app,
            &persisted_world_id,
            &binding.model,
            gml_agents::architect_map::MapScope::World,
            creating,
        ));
        let settings = app.settings.get();
        let architect_options = gml_agents::WorldArchitectOptions {
            image_prompts: app.config.image_enabled && app.settings.image_enabled(Some(&settings)),
            image_content_rating: app.settings.image_content_rating(Some(&settings)),
            creative_mode: app.settings.creative_mode_enabled(Some(&settings)),
        };
        let generation = gml_agents::world_architect_turn_with_options(
            client.as_ref(),
            &history,
            &draft,
            &message,
            architect_options,
            &mut sink,
        );
        let Some(result) = turn.generate(generation).await else {
            if let Ok(saved) = fetch_world_and_list(&app, &persisted_world_id).await {
                (world, worlds) = saved;
            }
            let event = turn
                .cancelled(
                    &app,
                    &persisted_world_id,
                    stored,
                    &binding,
                    &message,
                    json!({"world_id":persisted_world_id,"world":world,"worlds":worlds}),
                )
                .await;
            let _ = tx.send(event);
            return;
        };
        match result {
            Ok(output) => {
                // Content: persist only when the model actually changed the draft
                // (a reply-only turn bumps nothing).
                if let Some(new_draft) = output.draft.as_ref() {
                    let mut final_payload = architect_world_payload(new_draft);
                    package_rules::stamp(&mut final_payload, mode);
                    match persist_world_payload(
                        &app,
                        Some(persisted_world_id.clone()),
                        final_payload,
                    )
                    .await
                    {
                        Ok((saved_world, saved_worlds)) => {
                            world = saved_world;
                            worlds = saved_worlds;
                        }
                        Err(resp) => {
                            let _ = tx.send(architect::save_error(resp, "architect_world_save_failed", json!({
                                "world": world,
                                "worlds": worlds,
                                "world_id": persisted_world_id,
                            })).await);
                            return;
                        }
                    }
                }
                if let Some(map) = sink.world_map.as_ref() {
                    if map.changed && output.draft.is_none() {
                        match fetch_world_and_list(&app, &persisted_world_id).await {
                            Ok(updated) => (world, worlds) = updated,
                            Err(resp) => {
                                let _ = tx.send(architect::save_error(resp, "architect_load_failed", json!({"world_id":persisted_world_id})).await);
                                return;
                            }
                        }
                    }
                    if let Err(why) = map.finish(&world, draw_after_creation).await {
                        let _ = tx.send(json!({"kind":"architect_error", "data":why, "world_id":persisted_world_id, "world":world, "worlds":worlds}));
                        return;
                    }
                }
                // Chat: the ordered visible segments restore the interleaved view
                // on reopen; the model history stores the user TEXT only (the
                // digest/draft never enters history — that is the token fix).
                let mut visible_after = visible_with_user;
                visible_after.extend(output.visible_segments.clone());
                let mut model_history_after = history;
                model_history_after.push(json!({"role": "user", "content": message.trim()}));
                model_history_after.push(output.assistant_history_msg.clone());
                if let Err(e) = save_world_architect_state(
                    &app,
                    &persisted_world_id,
                    visible_after,
                    model_history_after,
                    Some(client.session_id().as_str()),
                    Some(client.thread_id().as_str()),
                    &binding,
                )
                .await
                {
                    // The content is already persisted; losing the CHAT write
                    // must still be loud — reopening would show a stale
                    // conversation and the model would replay a stale history.
                    let _ = tx.send(json!({
                        "kind": "architect_error",
                        "data": format!(
                            "The turn completed, but the architect conversation was not saved: {e}"
                        ),
                        "world": world,
                        "worlds": worlds,
                        "world_id": persisted_world_id,
                        "model_binding": binding,
                    }));
                    return;
                }
                let _ = tx.send(json!({
                    "kind": "architect_done",
                    "data": {
                        "ok": true,
                        "reply": output.reply,
                        "draft": output.draft,
                        "user_message": output.user_msg,
                        "assistant_history_message": output.assistant_msg.clone(),
                        "assistant_message": output.assistant_msg,
                        "calls": output.calls,
                        "cache_session_id": client.session_id(),
                        "cache_thread_id": client.thread_id(),
                        "usage": architect_usage(&output.stats),
                        "stats": output.stats,
                        "thinking": output.thinking,
                        "request_messages": output.request_messages,
                        "world_id": persisted_world_id,
                        "world": world,
                        "worlds": worlds,
                        "model_binding": binding,
                    }
                }));
            }
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": e.to_string(),
                    "world": world,
                    "worlds": worlds,
                    "world_id": persisted_world_id,
                    "model_binding": binding,
                }));
            }
        }
    });

    response
}

/// `GET /worlds/{id}/architect` — the world-architect panel's conversation
/// restore: `{ok, architect: {messages}}`. Only VISIBLE messages leave the
/// server; the model history and cache ids are server-internal.
async fn get_world_architect(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let db = state.store.clone();
    let store = state.world_store.clone();
    let world_id = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        // DB first; package artifacts (architect.json / legacy keys) are the
        // pre-migration fallback — for the row-NOT-PRESENT case only. A DB read
        // error is a 500, never a silently-empty conversation. WorldNotFound
        // still surfaces as a 404.
        match db.get_architect_chat("world", &world_id) {
            Ok(Some(v)) => {
                if store.world_exists(&world_id) {
                    Ok(Some(v))
                } else {
                    Err(gml_persistence::StoreError::WorldNotFound(world_id.clone()))
                }
            }
            Ok(None) => store.get_architect_state(&world_id),
            Err(e) => Err(e),
        }
    })
    .await;
    match result {
        Ok(Ok(loaded)) => {
            let (messages, model_binding) =
                match architect_public_state(loaded, state.store.default_binding()) {
                    Ok(public) => public,
                    Err(error) => {
                        return json_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            &json!({"ok": false, "error": error}),
                        )
                    }
                };
            ok_json(&json!({"ok": true, "architect": {
                "messages": messages,
                "model_binding": model_binding,
            }}))
        }
        Ok(Err(gml_persistence::StoreError::WorldNotFound(_))) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": format!("world not found: {id}")}),
        ),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// Append the current user message to the stored visible chat (skipping the
/// append when an identical trailing user message is already present).
fn visible_with_user_message(mut visible: Vec<Value>, message: &str) -> Vec<Value> {
    let has_current_user = visible.last().is_some_and(|item| {
        item.get("role").and_then(Value::as_str) == Some("user")
            && item
                .get("content")
                .and_then(Value::as_str)
                .map(|content| content.trim() == message.trim())
                .unwrap_or(false)
    });
    if !has_current_user {
        visible.push(json!({"role": "user", "content": message.trim()}));
    }
    visible
}

// =========================================================================
// С1.3 story-architect SSE (docs/CHARACTERS_AND_STORY_TZ.md §С1.2 + §С1.3)
// =========================================================================

/// `POST /story-architect/chat` — Server-Sent Events, the STORY-level mirror of
/// `POST /world-architect/chat`. Streams the architect's reply (`architect_delta`),
/// surfaces each tool call (`architect_tool`), then sends the full result
/// (`architect_done`) carrying the plot draft, usage, debug info and the persisted
/// story. Terminates with `done`. Same event vocabulary as the world one so the
/// frontend `streamArchitect` is reused.
///
/// Body `{message, history, draft(plot), story_id?, world_id (REQUIRED when
/// story_id absent), kind (fixed "authored"), cache ids, visible_messages}`.
/// DRAFT-FIRST: the story is persisted BEFORE the model call (create-on-first-turn
/// bound to `world_id` with the live world version pinned, then update per turn);
/// architect chat state (messages / model_history / cache ids) lives in the
/// story's `meta` — NEVER in `seed` (`§С1.1`).
/// `POST /story-architect/chat` — SERVER-AUTHORITATIVE architect turn, the
/// story-level mirror of the world handler. Body: `{message, story_id?,
/// world_id? (REQUIRED when story_id absent), draft?}`. The conversation state
/// lives in the story package's `architect.json`; an optional `draft` is the
/// panel's hand-edited PLOT, applied as a content update before the turn.
/// Client-sent history/cache ids are ignored.
async fn post_story_architect_chat(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let message = body_str(&data, "message");
    if message.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "message is required"}),
        );
    }
    let client_draft = match data.get("draft") {
        Some(v @ Value::Object(_)) => Some(v.clone()),
        _ => None,
    };
    let story_id = {
        let s = body_str(&data, "story_id");
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    let world_id = {
        let w = body_str(&data, "world_id");
        if w.is_empty() {
            None
        } else {
            Some(w)
        }
    };

    // Resolve the bound world eagerly (before spawning): it must exist so we can
    // (a) build the read-only lore block for the model and (b) pin the live world
    // version into world_ref for a create. A create with no/unknown world_id is a
    // hard error — no-fallback (`§С1.2`).
    let resolved =
        match resolve_story_architect_world(&state, story_id.as_deref(), world_id.as_deref()) {
            Ok(r) => r,
            Err(resp) => return resp,
        };

    let (turn, tx, response) = architect::Turn::start(&state, "story");
    let content_locale = response_content_locale(&state);
    let app = state.clone();
    tokio::spawn(async move {
        let Ok(mut _architect_guard) = turn.lock(&app, story_id.as_deref(), &message, &tx).await else {
            return;
        };
        if let Some(draft) = &client_draft {
            if let Err(error) = architect::validate_story_sites(&app, Some(&resolved.world_id), story_id.as_deref(), draft).await {
                let _ = tx.send(architect::save_error(package_rules::bad(error), "architect_story_save_failed", json!({})).await);
                return;
            }
        }
        // Content first: create-on-first-turn (applying any client draft), or
        // apply the client draft as a plain plot update. With no client draft and
        // an existing story, the content is NOT rewritten.
        let (persisted_story_id, mut story, mut stories) = match persist_story_payload(
            &app,
            story_id.clone(),
            mode,
            &resolved,
            &message,
            client_draft.as_ref(),
            content_locale,
            None,
        )
        .await
        {
            Ok(saved) => saved,
            Err(resp) => {
                let _ = tx.send(architect::save_error(resp, "architect_story_save_failed", json!({})).await);
                return;
            }
        };
        if _architect_guard.is_none() {
            _architect_guard = Some(
                app.architect_lock("story", &persisted_story_id)
                    .lock_owned()
                    .await,
            );
        }
        turn.bind(&app, &persisted_story_id);

        // Conversation state is server-side (the dialogs SQLite). Any load
        // error aborts the turn LOUDLY — running on a silently-empty history
        // would erase the real conversation on the next save.
        let stored = match load_story_architect_state(&app, &persisted_story_id).await {
            Ok(stored) => stored,
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": format!("Failed to load the architect conversation: {e}"),
                    "story": story,
                    "stories": stories,
                    "story_id": persisted_story_id,
                }));
                return;
            }
        };
        let binding = match resolve_architect_binding(&app, &data, &stored).await {
            Ok(binding) => binding,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error,
                    "story": story,
                    "stories": stories,
                    "story_id": persisted_story_id,
                    "model_binding": stored.model_binding,
                }));
                return;
            }
        };
        let (cache_session_id, cache_thread_id) = architect_cache_ids(&stored, &binding.model);
        let history = stored.model_history.clone();
        let visible_with_user = visible_with_user_message(stored.messages.clone(), &message);
        // Draft-first for the CHAT: a failed write aborts BEFORE the model call.
        if let Err(e) = save_story_architect_state(
            &app,
            &persisted_story_id,
            visible_with_user.clone(),
            history.clone(),
            cache_session_id.as_deref(),
            cache_thread_id.as_deref(),
            &binding,
        )
        .await
        {
            let _ = tx.send(json!({
                "kind": "architect_error",
                "data": format!("Failed to save the architect conversation: {e}"),
                "story": story,
                "stories": stories,
                "story_id": persisted_story_id,
            }));
            return;
        }

        // The model's plot source is the STORED seed (post any client update).
        let draft = story
            .get("seed")
            .cloned()
            .unwrap_or(Value::Object(Map::new()));

        let (client, child) = match binding.clients(&app) {
            Ok(bundle) => bundle,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error.to_string(),
                    "story": story,
                    "stories": stories,
                    "story_id": persisted_story_id,
                    "model_binding": binding,
                }));
                return;
            }
        };
        client.set_session_identity(cache_session_id.as_deref(), cache_thread_id.as_deref());
        let lore = package_rules::world(&app, &resolved.world_id)
            .and_then(|row| row.get("world_lore").cloned())
            .unwrap_or(Value::Null);
        let mut sink = ArchitectStreamSink::for_world(
            &tx,
            &app,
            &resolved.world_id,
            child,
            lore,
            &binding.model,
        );
        sink.world_map = Some(atlas::architect::WorldMapTools::new(
            &app, &resolved.world_id, &binding.model, gml_agents::architect_map::MapScope::Story, false,
        ));
        let architect_options = gml_agents::StoryArchitectOptions {
            creative_mode: app.settings.creative_mode_enabled(None),
        };
        let generation = async {
            if mode == Ruleset::Narrative {
                gml_agents::narrative_architect::turn(
                    gml_agents::narrative_architect::NativeStudio::Story,
                    client.as_ref(),
                    &history,
                    std::slice::from_ref(&resolved.lore_block),
                    &draft,
                    &message,
                    architect_options.creative_mode,
                    &mut sink,
                )
                .await
            } else {
                gml_agents::story_architect_turn_with_options(
                    client.as_ref(),
                    &history,
                    &resolved.lore_block,
                    &draft,
                    &message,
                    architect_options,
                    &mut sink,
                )
                .await
            }
        };
        let Some(result) = turn.generate(generation).await else {
            let event = turn
                .cancelled(
                    &app,
                    &persisted_story_id,
                    stored,
                    &binding,
                    &message,
                    json!({"story_id":persisted_story_id,"story":story,"stories":stories}),
                )
                .await;
            let _ = tx.send(event);
            return;
        };
        match result {
            Ok(output) => {
                if output.draft.is_some() || sink.world_map.as_ref().is_some_and(|map| map.has_site_edits()) {
                    match persist_story_payload(
                        &app,
                        Some(persisted_story_id.clone()),
                        mode,
                        &resolved,
                        &message,
                        output.draft.as_ref(),
                        content_locale,
                        sink.world_map.as_mut().map(|map| (map, &draft)),
                    )
                    .await
                    {
                        Ok((_id, saved_story, saved_stories)) => {
                            story = saved_story;
                            stories = saved_stories;
                        }
                        Err(resp) => {
                            let _ = tx.send(architect::save_error(resp, "architect_story_save_failed", json!({
                                "story": story,
                                "stories": stories,
                                "story_id": persisted_story_id,
                            })).await);
                            return;
                        }
                    }
                }
                // Chat: visible segments for the panel; model history stores the
                // user TEXT only (never the digest/draft — the token fix).
                let mut visible_after = visible_with_user;
                visible_after.extend(output.visible_segments.clone());
                let mut model_history_after = history;
                model_history_after.push(json!({"role": "user", "content": message.trim()}));
                model_history_after.push(output.assistant_history_msg.clone());
                if let Err(e) = save_story_architect_state(
                    &app,
                    &persisted_story_id,
                    visible_after,
                    model_history_after,
                    Some(client.session_id().as_str()),
                    Some(client.thread_id().as_str()),
                    &binding,
                )
                .await
                {
                    let _ = tx.send(json!({
                        "kind": "architect_error",
                        "data": format!(
                            "The turn completed, but the architect conversation was not saved: {e}"
                        ),
                        "story": story,
                        "stories": stories,
                        "story_id": persisted_story_id,
                        "model_binding": binding,
                    }));
                    return;
                }
                let _ = tx.send(json!({
                    "kind": "architect_done",
                    "data": {
                        "ok": true,
                        "reply": output.reply,
                        "draft": output.draft,
                        "user_message": output.user_msg,
                        "assistant_history_message": output.assistant_msg.clone(),
                        "assistant_message": output.assistant_msg,
                        "calls": output.calls,
                        "cache_session_id": client.session_id(),
                        "cache_thread_id": client.thread_id(),
                        "usage": architect_usage(&output.stats),
                        "stats": output.stats,
                        "thinking": output.thinking,
                        "request_messages": output.request_messages,
                        "story_id": persisted_story_id,
                        "story": story,
                        "stories": stories,
                        "model_binding": binding,
                    }
                }));
            }
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": e.to_string(),
                    "story": story,
                    "stories": stories,
                    "story_id": persisted_story_id,
                    "model_binding": binding,
                }));
            }
        }
    });

    response
}

/// The bound world resolved for a story-architect turn: the live version to pin
/// (for a create) and the read-only, image-stripped lore block for the model.
struct ResolvedStoryWorld {
    world_id: String,
    world_version: u64,
    lore_block: String,
}

/// Resolve the world a story-architect turn plots over. For an EXISTING story we
/// read its `world_ref` (the story must be world-bound authored — a builtin is
/// rejected). For a NEW story the caller MUST pass `world_id`. Either way the
/// world package MUST exist (no-fallback): its `world_lore` becomes the model's
/// read-only bible block and its live `version` is pinned into a create.
#[allow(clippy::result_large_err)]
fn resolve_story_architect_world(
    state: &AppState,
    story_id: Option<&str>,
    world_id: Option<&str>,
) -> Result<ResolvedStoryWorld, Response> {
    // Determine the bound world id: an existing story dictates it via world_ref;
    // a new story takes the request's world_id.
    let world_id = if let Some(story_id) = story_id {
        let store = state.story_store.lock().expect("story store lock poisoned");
        // Surface the same guards `update_story` enforces as clean 400s (so the
        // architect turn fails fast before any model call): unknown id, a
        // self-contained builtin (no world_ref), and a world-bound PROCEDURAL
        // story (editable only if AUTHORED — its launch path ignores an authored
        // seed, so folding a plot in would be silent data loss).
        let world_id = match store.world_ref(story_id) {
            Ok(Some(world_ref)) => world_ref.id,
            Ok(None) => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": format!("story {story_id} is not world-bound and cannot be edited by the architect")}),
                ))
            }
            Err(_) => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": format!("story not found: {story_id}")}),
                ))
            }
        };
        match store.kind(story_id) {
            Ok(kind) if kind == "authored" => world_id,
            Ok(_) => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": "update_story: only world-bound authored stories are editable"}),
                ))
            }
            Err(_) => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": format!("story not found: {story_id}")}),
                ))
            }
        }
    } else {
        match world_id {
            Some(w) => w.to_string(),
            None => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": "world_id is required to start a new story"}),
                ))
            }
        }
    };

    // The world package must exist: read its lore (for the model block) and its
    // live version (to pin into world_ref on a create).
    let mut world = state.world_store.get_world(&world_id).map_err(|_| {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": format!("world not found: {world_id}")}),
        )
    })?;
    let world_version = state.world_store.world_version(&world_id).map_err(|_| {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": format!("world not found: {world_id}")}),
        )
    })?;
    package_rules::prepare_world_for_story(&mut world).map_err(|error| {
        json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok":false, "code":"world_lore_required", "error":error}),
        )
    })?;
    let lore = world.get("world_lore").cloned().unwrap_or(Value::Null);
    // An EMPTY bible would inject a '## BOUND WORLD BIBLE' block over a literal
    // `{}` — instructions about canon that does not exist (and the system
    // prompt hard-references the bible, so the block cannot simply be
    // dropped). Reject cleanly instead: a story is authored over a filled world.
    if !value_has_text(&lore) {
        return Err(json_response(
            StatusCode::BAD_REQUEST,
            &json!({
                "ok": false,
                "code": "world_lore_required",
                "error": format!(
                    "world {world_id} has no world lore; complete the world in the studio before creating a story from its canon"
                ),
            }),
        ));
    }
    let lore_block = gml_agents::story_architect_world_lore_block(&lore);
    Ok(ResolvedStoryWorld {
        world_id,
        world_version,
        lore_block,
    })
}

/// The plot title for a create: the draft's title, else the first user message,
/// else a fallback in the model/content language (`§С1.3`).
fn story_title_from_draft(draft: &Value, message: &str, locale: ContentLocale) -> String {
    let from_draft = draft
        .as_object()
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !from_draft.is_empty() {
        return from_draft.to_string();
    }
    let msg = message.trim();
    if !msg.is_empty() {
        // Clip the message to a sensible title length (chars, not bytes).
        let clipped: String = msg.chars().take(80).collect();
        return clipped;
    }
    content_fallback(locale, "Новая история", "New Story").to_string()
}

/// The plot seed to persist: the draft plot as an object (empty when absent), so
/// `update_story` shallow-merges only real content into the stored plot.
fn story_plot_seed(draft: &Value) -> Value {
    match draft {
        Value::Object(_) => draft.clone(),
        _ => Value::Object(Map::new()),
    }
}

/// Persist a story-architect turn's CONTENT. Returns `(story_id, story,
/// stories)`. For an ABSENT `story_id` this CREATES a world-bound authored story
/// (title from the draft/message fallback, live world version pinned) then folds
/// the plot in; for a PRESENT id with a draft it `update_story`s in place; for a
/// PRESENT id WITHOUT a draft nothing is written (read-only fetch). The
/// architect CHAT never rides here — it goes to `architect.json` via
/// `save_story_architect_state`.
async fn persist_story_payload(
    state: &AppState,
    story_id: Option<String>,
    mode: Ruleset,
    resolved: &ResolvedStoryWorld,
    message: &str,
    draft: Option<&Value>,
    content_locale: ContentLocale,
    map_turn: Option<(&mut atlas::architect::WorldMapTools, &Value)>,
) -> Result<(String, Value, Vec<Value>), Response> {
    let store = state.story_store.clone();
    let mut plot_seed = draft.map(story_plot_seed);
    if let Some(plot) = plot_seed.as_mut() {
        package_rules::validate_content(plot, mode).map_err(package_rules::bad)?;
        bestiary::check_scene(state,&resolved.world_id,plot).map_err(package_rules::bad)?;
        package_rules::stamp(plot, mode);
        if map_turn.is_some() && mode == Ruleset::Narrative {
            gml_world::narrative_setup::validate_story(plot).map_err(package_rules::bad)?;
        }
    }
    let map_versions = match map_turn {
        Some((map, initial)) => map.commit_sites(initial, plot_seed.as_ref()).await?,
        None => None,
    };
    let mut empty = json!({});
    package_rules::stamp(&mut empty, mode);
    // A create needs a title now (fallback: message → localized default); an update
    // only carries `title` when the draft actually supplies a non-blank one, so a
    // fallback never clobbers a title the model already authored on a prior turn.
    let create_title =
        story_title_from_draft(draft.unwrap_or(&Value::Null), message, content_locale);
    let draft_title = draft
        .and_then(Value::as_object)
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let world_ref = StoryWorldRef {
        id: resolved.world_id.clone(),
        version: resolved.world_version,
    };

    let result = tokio::task::spawn_blocking(move || {
        let mut store = store.lock().expect("story store lock poisoned");
        // Allocate the story id up front (create when absent). `freshly_created`
        // tracks a create so a failing fold can roll the empty story back (no
        // orphan blank story left behind — mirrors persist_world_payload).
        let (id, freshly_created) = match story_id {
            Some(id) => (id, false),
            None => {
                let created =
                    store.create_bound_story(&create_title, "", "authored", world_ref.clone(), empty)?;
                let id = created
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                (id, true)
            }
        };
        // Fold the plot into `seed` (only when a draft was actually supplied).
        // The title is applied only when the draft supplies a non-blank one: a
        // create's fallback yields to a model-authored title as the draft grows,
        // and an update never overwrites an existing title with a fallback.
        if plot_seed.is_some() || map_versions.is_some() {
            let mut patch = Map::new();
            if !draft_title.is_empty() {
                patch.insert("title".to_string(), Value::String(draft_title.clone()));
            }
            if let Some(seed) = plot_seed {
                patch.insert("seed".to_string(), seed);
            }
            let map_edit = map_versions.map(|(before, after)| (world_ref.id.as_str(), before, after));
            if let Err(e) = store.update_story_after_map_edit(&id, Value::Object(patch), map_edit) {
                // Best-effort rollback: drop the just-created story so the fold
                // failure leaves the library untouched (the rollback error never
                // masks the original).
                if freshly_created {
                    let _ = store.delete_story(&id);
                }
                return Err(e);
            }
        }
        // `story` carries the GM-scoped content draft row (same builder as
        // `GET /stories/{id}/draft`); `stories` stays the MINIMAL catalog.
        let story = store.draft_row(&id)?;
        let stories = store.list_stories_for_locale(content_locale);
        Ok::<(String, Value, Vec<Value>), StoryStoreError>((
            id,
            Value::Object(story),
            stories.into_iter().map(Value::Object).collect(),
        ))
    })
    .await;

    match result {
        Ok(Ok((id, story, mut stories))) => {
            stories.retain(|row| package_rules::row(row) == Ok(mode));
            Ok((id, story, stories))
        }
        Ok(Err(StoryStoreError::Invalid(error))) => Err(package_rules::bad(error)),
        Ok(Err(e)) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        )),
        Err(e) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        )),
    }
}

/// The CONTENT payload of a world-architect save: the draft's world fields plus
/// the `draft` status stamp. The architect CHAT never rides in the payload —
/// it lives in the package's `architect.json` (see `save_world_architect_state`).
fn architect_world_payload(draft: &Value) -> Value {
    let mut payload = draft_payload_fields(draft);
    payload.insert("status".to_string(), json!("draft"));
    Value::Object(payload)
}

/// Parsed architect-chat state loaded from a package's `architect.json`.
#[derive(Default, Clone)]
struct ArchitectStateParts {
    state_exists: bool,
    messages: Vec<Value>,
    model_history: Vec<Value>,
    cache_session_id: Option<String>,
    cache_thread_id: Option<String>,
    model_binding: Option<ArchitectBinding>,
}

fn architect_state_parts(state: Option<Value>) -> Result<ArchitectStateParts, String> {
    let map = match state {
        Some(Value::Object(m)) => m,
        None => return Ok(ArchitectStateParts::default()),
        Some(value) => {
            return Err(format!(
                "architect state must be an object, got {}",
                json_type_name(&value)
            ));
        }
    };
    let arr = |key: &str| -> Vec<Value> {
        map.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let id = |key: &str| -> Option<String> {
        map.get(key)
            .and_then(Value::as_str)
            .and_then(normalize_cache_id)
    };
    let model_binding = map
        .get("model_binding")
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|error| format!("invalid architect model_binding: {error}"))
        })
        .transpose()?;
    Ok(ArchitectStateParts {
        state_exists: true,
        messages: arr("messages"),
        model_history: arr("model_history"),
        cache_session_id: id("cache_session_id"),
        cache_thread_id: id("cache_thread_id"),
        model_binding,
    })
}

/// Public restore projection. An existing legacy state without a canonical
/// binding is locked to the application default; a package with no architect
/// state remains unbound so the user can choose a connector for its first turn.
fn architect_public_state(
    state: Option<Value>,
    default_binding: &ModelBinding,
) -> Result<(Value, Option<ArchitectBinding>), String> {
    let parts = architect_state_parts(state)?;
    let binding = parts
        .model_binding
        .or_else(|| parts.state_exists.then(|| default_binding.clone().into()));
    Ok((Value::Array(parts.messages), binding))
}

async fn resolve_architect_binding(
    state: &AppState,
    request: &Map<String, Value>,
    stored: &ArchitectStateParts,
) -> Result<ArchitectBinding, String> {
    let stored_binding = stored
        .model_binding
        .as_ref()
        .map(|binding| &binding.model)
        .or_else(|| stored.state_exists.then(|| state.store.default_binding()));
    let fallback = stored_binding
        .cloned()
        .unwrap_or_else(|| state.store.new_history_binding());
    let requested = requested_binding(state, request, &fallback)?;
    if let Some(bound) = stored_binding {
        if requested.connector_id() != bound.connector_id() {
            return Err(
                "connector is fixed for this architect history; start a new architect to change it"
                    .to_string(),
            );
        }
    }
    let descriptor = validate_binding_for_use(state, &requested).await?;
    let previous = stored
        .model_binding
        .as_ref()
        .filter(|binding| binding.model == requested);
    let supported = descriptor.as_ref().map(|model| {
        model.supported_reasoning_efforts.as_deref().unwrap_or_default()
    });
    let reasoning_effort =
        architect::resolve_effort(request.get("reasoning_effort"), previous, supported)?;
    Ok(ArchitectBinding {
        model: requested,
        reasoning_effort,
    })
}

fn architect_cache_ids(
    stored: &ArchitectStateParts,
    binding: &ModelBinding,
) -> (Option<String>, Option<String>) {
    let model_changed = stored
        .model_binding
        .as_ref()
        .is_some_and(|previous| previous.model.model_id() != binding.model_id());
    if model_changed {
        (None, None)
    } else {
        (
            stored.cache_session_id.clone(),
            stored.cache_thread_id.clone(),
        )
    }
}

/// Assemble the canonical architect-state value for persisting.
fn architect_state_value(
    messages: Vec<Value>,
    model_history: Vec<Value>,
    cache_session_id: Option<&str>,
    cache_thread_id: Option<&str>,
    model_binding: &ArchitectBinding,
) -> Value {
    let mut state = Map::new();
    state.insert(
        "messages".into(),
        Value::Array(
            clean_architect_visible_messages(Some(&Value::Array(messages))).unwrap_or_default(),
        ),
    );
    state.insert(
        "model_history".into(),
        Value::Array(persisted_architect_model_history(&model_history)),
    );
    if let Some(id) = cache_session_id.and_then(normalize_cache_id) {
        state.insert("cache_session_id".into(), Value::String(id));
    }
    if let Some(id) = cache_thread_id.and_then(normalize_cache_id) {
        state.insert("cache_thread_id".into(), Value::String(id));
    }
    state.insert(
        "model_binding".into(),
        serde_json::to_value(model_binding).unwrap_or(Value::Null),
    );
    Value::Object(state)
}

/// Validate a loaded architect-chat value: present state must be a JSON object
/// (the canonical shape both writers produce). Anything else is corruption and
/// must be LOUD — silently starting an empty conversation would erase the
/// user's history on the next save.
fn require_architect_object(loaded: Option<Value>, source: &str) -> Result<Option<Value>, String> {
    match loaded {
        None => Ok(None),
        Some(v @ Value::Object(_)) => Ok(Some(v)),
        Some(other) => Err(format!(
            "architect chat in {source} is corrupted (expected an object, got {})",
            json_type_name(&other)
        )),
    }
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Load the world-architect conversation: the dialogs SQLite is the home
/// (`architect_chats`), with a one-time MIGRATION fallback to package artifacts
/// (`architect.json` / legacy in-payload keys) for packages written before the
/// DB move. The fallback covers ONLY the row-not-present case — any read error
/// (DB or package) fails the turn instead of silently starting an empty
/// conversation.
async fn load_world_architect_state(
    state: &AppState,
    world_id: &str,
) -> Result<ArchitectStateParts, String> {
    let db = state.store.clone();
    let store = state.world_store.clone();
    let id = world_id.to_string();
    let loaded = tokio::task::spawn_blocking(move || -> Result<Option<Value>, String> {
        match db.get_architect_chat("world", &id) {
            Ok(Some(v)) => require_architect_object(Some(v), "the dialogs DB"),
            Ok(None) => {
                let legacy = store
                    .get_architect_state(&id)
                    .map_err(|e| format!("read legacy architect state: {e}"))?;
                require_architect_object(legacy, "the world package")
            }
            Err(e) => Err(format!("read architect chat from the dialogs DB: {e}")),
        }
    })
    .await
    .map_err(|e| format!("join error: {e}"))??;
    architect_state_parts(loaded)
}

/// Persist the world architect chat into the dialogs SQLite. A failed DB write
/// is an ERROR (the conversation would otherwise be silently lost on reload);
/// only the post-write package purge stays best-effort — a stray legacy
/// artifact is harmless (the DB row has precedence, exports exclude the file)
/// and is retried on the next save.
async fn save_world_architect_state(
    state: &AppState,
    world_id: &str,
    messages: Vec<Value>,
    model_history: Vec<Value>,
    cache_session_id: Option<&str>,
    cache_thread_id: Option<&str>,
    model_binding: &ArchitectBinding,
) -> Result<(), String> {
    let db = state.store.clone();
    let store = state.world_store.clone();
    let id = world_id.to_string();
    let value = architect_state_value(
        messages,
        model_history,
        cache_session_id,
        cache_thread_id,
        model_binding,
    );
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        db.set_architect_chat("world", &id, &value)
            .map_err(|e| format!("save architect chat: {e}"))?;
        let _ = store.purge_architect_artifacts(&id);
        Ok(())
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

async fn load_story_architect_state(
    state: &AppState,
    story_id: &str,
) -> Result<ArchitectStateParts, String> {
    let db = state.store.clone();
    let store = state.story_store.clone();
    let id = story_id.to_string();
    let loaded = tokio::task::spawn_blocking(move || -> Result<Option<Value>, String> {
        match db.get_architect_chat("story", &id) {
            Ok(Some(v)) => require_architect_object(Some(v), "the dialogs DB"),
            Ok(None) => {
                let store = store.lock().expect("story store lock poisoned");
                let legacy = store
                    .get_architect_state(&id)
                    .map_err(|e| format!("read legacy architect state: {e}"))?;
                require_architect_object(legacy, "the story package")
            }
            Err(e) => Err(format!("read architect chat from the dialogs DB: {e}")),
        }
    })
    .await
    .map_err(|e| format!("join error: {e}"))??;
    architect_state_parts(loaded)
}

async fn save_story_architect_state(
    state: &AppState,
    story_id: &str,
    messages: Vec<Value>,
    model_history: Vec<Value>,
    cache_session_id: Option<&str>,
    cache_thread_id: Option<&str>,
    model_binding: &ArchitectBinding,
) -> Result<(), String> {
    let db = state.store.clone();
    let store = state.story_store.clone();
    let id = story_id.to_string();
    let value = architect_state_value(
        messages,
        model_history,
        cache_session_id,
        cache_thread_id,
        model_binding,
    );
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        db.set_architect_chat("story", &id, &value)
            .map_err(|e| format!("save architect chat: {e}"))?;
        let mut store = store.lock().expect("story store lock poisoned");
        let _ = store.purge_architect_artifacts(&id);
        Ok(())
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

// =========================================================================
// character-architect SSE (mirror of the story architect; optionally world/story-based hero)
// =========================================================================

/// `POST /character-architect/chat` — Server-Sent Events, the CHARACTER-level
/// mirror of `POST /story-architect/chat`. Streams the architect's reply
/// (`architect_delta`), surfaces each tool call (`architect_tool`), then sends
/// the full result (`architect_done`) carrying the sheet draft, usage, debug info
/// and the persisted character. Terminates with `done`. Same event vocabulary as
/// the other two so the frontend SSE reader is reused.
///
/// Body `{message, character_id?, draft?, world_id?, story_id?}`. A character
/// MAY be based on a world and/or story: on a CREATE (absent `character_id`)
/// the optional `world_id`/`story_id` pin the base packages into the new
/// `.gmchar` (`world_ref`/`story_ref`) and their PUBLIC content rides into the
/// model as read-only system blocks; for an existing character the stored refs
/// are used and the request ids are ignored (the base is fixed at creation).
/// Without a base the hero is standalone, as before. The conversation state
/// lives in the dialogs SQLite (`architect_chats` kind='character'); an optional
/// `draft` is the panel's hand-edited SHEET, applied as a content update BEFORE
/// the turn. Create-on-first-turn: an absent `character_id` allocates a fresh
/// `.gmchar` package. The model's sheet source is the STORED package content
/// (`payload.player_character`), never the client draft (sent == stored).
async fn post_character_architect_chat(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let message = body_str(&data, "message");
    if message.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "message is required"}),
        );
    }
    let client_draft = match data.get("draft") {
        Some(v @ Value::Object(_)) => Some(v.clone()),
        _ => None,
    };
    let character_id = {
        let c = body_str(&data, "character_id");
        if c.is_empty() {
            None
        } else {
            Some(c)
        }
    };
    let world_id = {
        let w = body_str(&data, "world_id");
        if w.is_empty() {
            None
        } else {
            Some(w)
        }
    };
    let story_id = {
        let s = body_str(&data, "story_id");
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };

    // Resolve the base world/story EAGERLY (mirrors the story architect's world
    // resolve): a dangling id on a create is a clean 400 before any model call.
    let base = match resolve_character_architect_base(
        &state,
        character_id.as_deref(),
        world_id.as_deref(),
        story_id.as_deref(),
        response_content_locale(&state),
    ) {
        Ok(base) => base,
        Err(resp) => return resp,
    };

    let (turn, tx, response) = architect::Turn::start(&state, "character");
    let app = state.clone();
    tokio::spawn(async move {
        let Ok(mut _architect_guard) = turn.lock(&app, character_id.as_deref(), &message, &tx).await else {
            return;
        };
        if let Some(draft) = &client_draft {
            if let Err(error) = architect::validate_character_sites(&app, base.map_world_id.as_deref(), character_id.as_deref(), draft).await {
                let _ = tx.send(architect::save_error(package_rules::bad(error), "architect_character_save_failed", json!({})).await);
                return;
            }
        }
        // Content first: create-on-first-turn (applying any client draft), or
        // snapshot the client draft into an existing package. With no client
        // draft and an existing character the content is NOT rewritten.
        let (persisted_id, mut character, mut characters) = match persist_character_payload(
            &app,
            character_id.clone(),
            mode,
            &message,
            client_draft.as_ref(),
            None,
            base.world_ref.clone(),
            base.story_ref.clone(),
            None,
        )
        .await
        {
            Ok(saved) => saved,
            Err(resp) => {
                let _ = tx.send(architect::save_error(resp, "architect_character_save_failed", json!({})).await);
                return;
            }
        };
        if _architect_guard.is_none() {
            _architect_guard = Some(
                app.architect_lock("character", &persisted_id)
                    .lock_owned()
                    .await,
            );
        }
        turn.bind(&app, &persisted_id);
        let _ = tx.send(json!({"kind":"architect_character","character_id":persisted_id,"request_id":turn.id.to_string()}));

        // Conversation state is server-side. A load error aborts LOUDLY —
        // running on a silently-empty history would erase the conversation.
        let stored = match load_character_architect_state(&app, &persisted_id).await {
            Ok(stored) => stored,
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": format!("Failed to load the architect conversation: {e}"),
                    "character": character,
                    "characters": characters,
                    "character_id": persisted_id,
                }));
                return;
            }
        };
        let binding = match resolve_architect_binding(&app, &data, &stored).await {
            Ok(binding) => binding,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error,
                    "character": character,
                    "characters": characters,
                    "character_id": persisted_id,
                    "model_binding": stored.model_binding,
                }));
                return;
            }
        };
        let (cache_session_id, cache_thread_id) = architect_cache_ids(&stored, &binding.model);
        let history = stored.model_history.clone();
        let visible_with_user = visible_with_user_message(stored.messages.clone(), &message);
        // Draft-first for the CHAT: a failed write aborts BEFORE the model call.
        if let Err(e) = save_character_architect_state(
            &app,
            &persisted_id,
            visible_with_user.clone(),
            history.clone(),
            cache_session_id.as_deref(),
            cache_thread_id.as_deref(),
            &binding,
            None,
        )
        .await
        {
            let _ = tx.send(json!({
                "kind": "architect_error",
                "data": format!("Failed to save the architect conversation: {e}"),
                "character": character,
                "characters": characters,
                "character_id": persisted_id,
            }));
            return;
        }

        // The model's sheet source is the STORED payload (post any client update).
        let draft = character
            .get("payload")
            .and_then(|p| p.get("player_character"))
            .cloned()
            .unwrap_or(Value::Object(Map::new()));

        let (client, _) = match binding.clients(&app) {
            Ok(bundle) => bundle,
            Err(error) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": error.to_string(),
                    "character": character,
                    "characters": characters,
                    "character_id": persisted_id,
                    "model_binding": binding,
                }));
                return;
            }
        };
        client.set_session_identity(cache_session_id.as_deref(), cache_thread_id.as_deref());
        let world_map = base.map_world_id.as_deref().map(|world_id| atlas::architect::WorldMapTools::new(
            &app, world_id, &binding.model, gml_agents::architect_map::MapScope::Character, false,
        ));
        let mut sink = ArchitectStreamSink { tx: tx.clone(), bestiary: None, world_map };
        let architect_options = gml_agents::CharacterArchitectOptions {
            creative_mode: app.settings.creative_mode_enabled(None),
        };
        let public_sheet = match mode {
            Ruleset::Narrative => Some(gml_agents::narrative_architect::public_character(&draft)),
            Ruleset::DndLegacy => None,
        };
        let generation = async {
            let output = if mode == Ruleset::Narrative {
                gml_agents::narrative_architect::turn(
                    gml_agents::narrative_architect::NativeStudio::Character,
                    client.as_ref(),
                    &history,
                    &base.context_blocks,
                    &draft,
                    &message,
                    architect_options.creative_mode,
                    &mut sink,
                )
                .await
            } else {
                gml_agents::character_architect_turn_with_options(
                    client.as_ref(),
                    &history,
                    &base.context_blocks,
                    &draft,
                    &message,
                    architect_options,
                    &mut sink,
                )
                .await
            }?;
            let portrait = prepare_character_portrait(
                &app,
                &persisted_id,
                &character,
                output.draft.as_ref(),
                &binding.model,
                &base.visual_setting,
            )
            .await;
            Ok::<_, gml_llm::BackendError>((output, portrait))
        };
        let Some(result) = turn.generate(generation).await else {
            rewrite_character_asset_url(&mut character);
            rewrite_character_asset_urls(&mut characters);
            let event = turn
                .cancelled(
                    &app,
                    &persisted_id,
                    stored,
                    &binding,
                    &message,
                    json!({"character_id":persisted_id,"character":character,"characters":characters}),
                )
                .await;
            let _ = tx.send(event);
            return;
        };
        match result {
            Ok((output, portrait)) => {
                if output.draft.is_some() || sink.world_map.as_ref().is_some_and(|map| map.has_site_edits()) {
                    match persist_character_payload(
                        &app,
                        Some(persisted_id.clone()),
                        mode,
                        &message,
                        output.draft.as_ref(),
                        public_sheet.as_ref(),
                        None,
                        None,
                        sink.world_map.as_mut().map(|map| (map, &draft)),
                    )
                    .await
                    {
                        Ok((_id, saved_char, _saved_chars)) => {
                            character = saved_char;
                        }
                        Err(resp) => {
                            let _ = tx.send(architect::save_error(resp, "architect_character_save_failed", json!({
                                "character": character,
                                "characters": characters,
                                "character_id": persisted_id,
                            })).await);
                            return;
                        }
                    }
                }
                // A completed character draft owns one portable portrait. The
                // generated bytes are copied into the `.gmchar` package before
                // the response is sent, so the architect, library export and a
                // newly launched game all reference the same image.
                if let Some(portrait) = portrait {
                    match portrait.save(&app, &persisted_id).await {
                        Ok(saved) => character = saved,
                        Err(error) => tracing::warn!(character_id = persisted_id, error = %error.message, "portrait save failed"),
                    }
                }
                rewrite_character_asset_url(&mut character);
                characters = {
                    let store = app
                        .character_store
                        .lock()
                        .expect("character store lock poisoned");
                    let mut rows = store.list_characters();
                    package_rules::list(&mut rows, mode);
                    rows
                };
                rewrite_character_asset_urls(&mut characters);
                // Chat: visible segments for the panel; model history stores the
                // user TEXT only (never the draft — the token fix).
                let mut visible_after = visible_with_user;
                visible_after.extend(output.visible_segments.clone());
                let mut model_history_after = history;
                model_history_after.push(json!({"role": "user", "content": message.trim()}));
                model_history_after.push(output.assistant_history_msg.clone());
                if let Err(e) = save_character_architect_state(
                    &app,
                    &persisted_id,
                    visible_after,
                    model_history_after,
                    Some(client.session_id().as_str()),
                    Some(client.thread_id().as_str()),
                    &binding,
                    Some(turn.id),
                )
                .await
                {
                    let _ = tx.send(json!({
                        "kind": "architect_error",
                        "data": format!(
                            "The turn completed, but the architect conversation was not saved: {e}"
                        ),
                        "character": character,
                        "characters": characters,
                        "character_id": persisted_id,
                        "model_binding": binding,
                    }));
                    return;
                }
                let draft = match mode {
                    Ruleset::Narrative => output.draft.as_ref().map(gml_agents::narrative_architect::public_character),
                    Ruleset::DndLegacy => output.draft,
                };
                let _ = tx.send(json!({
                    "kind": "architect_done",
                    "data": {
                        "ok": true,
                        "reply": output.reply,
                        "draft": draft,
                        "user_message": output.user_msg,
                        "assistant_history_message": output.assistant_msg.clone(),
                        "assistant_message": output.assistant_msg,
                        "calls": output.calls,
                        "cache_session_id": client.session_id(),
                        "cache_thread_id": client.thread_id(),
                        "usage": architect_usage(&output.stats),
                        "stats": output.stats,
                        "thinking": output.thinking,
                        "request_messages": output.request_messages,
                        "character_id": persisted_id,
                        "character": character,
                        "characters": characters,
                        "model_binding": binding,
                    }
                }));
            }
            Err(e) => {
                let _ = tx.send(json!({
                    "kind": "architect_error",
                    "data": e.to_string(),
                    "character": character,
                    "characters": characters,
                    "character_id": persisted_id,
                    "model_binding": binding,
                }));
            }
        }
    });

    response
}

/// `GET /characters/{id}/architect` — the character-architect panel's
/// conversation restore: `{ok, architect: {messages}}`. Only VISIBLE messages
/// leave the server; the model history and cache ids are server-internal. An
/// unknown character id is a 404 (there is NO legacy package fallback — character
/// packages are new and never carried in-package chat).
async fn get_character_architect(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let db = state.store.clone();
    let store = state.character_store.clone();
    let cid = id.clone();
    let result = tokio::task::spawn_blocking(
        move || -> Result<Option<Value>, gml_persistence::StoreError> {
            let exists = {
                let store = store.lock().expect("character store lock poisoned");
                store.character_exists(&cid)
            };
            if !exists {
                return Err(gml_persistence::StoreError::CharacterNotFound(cid));
            }
            db.get_architect_chat("character", &cid)
        },
    )
    .await;
    match result {
        Ok(Ok(loaded)) => {
            let (messages, model_binding) =
                match architect_public_state(loaded, state.store.default_binding()) {
                    Ok(public) => public,
                    Err(error) => {
                        return json_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            &json!({"ok": false, "error": error}),
                        )
                    }
                };
            ok_json(&json!({"ok": true, "architect": {
                "messages": messages,
                "model_binding": model_binding,
            }}))
        }
        Ok(Err(gml_persistence::StoreError::CharacterNotFound(_))) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": format!("character not found: {id}")}),
        ),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// The character title for a create: the draft's `name`, else the first user
/// message (clipped), else a fallback in the model/content language.
fn character_title_from_draft(draft: &Value, message: &str, locale: ContentLocale) -> String {
    let from_draft = draft
        .as_object()
        .and_then(|m| m.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if !from_draft.is_empty() {
        return from_draft.to_string();
    }
    let msg = message.trim();
    if !msg.is_empty() {
        return msg.chars().take(80).collect();
    }
    content_fallback(locale, "Персонаж", "Character").to_string()
}

/// Snapshot a character sheet into its package and follow the title to the hero
/// name — the shared body of BOTH the architect update branch
/// (`persist_character_payload`) and the direct draft-save route
/// (`post_character_draft`). `pc` MUST already be a validated object. A
/// non-empty hero name that differs from the current title retitles the package
/// (mirrors worlds retitling from the draft). Snapshot bumps the version.
/// Returns the updated character response.
fn snapshot_and_retitle(
    store: &mut CharacterStore,
    id: &str,
    pc: Value,
    mode: Ruleset,
    model_base: Option<&Value>,
) -> Result<Value, gml_persistence::StoreError> {
    let pc = if mode == Ruleset::Narrative {
        let current = store.get_character(id)?;
        gml_agents::narrative_architect::merge_character(&current["payload"]["player_character"], model_base, &pc)
            .map_err(gml_persistence::StoreError::Payload)?
    } else {
        pc
    };
    let hero_name = pc
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut character = store.snapshot_character(id, pc)?;
    let current_title = character
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !hero_name.is_empty() && hero_name != current_title {
        character = store.update_metadata(id, json!({"title": hero_name}))?;
    }
    Ok(character)
}

/// The optional base packages resolved for a character-architect turn: the refs
/// to pin into a create and the public, read-only context blocks for the model.
#[derive(Default)]
struct ResolvedCharacterBase {
    world_ref: Option<gml_persistence::CharacterBaseRef>,
    map_world_id: Option<String>,
    story_ref: Option<gml_persistence::CharacterBaseRef>,
    context_blocks: Vec<String>,
    visual_setting: String,
}

/// Resolve the base world/story of a character-architect turn.
///
/// For an EXISTING character the binding is FIXED at creation: the stored
/// `world_ref`/`story_ref` are read back and any request ids are ignored; a
/// base package deleted since then is SKIPPED silently (refs are provenance and
/// may dangle — a missing world must not brick the studio). For a NEW character
/// the request's `story_id`/`world_id` define the base: the ids the user NAMED
/// must exist (a dangling pick is a clean 400 before any model call) and their
/// live versions are pinned; a PROCEDURAL story is a 400 (no authored plot to
/// base a hero on). A story pin implies (and overrides) the world pin
/// via its own `world_ref` — but that implied world was NOT named by the user,
/// so when it dangles (base world deleted after the story was authored) the
/// story stays usable: the story's RECORDED world pin is kept as provenance and
/// only the world context block is skipped.
///
/// The context blocks are PUBLIC-ONLY (built by
/// `character_architect_world_block` / `character_architect_story_block`): the
/// character architect talks to the player, so GM secrets never ride here.
#[allow(clippy::result_large_err)]
fn resolve_character_architect_base(
    state: &AppState,
    character_id: Option<&str>,
    world_id: Option<&str>,
    story_id: Option<&str>,
    content_locale: ContentLocale,
) -> Result<ResolvedCharacterBase, Response> {
    // Existing character: refs come from the package, request ids are ignored.
    let (world_ref, story_ref, strict) = if let Some(cid) = character_id {
        let refs = {
            let store = state
                .character_store
                .lock()
                .expect("character store lock poisoned");
            store.base_refs(cid)
        };
        match refs {
            Ok((world_ref, story_ref)) => (world_ref, story_ref, false),
            // An unknown character id fails later on the package read with the
            // same 404-ish path as before; no base context either way.
            Err(_) => return Ok(ResolvedCharacterBase::default()),
        }
    } else {
        // New character: the request defines the base. A story pin implies (and
        // overrides) the world pin via its own world_ref. A PROCEDURAL story is
        // rejected here, not just in the UI pickers: it carries no authored plot
        // to base a hero on, so a story_ref to one would be meaningless
        // provenance driving false «под эту историю» badges.
        let (story_ref, story_world_ref) = match story_id {
            Some(sid) => {
                let store = state.story_store.lock().expect("story store lock poisoned");
                match store.version(sid) {
                    Ok(version) => {
                        if store.kind(sid).map(|k| k == "procedural").unwrap_or(false) {
                            return Err(json_response(
                                StatusCode::BAD_REQUEST,
                                &json!({"ok": false, "error": format!(
                                    "story {sid} is procedural and has no authored plot to base a character on"
                                )}),
                            ));
                        }
                        (
                            Some(gml_persistence::CharacterBaseRef {
                                id: sid.to_string(),
                                version,
                            }),
                            store.world_ref(sid).ok().flatten(),
                        )
                    }
                    Err(_) => {
                        return Err(json_response(
                            StatusCode::BAD_REQUEST,
                            &json!({"ok": false, "error": format!("story not found: {sid}")}),
                        ))
                    }
                }
            }
            None => (None, None),
        };
        let world_ref = if let Some(story_world) = story_world_ref {
            // Implied by the story — the user never named this id, so it MAY
            // dangle: pin the live version when the world exists, else keep the
            // story's recorded pin as provenance (the block is skipped below).
            let version = state
                .world_store
                .world_version(&story_world.id)
                .unwrap_or(story_world.version);
            Some(gml_persistence::CharacterBaseRef {
                id: story_world.id,
                version,
            })
        } else {
            match world_id {
                // Named by the user — a dangling id is a clean 400.
                Some(wid) => match state.world_store.world_version(wid) {
                    Ok(version) => Some(gml_persistence::CharacterBaseRef {
                        id: wid.to_string(),
                        version,
                    }),
                    Err(_) => {
                        return Err(json_response(
                            StatusCode::BAD_REQUEST,
                            &json!({"ok": false, "error": format!("world not found: {wid}")}),
                        ))
                    }
                },
                None => None,
            }
        };
        (world_ref, story_ref, true)
    };

    // Build the public context blocks from the LIVE packages. `strict` (a fresh
    // create) has already 400-ed on every USER-NAMED dangling id above; a stored
    // or story-implied ref whose package is missing just skips its block.
    let mut context_blocks = Vec::new();
    let mut visual_setting = Vec::new();
    let mut map_world_id = None;
    if let Some(world_ref) = &world_ref {
        if let Ok(mut world) = state.world_store.get_world(&world_ref.id) {
            map_world_id = Some(world_ref.id.clone());
            if package_rules::row(&world).map_err(package_rules::bad)? != Ruleset::DndLegacy {
                gml_world::canon::authoring::normalize_world_draft(&mut world).map_err(package_rules::bad)?;
            }
            let lore = world.get("world_lore").cloned().unwrap_or(Value::Null);
            for key in ["genre", "public_premise"] {
                if let Some(text) = lore
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| world.get(key).and_then(Value::as_str))
                {
                    visual_setting.push(text.chars().take(400).collect::<String>());
                }
            }
            context_blocks.push(gml_agents::character_architect_world_block(&lore));
        }
    }
    if let Some(story_ref) = &story_ref {
        let public = {
            let store = state.story_store.lock().expect("story store lock poisoned");
            story_public_for_character(&store, &story_ref.id, content_locale)
        };
        match public {
            Some(public) => {
                for key in ["description", "story_brief"] {
                    if let Some(text) = public.get(key).and_then(Value::as_str) {
                        visual_setting.push(text.chars().take(300).collect());
                    }
                }
                context_blocks.push(gml_agents::character_architect_story_block(&public))
            }
            None if strict => {
                return Err(json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": format!("story not found: {}", story_ref.id)}),
                ))
            }
            None => {}
        }
    }

    // Refs recorded but NO live material (bases deleted / nothing public):
    // substitute the static "reference unavailable" note. It keeps the
    // conversation on the BASED prompt — the standalone prompt's "do NOT tie"
    // would actively contradict a sheet that is already grounded in the base.
    if context_blocks.iter().all(|b| b.trim().is_empty())
        && (world_ref.is_some() || story_ref.is_some())
    {
        context_blocks = vec![gml_agents::character_architect_base_unavailable_block()];
    }

    Ok(ResolvedCharacterBase {
        world_ref,
        map_world_id,
        story_ref,
        context_blocks,
        visual_setting: visual_setting.join("\n"),
    })
}

/// The PUBLIC story object for the character architect's BASE STORY block:
/// `title`/`description` from the catalog row plus `story_brief`/`public_intro`
/// from the seed — exactly the player-visible premise, never `hidden_truth` or
/// NPC secrets (the block builder whitelists again on top of this).
fn story_public_for_character(
    store: &StoryStore,
    story_id: &str,
    content_locale: ContentLocale,
) -> Option<Value> {
    let meta = store
        .story_metadata_for_locale(story_id, content_locale)
        .ok()?;
    let seed = store
        .seed_for_locale(story_id, content_locale)
        .ok()
        .unwrap_or(Value::Null);
    let mut public = Map::new();
    for key in ["title", "description"] {
        if let Some(v) = meta.get(key) {
            public.insert(key.to_string(), v.clone());
        }
    }
    for key in ["story_brief", "public_intro"] {
        if let Some(v) = seed.get(key) {
            public.insert(key.to_string(), v.clone());
        }
    }
    Some(Value::Object(public))
}

/// `POST /characters/{id}/draft` — the character studio's DIRECT manual save:
/// snapshot the edited sheet into the package WITHOUT any architect chat or SSE.
/// Body `{player_character: {...}}` (must be an object, else 400). Snapshots the
/// sheet (FULL REPLACE + version bump) and follows the title to the hero name —
/// the SAME `snapshot_and_retitle` logic the architect update branch uses. The
/// architect conversation is never touched. Unknown id -> 404. Returns
/// `{ok, character}`.
async fn post_character_draft(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    body: Bytes,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("character", &id).lock_owned().await;
    let data = parse_body(&body);
    // The sheet to store IS the player_character. A missing/non-object value is a
    // 400 (never a silent no-op — a manual save with no sheet is a client bug).
    let mut pc = match data.get("player_character") {
        Some(Value::Object(m)) => Value::Object(m.clone()),
        _ => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": "player_character must be an object"}),
            )
        }
    };
    let mode = match package_rules::immutable(package_rules::character(&state, &id), &data) {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    if let Err(error) = package_rules::validate_sheet(&pc, mode) {
        return package_rules::bad(error);
    }
    if let Err(error) = architect::validate_character_sites(&state, None, Some(&id), &pc).await {
        return package_rules::bad(error);
    }
    if let Err(error) = normalize_character_portrait_ref(&id, &mut pc) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error}),
        );
    }

    let store = state.character_store.clone();
    let result =
        tokio::task::spawn_blocking(move || -> Result<Value, gml_persistence::StoreError> {
            let mut store = store.lock().expect("character store lock poisoned");
            snapshot_and_retitle(&mut store, &id, pc, mode, None)
        })
        .await;

    match result {
        Ok(Ok(mut character)) => {
            rewrite_character_asset_url(&mut character);
            ok_json(&json!({"ok": true, "character": character}))
        }
        Ok(Err(gml_persistence::StoreError::CharacterNotFound(id))) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": format!("character not found: {id}")}),
        ),
        Ok(Err(gml_persistence::StoreError::Payload(message))) => package_rules::bad(message),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// Persist a character-architect turn's CONTENT. Returns `(character_id,
/// character, characters)`. For an ABSENT `character_id` this CREATES a `.gmchar`
/// package (title from the draft name / message fallback) with the draft sheet as
/// its `player_character` and the resolved base `world_ref`/`story_ref` pinned
/// in; for a PRESENT id with a draft it `snapshot_character`s (FULL REPLACE +
/// version bump — the refs on the create-branch args are ignored, the stored
/// ones survive); for a PRESENT id WITHOUT a draft nothing is written (read-only
/// fetch). The architect CHAT never rides here — it goes to the dialogs SQLite
/// via `save_character_architect_state`.
async fn persist_character_payload(
    state: &AppState,
    character_id: Option<String>,
    mode: Ruleset,
    message: &str,
    draft: Option<&Value>,
    model_base: Option<&Value>,
    world_ref: Option<gml_persistence::CharacterBaseRef>,
    story_ref: Option<gml_persistence::CharacterBaseRef>,
    map_turn: Option<(&mut atlas::architect::WorldMapTools, &Value)>,
) -> Result<(String, Value, Vec<Value>), Response> {
    let store = state.character_store.clone();
    let model_base = model_base.cloned();
    // The sheet object to store (the draft IS the player_character). Only a real
    // object is folded — a null/absent draft is a no-op on an existing package.
    let mut pc_draft = draft
        .and_then(Value::as_object)
        .map(|m| Value::Object(m.clone()));
    if let Some(pc) = &pc_draft {
        package_rules::validate_sheet(pc, mode).map_err(package_rules::bad)?;
    }
    if let (Some(id), Some(player)) = (character_id.as_deref(), pc_draft.as_mut()) {
        if let Err(error) = normalize_character_portrait_ref(id, player) {
            return Err(json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            ));
        }
    }
    let create_title = character_title_from_draft(
        draft.unwrap_or(&Value::Null),
        message,
        response_content_locale(state),
    );
    if let Some((map, initial)) = map_turn {
        map.commit_sites(initial, pc_draft.as_ref()).await?;
    }

    let result = tokio::task::spawn_blocking(
        move || -> Result<(String, Value, Vec<Value>), gml_persistence::StoreError> {
            let mut store = store.lock().expect("character store lock poisoned");
            let (id, character) = match character_id {
                Some(id) => {
                    // Update in place: snapshot the sheet when a draft was
                    // supplied, else just read the current package. The title
                    // tracks the hero's name (mirrors worlds retitling from the
                    // draft): a create-on-first-turn starts with the raw brief
                    // as a transient title until the model names the hero.
                    let character = match &pc_draft {
                        Some(pc) => snapshot_and_retitle(
                            &mut store, &id, pc.clone(), mode, model_base.as_ref(),
                        )?,
                        None => store.get_character(&id)?,
                    };
                    (id, character)
                }
                None => {
                    // Create-on-first-turn: the draft sheet (or an empty object)
                    // becomes the package's player_character; the resolved base
                    // refs are pinned in (None, None for a standalone hero).
                    let mut payload = json!({
                        "player_character": pc_draft.clone().unwrap_or(Value::Object(Map::new()))
                    });
                    package_rules::stamp(&mut payload, mode);
                    let created =
                        store.create_character(&create_title, payload, world_ref, story_ref)?;
                    let id = created
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    (id, created)
                }
            };
            let mut characters = store.list_characters();
            package_rules::list(&mut characters, mode);
            Ok((id, character, characters))
        },
    )
    .await;

    match result {
        Ok(Ok(tuple)) => Ok(tuple),
        Ok(Err(e)) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        )),
        Err(e) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        )),
    }
}

/// Load the character-architect conversation from the dialogs SQLite
/// (`architect_chats` kind='character'). NO legacy package fallback — character
/// packages never carried in-package chat. A read error fails the turn instead of
/// silently starting an empty conversation.
async fn load_character_architect_state(
    state: &AppState,
    character_id: &str,
) -> Result<ArchitectStateParts, String> {
    let db = state.store.clone();
    let id = character_id.to_string();
    let loaded = tokio::task::spawn_blocking(move || -> Result<Option<Value>, String> {
        match db.get_architect_chat("character", &id) {
            Ok(v) => require_architect_object(v, "the dialogs DB"),
            Err(e) => Err(format!("read architect chat from the dialogs DB: {e}")),
        }
    })
    .await
    .map_err(|e| format!("join error: {e}"))??;
    architect_state_parts(loaded)
}

/// Persist the character architect chat into the dialogs SQLite. A failed write
/// is an ERROR (the conversation would otherwise be silently lost on reload).
async fn save_character_architect_state(
    state: &AppState,
    character_id: &str,
    messages: Vec<Value>,
    model_history: Vec<Value>,
    cache_session_id: Option<&str>,
    cache_thread_id: Option<&str>,
    model_binding: &ArchitectBinding,
    completed_request: Option<uuid::Uuid>,
) -> Result<(), String> {
    let db = state.store.clone();
    let id = character_id.to_string();
    let mut value = architect_state_value(
        messages,
        model_history,
        cache_session_id,
        cache_thread_id,
        model_binding,
    );
    if let Some(id) = completed_request {
        value["completed_request_id"] = json!(id.to_string());
    }
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        db.set_architect_chat("character", &id, &value)
            .map_err(|e| format!("save architect chat: {e}"))
    })
    .await
    .map_err(|e| format!("join error: {e}"))?
}

/// `POST /stories/{id}/save-protagonist` — create a `.gmchar` package from the
/// story draft's `seed.player_character`. Guards like the other story-architect
/// routes: unknown id -> 404, a self-contained builtin or a procedural story ->
/// 400 (via `draft_row`); a story with no authored protagonist -> 400. The loose
/// authored PC is coerced through the canonical PC seam so the package carries the
/// full sheet (missing fields default). The minted character records where it
/// came from: `story_ref` (this story, live version) and `world_ref` (the
/// story's own bound world). Returns `{ok, character}`.
async fn post_save_protagonist(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let content_locale = response_content_locale(&state);
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let mode = match package_rules::story(&state, &id)
        .as_ref()
        .map(package_rules::row)
        .transpose()
    {
        Ok(mode) => mode.unwrap_or_default(),
        Err(error) => return package_rules::bad(error),
    };
    // Read the story draft (draft_row enforces world-bound-authored) and pull the
    // suggested protagonist out of its seed, plus the provenance to pin: the
    // story itself (live version) and the story's own bound world.
    let (seed_pc, story_ref, world_ref) = {
        let store = state.story_store.lock().expect("story store lock poisoned");
        match store.draft_row(&id) {
            Ok(row) => {
                let seed_pc = row
                    .get("seed")
                    .and_then(|s| s.get("player_character"))
                    .cloned();
                let story_ref = Some(gml_persistence::CharacterBaseRef {
                    id: id.clone(),
                    version: row.get("version").and_then(Value::as_u64).unwrap_or(0),
                });
                // Pin the LIVE world version (the CharacterBaseRef contract:
                // "version at character creation"), falling back to the story's
                // recorded pin when the world is gone (refs may dangle).
                let world_ref = gml_persistence::CharacterBaseRef::from_value(row.get("world_ref"))
                    .map(|r| gml_persistence::CharacterBaseRef {
                        version: state.world_store.world_version(&r.id).unwrap_or(r.version),
                        id: r.id,
                    });
                (seed_pc, story_ref, world_ref)
            }
            Err(StoryStoreError::StoryNotFound(_)) => {
                return json_response(
                    StatusCode::NOT_FOUND,
                    &json!({"ok": false, "error": format!("story not found: {id}")}),
                )
            }
            Err(StoryStoreError::Invalid(msg)) => {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok": false, "error": msg}))
            }
            Err(e) => {
                return json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &json!({"ok": false, "error": e.to_string()}),
                )
            }
        }
    };
    let Some(seed_pc) = seed_pc.filter(Value::is_object) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "story has no protagonist to save"}),
        );
    };
    if let Err(error) = architect::validate_character_sites(&state, world_ref.as_ref().map(|world| world.id.as_str()), None, &seed_pc).await {
        return package_rules::bad(error);
    }

    // Coerce the loose authored PC through the canonical seam, then re-serialize
    // to the full package sheet (missing fields default; card_revision preserved).
    let pc = gml_orchestrator::session_payload::player_character_from_value_for_locale(
        Some(&seed_pc),
        content_locale,
    );
    let pc_payload = if mode != Ruleset::DndLegacy {
        seed_pc
    } else {
        gml_orchestrator::session_payload::player_character_payload(&pc)
    };
    let mut package = json!({"player_character":pc_payload});
    package_rules::stamp(&mut package, mode);
    let name = pc_payload
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let title = if name.is_empty() {
        content_fallback(content_locale, "Персонаж", "Character")
    } else {
        name
    };

    let result = {
        let mut cstore = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        cstore.create_character(title, package, world_ref, story_ref)
    };
    match result {
        Ok(mut character) => {
            redact_native_character(&mut character);
            ok_json(&json!({"ok": true, "character": character}))
        }
        Err(e) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": e.to_string()}),
        ),
    }
}

/// Read an existing world + the world list (asset URLs rewritten) without
/// writing anything — the no-client-draft architect turn's content source.
async fn fetch_world_and_list(
    state: &AppState,
    world_id: &str,
) -> Result<(Value, Vec<Value>), Response> {
    let store = state.world_store.clone();
    let id = world_id.to_string();
    let res = tokio::task::spawn_blocking(move || {
        let world = store.get_world(&id)?;
        let worlds = store.list_worlds()?;
        Ok::<(Value, Vec<Value>), gml_persistence::StoreError>((world, worlds))
    })
    .await;
    match res {
        Ok(Ok((mut world, mut worlds))) => {
            package_rules::list(
                &mut worlds,
                package_rules::row(&world).map_err(package_rules::bad)?,
            );
            rewrite_world_asset_urls(world_id, &mut world);
            rewrite_world_list_asset_urls(&mut worlds);
            Ok((world, worlds))
        }
        Ok(Err(gml_persistence::StoreError::WorldNotFound(id))) => Err(json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": format!("world not found: {id}")}),
        )),
        Ok(Err(e)) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        )),
        Err(e) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        )),
    }
}

fn draft_payload_fields(draft: &Value) -> Map<String, Value> {
    let mut payload = Map::new();
    let Some(map) = draft.as_object() else {
        return payload;
    };
    if let Some(books) = map.get("bestiary_collection_ids") {
        payload.insert("bestiary_collection_ids".into(), books.clone());
    }
    insert_string_field(&mut payload, "title", body_str_any(map, &["title"]));
    insert_string_field(&mut payload, "genre", body_str_any(map, &["genre"]));
    insert_string_field(&mut payload, "tone", body_str_any(map, &["tone"]));
    insert_string_field(
        &mut payload,
        "world_size",
        body_str_any(map, &["world_size", "worldSize"]),
    );
    insert_string_field(
        &mut payload,
        "population",
        body_str_any(map, &["population"]),
    );
    insert_string_field(
        &mut payload,
        "public_premise",
        body_str_any(map, &["public_premise", "publicPremise"]),
    );
    if let Some(lore) = map.get("world_lore").or_else(|| map.get("worldLore")) {
        if lore.is_object() {
            payload.insert("world_lore".to_string(), lore.clone());
        }
    }
    payload
}

/// Persist a world payload, copying any sidecar-hosted images INTO the package
/// first. The returned `world` + `worlds` have their image fields rewritten to
/// the servable `/world-assets/...` route (the on-disk manifest stays relative).
///
/// For an existing world (`world_id = Some`) the world dir already exists, so we
/// ingest before the write. For a new world we must allocate the id first
/// (create an empty package), then ingest against that id, then persist the
/// rewritten payload — so the stored manifest never contains a volatile sidecar
/// URL.
async fn persist_world_payload(
    state: &AppState,
    world_id: Option<String>,
    mut payload: Value,
) -> Result<(Value, Vec<Value>), Response> {
    let linked_books = payload.get("bestiary_collection_ids")
        .map(|value| serde_json::from_value::<Vec<String>>(value.clone()))
        .transpose().map_err(|error| package_rules::bad(error.to_string()))?;
    let expected_atlas = payload.as_object_mut()
        .and_then(|fields| fields.remove("_atlas_base_revision"))
        .and_then(|value| value.as_str().map(str::to_owned));
    let mode = package_rules::immutable(
        world_id
            .as_ref()
            .and_then(|id| package_rules::world(state, id)),
        payload
            .as_object()
            .ok_or_else(|| package_rules::bad("world payload must be an object"))?,
    )?;
    let store = state.world_store.clone();

    // Resolve the target world id (allocating a fresh package for a create) so
    // ingestion can write assets into the right directory. `freshly_created`
    // tracks a create so a downstream failure can roll the empty package back
    // (no orphan blank world left in the library).
    let mut freshly_created = false;
    let target_id = match world_id {
        Some(id) => id,
        None => {
            let store = store.clone();
            let atlas_locale = response_content_locale(state);
            let fallback_title = content_fallback(atlas_locale, "Новый мир", "New World");
            let mut initial = json!({"title":fallback_title, "atlas_content_locale":atlas_locale});
            if let Some(plan) = payload.as_object_mut().and_then(|p| p.remove("atlas_generation")) {
                initial["atlas_generation"] = plan;
                for field in ["world_lore", "genre", "public_premise"] {
                    if let Some(value) = payload.get(field) {
                        initial[field] = value.clone();
                    }
                }
                if let Some(lore) = initial["world_lore"].as_object_mut() {
                    for &(field, _) in WORLD_IMAGE_FIELDS {
                        lore.remove(field);
                    }
                }
            }
            match tokio::task::spawn_blocking(move || {
                package_rules::stamp(&mut initial, mode);
                store.create_world(initial)
            })
            .await
            {
                Ok(Ok(created)) => {
                    freshly_created = true;
                    created
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                }
                Ok(Err(gml_persistence::StoreError::Payload(why))) => {
                    return Err(package_rules::bad(why));
                }
                Ok(Err(e)) => {
                    return Err(json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &json!({"ok": false, "error": e.to_string()}),
                    ))
                }
                Err(e) => {
                    return Err(json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &json!({"ok": false, "error": format!("join error: {e}")}),
                    ))
                }
            }
        }
    };

    // Delete a just-created (empty) package so a failure leaves the library
    // untouched. Best-effort: the rollback error never masks the original. Also
    // GC any per-world RAG cache for the id (normally none for a fresh create,
    // but this keeps every world-delete site cache-clean — RAG_PER_WORLD_TZ §2.3).
    async fn rollback_created(store: &Arc<WorldStore>, config: &Arc<Config>, id: &str) {
        let store = store.clone();
        let config = config.clone();
        let id = id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            let res = store.delete_world(&id);
            gml_rag::delete_world_cache(&config, &id);
            res
        })
        .await;
    }

    // Copy sidecar images into the package + rewrite fields to assets/<role>.png.
    // HARD RULE: a referenced-but-unfetchable image FAILS the save.
    if let Err(e) = ingest_world_images(state, &target_id, &mut payload).await {
        if freshly_created {
            rollback_created(&store, &state.config, &target_id).await;
        }
        return Err(json_response(
            StatusCode::BAD_GATEWAY,
            &json!({"ok": false, "error": format!("world image ingest failed: {e}")}),
        ));
    }

    let store_for_write = store.clone();
    let target_for_store = target_id.clone();
    let catalog = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        // Both create and update funnel through update_world now: the package
        // already exists (we allocated it above for a create), and update's
        // shallow merge over an empty payload is identical to a fresh create.
        let save = || store_for_write.update_world_with_atlas_revision(
            &target_for_store, payload, expected_atlas.as_deref(),
        );
        let world = match linked_books {
            Some(books) => catalog.with_world_book_links(&target_for_store, &books, save)?,
            None => save()?,
        };
        let worlds = store_for_write.list_worlds()?;
        Ok::<(Value, Vec<Value>), gml_persistence::StoreError>((world, worlds))
    })
    .await;
    match res {
        Ok(Ok((mut world, mut worlds))) => {
            package_rules::list(&mut worlds, mode);
            rewrite_world_asset_urls(&target_id, &mut world);
            rewrite_world_list_asset_urls(&mut worlds);
            Ok((world, worlds))
        }
        Ok(Err(gml_persistence::StoreError::WorldNotFound(id))) => {
            if freshly_created {
                rollback_created(&store, &state.config, &target_id).await;
            }
            Err(json_response(
                StatusCode::NOT_FOUND,
                &json!({"ok": false, "error": format!("world not found: {id}")}),
            ))
        }
        Ok(Err(gml_persistence::StoreError::AtlasChanged)) => Err(atlas::revision_conflict()),
        Ok(Err(gml_persistence::StoreError::Payload(error))) => {
            if freshly_created {
                rollback_created(&store, &state.config, &target_id).await;
            }
            Err(package_rules::bad(error))
        }
        Ok(Err(e)) => {
            if freshly_created {
                rollback_created(&store, &state.config, &target_id).await;
            }
            Err(json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": e.to_string()}),
            ))
        }
        Err(e) => {
            if freshly_created {
                rollback_created(&store, &state.config, &target_id).await;
            }
            Err(json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("join error: {e}")}),
            ))
        }
    }
}

/// Normalize a call's `_meta` stats into the `{in, out, cached, tokens}` shape
/// the architect token-usage readout consumes (mirrors the main chat usage).
fn architect_usage(stats: &serde_json::Map<String, Value>) -> Value {
    let n = |key: &str| stats.get(key).and_then(Value::as_i64).unwrap_or(0);
    let input = n("prompt_eval_count");
    let output = n("eval_count");
    let cached = n("cached_tokens");
    json!({ "in": input, "out": output, "cached": cached, "tokens": input + output })
}

async fn get_settings(State(state): State<AppState>) -> Response {
    let _ = active_chat(&state);
    ok_json(&json!({
        "ok": true,
        "settings": state.settings.get(),
        "settings_options": state.settings.options(),
    }))
}

async fn get_codex_status(State(state): State<AppState>) -> Response {
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    let id = ConnectorId::new("codex").expect("codex connector id is valid");
    match registry.auth_status(&id).await {
        Ok(status) => ok_json(&legacy_codex_auth_payload(&status)),
        Err(error) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

fn legacy_codex_auth_payload(status: &ConnectorAuthStatus) -> Value {
    match status {
        ConnectorAuthStatus::SignedIn { account_label } => json!({
            "authenticated": true,
            "account_id": account_label,
            "state": "signed_in",
        }),
        ConnectorAuthStatus::NotRequired => json!({
            "authenticated": true,
            "state": "not_required",
        }),
        ConnectorAuthStatus::Pending { message } => json!({
            "authenticated": false,
            "state": "pending",
            "message": message,
        }),
        ConnectorAuthStatus::Expired { message } => json!({
            "authenticated": false,
            "state": "expired",
            "message": message,
        }),
        ConnectorAuthStatus::SignedOut => json!({
            "authenticated": false,
            "state": "signed_out",
        }),
    }
}

async fn get_sidecar_status(State(state): State<AppState>) -> Response {
    ok_json(&sidecar_status_payload(&state).await)
}

async fn sidecar_status_payload(state: &AppState) -> Value {
    let retrieval = state.settings.get();
    let rag_enabled = retrieval["rag_provider"] == "local";
    let remote_rag = retrieval["rag_provider"] == "openai";
    let rag_key_present = remote_rag
        && gml_config::rag::key(state.settings.settings_path()).source() != gml_llm::image_api::KeySource::Missing;
    let reranker_enabled = rag_enabled && state.config.rag_rerank_enabled;
    let stt_requested = gml_config::config::env_bool("GM_STT_ENABLED", false);
    let stt_available = local_stt_available(state);
    let stt_enabled = stt_requested && stt_available;
    let tts_requested = state.settings.tts_enabled(Some(&retrieval));
    let tts_status = role_tts::availability(state, &retrieval);
    let studio_failed = voice_studio::selected(&retrieval)
        && matches!(state.voice_studio.status(), "failed" | "startup_failed");
    let tts_available = tts_status.is_ok() && !studio_failed;
    let tts_enabled = state.settings.local_tts_enabled(Some(&retrieval)) && tts_available;
    let image_enabled = image_generation_enabled(state);
    let image_provider = state.settings.image_provider(None);
    let local_image_requested = image_enabled && image_provider == IMAGE_PROVIDER_LOCAL;
    let local_image_available = state
        .sidecar
        .as_ref()
        .map(|sidecar| sidecar.image_available())
        .unwrap_or(false);
    let local_image_enabled = local_image_requested && local_image_available;
    let (remote_image_ready, remote_image_error) =
        remote_image_status(state, image_enabled, &image_provider).await;
    let sidecar_enabled = rag_enabled || stt_enabled || tts_enabled || local_image_enabled;
    let enabled = rag_enabled || remote_rag || stt_requested || tts_requested || image_enabled;
    let capability_error = if remote_rag && !rag_key_present {
        "OpenAI RAG API key required"
    } else if stt_requested && !stt_available {
        "Local STT is not installed. Run setup.cmd with the Voice or Full profile."
    } else if tts_requested && studio_failed {
        "Local speech worker failed"
    } else if let Some(error) = tts_status.err().filter(|_| tts_requested) {
        error
    } else if local_image_requested && !local_image_available {
        "Local image generation is not installed. Connect ComfyUI with setup.cmd -ComfyUrl <URL> or request -InstallComfyUI."
    } else {
        ""
    };

    let Some(sidecar) = &state.sidecar else {
        let ready = enabled && !sidecar_enabled && capability_error.is_empty()
            && (!image_enabled || remote_image_ready);
        return json!({
            "ok": true,
            "enabled": enabled,
            "state": if ready { "ready" } else if enabled { "unavailable" } else { "disabled" },
            "ready": ready,
            "pid": Value::Null,
            "image_generating": image_debug::generating(),
            "base_url": state.config.infer_base_url.clone(),
            "components": sidecar_components(
                None,
                state,
                stt_requested,
                tts_requested,
                image_enabled,
                &image_provider,
                remote_image_ready,
                &remote_image_error,
                rag_key_present,
            ),
            "error": if ready || !enabled {
                String::new()
            } else if !capability_error.is_empty() {
                capability_error.to_string()
            } else if !remote_image_error.is_empty() {
                remote_image_error.clone()
            } else {
                "sidecar manager is not attached".to_string()
            },
        });
    };

    let snapshot = sidecar.snapshot();
    let health = if sidecar_enabled {
        let settings = state.settings.get();
        sidecar.health_payload(Some((&settings).into())).await.ok()
    } else {
        None
    };
    let sidecar_ready = !sidecar_enabled
        || sidecar_health_ready(
            health.as_ref(),
            rag_enabled,
            reranker_enabled,
            stt_enabled,
            tts_enabled,
            local_image_enabled,
        );
    let image_ready = !image_enabled
        || (local_image_requested && local_image_enabled)
        || (!local_image_requested && remote_image_ready);
    let capabilities_ready = (!remote_rag || rag_key_present)
        && (!stt_requested || stt_available)
        && (!tts_requested || tts_available)
        && (!local_image_requested || local_image_available);
    let ready = enabled && sidecar_ready && image_ready && capabilities_ready;
    let state_label = if ready {
        "ready".to_string()
    } else if !capability_error.is_empty() {
        "unavailable".to_string()
    } else {
        snapshot.state.as_str().to_string()
    };
    let error = if ready {
        String::new()
    } else if !capability_error.is_empty() {
        capability_error.to_string()
    } else if !remote_image_error.is_empty() {
        remote_image_error.clone()
    } else {
        snapshot.error.clone().unwrap_or_default()
    };

    json!({
        "ok": true,
        "enabled": enabled,
        "state": if enabled { state_label } else { "disabled".to_string() },
        "manager_state": snapshot.state.as_str(),
        "manager_ready": snapshot.ready,
        "ready": ready,
        "pid": snapshot.pid,
        "image_generating": image_debug::generating(),
        "base_url": snapshot.base_url,
        "elapsed_ms": snapshot.started_elapsed.map(|d| d.as_millis()),
        "ready_timeout_ms": snapshot.ready_timeout.as_millis(),
        "components": sidecar_components(
            health.as_ref(),
            state,
            stt_requested,
            tts_requested,
            image_enabled,
            &image_provider,
            remote_image_ready,
            &remote_image_error,
            rag_key_present,
        ),
        "error": error,
    })
}

fn image_generation_enabled(state: &AppState) -> bool {
    state.config.image_enabled && state.settings.image_enabled(None)
}

fn local_tts_available(state: &AppState) -> bool {
    state
        .sidecar
        .as_ref()
        .map(|sidecar| sidecar.tts_available())
        .unwrap_or(false)
}

fn local_stt_available(state: &AppState) -> bool {
    state
        .sidecar
        .as_ref()
        .map(|sidecar| sidecar.stt_available())
        .unwrap_or(false)
}

fn local_image_generation_enabled(state: &AppState, settings: Option<&SettingsMap>) -> bool {
    state.config.image_enabled
        && state.settings.image_enabled(settings)
        && state.settings.image_provider(settings) == IMAGE_PROVIDER_LOCAL
        && state
            .sidecar
            .as_ref()
            .map(|sidecar| sidecar.image_available())
            .unwrap_or(false)
}

fn remote_image_connector(provider: &str) -> (ConnectorId, &'static str) {
    let (id, name) = if provider == IMAGE_PROVIDER_CODEX {
        ("codex", "Codex")
    } else {
        ("xai", "SuperGrok")
    };
    (ConnectorId::new(id).expect("valid image connector"), name)
}

async fn remote_image_status(
    state: &AppState,
    image_enabled: bool,
    provider: &str,
) -> (bool, String) {
    if !image_enabled || provider == IMAGE_PROVIDER_LOCAL {
        return (false, String::new());
    }
    if provider == IMAGE_PROVIDER_OPENAI {
        return visuals::api_key::readiness(state);
    }
    let Some(registry) = state.store.connector_registry() else {
        return (false, "connector registry is unavailable".to_string());
    };
    let (connector_id, name) = remote_image_connector(provider);
    match registry.auth_status(&connector_id).await {
        Ok(ConnectorAuthStatus::SignedIn { .. } | ConnectorAuthStatus::NotRequired) => {
            (true, String::new())
        }
        Ok(ConnectorAuthStatus::Pending { message }) => (
            false,
            message.unwrap_or_else(|| format!("{name} authentication is pending")),
        ),
        Ok(ConnectorAuthStatus::Expired { message }) => (
            false,
            message.unwrap_or_else(|| format!("{name} authentication expired")),
        ),
        Ok(ConnectorAuthStatus::SignedOut) => (false, format!("{name} authentication is required")),
        Err(error) => (false, error.to_string()),
    }
}

fn bool_env(on: bool) -> String {
    if on { "1" } else { "0" }.to_string()
}

fn restart_sidecar_in_background(
    state: &AppState,
    tts_enabled: bool,
    image_enabled: bool,
    warm_image: bool,
) {
    let Some(sidecar) = state.sidecar.clone() else {
        return;
    };
    let stt_enabled = sidecar.stt_enabled();
    sidecar.set_env("TTS_ENABLED", bool_env(tts_enabled));
    sidecar.set_env("IMAGE_ENABLED", bool_env(image_enabled));
    let local_rag = state.settings.local_rag_enabled();
    sidecar.set_env("EMBEDDER_ENABLED", bool_env(local_rag));
    sidecar.set_env("RERANKER_ENABLED", bool_env(local_rag && state.config.rag_rerank_enabled));
    let should_start = local_rag || stt_enabled || tts_enabled || image_enabled;
    let http = state.http.clone();
    let base_url = state.config.infer_base_url.clone();
    let target = gml_config::comfy::ComfyTarget::from(&state.settings.get());
    let timeout =
        std::time::Duration::from_secs_f64((state.config.image_timeout_seconds + 10.0).max(1.0));
    tokio::spawn(async move {
        sidecar.shutdown().await;
        if !should_start {
            return;
        }
        if let Err(e) = sidecar.ensure_started(true).await {
            tracing::warn!("sidecar restart after settings update failed: {e}");
            return;
        }
        if !warm_image {
            return;
        }
        match http
            .post(format!("{base_url}/images/start"))
            .query(&target)
            .timeout(timeout)
            .send()
            .await
        {
            Ok(resp) if !resp.status().is_success() => {
                tracing::warn!("image ComfyUI warmup returned {}", resp.status());
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("image ComfyUI warmup request failed: {e}"),
        }
    });
}

fn sidecar_health_ready(
    health: Option<&Value>,
    rag_enabled: bool,
    reranker_enabled: bool,
    stt_enabled: bool,
    tts_enabled: bool,
    image_enabled: bool,
) -> bool {
    let Some(health) = health else {
        return false;
    };
    let mut any = false;
    for (enabled, key) in [
        (rag_enabled, "embedder"),
        (reranker_enabled, "reranker"),
        (stt_enabled, "stt"),
        (tts_enabled, "tts"),
        (image_enabled, "image"),
    ] {
        if enabled {
            any = true;
            if !component_up(health, key) {
                return false;
            }
        }
    }
    any
}

fn component_up(health: &Value, key: &str) -> bool {
    health
        .get(key)
        .and_then(|v| v.get("up"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn component_field<'a>(health: Option<&'a Value>, key: &str, field: &str) -> Option<&'a Value> {
    health
        .and_then(|body| body.get(key))
        .and_then(|v| v.get(field))
}

fn sidecar_components(
    health: Option<&Value>,
    state: &AppState,
    stt_enabled: bool,
    tts_enabled: bool,
    image_enabled: bool,
    image_provider: &str,
    remote_image_ready: bool,
    remote_image_error: &str,
    rag_key_present: bool,
) -> Value {
    let stt_available = local_stt_available(state);
    let local_image_available = state
        .sidecar
        .as_ref()
        .map(|sidecar| sidecar.image_available())
        .unwrap_or(false);
    let image = if image_provider == IMAGE_PROVIDER_LOCAL {
        let error = if image_enabled && !local_image_available {
            Value::String(
                "Local image generation is not installed. Connect ComfyUI with setup.cmd -ComfyUrl <URL> or request -InstallComfyUI."
                    .to_string(),
            )
        } else {
            component_field(health, "image", "error")
                .cloned()
                .unwrap_or(Value::String(String::new()))
        };
        json!({
            "enabled": image_enabled,
            "available": local_image_available,
            "provider": IMAGE_PROVIDER_LOCAL,
            "up": health.map(|body| component_up(body, "image")).unwrap_or(false),
            "warm": component_field(health, "image", "warm").cloned().unwrap_or(Value::Bool(false)),
            "runtime_ready": component_field(health, "image", "runtime_ready").cloned().unwrap_or(Value::Bool(false)),
            "runtime_root": component_field(health, "image", "runtime_root").cloned().unwrap_or(Value::Null),
            "output_dir": component_field(health, "image", "output_dir")
                .cloned()
                .unwrap_or_else(|| Value::String(state.config.image_output_dir.clone())),
            "comfy_url": component_field(health, "image", "comfy_url").cloned().unwrap_or(Value::Null),
            "comfy_up": component_field(health, "image", "comfy_up").cloned().unwrap_or(Value::Bool(false)),
            "models": component_field(health, "image", "models").cloned().unwrap_or(Value::Array(vec![])),
            "family": component_field(health, "image", "family"),
            "comfy_port": component_field(health, "image", "comfy_port"),
            "external": component_field(health, "image", "external"),
            "default_model": component_field(health, "image", "default_model"),
            "diffusion_models": component_field(health, "image", "diffusion_models").cloned().unwrap_or_else(|| json!([])),
            "text_encoders": component_field(health, "image", "text_encoders").cloned().unwrap_or_else(|| json!([])),
            "default_text_encoder": component_field(health, "image", "default_text_encoder"),
            "vaes": component_field(health, "image", "vaes").cloned().unwrap_or_else(|| json!([])),
            "loras": component_field(health, "image", "loras").cloned().unwrap_or_else(|| json!([])),
            "default_vae": component_field(health, "image", "default_vae"),
            "model_defaults": component_field(health, "image", "model_defaults"),
            "default_steps": component_field(health, "image", "default_steps"),
            "max_references": component_field(health, "image", "max_references"),
            "max_steps": component_field(health, "image", "max_steps"),
            "error": error,
        })
    } else {
        let settings = state.settings.get();
        let model = visuals::image_model(image_provider, &settings);
        json!({
            "enabled": image_enabled,
            "provider": image_provider,
            "up": image_enabled && remote_image_ready,
            "warm": image_enabled && remote_image_ready,
            "runtime_ready": image_enabled && remote_image_ready,
            "runtime_root": Value::Null,
            "output_dir": state.config.image_output_dir.clone(),
            "comfy_url": Value::Null,
            "comfy_up": false,
            "models": [model],
            "max_references": visuals::remote_reference_limit(image_provider),
            "error": remote_image_error,
        })
    };
    let settings = state.settings.get();
    let local_rag = settings["rag_provider"] == "local";
    let tts_status = role_tts::availability(state, &settings);
    let studio_project = voice_studio::project(&settings);
    let studio_status = if studio_project.is_some() {
        state.voice_studio.status()
    } else {
        "missing"
    };
    let tts_available = tts_status.is_ok();
    let tts_model = match settings["tts_provider"].as_str() {
        Some("openai") => Some(gml_audio::live::MODEL),
        Some("voicestudio" | "omnivoice") => Some(voice_studio::model(&settings).name()),
        _ => None,
    };
    let embedder = if settings["rag_provider"] == "openai" {
        json!({
            "enabled":true, "up":rag_key_present, "provider":"openai",
            "model":settings["rag_openai_model"], "quant":null, "dim":null
        })
    } else {
        json!({
            "enabled": local_rag,
            "up": health.map(|body| component_up(body, "embedder")).unwrap_or(false),
            "model": component_field(health, "embedder", "model")
                .and_then(Value::as_str)
                .unwrap_or(state.config.rag_embeddings_model.as_str()),
            "quant": component_field(health, "embedder", "quant")
                .and_then(Value::as_str)
                .unwrap_or(state.config.embedder_quant.as_str()),
            "dim": component_field(health, "embedder", "dim").cloned().unwrap_or(Value::Null),
        })
    };
    json!({
        "embedder": embedder,
        "reranker": {
            "enabled": local_rag && state.config.rag_rerank_enabled,
            "up": health.map(|body| component_up(body, "reranker")).unwrap_or(false),
            "model": component_field(health, "reranker", "model")
                .and_then(Value::as_str)
                .unwrap_or(state.config.rag_rerank_model.as_str()),
            "quant": component_field(health, "reranker", "quant")
                .and_then(Value::as_str)
                .unwrap_or(state.config.reranker_quant.as_str()),
        },
        "stt": {
            "enabled": stt_enabled,
            "available": stt_available,
            "up": health.map(|body| component_up(body, "stt")).unwrap_or(false),
            "model": component_field(health, "stt", "model"),
            "backend": component_field(health, "stt", "backend"),
            "device": component_field(health, "stt", "device"),
            "error": if stt_enabled && !stt_available {
                "Local STT is not installed. Run setup.cmd with the Voice or Full profile."
            } else {
                ""
            },
        },
        "tts": {
            "provider": settings["tts_provider"],
            "voicestudio_available": studio_project.is_some(),
            "voicestudio_project": gml_audio::voice_studio::Model::VoxCpm2.project(voice_studio::runtime(&settings)),
            "pending": state.voice_studio.pending(),
            "local_transcription": voice_studio::local_transcriber(state).is_some(),
            "voicestudio_models": voice_studio::models(&settings),
            "voicestudio_state": studio_status,
            "enabled": tts_enabled,
            "available": tts_available,
            "up": if voice_studio::selected(&settings) {
                tts_enabled && studio_status == "ready"
            } else if tts_model.is_some() {
                tts_enabled && tts_available
            } else {
                health.is_some_and(|body| component_up(body, "tts"))
            },
            "model": tts_model.map(Value::from).or_else(|| component_field(health, "tts", "model").cloned()),
            "voices": if tts_model.is_some() {
                json!([])
            } else {
                component_field(health, "tts", "voices").cloned().unwrap_or_else(|| json!([]))
            },
            "error": if tts_enabled && voice_studio::selected(&settings) && matches!(studio_status, "failed" | "startup_failed") {
                "Local speech worker failed"
            } else if tts_enabled { tts_status.err().unwrap_or_default() } else { "" },
        },
        "image": image,
    })
}

// --- dev token counter (OpenAI /v1/responses/input_tokens) + key storage -----

/// `{ok: true, saved, hint}` merged from `openai_key::status()`.
fn openai_key_ok() -> Response {
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    out.extend(openai_key::status());
    ok_json(&Value::Object(out))
}

/// `GET /debug/openai_key` — saved flag + masked hint (never the raw key).
async fn get_openai_key() -> Response {
    openai_key_ok()
}

/// `POST /debug/openai_key {key}` — store the key (server-side), return status.
async fn post_openai_key(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    openai_key::save_key(data.get("key").and_then(Value::as_str).unwrap_or(""));
    // A new/changed key can change the accurate baseline — drop it and re-warm.
    gml_orchestrator::compact::clear_sys_tokens_override();
    sys_tokens::reset();
    sys_tokens::ensure(&state.http);
    openai_key_ok()
}

/// `POST /debug/openai_key/delete`.
async fn post_openai_key_delete() -> Response {
    openai_key::delete_key();
    // No key → fall back to the chars/token estimate.
    gml_orchestrator::compact::clear_sys_tokens_override();
    sys_tokens::reset();
    ok_json(&json!({"ok": true, "saved": false, "hint": ""}))
}

/// `POST /debug/tokenize {text, model}` — proxy to OpenAI's free
/// `/v1/responses/input_tokens` (no model run; returns just the input-token
/// count). Faithful port of `server.py`'s handler.
async fn post_debug_tokenize(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let text = data
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let model = data
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let key = openai_key::load_key();
    if key.is_empty() {
        return ok_json(&json!({"ok": false, "error": "Save your OpenAI API key first."}));
    }
    if text.is_empty() {
        return ok_json(&json!({"ok": false, "error": "Text is empty."}));
    }
    let model_req = if model.is_empty() {
        "gpt-4o-mini".to_string()
    } else {
        model.clone()
    };
    let resp = state
        .http
        .post("https://api.openai.com/v1/responses/input_tokens")
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .json(&json!({"model": model_req, "input": text}))
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await;
    let resp = match resp {
        Ok(r) => r,
        Err(e) => return ok_json(&json!({"ok": false, "error": e.to_string()})),
    };
    let st = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    let body_val: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    if !st.is_success() {
        let msg = body_val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let detail = if msg.is_empty() {
            raw.chars().take(200).collect::<String>()
        } else {
            msg.to_string()
        };
        return ok_json(&json!({
            "ok": false,
            "status": st.as_u16(),
            "error": format!("OpenAI {}: {}", st.as_u16(), detail),
        }));
    }
    let count = body_val.get("input_tokens").cloned().unwrap_or(Value::Null);
    ok_json(&json!({
        "ok": true,
        "count": count,
        "chars": text.chars().count(),
        "model": model,
    }))
}

async fn get_chats(State(state): State<AppState>) -> Response {
    let scope = chat_scope_id();
    // get_active ensures at least one chat exists.
    if let Err(resp) = active_chat(&state) {
        return resp;
    }
    let store = state.store.clone();
    let scope2 = scope.clone();
    let res = tokio::task::spawn_blocking(move || {
        let chats = store.list_chats(&scope2)?;
        let active = store.active_chat_id(&scope2)?;
        Ok::<(Vec<Value>, Option<String>), gml_persistence::StoreError>((chats, active))
    })
    .await;
    match res {
        Ok(Ok((chats, active))) => ok_json(&json!({
            "ok": true,
            "active_chat_id": active.unwrap_or_default(),
            "chats": chats,
        })),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

async fn get_worlds(
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let mode = match package_rules::query(&query) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let store = state.world_store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let worlds = store.list_worlds()?;
        Ok::<Vec<Value>, gml_persistence::StoreError>(worlds)
    })
    .await;
    match res {
        Ok(Ok(mut worlds)) => {
            package_rules::list(&mut worlds, mode);
            rewrite_world_list_asset_urls(&mut worlds);
            ok_json(&json!({"ok": true, "worlds": worlds}))
        }
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

async fn post_create_world(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let mut payload = match reusable_world_payload_from_body(&data, mode) {
        Ok(payload) => payload,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            )
        }
    };
    package_rules::stamp(&mut payload, mode);
    if mode != Ruleset::DndLegacy && payload["status"] == "ready" {
        if let Err(error) = gml_world::canon::authoring::validate_world_handoff(&payload) {
            return package_rules::bad(error);
        }
    }
    match persist_world_payload(&state, None, payload).await {
        Ok((world, worlds)) => atlas::saved_world_response(&state, world, worlds, &data, true).await,
        Err(resp) => resp,
    }
}

async fn post_update_world(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    body: Bytes,
) -> Response {
    let world_id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("world", &world_id).lock_owned().await;
    let data = parse_body(&body);
    let mode = match package_rules::immutable(package_rules::world(&state, &world_id), &data) {
        Ok(mode) => mode,
        Err(resp) => return resp,
    };
    let payload = match reusable_world_payload_from_body(&data, mode) {
        Ok(payload) => payload,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            )
        }
    };
    let draw_if_missing = data.contains_key("atlas_generation") || payload["status"] == "ready";
    match persist_world_payload(&state, Some(world_id), payload).await {
        Ok((world, worlds)) => atlas::saved_world_response(&state, world, worlds, &data, draw_if_missing).await,
        Err(resp) => resp,
    }
}

async fn get_models(State(state): State<AppState>) -> Response {
    let settings = state.settings.clone();
    let binding = active_model_binding(&state);
    let models = if let Some(registry) = state.store.connector_registry() {
        match registry.list_models(binding.connector_id()).await {
            Ok(models) => serde_json::to_value(models)
                .ok()
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default(),
            Err(error) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": error.to_string(), "models": []}),
                )
            }
        }
    } else {
        let (client, _, _) = match state.store.clients_for_binding(&binding) {
            Ok(bundle) => bundle,
            Err(error) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": error.to_string(), "models": []}),
                )
            }
        };
        list_models(client.as_ref(), &state.config).await
    };
    ok_json(&json!({
        "ok": true,
        "model": binding.model_id(),
        "connector_id": binding.connector_id().as_str(),
        "model_binding": binding,
        "models": models,
        "settings": settings.get(),
        "settings_options": settings.options(),
    }))
}

async fn get_connectors(State(state): State<AppState>) -> Response {
    let Some(registry) = state.store.connector_registry() else {
        return ok_json(&json!({
            "ok": true,
            "connectors": [],
            "model_binding": state.store.default_binding(),
            "models": [],
        }));
    };
    let active = active_model_binding(&state);
    let mut connectors = Vec::new();
    for descriptor in registry.descriptors() {
        let id = descriptor.id.clone();
        let auth = registry
            .auth_status(&id)
            .await
            .map(|status| serde_json::to_value(status).unwrap_or(Value::Null));
        let mut value = serde_json::to_value(&descriptor)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        value.insert(
            "auth".to_string(),
            auth.unwrap_or_else(|error| {
                json!({
                    "state": "error",
                    "message": error.to_string(),
                })
            }),
        );
        if let Ok(default_binding) = registry.default_binding(&id) {
            value.insert(
                "default_model_id".to_string(),
                Value::String(default_binding.model_id().to_string()),
            );
        }
        if let Some(endpoint) = registry
            .connector(&id)
            .and_then(|connector| connector.endpoint())
        {
            value.insert("endpoint".into(), json!(endpoint));
        }
        value.insert("models".to_string(), Value::Array(Vec::new()));
        connectors.push(Value::Object(value));
    }
    ok_json(&json!({
        "ok": true,
        "connectors": connectors,
        "model_binding": active,
        "models": [],
    }))
}

fn connector_id_from_path(id: String) -> Result<ConnectorId, String> {
    let decoded = urlencoding::decode(&id)
        .map(|value| value.into_owned())
        .unwrap_or(id);
    ConnectorId::new(decoded).map_err(|error| error.to_string())
}

fn invalid_connector_id_response(error: String) -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"ok": false, "error": error}),
    )
}

async fn get_connector_models(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    match registry.list_models(&id).await {
        Ok(models) => ok_json(&json!({
            "ok": true,
            "connector_id": id,
            "models": models,
        })),
        Err(error) => json_response(
            connector_http_status(&error),
            &json!({"ok": false, "error": error.to_string(), "models": []}),
        ),
    }
}

async fn get_connector_auth_status(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    match registry.auth_status(&id).await {
        Ok(auth) => ok_json(&json!({"ok": true, "connector_id": id, "auth": auth})),
        Err(error) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

async fn post_connector_auth_start(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    let data = parse_body(&body);
    let mut method_id = body_str(&data, "method_id");
    if method_id.is_empty() {
        method_id = registry
            .descriptors()
            .into_iter()
            .find(|descriptor| descriptor.id == id)
            .and_then(|descriptor| descriptor.auth_methods.into_iter().next())
            .map(|method| method.id)
            .unwrap_or_default();
    }
    let ui_language = request_ui_locale(&headers).map(UiLocale::code);
    match registry.start_auth(&id, &method_id, ui_language).await {
        Ok(start) => {
            let auth = registry.auth_status(&id).await.ok();
            ok_json(&json!({
                "ok": true,
                "connector_id": id,
                "start": start,
                "auth": auth,
            }))
        }
        Err(error) => json_response(
            connector_http_status(&error),
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

fn connector_http_status(error: &gml_llm::ConnectorError) -> StatusCode {
    error
        .http_status()
        .and_then(|status| StatusCode::from_u16(status).ok())
        .unwrap_or(StatusCode::BAD_REQUEST)
}

async fn post_connector_auth_cancel(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(connector) = state.store.connector_registry().and_then(|r| r.connector(&id)) else {
        return not_found();
    };
    match connector.cancel_auth().await {
        Ok(()) => ok_json(&json!({"ok": true, "connector_id": id})),
        Err(error) => json_response(
            connector_http_status(&error),
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

async fn post_connector_auth_logout(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = match connector_id_from_path(id) {
        Ok(id) => id,
        Err(error) => return invalid_connector_id_response(error),
    };
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    match registry.logout_auth(&id).await {
        Ok(()) => {
            let auth = registry.auth_status(&id).await.ok();
            ok_json(&json!({"ok": true, "connector_id": id, "auth": auth}))
        }
        Err(error) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

async fn get_export(State(state): State<AppState>) -> Response {
    let cfg = state.config.clone();
    match with_active(&state, move |rt| payload::export_data(rt, &cfg)).await {
        Ok(v) => {
            // Python: json.dumps(..., ensure_ascii=False, indent=2, default=str).
            let body = serde_json::to_vec_pretty(&v).unwrap_or_default();
            let mut resp = Response::new(Body::from(body));
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            resp.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"taleshift-export.json\""),
            );
            resp
        }
        Err(resp) => resp,
    }
}

// =========================================================================
// chat lifecycle
// =========================================================================

/// A resolved plan for launching a saved/catalog STORY into a playable World
/// (`docs/MODS_PACKAGES_TZ.md` Phase 4). Captures the story id/version, kind, the
/// bound world reference (if any), and the authored plot/seed.
struct StoryLaunch {
    story_id: String,
    story_version: u64,
    kind: String,
    world_ref: Option<StoryWorldRef>,
    /// The authored plot overlay (procedural/authored bound to a world) OR the
    /// full self-contained seed (built-ins).
    plot: Value,
}

/// Resolve a story id into a [`StoryLaunch`] from the story store. Errors for an
/// unknown id (no-fallback).
fn resolve_story_launch(
    store: &StoryStore,
    story_id: &str,
    locale: ContentLocale,
) -> Result<StoryLaunch, String> {
    let kind = store.kind(story_id).map_err(|e| e.to_string())?;
    let world_ref = store.world_ref(story_id).map_err(|e| e.to_string())?;
    let story_version = store.version(story_id).map_err(|e| e.to_string())?;
    let plot = store
        .plot_for_locale(story_id, locale)
        .map_err(|e| e.to_string())?;
    if plot["ruleset_id"] == Ruleset::Narrative.id() {
        gml_world::narrative_setup::validate_story(&plot)?;
    }
    Ok(StoryLaunch {
        story_id: story_id.to_string(),
        story_version,
        kind,
        world_ref,
        plot,
    })
}

/// Build the playable [`World`] for a [`StoryLaunch`], recording `world_ref` /
/// `story_ref` provenance. HARD RULE: a story whose `world_ref` does not resolve
/// to an existing world package FAILS — never a default world.
///
/// Returns the built world alongside any structured launch warnings (currently
/// only `world_version_drift`). "Warn but allow": when the story pins a world
/// version (`world_ref.version >= 1`) that differs from the world's LIVE version,
/// the launch records the authored pin on the world and emits one warning; the
/// launch still succeeds. An unpinned story ref (`version == 0`) records no pin
/// and never warns. Self-contained stories (no `world_ref`) never warn.
fn build_story_world(
    state: &AppState,
    launch: StoryLaunch,
    locale: ContentLocale,
    world_seed: u128,
) -> Result<(World, Vec<Value>, Option<gml_world::atlas::WorldAtlas>), String> {
    let story_ref = Some(PackageRef {
        id: launch.story_id.clone(),
        version: launch.story_version,
    });
    let mut warnings: Vec<Value> = Vec::new();

    let (mut world, atlas) = match &launch.world_ref {
        // Self-contained story (the built-ins): the seed carries the whole world.
        None => {
            let world = World::from_seed_with_dice_seed_for_locale(&launch.plot, world_seed, locale);
            // No world_ref: provenance is the story only, no version to compare.
            return Ok((attach_story_ref(world, story_ref), warnings, None));
        }
        Some(world_ref) => {
            // Resolve the bound world's lore (no-fallback existence check) and a
            // WorldSpec derived from it so worldgen is reproducible-by-value.
            let spec = WorldSpec {
                seed: world_seed.to_string(),
                ..WorldSpec::default()
            };
            let (lore, world_version, atlas) = resolve_saved_world_lore(state, &world_ref.id, &spec)?;
            let world_provenance = PackageRef {
                id: world_ref.id.clone(),
                version: world_version,
            };
            let world = match launch.kind.as_str() {
                // Procedural story: generate the world from its bound lore and
                // overlay the story's identity (title/brief/public_intro). A plot
                // that carries a protagonist seeds it too — the protagonist gate
                // exempts `story_carries_pc` launches, so the PC must actually
                // land in the world (otherwise the worldgen default hero leaks).
                "procedural" => {
                    let mut world = World::from_worldgen_with_lore_for_locale(&spec, lore, locale);
                    overlay_story_identity(&mut world, &launch.plot);
                    let pc_raw = launch
                        .plot
                        .get("player_character")
                        .or_else(|| launch.plot.get("player"))
                        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()));
                    if pc_raw.is_some() {
                        world.seed_player_character(pc_raw);
                    }
                    world
                }
                // Authored story: compose the world bible + the authored plot.
                "authored" => World::compose_authored_for_locale(&spec, lore, &launch.plot, locale),
                other => {
                    return Err(format!("unsupported story kind: {other}"));
                }
            };
            let mut world = world;
            world.world_ref = Some(world_provenance);
            // Version-drift check (warn but allow). The authored pin is the
            // story's `world_ref.version`; `0` means unpinned ("any") -> no pin,
            // no warning. `>= 1` records the pin; a mismatch with the LIVE world
            // version surfaces a `world_version_drift` warning.
            let v_authored = world_ref.version;
            if v_authored >= 1 {
                world.world_ref_authored_version = Some(v_authored);
                if v_authored != world_version {
                    warnings.push(json!({
                        "code": "world_version_drift",
                        "world_id": world_ref.id,
                        "authored_version": v_authored,
                        "live_version": world_version,
                        "message": format!(
                            "The story was created for world version v{v_authored}; \
                             the world has since been updated to v{world_version} — \
                             the plot may conflict with the current canon."
                        ),
                    }));
                }
            }
            (world, atlas)
        }
    };
    world.story_ref = story_ref;
    Ok((world, warnings, Some(atlas)))
}

/// Attach a `story_ref` to a world and return it (helper for the self-contained
/// branch's early return).
fn attach_story_ref(mut world: World, story_ref: Option<PackageRef>) -> World {
    world.story_ref = story_ref;
    world
}

/// K1 (§К1.3): whether a STORY's plot/seed carries its OWN player character (an
/// authored protagonist). Mirrors `World`'s seed logic which reads
/// `player_character` (or the legacy `player` alias): a non-empty OBJECT under
/// either key counts. This is the trigger for the `story_pc_override` warning
/// when the launch ALSO selects a character package.
fn story_plot_has_pc(plot: &Value) -> bool {
    let pc = plot.get("player_character").or_else(|| plot.get("player"));
    matches!(pc, Some(Value::Object(m)) if !m.is_empty())
}

/// Overlay a story's identity (title / story_brief / public_intro) onto a
/// procedurally generated world, falling back to the world lore's own name /
/// public premise when the story leaves a field blank.
fn overlay_story_identity(world: &mut World, plot: &Value) {
    let title = plot
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !title.is_empty() {
        world.set_story_title(&title);
    } else if !world.world_canon.world_lore.name.is_empty() {
        let lore_name = world.world_canon.world_lore.name.clone();
        world.set_story_title(&lore_name);
    }
    let story_brief = plot
        .get("story_brief")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !story_brief.is_empty() {
        world.set_story_brief(&story_brief);
    }
    let public_intro = plot
        .get("public_intro")
        .and_then(Value::as_str)
        .or_else(|| plot.get("public").and_then(Value::as_str))
        .unwrap_or_default()
        .trim()
        .to_string();
    if !public_intro.is_empty() {
        world.set_public_intro(&public_intro);
    } else if !world.world_canon.world_lore.public_premise.is_empty() {
        let premise = world.world_canon.world_lore.public_premise.clone();
        world.set_public_intro(&premise);
    }
}

/// 400 response for a launch with no protagonist: neither a selected character
/// package nor a story that carries its own `player_character` (design §8). No
/// default hero is ever seeded — the player is sent to pick/generate a hero.
/// `procedural` selects the message: a procedural / procedural-kind / brief
/// campaign needs a library package; an authored story sends the player to the
/// story architect (or the library).
fn protagonist_required_response(procedural: bool) -> Response {
    let error = if procedural {
        "A procedural campaign requires a character: choose one from the library \
         (you can create one with the story architect and save the hero as a package)."
    } else {
        "This story has no protagonist. Generate one with the story architect \
         or choose a character from the library."
    };
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"ok": false, "code": "protagonist_required", "error": error}),
    )
}

async fn post_create_chat(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    let content_locale = response_content_locale(&state);
    let brief = body_str(&data, "brief");
    let story_id = body_str(&data, "story_id");
    let effective_story_id = if story_id.is_empty() {
        PROCEDURAL_STORY_ID.to_string()
    } else {
        story_id.clone()
    };
    let title = body_str(&data, "title");
    let world_id = body_str(&data, "world_id");
    let character_id = body_str(&data, "character_id");
    let activate = bool_from_body(data.get("activate"), true);

    // K1 (§К1.3): an optional `character_id` selects a CHARACTER package whose
    // hero is overlaid onto the launched world. A supplied-but-unknown id is a
    // 400 BEFORE anything is written (no-fallback). We resolve it up front and
    // carry the `{payload, version, base refs}` into the single overlay tail
    // below (the base refs power the warn-but-allow mismatch notices and the
    // story_pc_override exemption for a hero built FOR the launched story).
    struct SelectedCharacter {
        player_character: Value,
        version: u64,
        world_ref: Option<gml_persistence::CharacterBaseRef>,
        story_ref: Option<gml_persistence::CharacterBaseRef>,
        portrait: Option<(GeneratedImage, bool)>,
    }
    let selected_character: Option<SelectedCharacter> = if character_id.is_empty() {
        None
    } else {
        let resolved = {
            let store = state
                .character_store
                .lock()
                .expect("character store lock poisoned");
            store.get_character(&character_id).and_then(|c| {
                let (base_world_ref, base_story_ref) =
                    store.base_refs(&character_id).unwrap_or((None, None));
                let version = store.version(&character_id).unwrap_or(0);
                let portrait = visuals::library::read_portrait(&store, &character_id, &c)?;
                Ok((c, version, base_world_ref, base_story_ref, portrait))
            })
        };
        match resolved {
            Ok((character, version, base_world_ref, base_story_ref, portrait)) => {
                // Extract the opaque `payload.player_character` object; the store
                // guarantees it is an object on create/import, but be defensive.
                let pc = character
                    .get("payload")
                    .and_then(|p| p.get("player_character"))
                    .cloned();
                match pc {
                    Some(pc @ Value::Object(_)) => Some(SelectedCharacter {
                        player_character: pc,
                        version,
                        world_ref: base_world_ref,
                        story_ref: base_story_ref,
                        portrait,
                    }),
                    _ => {
                        return json_response(
                            StatusCode::BAD_REQUEST,
                            &json!({"ok": false, "error": format!(
                                "character package {character_id} has no player_character object"
                            )}),
                        )
                    }
                }
            }
            Err(gml_persistence::StoreError::CharacterNotFound(_)) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": format!("unknown character_id: {character_id}")}),
                )
            }
            Err(error) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok":false,"error":error.to_string()}),
                )
            }
        }
    };

    let is_procedural = effective_story_id == PROCEDURAL_STORY_ID;
    // A non-procedural story_id must resolve to a real package (catalog default
    // or a Phase-4 created story). No-fallback: an unknown id is a 400.
    if !story_id.is_empty() && !is_procedural {
        let known = {
            let store = state.story_store.lock().expect("story store lock poisoned");
            store.story_ids().contains(&story_id)
        };
        if !known {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": format!("unknown story_id: {story_id}")}),
            );
        }
    }

    let scope = chat_scope_id();
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let store = state.store.clone();
    let fallback_binding = active_model_binding(&state);
    let binding = match checked_requested_binding(&state, &data, &fallback_binding).await {
        Ok(binding) => binding,
        Err(response) => return response,
    };
    let (bound_client, bound_factory, binding) = match store.clients_for_binding(&binding) {
        Ok(bundle) => bundle,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error.to_string()}),
            )
        }
    };

    // Structured launch warnings: seeded by `build_story_world`
    // (`world_version_drift`) and extended by the unified overlay tail below
    // (`story_pc_override`, `character_world_mismatch`,
    // `character_story_mismatch` — any launch shape with a selected character).
    // The `warnings` key is emitted only when non-empty.
    let mut launch_warnings: Vec<Value> = Vec::new();

    // K1 (§К1.3) launch refactor: each of the three launch shapes (brief /
    // procedural / named story) now yields `(World, client, story_carries_pc)`
    // WITHOUT building the session. A SINGLE tail then applies the character
    // overlay, sets `char_ref`, surfaces the `story_pc_override` warning, and
    // builds the session exactly once. `is_brief` selects the session builder
    // (only the brief path threads a live world-seed client through
    // `build_session`; the other two use `story_session`). `story_carries_pc` is
    // true only when the launching STORY's plot/seed carries its own
    // `player_character` key — the trigger for the override warning.
    let mut campaign_seed = Value::Null;
    let is_brief = !brief.is_empty();
    let mut package_atlas = None;
    let (mut world, client, story_carries_pc) = if is_brief {
        // Protagonist gate (design §8): a brief-seeded world never carries an
        // authored PC, so it needs a selected character package. No default hero.
        if selected_character.is_none() {
            return protagonist_required_response(true);
        }
        let client = bound_client.clone();
        let hero = selected_character.as_ref().map(|pc|
            (&pc.player_character, pc.world_ref.as_ref().map(|r| r.id.as_str()))
        );
        match atlas::brief::build(
            &state, client.as_ref(), &brief, mode, content_locale, &world_id, hero,
        ).await {
            Ok((world, seed, atlas)) => {
                campaign_seed = seed;
                package_atlas = Some(atlas);
                (world, client, false)
            }
            Err(error) => return package_rules::bad(error),
        }
    } else if is_procedural {
        // Living-world canon path (locked decision #4): generate the canon and
        // derive the legacy-facing World from it. The resulting session is
        // canon-authoritative — its scene is rebuilt from the start place.
        //
        // Phase 4 "play a saved world": when a `world_id` is supplied, the lore
        // comes from that SAVED package (and `world_id` takes precedence over any
        // inline `world_lore`); otherwise the caller must supply inline lore.
        let spec = worldspec_from_body(&data);
        let (world_lore, world_ref) = if !world_id.is_empty() {
            match resolve_saved_world_lore(&state, &world_id, &spec) {
                Ok((lore, version, atlas)) => {
                    package_atlas = Some(atlas);
                    (lore, Some(PackageRef {
                        id: world_id.clone(),
                        version,
                    }))
                }
                Err(error) => {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        &json!({"ok": false, "error": error}),
                    );
                }
            }
        } else {
            match required_world_lore_from_body(&data, &spec) {
                Ok(v) => (v, None),
                Err(error) => {
                    return json_response(
                        StatusCode::BAD_REQUEST,
                        &json!({"ok": false, "error": error}),
                    );
                }
            }
        };
        // Protagonist gate (design §8): procedural worldgen never carries an
        // authored PC. Placed AFTER world_lore validation to preserve the
        // existing error precedence (missing world_lore still 400s first).
        if selected_character.is_none() {
            return protagonist_required_response(true);
        }
        let client = bound_client.clone();
        let mut world =
            World::from_worldgen_with_lore_for_locale(&spec, world_lore, content_locale);
        world.world_ref = world_ref;
        let story_title = body_str(&data, "story_title");
        if !story_title.is_empty() {
            world.set_story_title(&story_title);
        } else if !title.is_empty() {
            world.set_story_title(&title);
        } else if !world.world_canon.world_lore.name.is_empty() {
            let lore_name = world.world_canon.world_lore.name.clone();
            world.set_story_title(&lore_name);
        }
        let story_brief = body_str(&data, "story_brief");
        if !story_brief.is_empty() {
            world.set_story_brief(&story_brief);
        }
        let public_intro = body_str(&data, "public_intro");
        if !public_intro.is_empty() {
            world.set_public_intro(&public_intro);
        } else if !world.world_canon.world_lore.public_premise.is_empty() {
            let public_premise = world.world_canon.world_lore.public_premise.clone();
            world.set_public_intro(&public_premise);
        }
        // Procedural worldgen never carries an authored player_character.
        (world, client, false)
    } else {
        // Launch a saved/catalog STORY package. Three shapes
        // (`docs/MODS_PACKAGES_TZ.md` Phase 4):
        //   * self-contained authored (the built-ins; no world_ref) -> from_seed;
        //   * procedural + world_ref -> worldgen from the bound world's lore,
        //     overlay the story's title/brief/public_intro;
        //   * authored + world_ref -> compose the world bible + authored plot.
        let launch = {
            let store = state.story_store.lock().expect("story store lock poisoned");
            resolve_story_launch(&store, &effective_story_id, content_locale)
        };
        let launch = match launch {
            Ok(l) => l,
            Err(e) => {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok": false, "error": e}))
            }
        };
        // The override warning fires when the STORY's plot/seed carries its own
        // player_character (an authored protagonist) — read from the plot BEFORE
        // it is consumed by `build_story_world`.
        let story_carries_pc = story_plot_has_pc(&launch.plot);
        campaign_seed = launch.plot.clone();
        // Protagonist gate (design §8): a story with no authored PC needs a
        // selected character package. A procedural-KIND story routes the player
        // to the library; an authored story to the story architect. No default
        // hero. Placed AFTER launch resolution (unknown-id 400s first).
        if selected_character.is_none() && !story_carries_pc {
            return protagonist_required_response(launch.kind == "procedural");
        }
        let client = bound_client.clone();
        let world = match build_story_world(&state, launch, content_locale, World::new_dice_seed()) {
            Ok((w, warnings, atlas)) => {
                package_atlas = atlas;
                launch_warnings = warnings;
                w
            }
            Err(e) => {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok": false, "error": e}))
            }
        };
        (world, client, story_carries_pc)
    };

    // K1 (§К1.3) UNIFIED overlay tail — runs for all three launch shapes.
    // Precedence: chosen character package > player_character from plot/seed
    // (no default hero exists — the protagonist gates above 400 instead). When
    // a package is chosen we overlay it via `seed_player_character` (FULL
    // REPLACE, no event, no revision bump — the package's card_revision travels
    // verbatim), record `char_ref` provenance, and surface the warn-but-allow
    // notices (like world_version_drift).
    //
    // The launched STORY id for the story-mismatch/override checks: only a real
    // named-story launch counts — a procedural campaign is not "another story".
    let selected_dialog_portrait = if let Some((portrait, neutral)) = selected_character
        .as_ref()
        .and_then(|character| character.portrait.clone())
    {
        match persist_generated_images(&state, vec![portrait]).await {
            Ok((_run_id, images)) => images
                .first()
                .and_then(|image| image.get("url"))
                .and_then(Value::as_str)
                .and_then(safe_dialog_visual_url)
                .map(|url| DialogVisualAsset {
                    base: if neutral { url.clone() } else { String::new() },
                    neutral_base: neutral,
                    url,
                    provider: "character_package".to_string(),
                    model: String::new(),
                    ..Default::default()
                }),
            Err(error) if neutral => {
                return json_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &json!({"ok":false,"error":format!("could not preserve the character reference: {error}")}),
                )
            }
            Err(error) => {
                tracing::warn!(
                    character_id,
                    error,
                    "copying character portrait into dialog history failed"
                );
                None
            }
        }
    } else {
        None
    };
    let launch_story_id_for_warnings = if is_procedural {
        String::new()
    } else {
        story_id.clone()
    };
    if let Some(selected) = &selected_character {
        world.seed_player_character(Some(&selected.player_character));
        world.char_ref = Some(PackageRef {
            id: character_id.clone(),
            version: selected.version,
        });
        // A hero authored FOR the launched story (story_ref matches) IS its
        // intended protagonist replacement — the blessed picker/wizard flow —
        // so overriding the story's own PC is expected, not warning-worthy.
        let built_for_this_story = selected
            .story_ref
            .as_ref()
            .is_some_and(|r| r.id == launch_story_id_for_warnings);
        if story_carries_pc && !built_for_this_story {
            launch_warnings.push(json!({
                "code": "story_pc_override",
                "character_id": character_id,
                "message": "This story was written for its own protagonist; the selected \
                            character overrides them — the plot, clues, and NPCs may refer \
                            to the original protagonist.",
            }));
        }
        // Warn-but-allow: the hero was authored FOR a different world than the
        // one launching. Only fires when BOTH sides are known — a standalone
        // hero or a brief/self-contained launch stays quiet.
        let world_mismatch = match (&selected.world_ref, &world.world_ref) {
            (Some(base), Some(launch_world)) if base.id != launch_world.id => {
                launch_warnings.push(json!({
                    "code": "character_world_mismatch",
                    "character_id": character_id,
                    "character_world_id": base.id,
                    "world_id": launch_world.id,
                    "message": "This character was created for another world — their \
                                backstory and names may not match this setting.",
                }));
                true
            }
            _ => false,
        };
        // The story-shaped sibling (covers heroes based on a builtin
        // self-contained story, which have story_ref but NO world_ref).
        // Suppressed when the world already warned — one mismatch notice is
        // enough to make the point.
        if !world_mismatch && !launch_story_id_for_warnings.is_empty() {
            if let Some(base) = &selected.story_ref {
                if base.id != launch_story_id_for_warnings {
                    launch_warnings.push(json!({
                        "code": "character_story_mismatch",
                        "character_id": character_id,
                        "character_story_id": base.id,
                        "story_id": launch_story_id_for_warnings,
                        "message": "This character was created for another story — their \
                                    backstory may not match this premise.",
                    }));
                }
            }
        }
    }

    if let Err(error) = package_rules::start_campaign(
        &state, mode, &mut world, &campaign_seed, selected_character.as_ref().map(|pc| &pc.player_character),
    ) {
        return package_rules::bad(error);
    }

    let hero_world_id = selected_character.as_ref()
        .and_then(|hero| hero.world_ref.as_ref()).map(|r| r.id.as_str());
    package_rules::scope_hero_origin(&mut world, hero_world_id);
    if let Some(atlas) = package_atlas {
        if let Err(error) = package_rules::install_story_atlas(&mut world, atlas, &campaign_seed) {
            return package_rules::bad(error);
        }
    } else {
        match gml_agents::architect_map::story_start_site(&campaign_seed) {
            Ok(None) => {}
            Ok(Some(_)) => return package_rules::bad("This story specifies a mapped starting place but has no bound world map."),
            Err(error) => return package_rules::bad(error),
        }
    }
    // Build the session ONCE, choosing the builder by launch shape.
    let session = if is_brief {
        build_session(client, world, &bound_factory, &cfg, binding.clone())
    } else {
        story_session(client, world, &bound_factory, &cfg, binding.clone())
    };

    let derived_title = if !title.is_empty() {
        title.clone()
    } else if !brief.is_empty() {
        brief.clone()
    } else {
        session.world.story_title.clone()
    };

    let cfg2 = cfg.clone();
    let settings2 = settings.clone();
    let res = tokio::task::spawn_blocking(move || {
        let chat_id = store.create_chat_with_binding(
            &scope,
            Some(session),
            None,
            0,
            Some(&derived_title),
            None,
            activate,
            Some(binding),
        )?;
        if let Some(portrait) = selected_dialog_portrait {
            let mut runtime = store.load_chat(&scope, &chat_id)?;
            runtime
                .visual_assets
                .characters
                .insert(PLAYER_VISUAL_ID.to_string(), portrait);
            store.save_owned(runtime)?;
        }
        let active = store.active_chat_id(&scope)?.unwrap_or_default();
        let is_active = chat_id == active;
        let mut response = Map::new();
        response.insert("ok".to_string(), Value::Bool(true));
        response.insert("active_chat_id".to_string(), Value::String(active.clone()));
        // Structured launch warnings, top-level and additive: emitted ONLY when
        // non-empty (a story-launch that drifted from its authored world version).
        if !launch_warnings.is_empty() {
            response.insert("warnings".to_string(), Value::Array(launch_warnings));
        }
        store.with_runtime(&scope, &chat_id, |rt| {
            response.insert("chat".to_string(), payload::chat_response(rt, is_active));
            if is_active {
                response.insert("state".to_string(), payload::state(rt, &cfg2, &settings2));
                response.insert(
                    "transcript".to_string(),
                    json!({"events": payload::replay_events(rt)}),
                );
            }
        })?;
        Ok::<Value, gml_persistence::StoreError>(Value::Object(response))
    })
    .await;
    join_json(res)
}

async fn post_activate_chat(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let chat_id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let scope = chat_scope_id();
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        if !store.activate_chat(&scope, &chat_id)? {
            return Ok(json!({"ok": false, "error": "chat not found"}));
        }
        let mut out = Map::new();
        store.with_runtime(&scope, &chat_id, |rt| {
            out.insert("ok".to_string(), Value::Bool(true));
            out.insert("chat".to_string(), payload::chat_response(rt, true));
            out.insert("state".to_string(), payload::state(rt, &cfg, &settings));
            out.insert(
                "transcript".to_string(),
                json!({"events": payload::replay_events(rt)}),
            );
        })?;
        Ok::<Value, gml_persistence::StoreError>(Value::Object(out))
    })
    .await;
    match res {
        Ok(Ok(v)) => {
            if v.get("ok").and_then(Value::as_bool) == Some(false) {
                json_response(StatusCode::NOT_FOUND, &v)
            } else {
                ok_json(&v)
            }
        }
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

fn canonical_chat_bundle(
    store: &DialogStore,
    scope: &str,
    chat_id: &str,
    config: &Config,
    settings: &RuntimeSettings,
) -> Result<Value, gml_persistence::StoreError> {
    let chats = store.list_chats(scope)?;
    let active_chat_id = store.active_chat_id(scope)?.unwrap_or_default();
    let mut out = Map::new();
    store
        .with_runtime(scope, chat_id, |runtime| {
            out.insert("ok".to_string(), Value::Bool(true));
            out.insert(
                "active_chat_id".to_string(),
                Value::String(active_chat_id.clone()),
            );
            out.insert("chats".to_string(), Value::Array(chats));
            out.insert(
                "chat".to_string(),
                payload::chat_response(runtime, active_chat_id == chat_id),
            );
            out.insert(
                "state".to_string(),
                payload::state(runtime, config, settings),
            );
            out.insert(
                "transcript".to_string(),
                json!({"events": payload::replay_events(runtime)}),
            );
        })?
        .ok_or_else(|| gml_persistence::StoreError::ChatNotFound(chat_id.to_string()))?;
    Ok(Value::Object(out))
}

fn history_mutation_error(error: gml_persistence::StoreError) -> Response {
    match error {
        gml_persistence::StoreError::ChatNotFound(chat_id) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "code": "chat_not_found", "error": format!("chat not found: {chat_id}")}),
        ),
        gml_persistence::StoreError::TurnNotRewindable { chat_id, turn } => json_response(
            StatusCode::CONFLICT,
            &json!({
                "ok": false,
                "code": "turn_not_rewindable",
                "chat_id": chat_id,
                "turn": turn,
                "error": "This turn is no longer available for editing.",
            }),
        ),
        gml_persistence::StoreError::HistoryChanged { chat_id } => json_response(
            StatusCode::CONFLICT,
            &json!({
                "ok": false,
                "code": "history_changed",
                "chat_id": chat_id,
                "error": "The story changed during generation. Try again.",
            }),
        ),
        other => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": other.to_string()}),
        ),
    }
}

async fn post_delete_chat(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let chat_id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let scope = chat_scope_id();

    // Turns are detached from their HTTP responses, so an in-flight turn can
    // outlive every client and would re-insert the chat row on commit. Bar
    // new registrations for this chat (guard lifts on every exit path), then
    // cancel the live turns and cross the same fence the cancel endpoint
    // uses: after this, each turn either committed already (and gets deleted
    // with the chat) or can no longer commit.
    let delete_guard = state.turn_registry.begin_chat_delete(&scope, &chat_id);
    let live_turns = state.turn_registry.live_for_chat(&scope, &chat_id);
    if !live_turns.is_empty() {
        for control in &live_turns {
            control.request_cancellation();
        }
        if let Err(error) = tokio::task::spawn_blocking(move || {
            for control in live_turns {
                control.wait_for_commit();
            }
        })
        .await
        {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("cancel fence task failed: {error}")}),
            );
        }
    }

    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let content_locale = response_content_locale(&state);
    let store = state.store.clone();
    let guard = state.chat_lock(&chat_id).lock_owned().await;
    let res = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        let _delete_guard = delete_guard;
        let result = store.delete_chat(&scope, &chat_id)?;
        if result.get("deleted").and_then(Value::as_bool) != Some(true) {
            let reason = result
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("chat not found")
                .to_string();
            return Ok(json!({"ok": false, "error": reason, "__status": 404}));
        }
        let active_id = store.get_active_for_locale(&scope, content_locale)?;
        let chats = store.list_chats(&scope)?;
        let active_chat_id = store.active_chat_id(&scope)?.unwrap_or_default();
        let embeddings_purged = result
            .get("embeddings_purged")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let mut out = Map::new();
        store.with_runtime(&scope, &active_id, |rt| {
            out.insert("ok".to_string(), Value::Bool(true));
            out.insert("deleted".to_string(), Value::Bool(true));
            out.insert("active_chat_id".to_string(), Value::String(active_chat_id));
            out.insert("chats".to_string(), Value::Array(chats));
            out.insert("chat".to_string(), payload::chat_response(rt, true));
            out.insert("state".to_string(), payload::state(rt, &cfg, &settings));
            out.insert(
                "transcript".to_string(),
                json!({"events": payload::replay_events(rt)}),
            );
            out.insert("embeddings_purged".to_string(), json!(embeddings_purged));
        })?;
        Ok::<Value, gml_persistence::StoreError>(Value::Object(out))
    })
    .await;
    match res {
        Ok(Ok(mut v)) => {
            let status = v.get("__status").and_then(Value::as_i64);
            if let Value::Object(ref mut m) = v {
                m.remove("__status");
            }
            if status == Some(404) {
                json_response(StatusCode::NOT_FOUND, &v)
            } else {
                ok_json(&v)
            }
        }
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

async fn post_delete_world(State(state): State<AppState>, AxPath(id): AxPath<String>) -> Response {
    let world_id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    let _architect_guard = state.architect_lock("world", &world_id).lock_owned().await;
    let store = state.world_store.clone();
    let config = state.config.clone();
    let db = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mode = store
            .get_world(&world_id)
            .ok()
            .as_ref()
            .and_then(|row| package_rules::row(row).ok())
            .unwrap_or_default();
        let result = db.with_world_book_links(&world_id, &[], || store.delete_world(&world_id))?;
        if result.get("deleted").and_then(Value::as_bool) != Some(true) {
            let reason = result
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("world not found")
                .to_string();
            return Ok(json!({"ok": false, "error": reason, "__status": 404}));
        }
        // Best-effort GC of the deleted world's per-world RAG cache (file +
        // sqlite sidecars) AND its architect conversation in the dialogs DB.
        // Never fatal — matches the purge-hook culture.
        gml_rag::delete_world_cache(&config, &world_id);
        let _ = db.delete_architect_chat("world", &world_id);
        let mut worlds = store.list_worlds()?;
        package_rules::list(&mut worlds, mode);
        Ok::<Value, gml_persistence::StoreError>(json!({
            "ok": true,
            "deleted": true,
            "worlds": worlds,
        }))
    })
    .await;
    match res {
        Ok(Ok(mut v)) => {
            let status = v.get("__status").and_then(Value::as_i64);
            if let Value::Object(ref mut m) = v {
                m.remove("__status");
            }
            if status == Some(404) {
                json_response(StatusCode::NOT_FOUND, &v)
            } else {
                ok_json(&v)
            }
        }
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

// =========================================================================
// model / settings / cmd
// =========================================================================

async fn post_model(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let model = {
        let value = body_str(&data, "model_id");
        if value.is_empty() {
            body_str(&data, "model")
        } else {
            value
        }
    };
    if model.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "model is required"}),
        );
    }
    let chat_id = match active_chat(&state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    if data.get("chat_id").and_then(Value::as_str).is_some_and(|expected| expected != chat_id) {
        return history_mutation_error(gml_persistence::StoreError::HistoryChanged { chat_id });
    }
    let current_binding = match with_chat(&state, chat_id.clone(), |rt| {
        rt.session.model_binding().clone()
    })
    .await
    {
        Ok(binding) => binding,
        Err(response) => return response,
    };
    let requested_connector = body_str(&data, "connector_id");
    if !requested_connector.is_empty()
        && requested_connector != current_binding.connector_id().as_str()
    {
        return json_response(
            StatusCode::CONFLICT,
            &json!({
                "ok": false,
                "error": "connector is fixed for this chat; create a new chat to change it",
            }),
        );
    }
    let next_binding = match current_binding.with_model(&model) {
        Ok(binding) => binding,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error.to_string()}),
            )
        }
    };
    let speed = match data.get("game_speed").map(|value| {
        serde_json::from_value::<gml_llm::GameSpeed>(value.clone())
    }).transpose() {
        Ok(speed) => speed,
        Err(_) => return json_response(StatusCode::BAD_REQUEST,
            &json!({"ok":false, "error":"unknown game speed"})),
    };
    if speed.is_some() && current_binding != next_binding {
        return json_response(StatusCode::CONFLICT,
            &json!({"ok":false, "error":"the active model changed"}));
    }
    if speed != Some(gml_llm::GameSpeed::Standard) {
        let descriptor = match validate_binding_for_use(&state, &next_binding).await {
            Ok(descriptor) => descriptor,
            Err(error) => return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            ),
        };
        if let Some(speed) = speed {
            if !descriptor.is_some_and(|model| model.supported_speeds.contains(&speed)) {
                return json_response(StatusCode::BAD_REQUEST,
                    &json!({"ok":false, "error":"game speed unavailable for this model", "code":"game_speed_unavailable"}));
            }
        }
    }
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    let app = state.clone();
    let model2 = next_binding.model_id().to_string();
    let connector_id = next_binding.connector_id().clone();
    match with_chat_saved(&state, chat_id, move |rt| {
        if rt.session.model_binding().connector_id() != &connector_id {
            return Err(
                "connector binding changed while the model update was being validated".to_string(),
            );
        }
        if speed.is_some() && rt.session.model_binding() != &current_binding {
            return Err("the active model changed".to_owned());
        }
        ensure_client(rt, &app);
        rt.session.set_model_for_all_clients(&model2);
        app.store.refresh_model_window(&mut rt.session);
        if let Some(speed) = speed {
            rt.session.set_game_speed(speed);
        }
        // reconcile_for_model best-effort (model meta lookup omitted for the
        // sync path — settings reconcile uses None which is a safe no-op clamp).
        let _ = settings.reconcile_for_model(None);
        Ok(payload::state(rt, &cfg, &settings))
    })
    .await
    {
        Ok(Ok(state_payload)) => ok_json(&json!({"ok": true, "state": state_payload})),
        Ok(Err(error)) => {
            json_response(StatusCode::CONFLICT, &json!({"ok": false, "error": error}))
        }
        Err(resp) => resp,
    }
}

async fn post_settings(
    State(state): State<AppState>,
    peer: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let data = parse_body(&body);
    // Python: runtime_settings.update(data["settings"] if "settings" in data else data).
    let update = match data.get("settings") {
        Some(Value::Object(m)) => Some(m.clone()),
        Some(_) => Some(Map::new()),
        None => Some(data.clone()),
    };
    if let Some(value) = update
        .as_ref()
        .and_then(|patch| patch.get("image_prompt_binding"))
    {
        if let Err(error) = visuals::prompt_model::validate_setting(&state, value).await {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    }
    if let Some(patch) = &update {
        if let Some(value) = patch.get("gm_context_tokens") {
            if !value.as_i64().is_some_and(|n| gml_config::GM_CONTEXT_PRESETS.contains(&n)) {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok":false,"code":"invalid_context_budget","error":"Choose a supported GM context size."}),
                );
            }
        }
        if let Some(value) = patch.get("loot_binding").filter(|v| !v.is_null()) {
            let Ok(binding) = serde_json::from_value::<ModelBinding>(value.clone()) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok":false,"error":"Invalid loot binding"}),
                );
            };
            if let Err(why) = validate_binding_for_use(&state, &binding).await {
                return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false,"error":why}));
            }
        }
        if patch.contains_key("voicestudio_runtime")
            && !voice_studio::local_editor(peer.map(|axum::Extension(info)| info.0), &headers)
        {
            return json_response(StatusCode::FORBIDDEN, &json!({"ok":false, "code":"local_only"}));
        }
        if let Err(message) = rag_api::validate(&state.settings, patch)
            .and_then(|_| role_tts::validate(&state, patch))
        {
            return json_response(StatusCode::BAD_REQUEST, &json!({"ok":false, "error":message}));
        }
    }
    let local_rag_before = state.settings.local_rag_enabled();
    let tts_was_enabled = state.settings.local_tts_enabled(None) && local_tts_available(&state);
    let local_image_was_enabled = local_image_generation_enabled(&state, None);
    let images_were_enabled = image_generation_enabled(&state);
    let studio_changed = update.as_ref().is_some_and(|p| {
        p.contains_key("voicestudio_runtime")
            || p.contains_key("voicestudio_model")
            || p.contains_key("tts_provider")
    });
    let result = voice_studio::narrator::update(&state, update.unwrap_or_default()).await;
    let settings_map = match result {
        Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
            return json_response(StatusCode::CONFLICT, &json!({"ok":false, "code":"voice_changed"}));
        }
        Ok(saved) => saved,
        Err(error) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("Could not save settings: {error}")}),
            )
        }
    };
    if let Some(sidecar) = &state.sidecar {
        sidecar.set_comfy_target((&settings_map).into());
    }
    let tts_now_enabled =
        state.settings.local_tts_enabled(Some(&settings_map)) && local_tts_available(&state);
    if studio_changed
        || !voice_studio::selected(&settings_map)
        || !state.settings.tts_enabled(Some(&settings_map))
    {
        state.voice_studio.unload().await;
    }
    let local_image_now_enabled = local_image_generation_enabled(&state, Some(&settings_map));
    if !images_were_enabled && image_generation_enabled(&state) {
        state.resume_bestiary_illustrations();
    }
    if tts_was_enabled != tts_now_enabled
        || local_image_was_enabled != local_image_now_enabled
        || local_rag_before != state.settings.local_rag_enabled()
    {
        restart_sidecar_in_background(
            &state,
            tts_now_enabled,
            local_image_now_enabled,
            !local_image_was_enabled && local_image_now_enabled,
        );
    }
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    match with_active(&state, move |rt| payload::state(rt, &cfg, &settings)).await {
        Ok(state_payload) => ok_json(&json!({
            "ok": true,
            "settings": settings_map,
            "settings_options": state.settings.options(),
            "state": state_payload,
        })),
        Err(resp) => resp,
    }
}

async fn post_cmd(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let content_locale = response_content_locale(&state);
    let cmd = body_str(&data, "cmd");
    let arg = body_str(&data, "arg");
    let cfg = state.config.clone();
    let settings = state.settings.clone();

    let mode = match package_rules::request(&state, &data) {
        Ok(mode) => mode,
        Err(response) => return response,
    };
    if cmd == "new" && !arg.is_empty() {
        // Create a new seeded chat (mirrors /chats with brief).
        let scope = chat_scope_id();
        let store = state.store.clone();
        let binding = active_model_binding(&state);
        let (client, client_factory, binding) = match store.clients_for_binding(&binding) {
            Ok(bundle) => bundle,
            Err(error) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    &json!({"ok": false, "error": error.to_string()}),
                )
            }
        };
        let world_id = body_str(&data, "world_id");
        let session = match atlas::brief::build(
            &state, client.as_ref(), &arg, mode, content_locale, &world_id, None,
        ).await {
            Ok((mut world, seed, atlas)) => {
                if let Err(error) = package_rules::start_campaign(&state, mode, &mut world, &seed, None) {
                    return package_rules::bad(error);
                }
                if let Err(error) = package_rules::install_story_atlas(&mut world, atlas, &seed) {
                    return package_rules::bad(error);
                }
                build_session(client, world, &client_factory, &cfg, binding.clone())
            }
            Err(error) => return package_rules::bad(error),
        };
        let arg2 = arg.clone();
        let res = tokio::task::spawn_blocking(move || {
            let chat_id = store.create_chat_with_binding(
                &scope,
                Some(session),
                None,
                0,
                Some(&arg2),
                None,
                true,
                Some(binding),
            )?;
            let mut out = Map::new();
            store.with_runtime(&scope, &chat_id, |rt| {
                out.insert("ok".to_string(), Value::Bool(true));
                out.insert("chat".to_string(), payload::chat_response(rt, true));
                out.insert("state".to_string(), payload::state(rt, &cfg, &settings));
            })?;
            Ok::<Value, gml_persistence::StoreError>(Value::Object(out))
        })
        .await;
        return join_json(res);
    }

    // reset / constraint / event — mutate the active chat in place.
    let app = state.clone();
    let cmd2 = cmd.clone();
    let arg2 = arg.clone();
    let chat_id = match active_chat(&state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let result = with_chat_saved(
        &state,
        chat_id.clone(),
        move |rt| -> Result<Value, (StatusCode, String)> {
            match cmd2.as_str() {
                "reset" => {
                    let session = &mut rt.session;
                    let binding = session.model_binding().clone();
                    let bound_story = session.world.story_ref.is_some() && session.world.world_ref.is_some();
                    let world = if session.world.ruleset() != Ruleset::DndLegacy || !session.world.creatures.is_empty() || bound_story {
                        campaign_restart::restart(&app, &session.world)
                            .map_err(|error| (StatusCode::BAD_REQUEST, error))?
                    } else {
                        let story_id = session.world.story_id.clone();
                        // Route reset through the INJECTED story store (the single live
                        // store) — there is no global store to fall back to.
                        let store = app.story_store.lock().expect("story store lock poisoned");
                        if !store.story_ids().contains(&story_id) {
                            let label = if story_id.is_empty() {
                                "unknown".to_string()
                            } else {
                                story_id
                            };
                            return Err((
                                StatusCode::BAD_REQUEST,
                                format!("cannot reset non-catalog story: {label}"),
                            ));
                        }
                        let locale = session.world.world_canon.content_locale;
                        let seed = store
                            .seed_for_locale(&story_id, locale)
                            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
                        drop(store);
                        let mut world = World::from_seed_for_locale(&seed, locale);
                        if let Some(atlas) = session.world.world_canon.atlas.clone() {
                            package_rules::install_story_atlas(&mut world, atlas, &seed)
                                .map_err(|error| (StatusCode::BAD_REQUEST, error))?;
                        }
                        world
                    };
                    let factory = session.npc_client_factory.clone();
                    let client = factory();
                    client.set_model(binding.model_id());
                    let mut new_session =
                        Session::with_world_binding(client, world, factory, binding);
                    new_session.compaction = CompactionThresholds::from_config(&app.config);
                    rt.session = new_session;
                    rt.transcript.clear();
                    rt.turn_count = 0;
                }
                "constraint" if !arg2.is_empty() => {
                    rt.session.world.scene.constraints.push(arg2.clone());
                    rt.session.world.constraints.push(arg2.clone());
                }
                "event" if !arg2.is_empty() => {
                    rt.session.world.hidden_events.push(arg2.clone());
                }
                _ => {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        format!("unknown or incomplete command: {cmd2}"),
                    ));
                }
            }
            Ok(payload::state(rt, &app.config, &app.settings))
        },
    )
    .await;

    match result {
        Ok(Ok(state_payload)) => ok_json(&json!({"ok": true, "state": state_payload})),
        Ok(Err((code, msg))) => json_response(code, &json!({"ok": false, "error": msg})),
        Err(resp) => resp,
    }
}

// =========================================================================
// /turn (SSE)
// =========================================================================

const MAX_TURN_REQUEST_ID_BYTES: usize = 128;
const LEGACY_MODEL_ERROR_PREFIX: &str = "Ошибка вызова модели:";
const LEGACY_RESUME_REJECTED: &str = "The saved turn cannot be retried safely. Send a new action.";

#[derive(Clone, Debug)]
struct TurnDone {
    ok: bool,
    cancelled: bool,
    retryable: bool,
    replayed: bool,
    request_id: String,
    chat_id: Option<String>,
    turn: Option<i64>,
    rewindable: bool,
}

impl TurnDone {
    fn completed(
        request_id: String,
        chat_id: String,
        replayed: bool,
        turn: i64,
        rewindable: bool,
    ) -> Self {
        Self {
            ok: true,
            cancelled: false,
            retryable: false,
            replayed,
            request_id,
            chat_id: Some(chat_id),
            turn: Some(turn),
            rewindable,
        }
    }

    fn failed(request_id: String, retryable: bool) -> Self {
        Self {
            ok: false,
            cancelled: false,
            retryable,
            replayed: false,
            request_id,
            chat_id: None,
            turn: None,
            rewindable: false,
        }
    }

    fn cancelled(request_id: String) -> Self {
        Self {
            ok: false,
            cancelled: true,
            retryable: false,
            replayed: false,
            request_id,
            chat_id: None,
            turn: None,
            rewindable: false,
        }
    }

    fn as_value(&self, fallback_chat_id: &str) -> Value {
        json!({
            "kind": "done",
            "ok": self.ok,
            "cancelled": self.cancelled,
            "retryable": self.retryable,
            "replayed": self.replayed,
            "request_id": self.request_id,
            "chat_id": self.chat_id.as_deref().unwrap_or(fallback_chat_id),
            "turn": self.turn,
            "rewindable": self.rewindable,
        })
    }
}

/// Aborts a spawned task when the owner future is dropped.
///
/// Tokio detaches a task when its [`tokio::task::JoinHandle`] is dropped. A
/// streamed turn must do the opposite: dropping the HTTP body (for example,
/// after the browser aborts `fetch`) cancels both the server turn and the
/// orchestrator task it spawned.
struct AbortTaskOnDrop(tokio::task::AbortHandle);

impl AbortTaskOnDrop {
    fn new<T>(handle: &tokio::task::JoinHandle<T>) -> Self {
        Self(handle.abort_handle())
    }
}

impl Drop for AbortTaskOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SavedTurnRequest {
    NotFound,
    SameText(i64),
    DifferentText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TurnHistoryMutation {
    Edit { turn: i64 },
    Branch { turn: i64, title: Option<String> },
}

struct TurnExecutionRequest {
    movement_mode: String,
    scope: String,
    chat_id: String,
    text: String,
    request_id: String,
    legacy_resume: bool,
    history: Option<TurnHistoryMutation>,
}

impl TurnHistoryMutation {
    fn into_persistence(self) -> (i64, HistoryTurnKind) {
        match self {
            Self::Edit { turn } => (turn, HistoryTurnKind::Edit),
            Self::Branch { turn, title } => (turn, HistoryTurnKind::Branch { title }),
        }
    }

    fn matches_receipt(
        &self,
        kind: HistoryTurnReceiptKind,
        source_turn: i64,
        player_text: &str,
        expected_text: &str,
    ) -> bool {
        let same_operation = matches!(
            (self, kind),
            (Self::Edit { .. }, HistoryTurnReceiptKind::Edit)
                | (Self::Branch { .. }, HistoryTurnReceiptKind::Branch)
        );
        let requested_turn = match self {
            Self::Edit { turn } | Self::Branch { turn, .. } => *turn,
        };
        same_operation && requested_turn == source_turn && player_text == expected_text
    }
}

fn resolve_turn_history(
    data: &Map<String, Value>,
) -> Result<Option<TurnHistoryMutation>, &'static str> {
    let history = match data.get("history") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(history)) => history,
        Some(_) => return Err("history must be an object"),
    };
    let kind = history
        .get("kind")
        .and_then(Value::as_str)
        .ok_or("history.kind must be edit or branch")?;
    let turn = history
        .get("turn")
        .and_then(Value::as_i64)
        .filter(|turn| *turn > 0)
        .ok_or("history.turn must be a positive integer")?;
    let title = match history.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(title)) => {
            let title = title.trim();
            (!title.is_empty()).then(|| title.to_string())
        }
        Some(_) => return Err("history.title must be a string"),
    };
    match kind {
        "edit" if title.is_none() => Ok(Some(TurnHistoryMutation::Edit { turn })),
        "edit" => Err("history.title is only valid for a branch"),
        "branch" => Ok(Some(TurnHistoryMutation::Branch { turn, title })),
        _ => Err("history.kind must be edit or branch"),
    }
}

fn resolve_turn_request_id(data: &Map<String, Value>) -> Result<String, &'static str> {
    match data.get("request_id") {
        None | Some(Value::Null) => Ok(uuid::Uuid::new_v4().to_string()),
        Some(Value::String(value)) if value.trim().is_empty() => {
            Ok(uuid::Uuid::new_v4().to_string())
        }
        Some(Value::String(value)) => validate_turn_request_id(value),
        Some(_) => Err("request_id must be a string"),
    }
}

fn validate_turn_request_id(request_id: &str) -> Result<String, &'static str> {
    let request_id = request_id.trim();
    if request_id.is_empty() {
        return Err("request_id is required");
    }
    if request_id.len() > MAX_TURN_REQUEST_ID_BYTES || request_id.chars().any(char::is_control) {
        return Err("request_id is invalid");
    }
    Ok(request_id.to_string())
}

fn explicit_turn_chat_id(data: &Map<String, Value>) -> Result<Option<String>, &'static str> {
    match data.get("chat_id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => {
            Ok(Some(value.trim().to_string()))
        }
        Some(Value::String(_)) => Err("chat_id must not be empty"),
        Some(_) => Err("chat_id must be a string"),
    }
}

async fn resolve_owned_turn_chat(
    state: &AppState,
    scope: &str,
    explicit_chat_id: Option<String>,
) -> Result<String, Response> {
    let Some(chat_id) = explicit_chat_id else {
        return active_chat(state);
    };

    let store = state.store.clone();
    let owned_scope = scope.to_string();
    let checked_chat_id = chat_id.clone();
    match tokio::task::spawn_blocking(move || store.chat_exists(&owned_scope, &checked_chat_id))
        .await
    {
        Ok(Ok(true)) => Ok(chat_id),
        Ok(Ok(false)) => Err(json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "code": "chat_not_found", "error": "chat not found"}),
        )),
        Ok(Err(error)) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": error.to_string()}),
        )),
        Err(error) => Err(json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("chat ownership task failed: {error}")}),
        )),
    }
}

fn resolve_legacy_resume(data: &Map<String, Value>) -> Result<bool, &'static str> {
    match data.get("legacy_resume") {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err("legacy_resume must be a boolean"),
    }
}

fn turn_input_hash(input: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(input.as_bytes()))
}

fn saved_turn_request(
    transcript: &[Value],
    request_id: &str,
    current_text: &str,
) -> SavedTurnRequest {
    let mut seen = false;
    for row in transcript.iter().rev() {
        if row.get("request_id").and_then(Value::as_str) != Some(request_id) {
            continue;
        }
        seen = true;
        let event = match row.get("event") {
            Some(Value::Object(event)) => event,
            _ => continue,
        };
        if event.get("kind").and_then(Value::as_str) != Some("player") {
            continue;
        }
        let same_text = match row.get("request_hash").and_then(Value::as_str) {
            Some(hash) => turn_input_hash(current_text) == hash,
            None => event.get("data").and_then(Value::as_str) == Some(current_text),
        };
        return if same_text {
            SavedTurnRequest::SameText(row.get("turn").and_then(Value::as_i64).unwrap_or(0))
        } else {
            SavedTurnRequest::DifferentText
        };
    }
    if seen {
        // A successfully saved request always contains its player echo. Refuse
        // to execute an ambiguous/corrupt receipt rather than risk duplication.
        SavedTurnRequest::DifferentText
    } else {
        SavedTurnRequest::NotFound
    }
}

fn committed_turn_for_request(transcript: &[Value], request_id: &str) -> Option<i64> {
    transcript.iter().rev().find_map(|row| {
        if row.get("request_id").and_then(Value::as_str) != Some(request_id)
            || row
                .get("event")
                .and_then(Value::as_object)
                .and_then(|event| event.get("kind"))
                .and_then(Value::as_str)
                != Some("player")
        {
            return None;
        }
        row.get("turn").and_then(Value::as_i64)
    })
}

fn committed_history_runtime(
    store: &DialogStore,
    scope: &str,
    request_id: &str,
    receipt: &gml_persistence::HistoryTurnReceipt,
) -> Result<DialogRuntime, gml_persistence::StoreError> {
    let runtime = store.load_chat(scope, &receipt.destination_chat_id)?;
    if committed_turn_for_request(&runtime.transcript, request_id) != Some(receipt.source_turn) {
        return Err(gml_persistence::StoreError::HistoryChanged {
            chat_id: runtime.chat_id,
        });
    }
    Ok(runtime)
}

fn send_turn_error(control: &TurnControl, message: String) {
    control.publish(gml_types::Event::new(
        "error",
        Some("GM".to_string()),
        Value::String(message),
        None,
    ));
}

#[derive(Debug)]
struct LegacyResumeCheckpoint {
    player_row_index: usize,
    player_event_index: usize,
    turn_no: i64,
    meta_total: Value,
}

fn transcript_event(row: &Value) -> Option<&Map<String, Value>> {
    row.get("event")?.as_object()
}

fn event_has_kind_and_agent(event: &Map<String, Value>, kind: &str, agent: &str) -> bool {
    event.get("kind").and_then(Value::as_str) == Some(kind)
        && event.get("agent").and_then(Value::as_str) == Some(agent)
}

fn is_zero_number(data: &Map<String, Value>, key: &str) -> bool {
    data.get(key).and_then(Value::as_f64) == Some(0.0)
}

/// Recognize the one legacy failure shape that is safe to continue in place.
///
/// Older servers persisted the player prelude before a model connection error.
/// Retrying that text as a new turn duplicates durable world state, so this path
/// is deliberately fail-closed: any extra event or mutated per-turn state makes
/// the caller start a new action instead.
fn legacy_resume_checkpoint(rt: &DialogRuntime, text: &str) -> Option<LegacyResumeCheckpoint> {
    let player_row_index = rt.transcript.len().checked_sub(3)?;
    let player_row = rt.transcript.get(player_row_index)?;
    let error_row = rt.transcript.get(player_row_index + 1)?;
    let meta_row = rt.transcript.get(player_row_index + 2)?;

    if [player_row, error_row, meta_row]
        .iter()
        .any(|row| row.get("request_id").is_some())
    {
        return None;
    }

    let turn_no = player_row.get("turn")?.as_i64()?;
    if turn_no <= 0
        || error_row.get("turn").and_then(Value::as_i64) != Some(turn_no)
        || meta_row.get("turn").and_then(Value::as_i64) != Some(turn_no)
        || rt.turn_count != turn_no
        || rt.session.turn != turn_no
    {
        return None;
    }

    let rows_for_turn = rt
        .transcript
        .iter()
        .filter(|row| row.get("turn").and_then(Value::as_i64) == Some(turn_no))
        .count();
    if rows_for_turn != 3 {
        return None;
    }

    let player_event = transcript_event(player_row)?;
    if !event_has_kind_and_agent(player_event, "player", "Игрок")
        || player_event.get("data").and_then(Value::as_str) != Some(text)
    {
        return None;
    }

    let error_event = transcript_event(error_row)?;
    if !event_has_kind_and_agent(error_event, "error", "ГМ")
        || !error_event
            .get("data")
            .and_then(Value::as_str)
            .is_some_and(|message| message.starts_with(LEGACY_MODEL_ERROR_PREFIX))
    {
        return None;
    }

    let meta_event = transcript_event(meta_row)?;
    if meta_event.get("kind").and_then(Value::as_str) != Some("meta_total") {
        return None;
    }
    let meta_total = meta_event.get("data")?.as_object()?;
    if !meta_total
        .get("calls")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
        || ["in", "out", "cached", "tokens", "peak_context"]
            .iter()
            .any(|key| !is_zero_number(meta_total, key))
        || meta_total.get("run") != Some(&Value::Object(rt.session.run_usage.clone()))
    {
        return None;
    }

    if !rt.session.pending.is_empty()
        || !rt.session.turn_time_advances.is_empty()
        || rt.session.last_player_action != text
        || rt.session.gm_messages.last() != Some(&gml_agents::gm_user_message(text))
    {
        return None;
    }

    let mut matching_player_events = rt.session.events.iter().enumerate().filter(|(_, event)| {
        event.turn == turn_no
            && event.actor == "player"
            && event.kind == "speech"
            && event.speech == text
    });
    let player_event_index = matching_player_events.next()?.0;
    if matching_player_events.next().is_some() {
        return None;
    }

    Some(LegacyResumeCheckpoint {
        player_row_index,
        player_event_index,
        turn_no,
        meta_total: Value::Object(meta_total.clone()),
    })
}

pub(crate) fn scene_visual_key(scene: &gml_world::SceneState) -> Option<String> {
    [
        scene.location_id.as_str(),
        scene.scene_id.as_str(),
        scene.title.as_str(),
    ]
    .into_iter()
    .map(str::trim)
    .find(|value| !value.is_empty())
    .map(str::to_string)
}

pub(crate) fn safe_dialog_visual_url(url: &str) -> Option<String> {
    sidecar_image_path(url).or_else(|| character_asset_url(url))
}

fn decorate_scene_data_with_visual(data: &mut Value, visual_assets: &DialogVisualAssets) {
    let Some(scene) = data.as_object_mut() else {
        return;
    };
    let Some(url) = visuals::moment::background(scene, visual_assets) else {
        return;
    };
    if let Some(moment) =
        visuals::moment::displayed(scene, visual_assets, &url).and_then(safe_dialog_visual_url)
    {
        scene.insert("base_image_url".into(), Value::String(url));
        scene.insert("image_url".into(), Value::String(moment));
    } else {
        scene.remove("base_image_url");
        scene.insert("image_url".into(), Value::String(url));
    }
}

/// Add already-generated visual assets to the exact player-state projection
/// used by both `GET /state` and transient per-tool synchronization.
pub(crate) fn decorate_player_state_visuals(state: &mut Value, visual_assets: &DialogVisualAssets) {
    let Some(state) = state.as_object_mut() else {
        return;
    };

    if let Some(scene) = state.get_mut("scene") {
        decorate_scene_data_with_visual(scene, visual_assets);
    }

    let attach = |card: &mut Map<String, Value>, asset: &DialogVisualAsset| {
        if let Some(url) = safe_dialog_visual_url(&asset.url) {
            card.insert("portrait_url".into(), Value::from(url));
        }
        if asset.has_neutral_base() {
            if let Some(url) = safe_dialog_visual_url(&asset.base) {
                card.insert("portrait_reference_url".into(), Value::from(url));
            }
        }
    };
    if let (Some(player), Some(asset)) = (
        state
            .get_mut("player_character")
            .and_then(Value::as_object_mut),
        visual_assets.characters.get(PLAYER_VISUAL_ID),
    ) {
        attach(player, asset);
    }
    if let Some(npcs) = state.get_mut("npcs").and_then(Value::as_array_mut) {
        for npc in npcs.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(asset) = npc
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| visual_assets.characters.get(id))
            {
                attach(npc, asset);
            }
        }
    }

    let Some(nodes) = state
        .get_mut("location_graph")
        .and_then(|graph| graph.get_mut("nodes"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for node in nodes {
        let Some(node) = node.as_object_mut() else {
            continue;
        };
        let url = ["id", "name"]
            .into_iter()
            .filter_map(|field| node.get(field).and_then(Value::as_str))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .find_map(|key| visual_assets.locations.get(key))
            .and_then(|asset| safe_dialog_visual_url(&asset.url))
            .or_else(|| {
                node.get("scene")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|scene| {
                        ["location_id", "scene_id", "title"]
                            .into_iter()
                            .filter_map(|field| scene.get(field).and_then(Value::as_str))
                    })
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .find_map(|key| visual_assets.locations.get(key))
                    .and_then(|asset| safe_dialog_visual_url(&asset.url))
            });
        let Some(url) = url else {
            continue;
        };
        node.insert("image_url".to_string(), Value::String(url.clone()));
        if let Some(scene) = node.get_mut("scene").and_then(Value::as_object_mut) {
            scene.insert("image_url".to_string(), Value::String(url));
        }
    }
}

fn decorate_scene_event_with_visual(
    event: &mut gml_types::Event,
    visual_assets: &DialogVisualAssets,
) {
    if event.kind == gml_types::event_kind::SCENE_UPDATE {
        decorate_scene_data_with_visual(&mut event.data, visual_assets);
    } else if event.kind == gml_types::event_kind::STATE_SYNC {
        if let Some(state) = event.data.get_mut("state") {
            decorate_player_state_visuals(state, visual_assets);
        }
    }
}

fn is_transient_turn_event(event: &gml_types::Event) -> bool {
    matches!(event.kind.as_str(), gml_types::event_kind::STATE_SYNC | "compact_progress")
}

fn decorate_turn_scene_visuals(runtime: &mut DialogRuntime, turn_no: i64) {
    let visual_assets = &runtime.visual_assets;
    for row in &mut runtime.transcript {
        if row.get("turn").and_then(Value::as_i64) != Some(turn_no) {
            continue;
        }
        let Some(event) = row.get_mut("event").and_then(Value::as_object_mut) else {
            continue;
        };
        if event.get("kind").and_then(Value::as_str) != Some(gml_types::event_kind::SCENE_UPDATE) {
            continue;
        }
        if let Some(data) = event.get_mut("data") {
            decorate_scene_data_with_visual(data, visual_assets);
        }
    }
}

fn bounded_visual_prompt(prompt: String) -> String {
    const MAX_PROMPT_CHARS: usize = 1_000;
    const TAIL_CHARS: usize = 260;
    const SEPARATOR: &str = " ... ";
    let chars: Vec<char> = prompt.chars().collect();
    if chars.len() <= MAX_PROMPT_CHARS {
        prompt
    } else {
        let head_chars = MAX_PROMPT_CHARS - TAIL_CHARS - SEPARATOR.chars().count();
        let mut bounded = String::with_capacity(MAX_PROMPT_CHARS);
        bounded.extend(chars[..head_chars].iter().copied());
        bounded.push_str(SEPARATOR);
        bounded.extend(chars[chars.len() - TAIL_CHARS..].iter().copied());
        bounded
    }
}

fn dialog_visual_asset(value: &Value) -> Result<DialogVisualAsset, String> {
    let image = value
        .get("images")
        .and_then(Value::as_array)
        .and_then(|images| images.first())
        .ok_or_else(|| "image generation returned no saved image".to_string())?;
    let url = image
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| "image generation returned no saved image URL".to_string())?;
    let url = safe_dialog_visual_url(url)
        .ok_or_else(|| "image generation returned an unsafe saved image URL".to_string())?;
    Ok(DialogVisualAsset {
        url,
        provider: value
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        model: value
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        style: value
            .get("style")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ..Default::default()
    })
}

async fn execute_turn(
    state: AppState,
    request: TurnExecutionRequest,
    control: Arc<TurnControl>,
) -> TurnDone {
    let TurnExecutionRequest {
        movement_mode,
        scope,
        chat_id,
        text,
        request_id,
        legacy_resume,
        history,
    } = request;
    control.set_commit_target(&chat_id);
    let lock = state.chat_lock(&chat_id);
    let _guard = lock.lock().await;

    if control.cancellation_requested() {
        return TurnDone::cancelled(request_id);
    }

    // The database row is the pre-turn checkpoint. The owned runtime below is
    // staged until both orchestration and persistence succeed.
    let history_request_id = request_id.clone();
    let history_text = text.clone();
    let loaded = {
        let store = state.store.clone();
        let scope = scope.clone();
        let chat_id = chat_id.clone();
        tokio::task::spawn_blocking(move || match history {
            Some(history) => {
                if let Some(receipt) =
                    store.history_turn_receipt(&scope, &chat_id, &history_request_id)?
                {
                    if !history.matches_receipt(
                        receipt.kind,
                        receipt.source_turn,
                        &receipt.player_text,
                        &history_text,
                    ) {
                        return Err(gml_persistence::StoreError::Other(
                            "request_id has already been used for another history turn".to_string(),
                        ));
                    }
                    let destination =
                        committed_history_runtime(&store, &scope, &history_request_id, &receipt)?;
                    return Ok((destination, None, history_text, None));
                }
                let source = store.load_chat(&scope, &chat_id)?;
                if committed_turn_for_request(&source.transcript, &history_request_id).is_some() {
                    return Err(gml_persistence::StoreError::Other(
                        "request_id has already been used for another turn".to_string(),
                    ));
                }
                let (turn, kind) = history.into_persistence();
                let prepared = store.prepare_history_turn(&scope, &chat_id, turn, kind)?;
                let keep_selection = (prepared.source_player_text.starts_with("/quest ")
                    || prepared.source_player_text.starts_with("/atlas "))
                    && source.transcript.iter().any(|row| {
                        row["turn"].as_i64() == Some(turn)
                            && row["event"]["kind"] == "player"
                            && row["event"]["data"].as_str() == Some(history_text.as_str())
                    });
                let execution_text = if keep_selection {
                    prepared.source_player_text
                } else {
                    history_text
                };
                Ok((prepared.runtime, Some(prepared.commit), execution_text, None))
            }
            None => {
                if let Some(receipt) =
                    store.history_turn_receipt(&scope, &chat_id, &history_request_id)?
                {
                    if receipt.kind == HistoryTurnReceiptKind::Chapter
                        && receipt.player_text == history_text
                        && !legacy_resume
                    {
                        let destination = committed_history_runtime(
                            &store,
                            &scope,
                            &history_request_id,
                            &receipt,
                        )?;
                        return Ok((destination, None, history_text, None));
                    }
                    return Err(gml_persistence::StoreError::Other(
                        "request_id has already been used for a history turn".to_string(),
                    ));
                }
                store
                    .load_chapter_source(&scope, &chat_id)
                    .map(|(runtime, source)| (runtime, None, history_text, Some(source)))
            }
        })
        .await
    };
    let (mut rt, prepared_history, turn_text, chapter_source) = match loaded {
        Ok(Ok(runtime)) => runtime,
        Ok(Err(error)) => {
            send_turn_error(&control, error.to_string());
            return TurnDone::failed(request_id, false);
        }
        Err(error) => {
            send_turn_error(&control, format!("turn load task failed: {error}"));
            return TurnDone::failed(request_id, true);
        }
    };
    match saved_turn_request(&rt.transcript, &request_id, &text) {
        SavedTurnRequest::SameText(turn) => {
            let rewindable = rt.rewindable_turns.contains(&turn);
            return TurnDone::completed(request_id, rt.chat_id, true, turn, rewindable);
        }
        SavedTurnRequest::DifferentText => {
            send_turn_error(
                &control,
                "request_id has already been used for another turn".to_string(),
            );
            return TurnDone::failed(request_id, false);
        }
        SavedTurnRequest::NotFound => {}
    }

    rt.session.set_context_budget(state.settings.gm_context_tokens(None));
    let chapter = if let Some(source) = chapter_source.filter(|_| !legacy_resume) {
        let result = chapters::automatic(&state, rt, source, &text, &control).await;
        if control.cancellation_requested() {
            return TurnDone::cancelled(request_id);
        }
        match result {
            Ok((runtime, commit)) => {
                rt = runtime;
                commit
            }
            Err(error) => {
                send_turn_error(&control, error);
                return TurnDone::failed(request_id, true);
            }
        }
    } else {
        None
    };
    let destination_chat_id = rt.chat_id.clone();
    control.set_commit_target(&destination_chat_id);

    // Capture before *any* turn mutation. The snapshot is written only in the
    // same transaction as a fully completed turn, so cancellation/failure never
    // creates a rewind point for state that was not committed.
    let turn_checkpoint = if legacy_resume {
        None
    } else {
        let next_turn = rt.turn_count.saturating_add(1);
        match TurnCheckpoint::capture(&rt, next_turn, request_id.clone(), turn_text.clone()) {
            Ok(checkpoint) => Some(checkpoint.with_submitted_text(&text)),
            Err(error) => {
                send_turn_error(&control, error.to_string());
                return TurnDone::failed(request_id, false);
            }
        }
    };

    if !legacy_resume {
        if !movement_mode.is_empty() && rt.session.world.movement_mode(&movement_mode).is_none() {
            send_turn_error(&control, "Movement mode unavailable".into());
            return TurnDone::failed(request_id, false);
        }
        rt.session.movement_mode = movement_mode;
    }
    let resume_checkpoint = if legacy_resume {
        let Some(checkpoint) = legacy_resume_checkpoint(&rt, &text) else {
            send_turn_error(&control, LEGACY_RESUME_REJECTED.to_string());
            return TurnDone::failed(request_id, false);
        };
        if !rt
            .session
            .remove_empty_failed_turn_usage(&checkpoint.meta_total)
        {
            send_turn_error(&control, LEGACY_RESUME_REJECTED.to_string());
            return TurnDone::failed(request_id, false);
        }

        // The strict recognizer proved these are the final error + meta rows.
        // Keep the original player echo as the durable idempotency receipt.
        rt.transcript.truncate(checkpoint.player_row_index + 1);
        let Some(player_row) = rt
            .transcript
            .get_mut(checkpoint.player_row_index)
            .and_then(Value::as_object_mut)
        else {
            send_turn_error(&control, LEGACY_RESUME_REJECTED.to_string());
            return TurnDone::failed(request_id, false);
        };
        player_row.insert("request_id".to_string(), json!(&request_id));
        Some(checkpoint)
    } else {
        None
    };

    ensure_client_owned(&mut rt, &state);
    visuals::dialog::adopt_all_looks(&mut rt);
    let (turn_no, player_event_index) = match resume_checkpoint.as_ref() {
        Some(checkpoint) => (checkpoint.turn_no, Some(checkpoint.player_event_index)),
        None => {
            rt.turn_count += 1;
            (rt.turn_count, None)
        }
    };

    // Forward events from the orchestrator into the SSE channel and stage them
    // for transcript persistence. Failed attempts are streamed but discarded.
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<gml_types::Event>();
    let settings = state.settings.clone();
    let fallback_factory = rt.session.npc_client_factory.clone();
    let fallback_binding = rt.session.model_binding().clone();
    let placeholder_locale = rt.session.world.world_canon.content_locale;
    let placeholder = placeholder_session(&fallback_factory, &fallback_binding, placeholder_locale);
    let mut session = std::mem::replace(&mut rt.session, placeholder);
    session.bestiary = Some(bestiary::portraits::author_catalog(&state, &fallback_binding));
    session.trophy_model = economy::model(&state, &fallback_binding);
    if !session.chapters.is_empty() {
        let store = state.store.clone();
        let guest = scope.clone();
        session.chapter_search = Some(Arc::new(move |sources, query| {
            store.chapter_snippets(&guest, sources, query).unwrap_or_default()
        }));
    }
    let art_store = state.store.clone();
    let art_scope = scope.clone();
    session.publish_encounter_art = Some(Arc::new(move |world| {
        art_store
            .remember_encounter_images(&art_scope, world)
            .map_err(|error| error.to_string())
    }));
    let progress_tx = ev_tx.clone();
    let turn_handle = tokio::spawn(gml_orchestrator::compact::with_progress(move |data| {
        let _ = progress_tx.send(gml_types::Event::new("compact_progress", None, data, None));
    }, async move {
        let outcome = match player_event_index {
            Some(player_event_index) => {
                resume_turn_into(
                    &mut session,
                    &settings,
                    &turn_text,
                    player_event_index,
                    ev_tx,
                )
                .await
            }
            None => run_turn_into(&mut session, &settings, &turn_text, ev_tx).await,
        };
        (session, outcome)
    }));
    control.attach_model_task(turn_handle.abort_handle());
    // If `execute_turn` is cancelled because its SSE response was dropped,
    // abort the nested orchestrator task instead of detaching it.
    let turn_abort = AbortTaskOnDrop::new(&turn_handle);

    let mut unexpected_player_event = false;
    while let Some(mut event) = ev_rx.recv().await {
        if legacy_resume && event.kind == "player" {
            // A resumed turn must never duplicate the already persisted echo.
            // Drain the task but suppress this invalid event and discard all
            // staged state below.
            unexpected_player_event = true;
            continue;
        }
        decorate_scene_event_with_visual(&mut event, &rt.visual_assets);
        if is_transient_turn_event(&event) {
            // This is a live rendering aid for staged state. The authoritative
            // world is persisted atomically only after the turn succeeds, so a
            // transient snapshot must never become durable transcript history.
            control.publish(event);
            continue;
        }
        let transcript_row = if event.kind == "player" {
            // One durable receipt per logical turn is enough for idempotency;
            // do not repeat the UUID on every token delta in the transcript.
            let mut row = json!({"turn": turn_no, "request_id": &request_id, "event": &event});
            if event.data.as_str() != Some(text.as_str()) {
                row["request_hash"] = json!(turn_input_hash(&text));
            }
            row
        } else {
            json!({"turn": turn_no, "event": &event})
        };
        rt.transcript.push(transcript_row);
        control.publish(event);
    }

    let (session, outcome) = match turn_handle.await {
        Ok(result) => result,
        Err(error) => {
            control.detach_model_task();
            if control.cancellation_requested() {
                return TurnDone::cancelled(request_id);
            }
            send_turn_error(&control, format!("turn task failed: {error}"));
            return TurnDone::failed(request_id, true);
        }
    };
    control.detach_model_task();
    drop(turn_abort);

    if control.cancellation_requested() {
        return TurnDone::cancelled(request_id);
    }

    if unexpected_player_event {
        send_turn_error(
            &control,
            "Internal turn recovery error: duplicate player event.".to_string(),
        );
        return TurnDone::failed(request_id, false);
    }

    if !outcome.is_completed() {
        // Drop the staged session and transcript. The last saved database row
        // remains the exact pre-turn state, so sending the same request is safe.
        return TurnDone::failed(request_id, outcome.retryable());
    }
    rt.session = session;
    rt.session.bestiary = None;
    rt.session.trophy_model = None;
    rt.session.chapter_search = None;
    rt.session.publish_encounter_art = None;
    visuals::moment::retain_current(&mut rt);

    let has_visual_work = visuals::deferred::stage(&state, &mut rt, &request_id);
    visuals::dialog::stamp_portraits(&mut rt, turn_no);
    decorate_turn_scene_visuals(&mut rt, turn_no);
    if control.cancellation_requested() {
        return TurnDone::cancelled(request_id);
    }

    let store = state.store.clone();
    let save_control = control.clone();
    match tokio::task::spawn_blocking(move || {
        save_control.commit(|| match (chapter, prepared_history, turn_checkpoint) {
            (Some(commit), _, checkpoint) => store.commit_chapter(rt, commit, checkpoint),
            (None, Some(prepared), Some(checkpoint)) => {
                store.commit_prepared_history_turn(rt, checkpoint, prepared)
            }
            (None, Some(_), None) => Err(gml_persistence::StoreError::Other(
                "history turns require a pre-turn checkpoint".to_string(),
            )),
            (None, None, Some(checkpoint)) => store.save_owned_with_checkpoint(rt, checkpoint),
            (None, None, None) => store.save_owned(rt),
        })
    })
    .await
    {
        Ok(Err(TurnCommitCancelled)) => TurnDone::cancelled(request_id),
        Ok(Ok(Ok(()))) => {
            if has_visual_work {
                visuals::deferred::schedule(&state, &destination_chat_id);
            }
            TurnDone::completed(
                request_id,
                destination_chat_id,
                false,
                turn_no,
                !legacy_resume,
            )
        }
        Ok(Ok(Err(error))) => {
            send_turn_error(&control, format!("Failed to save the turn: {error}"));
            TurnDone::failed(request_id, true)
        }
        Err(error) => {
            send_turn_error(&control, format!("turn save task failed: {error}"));
            TurnDone::failed(request_id, true)
        }
    }
}

async fn post_turn(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let text = body_str(&data, "text");
    let request_id = match resolve_turn_request_id(&data) {
        Ok(request_id) => request_id,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    let legacy_resume = match resolve_legacy_resume(&data) {
        Ok(legacy_resume) => legacy_resume,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    let history = match resolve_turn_history(&data) {
        Ok(history) => history,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    if legacy_resume && history.is_some() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "legacy_resume cannot mutate history"}),
        );
    }
    let explicit_chat_id = match explicit_turn_chat_id(&data) {
        Ok(chat_id) => chat_id,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    if history.is_some() && explicit_chat_id.is_none() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "history turns require chat_id"}),
        );
    }

    let scope = chat_scope_id();
    let chat_id = match resolve_owned_turn_chat(&state, &scope, explicit_chat_id).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let control_key = TurnRequestKey::new(&scope, &chat_id, &request_id);
    let fallback_chat_id = chat_id.clone();
    let movement_mode = body_str(&data, "movement_mode");
    let fingerprint = TurnFingerprint {
        movement_mode: movement_mode.clone(),
        text: text.clone(),
        legacy_resume,
        history: history.clone(),
    };
    let control = match state
        .turn_registry
        .register(control_key, fingerprint.clone())
    {
        TurnRegistration::New(control) => {
            // The server owns the turn: the model stream is consumed by a
            // detached task and every result is committed through the usual
            // fenced save, no matter what happens to this HTTP response.
            // Subscribers (below) only read the buffered feed.
            let driver_control = control.clone();
            let driver_request_id = request_id.clone();
            tokio::spawn(async move {
                // The nested spawn turns an execute_turn panic into a
                // JoinError instead of a feed that never terminates.
                let turn_handle = tokio::spawn(execute_turn(
                    state,
                    TurnExecutionRequest {
                        movement_mode,
                        scope,
                        chat_id,
                        text,
                        request_id: driver_request_id.clone(),
                        legacy_resume,
                        history,
                    },
                    driver_control.clone(),
                ));
                let done = match turn_handle.await {
                    Ok(done) => done,
                    Err(error) => {
                        send_turn_error(&driver_control, format!("turn task failed: {error}"));
                        TurnDone::failed(driver_request_id, true)
                    }
                };
                driver_control.finish(done);
            });
            control
        }
        TurnRegistration::InFlight(control) => {
            // Same request id may re-attach to the live feed, but only for the
            // exact same work; a different payload is a conflicting id reuse.
            if control.fingerprint() != &fingerprint {
                return json_response(
                    StatusCode::CONFLICT,
                    &json!({
                        "ok": false,
                        "code": "turn_in_progress",
                        "error": "this request id is already in progress with a different payload",
                    }),
                );
            }
            control
        }
        TurnRegistration::ChatDeleting => {
            return json_response(
                StatusCode::CONFLICT,
                &json!({
                    "ok": false,
                    "code": "chat_deleting",
                    "error": "this chat is being deleted",
                }),
            );
        }
    };

    turn_feed_response(control, request_id, fallback_chat_id)
}

/// Stream a turn's buffered feed as SSE: replay everything published so far,
/// tail live events, then send the single terminal `done` frame. Dropping the
/// response body only ends this subscription — the turn keeps running.
fn turn_feed_response(
    control: Arc<TurnControl>,
    request_id: String,
    fallback_chat_id: String,
) -> Response {
    const TURN_FEED_PING_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

    let stream = async_stream::stream! {
        let mut progress = control.subscribe();
        let mut cursor = 0usize;
        loop {
            let (events, terminal) = control.feed_snapshot(cursor);
            cursor += events.len();
            for event in events {
                let line = format!("data: {}\n\n", serde_json::to_string(&event).unwrap_or_default());
                yield Ok::<Bytes, std::io::Error>(Bytes::from(line));
            }
            if let Some(done) = terminal {
                let line = format!(
                    "data: {}\n\n",
                    serde_json::to_string(&done.as_value(&fallback_chat_id)).unwrap_or_default()
                );
                yield Ok(Bytes::from(line));
                break;
            }
            match tokio::time::timeout(TURN_FEED_PING_INTERVAL, progress.changed()).await {
                Ok(Ok(())) => {}
                // The progress sender lives inside `control`, which this
                // stream holds an Arc to, so `changed` cannot fail; keep the
                // subscriber alive regardless.
                Ok(Err(_)) => {
                    let done = TurnDone::failed(request_id.clone(), true);
                    let line = format!(
                        "data: {}\n\n",
                        serde_json::to_string(&done.as_value(&fallback_chat_id)).unwrap_or_default()
                    );
                    yield Ok(Bytes::from(line));
                    break;
                }
                // Comment frames keep idle proxies from dropping the stream
                // during long silent model calls; clients skip them.
                Err(_) => yield Ok(Bytes::from(": ping\n\n")),
            }
        }
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    let body = Body::from_stream(stream);
    (headers, body).into_response()
}

/// Re-attach to one logical turn: a live turn streams its buffered feed plus
/// the live tail; a committed turn answers with a single replayed `done`
/// frame; anything else is 404 `turn_not_running` (a failed or cancelled turn
/// left the pre-turn checkpoint as the only truth, so there is nothing to
/// stream).
async fn get_turn_stream(
    State(state): State<AppState>,
    AxPath(encoded_request_id): AxPath<String>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let decoded_request_id = urlencoding::decode(&encoded_request_id)
        .map(|value| value.into_owned())
        .unwrap_or(encoded_request_id);
    let request_id = match validate_turn_request_id(&decoded_request_id) {
        Ok(request_id) => request_id,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    let explicit_chat_id = params
        .get("chat_id")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let scope = chat_scope_id();
    let chat_id = match resolve_owned_turn_chat(&state, &scope, explicit_chat_id).await {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let key = TurnRequestKey::new(&scope, &chat_id, &request_id);
    if let Some(control) = state.turn_registry.get(&key).filter(|c| !c.is_finished()) {
        return turn_feed_response(control, request_id, chat_id);
    }

    // No live control: the turn either committed (durable receipt in the
    // transcript / history-receipt table) or vanished without persisting
    // anything. The lookup runs after the registry miss, so a commit that
    // raced the upgrade is already visible in SQLite.
    let store = state.store.clone();
    let lookup_scope = scope.clone();
    let lookup_chat_id = chat_id.clone();
    let lookup_request_id = request_id.clone();
    let committed = tokio::task::spawn_blocking(move || {
        let (runtime, turn) =
            match store.history_turn_receipt(&lookup_scope, &lookup_chat_id, &lookup_request_id)? {
                Some(receipt) => (
                    committed_history_runtime(&store, &lookup_scope, &lookup_request_id, &receipt)?,
                    Some(receipt.source_turn),
                ),
                None => {
                    let runtime = store.load_chat(&lookup_scope, &lookup_chat_id)?;
                    let turn = committed_turn_for_request(&runtime.transcript, &lookup_request_id);
                    (runtime, turn)
                }
            };
        Ok::<_, gml_persistence::StoreError>(turn.map(|turn| {
            (
                runtime.chat_id,
                turn,
                runtime.rewindable_turns.contains(&turn),
            )
        }))
    })
    .await;

    match committed {
        Ok(Ok(Some((destination_chat_id, turn, rewindable)))) => {
            let done = TurnDone::completed(
                request_id,
                destination_chat_id.clone(),
                true,
                turn,
                rewindable,
            );
            single_done_frame_response(&done, &destination_chat_id)
        }
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({
                "ok": false,
                "code": "turn_not_running",
                "error": "this turn request is not running and was not committed",
            }),
        ),
        Ok(Err(error)) => history_mutation_error(error),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("turn lookup task failed: {error}")}),
        ),
    }
}

/// One-frame SSE response for turns that already resolved durably.
fn single_done_frame_response(done: &TurnDone, fallback_chat_id: &str) -> Response {
    let line = format!(
        "data: {}\n\n",
        serde_json::to_string(&done.as_value(fallback_chat_id)).unwrap_or_default()
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    (headers, Body::from(line)).into_response()
}

/// Report the still-running turn of a chat, if any, so a reloaded client can
/// re-attach instead of double-sending.
async fn get_active_turn(
    State(state): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    let explicit_chat_id = params
        .get("chat_id")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let scope = chat_scope_id();
    let chat_id = match resolve_owned_turn_chat(&state, &scope, explicit_chat_id).await {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    // The fingerprint travels with the discovery response so a reloaded
    // client can re-attach AND, if the turn later fails, retry it faithfully
    // (same text, same history mutation) instead of degrading an edit/branch
    // into a plain turn.
    match state.turn_registry.active_for_chat(&scope, &chat_id) {
        Some((request_id, fingerprint)) => json_response(
            StatusCode::OK,
            &json!({
                "ok": true,
                "chat_id": chat_id,
                "request_id": request_id,
                "text": fingerprint.text,
                "legacy_resume": fingerprint.legacy_resume,
                "history": fingerprint.history.as_ref().map(turn_history_value),
            }),
        ),
        None => json_response(
            StatusCode::OK,
            &json!({"ok": true, "chat_id": chat_id, "request_id": Value::Null}),
        ),
    }
}

/// Wire shape of a history mutation, mirroring the `history` field accepted
/// by POST /turn so discovery responses round-trip into retries.
fn turn_history_value(history: &TurnHistoryMutation) -> Value {
    match history {
        TurnHistoryMutation::Edit { turn } => json!({"kind": "edit", "turn": turn}),
        TurnHistoryMutation::Branch { turn, title } => match title {
            Some(title) => json!({"kind": "branch", "turn": turn, "title": title}),
            None => json!({"kind": "branch", "turn": turn}),
        },
    }
}

/// Stop one logical turn and resolve the commit race before acknowledging it.
///
/// `status=cancelled` guarantees that this request id was not persisted and can
/// no longer be persisted by the in-flight task. `status=committed` means the
/// SQLite commit acquired the fence first; the response includes the canonical
/// chat bundle so the client can replace any optimistic rollback.
async fn post_cancel_turn(
    State(state): State<AppState>,
    AxPath(encoded_request_id): AxPath<String>,
    body: Bytes,
) -> Response {
    let decoded_request_id = urlencoding::decode(&encoded_request_id)
        .map(|value| value.into_owned())
        .unwrap_or(encoded_request_id);
    let request_id = match validate_turn_request_id(&decoded_request_id) {
        Ok(request_id) => request_id,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };
    let data = parse_body(&body);
    let explicit_chat_id = match explicit_turn_chat_id(&data) {
        Ok(chat_id) => chat_id,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &json!({"ok": false, "error": error}),
            );
        }
    };

    let scope = chat_scope_id();
    let chat_id = match resolve_owned_turn_chat(&state, &scope, explicit_chat_id).await {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let key = TurnRequestKey::new(&scope, &chat_id, &request_id);
    let control = state.turn_registry.get(&key);
    let was_in_flight = control.is_some();
    if let Some(control) = control.as_ref() {
        control.request_cancellation();
        let wait_control = control.clone();
        if let Err(error) =
            tokio::task::spawn_blocking(move || wait_control.wait_for_commit()).await
        {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("cancel fence task failed: {error}")}),
            );
        }
    }
    // Read after the fence: a branch sets its destination before attempting
    // the fenced commit, so a commit winner cannot race this snapshot.
    let commit_target = control.as_ref().and_then(|control| control.commit_target());

    let store = state.store.clone();
    let config = state.config.clone();
    let settings = state.settings.clone();
    let response_scope = scope.clone();
    let source_chat_id = chat_id.clone();
    let response_request_id = request_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut committed = match store.history_turn_receipt(
            &response_scope,
            &source_chat_id,
            &response_request_id,
        )? {
            Some(receipt) => {
                let runtime = committed_history_runtime(
                    &store,
                    &response_scope,
                    &response_request_id,
                    &receipt,
                )?;
                Some((runtime.chat_id, receipt.source_turn))
            }
            None => None,
        };
        if committed.is_none() {
            if let Some(target_chat_id) =
                commit_target.filter(|target_chat_id| target_chat_id != &source_chat_id)
            {
                match store.load_chat(&response_scope, &target_chat_id) {
                    Ok(runtime) => {
                        if let Some(turn) =
                            committed_turn_for_request(&runtime.transcript, &response_request_id)
                        {
                            committed = Some((target_chat_id, turn));
                        }
                    }
                    Err(gml_persistence::StoreError::ChatNotFound(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        if committed.is_none() {
            let source_runtime = store.load_chat(&response_scope, &source_chat_id)?;
            committed =
                committed_turn_for_request(&source_runtime.transcript, &response_request_id)
                    .map(|turn| (source_chat_id.clone(), turn));
        }
        if committed.is_none() && !was_in_flight {
            return Ok::<_, gml_persistence::StoreError>(None);
        }

        let canonical_chat_id = committed
            .as_ref()
            .map(|(chat_id, _)| chat_id.as_str())
            .unwrap_or(&source_chat_id);

        let mut bundle = canonical_chat_bundle(
            &store,
            &response_scope,
            canonical_chat_id,
            &config,
            &settings,
        )?;
        if let Some(bundle) = bundle.as_object_mut() {
            bundle.insert("request_id".to_string(), json!(response_request_id));
            bundle.insert("chat_id".to_string(), json!(canonical_chat_id));
            bundle.insert("source_chat_id".to_string(), json!(source_chat_id));
            match committed {
                Some((_, turn)) => {
                    bundle.insert("status".to_string(), json!("committed"));
                    bundle.insert("committed".to_string(), json!(true));
                    bundle.insert("turn".to_string(), json!(turn));
                }
                None => {
                    bundle.insert("status".to_string(), json!("cancelled"));
                    bundle.insert("committed".to_string(), json!(false));
                }
            }
        }
        Ok(Some(bundle))
    })
    .await;

    match result {
        Ok(Ok(Some(bundle))) => ok_json(&bundle),
        Ok(Ok(None)) => json_response(
            StatusCode::CONFLICT,
            &json!({
                "ok": false,
                "code": "turn_not_running",
                "status": "unknown",
                "committed": false,
                "request_id": request_id,
                "chat_id": chat_id,
                "error": "turn is not running and has no committed receipt",
            }),
        ),
        Ok(Err(error)) => history_mutation_error(error),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("cancel resolution task failed: {error}")}),
        ),
    }
}

/// `ensure_client(dialog)` for an owned runtime (the `/turn` path operates on a
/// freshly loaded runtime rather than the cache).
fn ensure_client_owned(rt: &mut DialogRuntime, state: &AppState) {
    ensure_client(rt, state);
}

/// A throwaway session used while the real one is moved out for the async turn.
fn placeholder_session(
    client_factory: &gml_orchestrator::ClientFactory,
    binding: &ModelBinding,
    locale: ContentLocale,
) -> Session {
    let client = client_factory();
    let world = World::from_worldgen_for_locale(&WorldSpec::default(), locale);
    Session::with_world_binding(client, world, client_factory.clone(), binding.clone())
}

// =========================================================================
// transcribe / tts / codex
// =========================================================================

#[derive(Debug)]
struct ImageServiceError {
    status: StatusCode,
    message: String,
    code: Option<&'static str>,
}

impl ImageServiceError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
        }
    }

    fn with_code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }
}

async fn post_generate_image(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut data = parse_body(&body);
    let subject = body_str(&data, "bestiary_creature_id");
    let source = if subject.is_empty() {
        "image"
    } else {
        "bestiary"
    };
    let stream = source == "bestiary" && bestiary::activity::requested(&headers);
    let app = state.clone();
    bestiary::activity::respond(stream, async move {
        image_debug::track(&app, source, &subject, async {
            let settings = app.settings.get();
            let limit = match app.settings.image_provider(Some(&settings)).as_str() {
                IMAGE_PROVIDER_LOCAL => gml_config::comfy::ComfyTarget::from(&settings).family.max_references(),
                provider => visuals::remote_reference_limit(provider),
            };
            let references = visuals::references::read_uploads(data.remove("references"), limit)?;
            visuals::references::from_request(&app, data, &references).await
        })
        .await
        .map_err(|error| {
            if source == "bestiary" {
                tracing::warn!(species=%subject, status=%error.status, "bestiary illustration failed: {}", error.message);
            }
            let mut body = json!({"ok": false, "error": error.message});
            if let Some(code) = error.code {
                body["code"] = json!(code);
            }
            (error.status, body)
        })
    })
    .await
}

async fn generate_image_once(
    state: &AppState,
    data: &Map<String, Value>,
    references: &[gml_llm::ImageReference],
    writer: &visuals::prompt_model::PromptModel<'_>,
    prompt: &visuals::english::English,
    bestiary_style: Option<&str>,
) -> Result<Value, ImageServiceError> {
    let settings = state.settings.get();
    if !state.config.image_enabled || !state.settings.image_enabled(Some(&settings)) {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "image generation disabled",
        ));
    }
    let provider = state.settings.image_provider(Some(&settings));
    let rating = state.settings.image_content_rating(Some(&settings));
    let style = match bestiary_style {
        Some(style) => style.to_owned(),
        None if data.get("apply_style") == Some(&Value::Bool(false)) => String::new(),
        _ => state.settings.image_style(Some(&settings)),
    };
    let tag_model = provider == IMAGE_PROVIDER_LOCAL
        && visuals::director::is_tag_model(
            data.get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .or_else(|| settings.get("image_model").and_then(Value::as_str))
                .unwrap_or_default(),
        );
    let english_style = if style.trim().is_empty() {
        None
    } else {
        image_content::check_rating(&style, rating)?;
        Some(
            image_debug::part("style", async {
                visuals::english::PreparedText::Style
                    .prepare(state, &style, || writer.client())
                    .await
            })
            .await?,
        )
    };
    let mut styled = data.clone();
    styled.remove("apply_style");
    styled.insert(
        "prompt".into(),
        Value::String(visuals::prompts::with_style(
            english_style
                .as_ref()
                .map(|s| s.as_str())
                .unwrap_or_default(),
            prompt.as_str(),
            tag_model,
        )),
    );
    let mut data = image_content::prepare_request(&styled, rating)?;
    if provider == IMAGE_PROVIDER_LOCAL {
        visuals::comfy::apply_settings(
            &mut data,
            &settings,
            state.settings.image_steps(Some(&settings)),
            state.settings.image_resolution(Some(&settings)),
        );
        if data
            .get("lora")
            .and_then(Value::as_str)
            .is_some_and(|lora| !lora.is_empty() && !lora.eq_ignore_ascii_case("none"))
        {
            if let Some(trigger) = data.get("lora_trigger").and_then(Value::as_str) {
                image_content::check_rating(trigger, rating)?;
            }
        }
    }
    image_debug::sent(&provider, &data, references.len());
    let mut generated = if provider == IMAGE_PROVIDER_LOCAL {
        generate_local_image_value(state, &data, references).await
    } else {
        let model = visuals::image_model(&provider, &settings);
        generate_remote_image_value(state, &data, &provider, model, references).await
    }?;
    if data.get("require_references") == Some(&Value::Bool(true))
        && generated.get("references_used").and_then(Value::as_u64) != Some(references.len() as u64)
    {
        return Err(ImageServiceError::new(
            StatusCode::BAD_GATEWAY,
            "image provider did not use the supplied reference",
        ));
    }
    if let (Some(object), false) = (generated.as_object_mut(), style.is_empty()) {
        object.insert("style".to_string(), Value::String(style));
    }
    image_debug::rendered(&generated);
    Ok(generated)
}

async fn ready_image_sidecar(state: &AppState) -> Result<&Sidecar, ImageServiceError> {
    let Some(sidecar) = &state.sidecar else {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sidecar manager is not attached",
        ));
    };
    if !sidecar.image_available() {
        return Err(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Local image generation is not installed. Connect ComfyUI with setup.cmd -ComfyUrl <URL> or request -InstallComfyUI.",
        ));
    }
    sidecar.ensure_started(true).await.map_err(|error| {
        ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("image sidecar unavailable: {error}"),
        )
    })?;

    Ok(sidecar)
}

async fn generate_local_image_value(
    state: &AppState,
    data: &Map<String, Value>,
    references: &[gml_llm::ImageReference],
) -> Result<Value, ImageServiceError> {
    image_debug::stage("sidecar");
    ready_image_sidecar(state).await?;
    let url = format!("{}/images/generate", state.config.infer_base_url);
    let timeout = std::time::Duration::from_secs_f64(state.config.image_timeout_seconds + 10.0);
    let mut body = data.clone();
    if !references.is_empty() {
        use base64::Engine as _;
        body.insert(
            "references".to_string(),
            Value::Array(
                references
                    .iter()
                    .map(|reference| {
                        Value::String(
                            base64::engine::general_purpose::STANDARD.encode(&reference.bytes),
                        )
                    })
                    .collect(),
            ),
        );
    }
    let mut request = state.http.post(url);
    if image_debug::enabled() {
        request = request.header("Accept", "application/x-ndjson");
    }
    let capture = image_debug::inputs::capture(state, IMAGE_PROVIDER_LOCAL, references).await;
    if capture.is_some() {
        request = request.header("X-Gml-Debug-References", "1");
    }
    image_debug::stage("local_request");
    let response = request
        .timeout(timeout)
        .json(&body)
        .send()
        .await
        .map_err(|error| {
            ImageServiceError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("image sidecar request failed: {error}"),
            )
        })?;
    let mut value = image_debug::sidecar_response(response, capture.as_ref()).await?;
    let object = value.as_object_mut().ok_or_else(|| {
        ImageServiceError::new(StatusCode::BAD_GATEWAY, "invalid image sidecar response")
    })?;
    object.insert(
        "provider".to_string(),
        Value::String(IMAGE_PROVIDER_LOCAL.to_string()),
    );
    Ok(value)
}

async fn generate_remote_image_value(
    state: &AppState,
    data: &Map<String, Value>,
    provider: &str,
    model: &str,
    references: &[gml_llm::ImageReference],
) -> Result<Value, ImageServiceError> {
    image_debug::stage("remote_render");
    let prompt = data
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if prompt.is_empty() {
        return Err(ImageServiceError::new(
            StatusCode::BAD_REQUEST,
            "empty prompt",
        ));
    }
    let width = remote_image_dimension(data, "width", 1024, state.config.image_max_width)
        .map_err(|error| ImageServiceError::new(StatusCode::BAD_REQUEST, error))?;
    let height = remote_image_dimension(data, "height", 1024, state.config.image_max_height)
        .map_err(|error| ImageServiceError::new(StatusCode::BAD_REQUEST, error))?;
    let batch_value = data
        .get("batch")
        .or_else(|| data.get("batch_size"))
        .or_else(|| data.get("n"));
    let batch = positive_bounded_u32(
        batch_value,
        1,
        state.config.image_max_batch.max(1) as u32,
        "batch",
    )
    .map_err(|error| ImageServiceError::new(StatusCode::BAD_REQUEST, error))?;
    image_debug::inputs::capture(state, provider, references).await;
    let started = std::time::Instant::now();
    let request = ImageGenerationRequest {
        prompt: prompt.to_string(),
        model: Some(model.to_owned()),
        width: Some(width),
        height: Some(height),
        use_requested_size: data.get("use_requested_size") == Some(&Value::Bool(true)),
        count: batch,
        references: references.to_vec(),
    };
    let generated = if provider == IMAGE_PROVIDER_OPENAI {
        let api = state.image_api.as_ref().ok_or_else(|| {
            ImageServiceError::new(StatusCode::SERVICE_UNAVAILABLE, "Image API unavailable")
        })?;
        api.generate_images(&request).await
    } else {
        let registry = state.store.connector_registry().ok_or_else(|| {
            ImageServiceError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "connector registry is unavailable",
            )
        })?;
        let (connector_id, _) = remote_image_connector(provider);
        registry.generate_images(&connector_id, &request).await
    }
    .map_err(|error| {
        let status = error
            .http_status()
            .and_then(|status| StatusCode::from_u16(status).ok())
            .unwrap_or(StatusCode::BAD_GATEWAY);
        ImageServiceError::new(status, error.to_string())
    })?;
    let elapsed = started.elapsed().as_secs_f64();
    let (width, height) = if matches!(provider, IMAGE_PROVIDER_CODEX | IMAGE_PROVIDER_OPENAI) {
        generated
            .images
            .first()
            .and_then(|image| {
                image::ImageReader::new(std::io::Cursor::new(&image.bytes))
                    .with_guessed_format()
                    .ok()?
                    .into_dimensions()
                    .ok()
            })
            .unwrap_or((width, height))
    } else {
        (width, height)
    };
    let (run_id, images) = persist_generated_images(state, generated.images)
        .await
        .map_err(|error| ImageServiceError::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    Ok(json!({
        "ok": true,
        "provider": provider,
        "run_id": run_id,
        "seed": Value::Null,
        "model": generated.model,
        "width": width,
        "height": height,
        "batch": images.len(),
        "references_used": references.len(),
        "elapsed_seconds": elapsed,
        "images": images,
    }))
}

fn image_provider_message(value: &Value, raw: &str) -> String {
    value
        .get("error")
        .and_then(|error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
        })
        .or_else(|| value.get("message").and_then(Value::as_str))
        .unwrap_or(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn remote_image_dimension(
    data: &Map<String, Value>,
    key: &str,
    default: u32,
    configured_max: i64,
) -> Result<u32, String> {
    positive_bounded_u32(data.get(key), default, configured_max.max(64) as u32, key)
}

fn positive_bounded_u32(
    value: Option<&Value>,
    default: u32,
    max: u32,
    label: &str,
) -> Result<u32, String> {
    let value = match value {
        None | Some(Value::Null) => return Ok(default.min(max)),
        Some(value) => value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| format!("{label} must be a positive integer"))?,
    };
    if value == 0 || value > max {
        return Err(format!("{label} must be between 1 and {max}"));
    }
    Ok(value)
}

async fn persist_generated_images(
    state: &AppState,
    generated: Vec<gml_llm::GeneratedImage>,
) -> Result<(String, Vec<Value>), String> {
    image_debug::stage("save_file");
    if generated.is_empty() {
        return Err("image provider returned no images".to_string());
    }
    let root = std::path::PathBuf::from(&state.config.image_output_dir);
    tokio::fs::create_dir_all(&root)
        .await
        .map_err(|error| format!("create image output directory failed: {error}"))?;
    let run_id = uuid::Uuid::new_v4().simple().to_string();
    let run_dir = root.join(&run_id);
    tokio::fs::create_dir(&run_dir)
        .await
        .map_err(|error| format!("create image run directory failed: {error}"))?;

    let mut images = Vec::with_capacity(generated.len());
    for (index, image) in generated.into_iter().enumerate() {
        let extension = image_extension_for_media_type(&image.media_type)
            .ok_or_else(|| format!("unsupported generated image type: {}", image.media_type));
        let extension = match extension {
            Ok(extension) => extension,
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&run_dir).await;
                return Err(error);
            }
        };
        let filename = format!("image_{index}.{extension}");
        let byte_len = image.bytes.len();
        if let Err(error) = tokio::fs::write(run_dir.join(&filename), image.bytes).await {
            let _ = tokio::fs::remove_dir_all(&run_dir).await;
            return Err(format!("write generated image failed: {error}"));
        }
        images.push(json!({
            "filename": filename,
            "url": format!("/image-files/{run_id}/{filename}"),
            "bytes": byte_len,
        }));
    }
    Ok((run_id, images))
}

fn image_extension_for_media_type(media_type: &str) -> Option<&'static str> {
    match media_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

async fn get_generated_image(
    State(state): State<AppState>,
    AxPath((run_id, filename)): AxPath<(String, String)>,
    axum::extract::Query(preview): axum::extract::Query<visuals::portrait::Preview>,
) -> Response {
    let Some(path) = generated_image_file_path(&state, &run_id, &filename) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid image path"}),
        );
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => return preview.response(bytes, image_content_type(&filename)).await,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("image read failed: {error}")}),
            )
        }
    }

    if !local_image_generation_enabled(&state, None) {
        return not_found();
    }
    let Some(sidecar) = &state.sidecar else {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": "sidecar manager is not attached"}),
        );
    };
    if let Err(e) = sidecar.ensure_started(true).await {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": format!("image sidecar unavailable: {e}")}),
        );
    }

    let url = format!(
        "{}/image-files/{}/{}",
        state.config.infer_base_url,
        urlencoding::encode(&run_id),
        urlencoding::encode(&filename)
    );
    match state
        .http
        .get(url)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
    {
        Ok(resp) => proxy_sidecar_response(resp, image_content_type(&filename), preview).await,
        Err(e) => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": format!("image fetch failed: {e}")}),
        ),
    }
}

fn generated_image_file_path(
    state: &AppState,
    run_id: &str,
    filename: &str,
) -> Option<std::path::PathBuf> {
    if !is_safe_sidecar_segment(run_id) || !is_safe_sidecar_segment(filename) {
        return None;
    }
    Some(
        std::path::PathBuf::from(&state.config.image_output_dir)
            .join(run_id)
            .join(filename),
    )
}

fn image_content_type(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "image/png"
    }
}

async fn proxy_sidecar_response(
    resp: reqwest::Response,
    default_content_type: &str,
    preview: visuals::portrait::Preview,
) -> Response {
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or(default_content_type)
        .to_string();
    match resp.bytes().await {
        Ok(bytes) if status == StatusCode::OK => preview.response(bytes, &content_type).await,
        Ok(bytes) => {
            let mut out = Response::new(Body::from(bytes));
            *out.status_mut() = status;
            out.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&content_type)
                    .unwrap_or(HeaderValue::from_static("application/octet-stream")),
            );
            out
        }
        Err(e) => json_response(
            StatusCode::BAD_GATEWAY,
            &json!({"ok": false, "error": format!("sidecar response read failed: {e}")}),
        ),
    }
}

// =========================================================================
// world image ingestion (copy generated images INTO the world package)
// =========================================================================

/// The two image fields inside `world_lore`, each paired with the stable file
/// stem used in the package's `assets/` dir. The source image format is kept.
const WORLD_IMAGE_FIELDS: &[(&str, &str)] = &[
    ("world_image_url", "world_image"),
    ("world_map_url", "world_map"),
];

/// Allowed asset file extensions for the static `/world-assets` route, mapped
/// to their `Content-Type`.
const ASSET_CONTENT_TYPES: &[(&str, &str)] = &[
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".webp", "image/webp"),
];

/// Is this a value the package already owns (a stored package-relative
/// `assets/...` path, or our own servable `/world-assets/...` route)? Such a
/// value must NOT be re-fetched — ingestion is idempotent.
fn is_package_asset_ref(value: &str) -> bool {
    value.starts_with("assets/") || value.starts_with("/world-assets/")
}

fn package_asset_filename(value: &str) -> Option<&str> {
    if let Some(filename) = value.strip_prefix("assets/") {
        return (!filename.is_empty() && !filename.contains('/')).then_some(filename);
    }
    let rest = value.strip_prefix("/world-assets/")?;
    let mut parts = rest.split('/');
    let world_id = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some()
        || !is_safe_sidecar_segment(world_id)
        || validate_asset_filename(filename).is_none()
    {
        return None;
    }
    Some(filename)
}

/// Validate ONE sidecar path segment (a run id or a file name): non-empty,
/// `[A-Za-z0-9._-]` only, and never `.`/`..`. Dots are allowed (file
/// extensions) but a segment that is solely dots is rejected so it can never act
/// as a traversal component.
fn is_safe_sidecar_segment(segment: &str) -> bool {
    if segment.is_empty() || segment == "." || segment == ".." {
        return false;
    }
    segment
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// If `value` is a sidecar run URL it MUST be EXACTLY
/// `/image-files/<run>/<file>` or `/images/<run>/<file>` — a SAME-ORIGIN
/// absolute path with a known prefix and EXACTLY two further non-empty, safe
/// segments. Anything else (a scheme/host, extra path segments, `..`, an empty
/// segment) returns `None` so ingestion ERRORS rather than fetches an
/// attacker-chosen URL (SSRF / path traversal). No-fallback: never fetch a
/// loosely-parsed client path.
fn sidecar_image_path(value: &str) -> Option<String> {
    let value = value.trim();
    // Reject anything carrying a scheme/host (`http://`, `//host/…`, etc.): the
    // server GETs `{infer_base_url}{path}`, so only a bare same-origin absolute
    // path is acceptable. Query/fragment are not part of the sidecar route.
    if value.contains("://") || value.starts_with("//") || value.contains(['?', '#']) {
        return None;
    }
    let rest = value
        .strip_prefix("/image-files/")
        .or_else(|| value.strip_prefix("/images/"))?;
    let prefix = if value.starts_with("/image-files/") {
        "/image-files/"
    } else {
        "/images/"
    };
    // EXACTLY two segments: <run>/<file>. `splitn(3, …)` would let a third
    // segment slip in; require the split to yield precisely two parts.
    let mut parts = rest.split('/');
    let run = parts.next()?;
    let file = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !is_safe_sidecar_segment(run) || !is_safe_sidecar_segment(file) {
        return None;
    }
    Some(format!("{prefix}{run}/{file}"))
}

/// Validate and normalize a same-origin character-package asset URL.
fn character_asset_url(value: &str) -> Option<String> {
    let value = value.trim();
    if value.contains("://") || value.starts_with("//") || value.contains(['?', '#']) {
        return None;
    }
    let rest = value.strip_prefix("/character-assets/")?;
    let mut parts = rest.split('/');
    let character_id = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some()
        || !validate_world_id_segment(character_id)
        || validate_asset_filename(filename).is_none()
    {
        return None;
    }
    Some(format!("/character-assets/{character_id}/{filename}"))
}

fn character_asset_segments(value: &str) -> Option<(&str, &str)> {
    character_asset_url(value)?;
    let rest = value.trim().strip_prefix("/character-assets/")?;
    let mut parts = rest.split('/');
    Some((parts.next()?, parts.next()?))
}

fn generated_image_segments(path: &str) -> Option<(&str, &str)> {
    let rest = path
        .strip_prefix("/image-files/")
        .or_else(|| path.strip_prefix("/images/"))?;
    let mut parts = rest.split('/');
    let run_id = parts.next()?;
    let filename = parts.next()?;
    if parts.next().is_some()
        || !is_safe_sidecar_segment(run_id)
        || !is_safe_sidecar_segment(filename)
    {
        return None;
    }
    Some((run_id, filename))
}

/// Fetch one image from the sidecar by its `/image-files/...`-shaped path and
/// return the raw bytes. Errors (transport, non-200, empty body) propagate so
/// the caller can FAIL the save — never write a placeholder.
///
/// This deliberately does NOT call `Sidecar::ensure_started`: ingestion runs
/// right after the image was generated (so the sidecar is already up), and it
/// must work purely against `infer_base_url` so a save with images is testable
/// and does not silently spin up a model process. If the sidecar is unreachable
/// the GET simply fails and the save fails — which is the intended no-fallback
/// behavior, never a placeholder.
async fn fetch_generated_image_bytes(state: &AppState, path: &str) -> Result<Vec<u8>, String> {
    if let Some((run_id, filename)) = generated_image_segments(path) {
        let local_path = std::path::PathBuf::from(&state.config.image_output_dir)
            .join(run_id)
            .join(filename);
        match tokio::fs::read(&local_path).await {
            Ok(bytes) if !bytes.is_empty() => return Ok(bytes),
            Ok(_) => return Err(format!("image file for {path} is empty")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("image file read failed for {path}: {error}")),
        }
    }
    let url = format!("{}{}", state.config.infer_base_url, path);
    let resp = state
        .http
        .get(&url)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("image fetch failed for {path}: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("image fetch for {path} returned HTTP {status}"));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("image fetch read failed for {path}: {e}"))?;
    if bytes.is_empty() {
        return Err(format!("image fetch for {path} returned an empty body"));
    }
    Ok(bytes.to_vec())
}

fn image_extension_from_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn character_portrait_ref(character: &Value) -> &str {
    character
        .get("payload")
        .and_then(|payload| payload.get("player_character"))
        .and_then(|player| player.get("portrait_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn character_package_portrait_filename(player_character: &Value) -> Option<&str> {
    let value = player_character
        .get("portrait_url")
        .and_then(Value::as_str)?
        .trim();
    let filename = value.strip_prefix("assets/")?;
    (!filename.is_empty() && !filename.contains('/') && validate_asset_filename(filename).is_some())
        .then_some(filename)
}

fn normalize_character_portrait_ref(
    character_id: &str,
    player_character: &mut Value,
) -> Result<(), String> {
    let Some(player) = player_character.as_object_mut() else {
        return Err("player_character must be an object".to_string());
    };
    let current = player
        .get("portrait_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if current.is_empty() {
        return Ok(());
    }
    let filename = if let Some(filename) = current.strip_prefix("assets/") {
        if filename.is_empty()
            || filename.contains('/')
            || validate_asset_filename(filename).is_none()
        {
            return Err(format!("invalid character portrait asset: {current}"));
        }
        filename.to_string()
    } else if let Some((asset_character_id, filename)) = character_asset_segments(current) {
        if asset_character_id != character_id {
            return Err("character portrait belongs to another package".to_string());
        }
        filename.to_string()
    } else {
        return Err(format!(
            "unrecognized character portrait reference: {current}"
        ));
    };
    player.insert(
        "portrait_url".to_string(),
        Value::String(format!("{CHARACTER_ASSETS_DIR}/{filename}")),
    );
    Ok(())
}

fn redact_native_character(row: &mut Value) {
    if row["ruleset_id"] == Ruleset::Narrative.id() {
        if let Some(sheet) = row.pointer_mut("/payload/player_character") {
            *sheet = gml_agents::narrative_architect::player_sheet(sheet);
        }
    }
}

fn redact_studio_characters(frame: &mut Value) {
    if let Some(row) = frame.get_mut("character") { redact_native_character(row); }
    if let Some(rows) = frame.get_mut("characters").and_then(Value::as_array_mut) {
        for row in rows { redact_native_character(row); }
    }
}

fn rewrite_character_asset_url(character: &mut Value) {
    redact_native_character(character);
    let character_id = character
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if !validate_world_id_segment(&character_id) {
        return;
    }
    let Some(player) = character
        .get_mut("payload")
        .and_then(Value::as_object_mut)
        .and_then(|payload| payload.get_mut("player_character"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let Some(current) = player
        .get("portrait_url")
        .and_then(Value::as_str)
        .map(str::trim)
    else {
        return;
    };
    let Some(filename) = current.strip_prefix("assets/") else {
        return;
    };
    if filename.is_empty() || filename.contains('/') || validate_asset_filename(filename).is_none()
    {
        return;
    }
    player.insert(
        "portrait_url".to_string(),
        Value::String(format!("/character-assets/{character_id}/{filename}")),
    );
}

fn rewrite_character_asset_urls(characters: &mut [Value]) {
    for character in characters {
        rewrite_character_asset_url(character);
    }
}

fn character_prompt_field<'a>(player: &'a Value, key: &str) -> &'a str {
    player
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

async fn prepare_character_portrait(
    state: &AppState,
    character_id: &str,
    character: &Value,
    draft: Option<&Value>,
    binding: &ModelBinding,
    setting: &str,
) -> Option<visuals::library::PreparedPortrait> {
    if (!character_portrait_ref(character).is_empty()
        && character.pointer("/payload/portrait_reference").is_some())
        || !image_generation_enabled(state)
    {
        return None;
    }
    let provider = state.settings.image_provider(None);
    if provider == IMAGE_PROVIDER_LOCAL && state.sidecar.is_none() {
        return None;
    }
    let player = draft.unwrap_or(&character["payload"]["player_character"]);
    if character_prompt_field(player, "name").is_empty() {
        return None;
    }
    let candidate = json!({"payload":{"player_character":player}});
    match image_debug::track(state, "portrait", character_id,
        visuals::library::prepare_portrait(state, character_id, &candidate, binding, setting)).await {
        Ok(portrait) => Some(portrait),
        Err(error) => {
            tracing::warn!(
                character_id,
                status = %error.status,
                error = %error.message,
                "character architect portrait generation failed"
            );
            None
        }
    }
}

/// `POST /characters/{id}/portrait/regenerate` — draw the portrait again and
/// replace the stored one. Returns `{ok, character}`.
async fn post_regenerate_character_portrait(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
) -> Response {
    let id = urlencoding::decode(&id)
        .map(|c| c.into_owned())
        .unwrap_or(id);
    image_debug::track_http(
        &state,
        "portrait",
        &id,
        regenerate_character_portrait(&state, &id),
    )
    .await
}

async fn regenerate_character_portrait(state: &AppState, id: &str) -> Response {
    image_debug::stage("character_lock");
    let _architect_guard = state.architect_lock("character", id).lock_owned().await;
    image_debug::stage("context");
    let respond = |error: ImageServiceError| {
        image_debug::fields(|f| {
            f.insert("error".into(), json!(&error.message));
        });
        json_response(error.status, &json!({"ok": false, "error": error.message}))
    };
    if !image_generation_enabled(state) {
        return respond(ImageServiceError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "image generation disabled",
        ));
    }
    let character = {
        let store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.get_character(id)
    };
    let character = match character {
        Ok(character) => character,
        Err(gml_persistence::StoreError::CharacterNotFound(_)) => {
            return respond(ImageServiceError::new(
                StatusCode::NOT_FOUND,
                format!("character not found: {id}"),
            ))
        }
        Err(error) => {
            return respond(ImageServiceError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                error.to_string(),
            ))
        }
    };
    let stored = match load_character_architect_state(state, id).await {
        Ok(stored) => stored,
        Err(err) => {
            return respond(ImageServiceError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                err,
            ))
        }
    };
    let binding = stored
        .model_binding
        .as_ref()
        .map(|binding| &binding.model)
        .unwrap_or_else(|| state.store.default_binding());
    let base = match resolve_character_architect_base(
        state,
        Some(id),
        None,
        None,
        response_content_locale(state),
    ) {
        Ok(base) => base,
        Err(response) => return response,
    };
    match visuals::library::draw_portrait(state, id, &character, binding, &base.visual_setting)
        .await
    {
        Ok(mut saved) => {
            rewrite_character_asset_url(&mut saved);
            ok_json(&json!({"ok": true, "character": saved}))
        }
        Err(error) => respond(error),
    }
}

/// Copy generated world images referenced in `payload.world_lore` INTO the
/// world package, rewriting each field to its package-relative asset path.
/// Idempotent: empty fields are left empty (a valid
/// state — the user simply did not generate an image) and fields that already
/// point at a package asset are kept as-is.
///
/// HARD RULE: if a field references a sidecar image that cannot be fetched,
/// this returns `Err` so the SAVE fails — it never writes a placeholder and
/// never silently drops the reference.
async fn ingest_world_images(
    state: &AppState,
    world_id: &str,
    payload: &mut Value,
) -> Result<(), String> {
    for (field, asset_stem) in WORLD_IMAGE_FIELDS {
        let current = payload
            .get("world_lore")
            .and_then(|lore| lore.get(*field))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if current.is_empty() {
            // Empty = valid (no image): leave it empty, do not error.
            continue;
        }
        if is_package_asset_ref(&current) {
            // Already a package asset (a stored `assets/...` path or our own
            // servable `/world-assets/...` route): idempotent — do NOT re-fetch.
            // Normalize the STORED field back to the package-relative path so the
            // on-disk manifest stays portable even if a servable route was sent
            // back to us on a re-save.
            let filename = package_asset_filename(&current).ok_or_else(|| {
                format!("world image field {field} has an invalid package asset: {current}")
            })?;
            let expected_prefix = format!("{asset_stem}.");
            if !filename.starts_with(&expected_prefix)
                || validate_asset_filename(filename).is_none()
            {
                return Err(format!(
                    "world image field {field} has an unexpected package asset: {current}"
                ));
            }
            if let Some(lore) = payload.get_mut("world_lore").and_then(Value::as_object_mut) {
                lore.insert(
                    (*field).to_string(),
                    Value::String(format!("{}/{}", gml_persistence::ASSETS_DIR_NAME, filename)),
                );
            }
            continue;
        }
        let Some(path) = sidecar_image_path(&current) else {
            // Not empty, not a package ref, not a recognizable sidecar URL.
            // We cannot fetch it and must not drop or placeholder it.
            return Err(format!(
                "world image field {field} has an unrecognized reference: {current}"
            ));
        };
        let bytes = fetch_generated_image_bytes(state, &path).await?;
        let extension = image_extension_from_bytes(&bytes)
            .ok_or_else(|| format!("world image field {field} is not a supported image format"))?;
        let asset_file = format!("{asset_stem}.{extension}");
        let store = state.world_store.clone();
        let world_id_owned = world_id.to_string();
        let asset_file_owned = asset_file.clone();
        tokio::task::spawn_blocking(move || {
            store.write_asset(&world_id_owned, &asset_file_owned, &bytes)
        })
        .await
        .map_err(|e| format!("join error writing asset: {e}"))?
        .map_err(|e| format!("write world asset failed: {e}"))?;
        // Rewrite the stored field to the package-relative path.
        if let Some(lore) = payload.get_mut("world_lore").and_then(Value::as_object_mut) {
            lore.insert(
                (*field).to_string(),
                Value::String(format!(
                    "{}/{}",
                    gml_persistence::ASSETS_DIR_NAME,
                    asset_file
                )),
            );
        }
    }
    Ok(())
}

/// Rewrite a world response object's `world_lore` image fields from the stored
/// package-relative `assets/<file>` paths to the same-origin servable
/// `/world-assets/<world_id>/<file>` route. The on-disk manifest stays relative
/// (portable); only the response the frontend receives is rewritten.
fn rewrite_world_asset_urls(world_id: &str, world_json: &mut Value) {
    let Some(lore) = world_json
        .get_mut("world_lore")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for (field, _asset_file) in WORLD_IMAGE_FIELDS {
        let Some(value) = lore.get(*field).and_then(Value::as_str) else {
            continue;
        };
        if let Some(file) = value.strip_prefix("assets/") {
            if file.is_empty() || file.contains('/') {
                continue;
            }
            let servable = format!(
                "/world-assets/{}/{}",
                urlencoding::encode(world_id),
                urlencoding::encode(file)
            );
            lore.insert((*field).to_string(), Value::String(servable));
        }
    }
}

/// Apply [`rewrite_world_asset_urls`] to every world object in a list response,
/// using each world's own `id`.
fn rewrite_world_list_asset_urls(worlds: &mut [Value]) {
    for world in worlds.iter_mut() {
        let id = world
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if !id.is_empty() {
            rewrite_world_asset_urls(&id, world);
        }
    }
}

/// Validate that `segment` is a single safe path component: non-empty, made of
/// `[A-Za-z0-9_-]` plus a single allowed image extension, with no path
/// separators or `..`. Returns the matching `Content-Type` on success.
fn validate_asset_filename(segment: &str) -> Option<&'static str> {
    if segment.is_empty()
        || segment.contains('/')
        || segment.contains('\\')
        || segment.contains("..")
    {
        return None;
    }
    let lower = segment.to_ascii_lowercase();
    let (content_type, ext) = ASSET_CONTENT_TYPES
        .iter()
        .find_map(|(ext, ct)| lower.ends_with(ext).then_some((*ct, *ext)))?;
    let stem = &segment[..segment.len() - ext.len()];
    if stem.is_empty() {
        return None;
    }
    if stem
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Some(content_type)
    } else {
        None
    }
}

/// Validate a `world_id` path segment: non-empty, `[A-Za-z0-9_-]` only (the
/// urlsafe shape `token_urlsafe` produces), no separators / `..`.
fn validate_world_id_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Serve a portrait stored inside a portable character package.
async fn get_character_asset(
    State(state): State<AppState>,
    AxPath((character_id, filename)): AxPath<(String, String)>,
    axum::extract::Query(preview): axum::extract::Query<visuals::portrait::Preview>,
) -> Response {
    if !validate_world_id_segment(&character_id) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid character id"}),
        );
    }
    let Some(content_type) = validate_asset_filename(&filename) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid asset filename"}),
        );
    };

    let store = state.character_store.clone();
    let read = tokio::task::spawn_blocking(move || {
        let store = store.lock().expect("character store lock poisoned");
        let path = store.asset_path(&character_id, &filename);
        let assets_dir = store.assets_dir(&character_id);
        match (
            std::fs::canonicalize(&path),
            std::fs::canonicalize(&assets_dir),
        ) {
            (Ok(canonical_file), Ok(canonical_dir))
                if canonical_file.starts_with(&canonical_dir) =>
            {
                std::fs::read(canonical_file).map(Some)
            }
            _ => Ok(None),
        }
    })
    .await;

    match read {
        Ok(Ok(Some(bytes))) => {
            let mut response = preview.response(bytes, content_type).await;
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            );
            response
        }
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "character asset not found"}),
        ),
        Ok(Err(error)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("read character asset failed: {error}")}),
        ),
        Err(error) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {error}")}),
        ),
    }
}

/// `GET /world-assets/{world_id}/{filename}` — serve an image stored inside a
/// world package's `assets/` directory, straight from disk. This route is
/// INDEPENDENT of the image-generation feature flag and the sidecar lifecycle:
/// once an image is ingested into the package it is always servable.
async fn get_world_asset(
    State(state): State<AppState>,
    AxPath((world_id, filename)): AxPath<(String, String)>,
) -> Response {
    if !validate_world_id_segment(&world_id) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid world id"}),
        );
    }
    let Some(content_type) = validate_asset_filename(&filename) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid asset filename"}),
        );
    };

    let store = state.world_store.clone();
    let path = store.asset_path(&world_id, &filename);
    // Canonicalize-check: the resolved file must stay inside the world's
    // assets directory (defense in depth atop the segment allowlist).
    let assets_dir = store.assets_dir(&world_id);
    let read = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, std::io::Error> {
        match (
            std::fs::canonicalize(&path),
            std::fs::canonicalize(&assets_dir),
        ) {
            (Ok(canon_file), Ok(canon_dir)) => {
                if !canon_file.starts_with(&canon_dir) {
                    return Ok(None);
                }
                Ok(Some(std::fs::read(&canon_file)?))
            }
            // Missing file (or assets dir) -> 404.
            _ => Ok(None),
        }
    })
    .await;

    match read {
        Ok(Ok(Some(bytes))) => {
            let mut out = Response::new(Body::from(bytes));
            *out.status_mut() = StatusCode::OK;
            out.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            out.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            out
        }
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "asset not found"}),
        ),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("read asset failed: {e}")}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

// =========================================================================
// Phase-5 share UX: open library folder, export package zip, import zip.
// =========================================================================

/// A downloadable zip Response: `application/zip` + `Content-Disposition`
/// attachment with the given filename.
fn zip_attachment_response(bytes: Vec<u8>, filename: &str) -> Response {
    let mut resp = Response::new(Body::from(bytes));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    // The filename is server-derived from an already-validated package id
    // (`[A-Za-z0-9_-]`), so it is safe to embed verbatim.
    let disposition = format!("attachment; filename=\"{filename}\"");
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        resp.headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
    resp
}

/// `POST /library/reveal` — open the library root (`<root>`) in the OS file
/// manager. Returns `{ok:true, path}`. If the OS open fails, returns an error
/// (no pretend-success).
async fn post_library_reveal(State(state): State<AppState>) -> Response {
    let root = state.world_store.root().to_path_buf();
    let path_str = root.to_string_lossy().to_string();
    let to_open = root.clone();
    let opened = tokio::task::spawn_blocking(move || open::that(&to_open)).await;
    match opened {
        Ok(Ok(())) => ok_json(&json!({"ok": true, "path": path_str})),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("could not open library folder: {e}")}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// `GET /worlds/{id}/export` — stream a `.zip` of the world package directory
/// (`world.json` + assets). 404 when the world does not exist.
async fn get_world_export(
    State(state): State<AppState>,
    AxPath(world_id): AxPath<String>,
) -> Response {
    if !validate_world_id_segment(&world_id) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid world id"}),
        );
    }
    let store = state.world_store.clone();
    let id = world_id.clone();
    let catalog = state.store.clone();
    let zipped =
        tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, share::ShareError> {
            if !store.world_exists(&id) {
                return Ok(None);
            }
            let dir = store.world_dir(&id);
            let creatures =
                catalog.assigned_bestiary(&id, share::MAX_TOTAL_UNCOMPRESSED_BYTES as usize)?;
            let books = catalog.linked_bestiary_packs(&id, share::MAX_TOTAL_UNCOMPRESSED_BYTES as usize)?;
            Ok(Some(share::zip_world(&dir, &creatures, &books)?))
        })
        .await;

    match zipped {
        Ok(Ok(Some(bytes))) => zip_attachment_response(bytes, &format!("{world_id}.gmworld.zip")),
        Ok(Ok(None)) => json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "world not found"}),
        ),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("export failed: {e}")}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// `GET /stories/{id}/export?bake=1` — stream a `.zip` of the story package.
/// With `bake=1` AND a resolvable `world_ref`, also bakes the referenced world
/// package under `world/` and sets `world_embedded=true` in the embedded
/// `story.json` copy. 404 when the story is absent; a dangling `world_ref` under
/// `bake=1` is a hard error (no silent skip).
async fn get_story_export(
    State(state): State<AppState>,
    AxPath(story_id): AxPath<String>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Response {
    if !validate_world_id_segment(&story_id) {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "invalid story id"}),
        );
    }
    let bake = matches!(params.get("bake").map(String::as_str), Some("1" | "true"));

    // Resolve story dir + (optional) world_ref under the story store lock, then
    // do the blocking zip work without holding it.
    let story_dir;
    let world_ref;
    let story_exists;
    {
        let store = state.story_store.lock().expect("story store lock poisoned");
        story_exists = store.story_exists(&story_id);
        story_dir = store.story_dir(&story_id);
        world_ref = if story_exists {
            store.world_ref(&story_id).ok().flatten()
        } else {
            None
        };
    }
    if !story_exists {
        return json_response(
            StatusCode::NOT_FOUND,
            &json!({"ok": false, "error": "story not found"}),
        );
    }

    if !bake {
        let zipped = tokio::task::spawn_blocking(move || share::zip_dir(&story_dir, "")).await;
        return match zipped {
            Ok(Ok(bytes)) => zip_attachment_response(bytes, &format!("{story_id}.gmstory.zip")),
            Ok(Err(e)) => json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("export failed: {e}")}),
            ),
            Err(e) => json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"ok": false, "error": format!("join error: {e}")}),
            ),
        };
    }

    // bake=1: the world_ref MUST exist and resolve to a present world package.
    let Some(world_ref) = world_ref else {
        return json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({"ok": false, "error": "cannot bake: story has no world_ref"}),
        );
    };
    if !validate_world_id_segment(&world_ref.id) {
        return json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({"ok": false, "error": "cannot bake: world_ref id is invalid"}),
        );
    }
    let world_store = state.world_store.clone();
    let catalog = state.store.clone();
    let world_id = world_ref.id.clone();
    let story_id_for_file = story_id.clone();
    let zipped =
        tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, share::ShareError> {
            if !world_store.world_exists(&world_id) {
                return Ok(None);
            }
            let world_dir = world_store.world_dir(&world_id);
            // Read the on-disk story.json and flip world_embedded=true for the
            // embedded copy (key order preserved by serde_json preserve_order).
            let manifest_path = story_dir.join("story.json");
            let raw =
                std::fs::read(&manifest_path).map_err(|e| share::ShareError::Io(e.to_string()))?;
            let mut manifest: Value = serde_json::from_slice(&raw)
                .map_err(|e| share::ShareError::Io(format!("parse story.json: {e}")))?;
            if let Value::Object(map) = &mut manifest {
                map.insert("world_embedded".to_string(), Value::Bool(true));
            }
            let manifest_bytes = serde_json::to_vec(&manifest)
                .map_err(|e| share::ShareError::Io(format!("serialize story.json: {e}")))?;
            let creatures = bestiary::story_archive_cards(&catalog, &world_id, &manifest)?;
            let books = catalog.linked_bestiary_packs(&world_id, share::MAX_TOTAL_UNCOMPRESSED_BYTES as usize)?;
            let bytes =
                share::zip_story_with_creatures(&story_dir, &world_dir, &manifest_bytes, &creatures, &books)?;
            Ok(Some(bytes))
        })
        .await;

    match zipped {
        Ok(Ok(Some(bytes))) => {
            zip_attachment_response(bytes, &format!("{story_id_for_file}.gmstory.zip"))
        }
        Ok(Ok(None)) => json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!({"ok": false, "error": format!("cannot bake: referenced world {:?} not found", world_ref.id)}),
        ),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("export failed: {e}")}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// `POST /library/import` (raw `application/zip` body) — inspect the archive and
/// import it as a world or story package. `?overwrite=1` allows replacing an
/// existing package id. Returns `{ok:true, kind, id}`.
///
/// No-fallback: an unrecognized/malformed archive, a zip-slip path, or a
/// colliding id without `overwrite` changes nothing on disk.
async fn post_library_import(
    State(state): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let overwrite = matches!(
        params.get("overwrite").map(String::as_str),
        Some("1" | "true")
    );
    if body.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "empty request body (expected zip bytes)"}),
        );
    }

    // `world_dir("")` / `story_dir("")` resolve to the `worlds/` / `stories/`
    // parent directories (a `join("")` is a no-op tail), which is exactly the
    // parent the import writes into.
    let worlds_dir = state.world_store.world_dir("");
    let stories_dir = {
        let store = state.story_store.lock().expect("story store lock poisoned");
        store.story_dir("")
    };
    let characters_dir = {
        let store = state
            .character_store
            .lock()
            .expect("character store lock poisoned");
        store.character_dir("")
    };

    let selected = match params.get("ruleset_id") {
        Some(id) => match Ruleset::parse(id) {
            Ok(mode) => Some(mode),
            Err(error) => return package_rules::bad(error),
        },
        None => None,
    };
    let import_state = state.clone();
    let bytes = body.to_vec();
    let config = state.config.clone();
    let imported = tokio::task::spawn_blocking(
        move || -> Result<(share::PackageKind, String), share::ShareError> {
            let mut archive = share::Archive::from_zip_bytes(&bytes)?;
            let kind = archive.detect_kind()?;
            package_rules::import_check(&import_state, &archive, kind, selected)
                .map_err(share::ShareError::Unrecognized)?;
            let assignment = bestiary::take_world_assignment(&mut archive, kind)?;
            let install = || match kind {
                share::PackageKind::World => {
                    let id = import_world_into(&archive, &worlds_dir, overwrite, &config)?;
                    Ok((kind, id))
                }
                share::PackageKind::Story => {
                    let id =
                        import_story_into(&archive, &stories_dir, &worlds_dir, overwrite, &config)?;
                    Ok((kind, id))
                }
                share::PackageKind::Character => {
                    let id = import_character_into(&archive, &characters_dir, overwrite)?;
                    Ok((kind, id))
                }
            };
            if let Some(assignment) = assignment {
                import_state.store.restore_world_bestiaries(&assignment.world_id, &assignment.cards, &assignment.book_ids, &assignment.books, install)
            } else {
                install()
            }
        },
    )
    .await;

    match imported {
        Ok(Ok((kind, id))) => {
            // Stories and characters cache their scanned list in memory; rescan
            // so the new package is live. Worlds read disk per call (no rescan).
            match kind {
                share::PackageKind::Story => {
                    let mut store = state.story_store.lock().expect("story store lock poisoned");
                    if let Err(e) = store.reload() {
                        return json_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            &json!({"ok": false, "error": format!("rescan after import failed: {e}")}),
                        );
                    }
                }
                share::PackageKind::Character => {
                    let mut store = state
                        .character_store
                        .lock()
                        .expect("character store lock poisoned");
                    if let Err(e) = store.reload() {
                        return json_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            &json!({"ok": false, "error": format!("rescan after import failed: {e}")}),
                        );
                    }
                }
                share::PackageKind::World => {}
            }
            ok_json(&json!({"ok": true, "kind": kind.as_str(), "id": id}))
        }
        Ok(Err(e)) => {
            let code = match e {
                share::ShareError::Zip(_) | share::ShareError::Unrecognized(_) => {
                    StatusCode::BAD_REQUEST
                }
                share::ShareError::Traversal(_) => StatusCode::BAD_REQUEST,
                share::ShareError::Io(ref m) if m == IMPORT_COLLISION => StatusCode::CONFLICT,
                share::ShareError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            json_response(code, &json!({"ok": false, "error": e.to_string()}))
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

/// Sentinel message for an id-collision-without-overwrite, mapped to a 409 by the
/// import handler.
const IMPORT_COLLISION: &str = "package id already exists (pass overwrite=1 to replace)";

/// Max COMPRESSED body for `POST /library/import` (64 MiB). The uncompressed
/// zip-bomb caps are enforced separately in `share::Archive::from_zip_bytes`.
const LIBRARY_IMPORT_BODY_LIMIT: usize = 64 * 1024 * 1024;

/// Allocate a fresh, urlsafe, non-colliding package id under `parent` (the
/// `worlds/` or `stories/` directory).
fn allocate_package_id(parent: &std::path::Path) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut n: u64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for _ in 0..64 {
        n = (n ^ (n >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        n ^= n >> 27;
        let mut v = n;
        let mut s = String::with_capacity(13);
        const ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        if v == 0 {
            s.push('0');
        }
        while v > 0 {
            s.push(ALPHABET[(v % 36) as usize] as char);
            v /= 36;
        }
        if !parent.join(&s).exists() {
            return s;
        }
    }
    // Astronomically unlikely fallthrough; n is mixed each loop.
    format!("import-{n:x}")
}

/// Resolve the destination id for an imported package: prefer the manifest id
/// when it is a safe segment; otherwise allocate a fresh one. Enforces the
/// overwrite-collision rule.
fn resolve_import_id(
    archive: &share::Archive,
    kind: share::PackageKind,
    parent: &std::path::Path,
    overwrite: bool,
) -> Result<String, share::ShareError> {
    let id = archive
        .manifest_id(kind)
        .filter(|s| validate_world_id_segment(s))
        .unwrap_or_else(|| allocate_package_id(parent));
    let dest = parent.join(&id);
    if dest.exists() && !overwrite {
        return Err(share::ShareError::Io(IMPORT_COLLISION.to_string()));
    }
    Ok(id)
}

/// Import a world archive into `worlds_dir`. Writes into a fresh temp directory
/// then atomically swaps it into place so a failed extraction never leaves a
/// partial package.
fn import_world_into(
    archive: &share::Archive,
    worlds_dir: &std::path::Path,
    overwrite: bool,
    config: &Config,
) -> Result<String, share::ShareError> {
    let id = resolve_import_id(archive, share::PackageKind::World, worlds_dir, overwrite)?;
    let dest = worlds_dir.join(&id);
    // GC the previous world's per-world RAG cache IFF we are replacing an
    // existing world id (only reachable with overwrite=1 — `resolve_import_id`
    // errors on a collision otherwise). A reimport under a reused id must never
    // serve the prior world's cached texts (RAG_PER_WORLD_TZ §2.3). Best-effort.
    if dest.exists() {
        gml_rag::delete_world_cache(config, &id);
    }
    std::fs::create_dir_all(worlds_dir).map_err(|e| share::ShareError::Io(e.to_string()))?;
    let staging = worlds_dir.join(format!(".import-{id}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    archive.extract_all(&staging)?;
    swap_in(&staging, &dest)?;
    Ok(id)
}

/// Import a story archive into `stories_dir`, also importing any baked `world/`
/// subtree into `worlds_dir`. Both writes go through staging dirs so a failure
/// leaves the library untouched.
fn import_story_into(
    archive: &share::Archive,
    stories_dir: &std::path::Path,
    worlds_dir: &std::path::Path,
    overwrite: bool,
    config: &Config,
) -> Result<String, share::ShareError> {
    let id = resolve_import_id(archive, share::PackageKind::Story, stories_dir, overwrite)?;
    let dest = stories_dir.join(&id);

    // Baked world (optional) first: validate + stage it, but only swap after the
    // story stages successfully.
    let baked = archive.has_baked_world();
    let world_subtree = archive.subtree("world/");
    let world_id = if baked {
        let wid = resolve_import_id(
            &world_subtree,
            share::PackageKind::World,
            worlds_dir,
            overwrite,
        )?;
        Some(wid)
    } else {
        None
    };

    std::fs::create_dir_all(stories_dir).map_err(|e| share::ShareError::Io(e.to_string()))?;
    let story_staging = stories_dir.join(format!(".import-{id}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&story_staging);
    // Story package without the baked world/ subtree.
    archive.extract_excluding(&story_staging, "world/")?;

    let world_staging = if let Some(wid) = &world_id {
        std::fs::create_dir_all(worlds_dir).map_err(|e| share::ShareError::Io(e.to_string()))?;
        let ws = worlds_dir.join(format!(".import-{wid}.{}.tmp", std::process::id()));
        let _ = std::fs::remove_dir_all(&ws);
        world_subtree.extract_all(&ws)?;
        // Rewrite the staged story.json's world_ref.id to the ACTUAL imported
        // world id so the bundle is internally consistent (the baked world is
        // imported under `wid`, which may differ from the manifest's original
        // ref). No-fallback: a rewrite failure aborts the import.
        rewrite_staged_story_world_ref(&story_staging, wid)?;
        Some(ws)
    } else {
        None
    };

    // Swap the baked WORLD in FIRST (the dependency), THEN the story — so a
    // failure can never leave a live story pointing at a missing world.
    if let (Some(ws), Some(wid)) = (&world_staging, &world_id) {
        let world_dest = worlds_dir.join(wid);
        // GC the previous world's per-world RAG cache IFF we are replacing an
        // existing world id (only reachable with overwrite=1 — `resolve_import_id`
        // errors on a collision otherwise). A reimport under a reused id must
        // never serve the prior world's cached texts (RAG_PER_WORLD_TZ §2.3),
        // mirroring `import_world_into`. Best-effort.
        if world_dest.exists() {
            gml_rag::delete_world_cache(config, wid);
        }
        swap_in(ws, &world_dest)?;
    }
    swap_in(&story_staging, &dest)?;
    Ok(id)
}

/// Import a character archive into `characters_dir` (`§К1.2`). Mirrors
/// `import_world_into` (staging + swap_in + 409-on-collision) but runs STRUCTURAL
/// validation BEFORE swap_in: `character.json` present with the right `format`,
/// `payload` is an object, `payload.player_character` is an object, and `title`
/// non-empty — otherwise a hard error and nothing is written to the library.
/// Deep stat validation is deferred to launch (lazy coercion), like worlds. No
/// per-world RAG cache GC (characters carry none).
fn import_character_into(
    archive: &share::Archive,
    characters_dir: &std::path::Path,
    overwrite: bool,
) -> Result<String, share::ShareError> {
    // Structural validation of the manifest BEFORE any id allocation / write.
    let manifest = archive.character_manifest().ok_or_else(|| {
        share::ShareError::Unrecognized("archive has no character.json".to_string())
    })?;
    validate_imported_character_manifest(&manifest)?;

    let id = resolve_import_id(
        archive,
        share::PackageKind::Character,
        characters_dir,
        overwrite,
    )?;
    let dest = characters_dir.join(&id);
    std::fs::create_dir_all(characters_dir).map_err(|e| share::ShareError::Io(e.to_string()))?;
    let staging = characters_dir.join(format!(".import-{id}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    archive.extract_all(&staging)?;
    swap_in(&staging, &dest)?;
    Ok(id)
}

/// Structural validation of an imported `character.json` (`§К1.2`): `format` is
/// the character tag, `title` non-empty after trim, `payload` is an object, and
/// `payload.player_character` is an object. Any failure is a hard
/// [`share::ShareError::Unrecognized`] (400) — the package never lands.
fn validate_imported_character_manifest(manifest: &Value) -> Result<(), share::ShareError> {
    let obj = manifest.as_object().ok_or_else(|| {
        share::ShareError::Unrecognized("character.json is not an object".to_string())
    })?;
    let format = obj.get("format").and_then(Value::as_str).unwrap_or("");
    if format != share::CHARACTER_FORMAT {
        return Err(share::ShareError::Unrecognized(format!(
            "character.json format {format:?} is not {:?}",
            share::CHARACTER_FORMAT
        )));
    }
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if title.is_empty() {
        return Err(share::ShareError::Unrecognized(
            "character.json title must be non-empty".to_string(),
        ));
    }
    let payload = obj
        .get("payload")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            share::ShareError::Unrecognized("character.json payload must be an object".to_string())
        })?;
    match payload.get("player_character") {
        Some(Value::Object(_)) => Ok(()),
        _ => Err(share::ShareError::Unrecognized(
            "character.json payload.player_character must be an object".to_string(),
        )),
    }
}

/// Rewrite the `world_ref.id` field of a staged `story.json` to `world_id` so an
/// imported story always references the world id it was actually imported under.
/// No-fallback: a missing/unparsable manifest is an error (the bundle would be
/// inconsistent otherwise).
fn rewrite_staged_story_world_ref(
    story_staging: &std::path::Path,
    world_id: &str,
) -> Result<(), share::ShareError> {
    let manifest_path = story_staging.join("story.json");
    let bytes = std::fs::read(&manifest_path).map_err(|e| share::ShareError::Io(e.to_string()))?;
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| {
        share::ShareError::Unrecognized(format!("story.json is not valid JSON: {e}"))
    })?;
    let obj = value.as_object_mut().ok_or_else(|| {
        share::ShareError::Unrecognized("story.json is not an object".to_string())
    })?;
    let world_ref = obj
        .entry("world_ref".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let world_ref = world_ref.as_object_mut().ok_or_else(|| {
        share::ShareError::Unrecognized("story.json world_ref is not an object".to_string())
    })?;
    world_ref.insert("id".to_string(), Value::String(world_id.to_string()));
    let serialized =
        serde_json::to_vec(&value).map_err(|e| share::ShareError::Io(e.to_string()))?;
    std::fs::write(&manifest_path, serialized).map_err(|e| share::ShareError::Io(e.to_string()))?;
    Ok(())
}

/// Atomically replace `dest` with `staging`: remove an existing `dest`, then
/// rename `staging` over it. On rename failure the staging dir is cleaned up.
fn swap_in(staging: &std::path::Path, dest: &std::path::Path) -> Result<(), share::ShareError> {
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(|e| share::ShareError::Io(e.to_string()))?;
    }
    if let Err(e) = std::fs::rename(staging, dest) {
        let _ = std::fs::remove_dir_all(staging);
        return Err(share::ShareError::Io(e.to_string()));
    }
    Ok(())
}

const TRANSCRIBE_BODY_LIMIT: usize = 32 * 1024 * 1024;

async fn post_transcribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "empty audio"}),
        );
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("audio/webm")
        .to_string();
    if let Some(sidecar) = state
        .sidecar
        .as_ref()
        .filter(|sidecar| sidecar.stt_enabled())
    {
        return match sidecar.transcribe(body.clone(), &content_type).await {
            Ok(text) => ok_json(&json!({"ok": true, "text": text, "provider": "local"})),
            Err(error) => json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"ok": false, "error": error.to_string(), "provider": "local"}),
            ),
        };
    }
    if gml_config::config::env_bool("GM_STT_ENABLED", false) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok":false, "provider":"local", "error":"Local transcription unavailable"}),
        );
    }
    let binding = active_model_binding(&state);
    let Some(registry) = state.store.connector_registry() else {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": "model connectors are not initialized"}),
        );
    };
    match registry
        .transcribe(binding.connector_id(), &body, &content_type, None)
        .await
    {
        Ok(text) => ok_json(&json!({"ok": true, "text": text})),
        Err(error) => {
            let provider_status = error.http_status();
            let response_status =
                if matches!(&error, gml_llm::ConnectorError::UnsupportedOperation { .. }) {
                    StatusCode::NOT_IMPLEMENTED
                } else {
                    provider_status
                        .and_then(|status| StatusCode::from_u16(status).ok())
                        .unwrap_or(StatusCode::BAD_GATEWAY)
                };
            json_response(
                response_status,
                &json!({
                    "ok": false,
                    "error": error.to_string(),
                    "status": provider_status,
                    "connector_id": binding.connector_id(),
                }),
            )
        }
    }
}

async fn post_tts(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    let text = body_str(&data, "text");
    if text.is_empty() {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": "empty text"}),
        );
    }
    match data.get("provider").and_then(Value::as_str) {
        Some("openai") => return openai_tts::speech(&state, &data, text).await,
        Some("voicestudio" | "omnivoice") => {
            return voice_studio::speech(&state, &data, text).await
        }
        _ => {}
    }
    // Resolve the voice (explicit / role / npc gender), mirroring the handler.
    let explicit = data
        .get("voice")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let voice = if matches!(explicit.as_str(), "gm" | "male" | "female") {
        explicit
    } else {
        let role = data
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let npc_id = body_str(&data, "npc_id");
        if role == "gm" || npc_id.is_empty() {
            "gm".to_string()
        } else {
            // Look up the NPC's pronouns from the active session.
            let pronouns = npc_pronouns(&state, &npc_id).await;
            gml_audio::npc_voice(&pronouns).to_string()
        }
    };

    let dir = gml_audio::tts::cache_dir();
    let fmt = tts_format();

    // Disk-cache hit -> no sidecar.
    if let Some(clip) = cache_lookup(&dir, &voice, &text, fmt) {
        return tts_clip_response(clip.bytes, clip.content_type, &voice);
    }
    if !state.settings.local_tts_enabled(None) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": "TTS is disabled"}),
        );
    }
    if !local_tts_available(&state) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "error": "Local TTS is not installed. Run setup.cmd with the Voice or Full profile."
            }),
        );
    }

    let stream = bool_from_body(data.get("stream"), false);
    if stream {
        // cache miss + streaming requested -> head-first PCM proxy, cache after.
        match gml_audio::tts::stream_open(&state.http, &text, &voice).await {
            Ok(pcm_stream) => {
                return pcm_stream_response(pcm_stream, voice, text, dir, fmt);
            }
            Err(e) => {
                return json_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &json!({"ok": false, "error": format!("TTS service is unavailable: {e}")}),
                );
            }
        }
    }

    // cache miss, non-stream -> /speak synth, compress, cache, return.
    match tts_synth(&state.http, &text, &voice).await {
        Ok(wav) => {
            let clip = compress_audio(wav, fmt).await;
            cache_store(&dir, &voice, &text, &clip.bytes, clip.ext);
            tts_clip_response(clip.bytes, clip.content_type, &voice)
        }
        Err(e) => json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"ok": false, "error": format!("TTS service is unavailable: {e}")}),
        ),
    }
}

fn tts_clip_response(bytes: Vec<u8>, content_type: &str, voice: &str) -> Response {
    let mut resp = Response::new(Body::from(bytes));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).unwrap_or(HeaderValue::from_static("audio/ogg")),
    );
    resp.headers_mut().insert(
        HeaderName::from_static("x-tts-voice"),
        HeaderValue::from_str(voice).unwrap_or(HeaderValue::from_static("gm")),
    );
    resp
}

/// Stream PCM head-first from the sidecar, accumulating for a post-stream cache.
fn pcm_stream_response(
    pcm_stream: gml_audio::tts::PcmStream,
    voice: String,
    text: String,
    dir: std::path::PathBuf,
    fmt: gml_audio::TtsFormat,
) -> Response {
    use futures::StreamExt;
    let sr = pcm_stream.sample_rate;
    let upstream = pcm_stream.response.bytes_stream();
    let voice_hdr = voice.clone();
    let body_stream = async_stream::stream! {
        let mut acc: Vec<u8> = Vec::new();
        let mut completed = true;
        let mut upstream = upstream;
        while let Some(chunk) = upstream.next().await {
            match chunk {
                Ok(bytes) => {
                    acc.extend_from_slice(&bytes);
                    yield Ok::<Bytes, std::io::Error>(bytes);
                }
                Err(_) => {
                    completed = false;
                    break;
                }
            }
        }
        if completed && !acc.is_empty() {
            gml_audio::tts::finalize_stream_cache(&dir, &voice, &text, &acc, sr, fmt).await;
        }
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/pcm"));
    headers.insert(
        HeaderName::from_static("x-sample-rate"),
        HeaderValue::from_str(&sr.to_string()).unwrap_or(HeaderValue::from_static("24000")),
    );
    headers.insert(
        HeaderName::from_static("x-tts-voice"),
        HeaderValue::from_str(&voice_hdr).unwrap_or(HeaderValue::from_static("gm")),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    (headers, Body::from_stream(body_stream)).into_response()
}

/// Look up an NPC's pronouns from the active session (for voice mapping).
async fn npc_pronouns(state: &AppState, npc_id: &str) -> String {
    let npc_id = npc_id.to_string();
    with_active(state, move |rt| {
        rt.session
            .world
            .npcs
            .get(&npc_id)
            .map(|n| n.pronouns.clone())
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

async fn post_codex_login(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    let id = ConnectorId::new("codex").expect("codex connector id is valid");
    let ui_language = request_ui_locale(&headers).map(UiLocale::code);
    match registry.start_auth(&id, "chatgpt", ui_language).await {
        Ok(start) => {
            let auth = registry.auth_status(&id).await.ok();
            ok_json(&json!({
                "ok": true,
                "start": start,
                "auth": auth.as_ref().map(legacy_codex_auth_payload),
            }))
        }
        Err(error) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

async fn post_codex_logout(State(state): State<AppState>) -> Response {
    let Some(registry) = state.store.connector_registry() else {
        return not_found();
    };
    let id = ConnectorId::new("codex").expect("codex connector id is valid");
    match registry.logout_auth(&id).await {
        Ok(()) => {
            let auth = registry.auth_status(&id).await.ok();
            ok_json(&json!({
                "ok": true,
                "auth": auth.as_ref().map(legacy_codex_auth_payload),
            }))
        }
        Err(error) => json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "error": error.to_string()}),
        ),
    }
}

// =========================================================================
// debug mutators
// =========================================================================

/// Shared body for the debug mutators that return the fresh debug payload.
async fn debug_mutate<F>(state: &AppState, f: F) -> Response
where
    F: FnOnce(&mut DialogRuntime, &Config, &RuntimeSettings) -> Value + Send + 'static,
{
    let chat_id = match active_chat(state) {
        Ok(chat_id) => chat_id,
        Err(response) => return response,
    };
    let cfg = state.config.clone();
    let settings = state.settings.clone();
    match with_chat_saved(state, chat_id, move |rt| {
        let value = f(rt, &cfg, &settings);
        if value["ok"] == false {
            Err(value)
        } else {
            Ok(value)
        }
    })
    .await
    {
        Ok(Ok(value)) => ok_json(&value),
        Ok(Err(value)) => json_response(StatusCode::BAD_REQUEST, &value),
        Err(resp) => resp,
    }
}

async fn post_debug_roll(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let w = &mut rt.session.world;
        if w.ruleset() != Ruleset::DndLegacy {
            return json!({"ok":false,"error":"Dice overrides require D&D rules."});
        }
        if data.contains_key("next") {
            w.forced_die_next = die_or_none(data.get("next"));
        }
        if data.contains_key("all") {
            w.forced_die_all = die_or_none(data.get("all"));
        }
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_fact(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let text = data.get("text").and_then(Value::as_str).unwrap_or("");
        let kind = data
            .get("kind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("public");
        rt.session.world.add_fact(text, kind);
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_fact_delete(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let id = data.get("id").and_then(Value::as_str).unwrap_or("");
        rt.session.world.remove_fact(id);
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_player(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let fields = data.get("fields").cloned().unwrap_or(Value::Null);
        let fields = if fields.is_object() {
            fields
        } else {
            Value::Object(Map::new())
        };
        let reason = data
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("debug edit");
        if let Err(error) = rt.session.world.validate_character_fields(&fields) {
            return json!({"ok":false,"error":error});
        }
        let result = rt.session.world.update_player_character(&fields, reason);
        if result["ok"] == false {
            return result;
        }
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_npc(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let npc_id = data
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match rt.session.try_apply_debug_edit(&npc_id, &Value::Object(data.clone())) {
            Ok(()) => payload::debug_data(rt, cfg, settings),
            Err(error) => json!({"ok":false,"error":error}),
        }
    })
    .await
}

async fn post_debug_story(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let w = &mut rt.session.world;
        if let Some(v) = data.get("title").and_then(Value::as_str) {
            w.set_story_title(v);
        }
        if let Some(v) = data.get("story_brief").and_then(Value::as_str) {
            w.set_story_brief(v);
        }
        if let Some(v) = data.get("public_intro").and_then(Value::as_str) {
            w.set_public_intro(v);
        }
        if let Some(v) = data.get("hidden_truth").and_then(Value::as_str) {
            w.set_hidden_truth(v);
        }
        if let Some(v) = data.get("hidden_events") {
            w.set_hidden_events(v);
        }
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_scene(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let patch = match data.get("patch") {
            Some(Value::Object(_)) => data.get("patch").unwrap().clone(),
            _ => Value::Object(data.clone()),
        };
        let result = rt.session.world.patch_scene(&patch);
        if result.get("ok").and_then(Value::as_bool) == Some(false) {
            result
        } else {
            payload::debug_data(rt, cfg, settings)
        }
    })
    .await
}

async fn post_debug_state_record(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let null = Value::Null;
        rt.session.world.apply_state_memory_record_batch(
            data.get("add").unwrap_or(&null),
            data.get("update").unwrap_or(&null),
            data.get("delete").unwrap_or(&null),
            data.get("hard_delete")
                .map(gml_orchestrator::truthy)
                .unwrap_or(false),
        );
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

async fn post_debug_rumor(State(state): State<AppState>, body: Bytes) -> Response {
    let data = parse_body(&body);
    debug_mutate(&state, move |rt, cfg, settings| {
        let w = &mut rt.session.world;
        let action = data
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        match action.as_str() {
            "add" => {
                w.add_debug_rumor(
                    data.get("speaker").and_then(Value::as_str).unwrap_or(""),
                    data.get("text").and_then(Value::as_str).unwrap_or(""),
                    gml_orchestrator::session::RUMORS_CAP,
                );
            }
            "delete" => {
                w.remove_rumor(data.get("seq").unwrap_or(&Value::Null));
            }
            "confirm" => {
                let confirmed = data
                    .get("confirmed")
                    .map(gml_orchestrator::truthy)
                    .unwrap_or(true);
                w.set_rumor_confirmed(data.get("seq").unwrap_or(&Value::Null), confirmed);
            }
            _ => {}
        }
        payload::debug_data(rt, cfg, settings)
    })
    .await
}

// =========================================================================
// fallback (unknown route -> 404 / index for /index*)
// =========================================================================

async fn fallback_handler(
    State(state): State<AppState>,
    req: axum::http::Request<Body>,
) -> Response {
    let path = req.uri().path();
    if req.method() == axum::http::Method::GET && path.starts_with("/index") {
        let _ = active_chat(&state);
        return serve_index(
            &state,
            request_ui_locale(req.headers()).unwrap_or(UiLocale::English),
        );
    }
    not_found()
}

// =========================================================================
// small helpers
// =========================================================================

fn die_or_none(value: Option<&Value>) -> Option<i64> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => {
            let n = v
                .as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()));
            n.map(|x| x.max(1))
        }
    }
}

/// Build a seeded session (`_seeded_session`).
fn build_session(
    client: Arc<dyn Backend>,
    world: World,
    client_factory: &gml_orchestrator::ClientFactory,
    cfg: &Config,
    binding: ModelBinding,
) -> Session {
    let mut session =
        Session::with_world_binding(client.clone(), world, client_factory.clone(), binding);
    session.compaction = CompactionThresholds::from_config(cfg);
    session.client_session_id = client.session_id();
    session.client_thread_id = client.thread_id();
    session
}

/// Build a story session with the same live connector semantics as every other
/// chat shape. There is no placeholder that can later rebind the history.
fn story_session(
    client: Arc<dyn Backend>,
    world: World,
    client_factory: &gml_orchestrator::ClientFactory,
    cfg: &Config,
    binding: ModelBinding,
) -> Session {
    let mut session = Session::with_world_binding(client, world, client_factory.clone(), binding);
    session.compaction = CompactionThresholds::from_config(cfg);
    session
}

/// `_list_models(client)`.
async fn list_models(client: &dyn Backend, cfg: &Config) -> Vec<Value> {
    let models = client.list_models().await;
    if !models.is_empty() {
        return models;
    }
    let model = {
        let m = client.model();
        if m.is_empty() {
            if cfg.model.is_empty() {
                "default".to_string()
            } else {
                cfg.model.clone()
            }
        } else {
            m
        }
    };
    vec![json!({"id": model, "name": model, "supported": true})]
}

/// Collapse a `spawn_blocking` of a `Result<Value, StoreError>` into a Response.
fn join_json(
    res: Result<Result<Value, gml_persistence::StoreError>, tokio::task::JoinError>,
) -> Response {
    match res {
        Ok(Ok(v)) => ok_json(&v),
        Ok(Err(e)) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": e.to_string()}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "error": format!("join error: {e}")}),
        ),
    }
}

// =========================================================================
// run_http / run_https
// =========================================================================

/// `run_http(addr, router)` — serve plain HTTP (Tauri loopback / `--server`
/// without TLS). Binds and serves until the process is killed.
pub async fn run_http(addr: std::net::SocketAddr, router: Router) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
}

/// `run_https(addr, router, cert_dir)` — serve the dual HTTP/HTTPS LAN listener
/// with the 1-byte TLS sniff (`0x16` -> TLS handshake; else 308-redirect to
/// https). Ports `tls_cert.py` + the `_SniffingHTTPSServer` peek logic.
pub async fn run_https(
    addr: std::net::SocketAddr,
    router: Router,
    cert_dir: &std::path::Path,
) -> std::io::Result<()> {
    let acceptor = tls::acceptor(tls::ensure_self_signed(cert_dir))?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    serve_with_tls(listener, router, acceptor, true).await
}

async fn serve_with_tls(
    listener: tokio::net::TcpListener,
    router: Router,
    acceptor: tokio_rustls::TlsAcceptor,
    redirect_http: bool,
) -> std::io::Result<()> {
    let make_service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();

    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let acceptor = acceptor.clone();
        let mut make_service = make_service.clone();
        tokio::spawn(async move {
            // Peek the first byte: 0x16 = TLS ClientHello.
            let mut first = [0u8; 1];
            let n = match stream.peek(&mut first).await {
                Ok(n) => n,
                Err(_) => return,
            };
            if n == 1 && first[0] == 0x16 {
                if let Ok(tls_stream) = acceptor.accept(stream).await {
                    serve_conn(tls_stream, &mut make_service, peer).await;
                }
            } else if redirect_http {
                redirect_plaintext_to_https(stream).await;
            } else if n > 0 {
                serve_conn(stream, &mut make_service, peer).await;
            }
        });
    }
}

async fn serve_conn<S>(
    stream: S,
    make_service: &mut axum::extract::connect_info::IntoMakeServiceWithConnectInfo<
        Router,
        std::net::SocketAddr,
    >,
    peer: std::net::SocketAddr,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use hyper::service::service_fn;
    use hyper_util::rt::{TokioExecutor, TokioIo};
    use tower::Service;

    let tower_service = match make_service.call(peer).await {
        Ok(s) => s,
        Err(_) => return,
    };
    let io = TokioIo::new(stream);
    let hyper_service = service_fn(move |req: axum::http::Request<hyper::body::Incoming>| {
        let mut svc = tower_service.clone();
        async move {
            let req = req.map(Body::new);
            svc.call(req).await
        }
    });
    let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
        .serve_connection_with_upgrades(io, hyper_service)
        .await;
}

/// Read just enough of a plaintext request to find the Host, then 308-redirect
/// to `https://host{path}`.
async fn redirect_plaintext_to_https<S>(mut stream: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await.unwrap_or(0);
    let text = String::from_utf8_lossy(&buf[..n]);
    let mut path = "/".to_string();
    let mut host = String::new();
    for (i, line) in text.lines().enumerate() {
        if i == 0 {
            // "GET /path HTTP/1.1"
            let mut parts = line.split_whitespace();
            let _method = parts.next();
            if let Some(p) = parts.next() {
                path = p.to_string();
            }
        } else if let Some(h) = line
            .strip_prefix("Host:")
            .or_else(|| line.strip_prefix("host:"))
        {
            host = h.trim().to_string();
        }
    }
    if host.is_empty() {
        return;
    }
    let location = format!("https://{host}{path}");
    let response = format!(
        "HTTP/1.1 308 Permanent Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

fn load_certs(
    path: &std::path::Path,
) -> std::io::Result<Vec<rustls::pki_types::CertificateDer<'static>>> {
    let pem = std::fs::read(path)?;
    let mut reader = std::io::BufReader::new(&pem[..]);
    rustls_pemfile::certs(&mut reader).collect::<Result<Vec<_>, _>>()
}

fn load_key(path: &std::path::Path) -> std::io::Result<rustls::pki_types::PrivateKeyDer<'static>> {
    let pem = std::fs::read(path)?;
    let mut reader = std::io::BufReader::new(&pem[..]);
    rustls_pemfile::private_key(&mut reader)?.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "no private key in PEM")
    })
}

#[cfg(test)]
mod localization_tests {
    use super::*;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[test]
    fn accept_language_uses_quality_and_regional_tags() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::ACCEPT_LANGUAGE,
            HeaderValue::from_static("ru-RU;q=0.4, en-US;q=0.9"),
        );
        assert_eq!(request_ui_locale(&headers), Some(UiLocale::English));

        headers.insert(
            header::ACCEPT_LANGUAGE,
            HeaderValue::from_static("de, ru;q=0.8, en;q=0"),
        );
        assert_eq!(request_ui_locale(&headers), Some(UiLocale::Russian));
        assert_eq!(request_ui_locale(&HeaderMap::new()), None);
    }

    #[test]
    fn placeholder_and_content_fallbacks_use_independent_languages() {
        let english_page = placeholder_html(UiLocale::English);
        assert!(english_page.contains("<html lang=\"en\">"));
        assert!(english_page.contains("frontend has not been built"));
        assert!(!english_page.contains("Фронтенд"));

        assert_eq!(
            story_title_from_draft(&Value::Null, "", ContentLocale::English),
            "New Story"
        );
        assert_eq!(
            character_title_from_draft(&Value::Null, "", ContentLocale::Russian),
            "Персонаж"
        );
    }

    #[test]
    fn presentation_localization_changes_only_reserved_defaults() {
        let mut value = json!({
            "chats": [
                {"title": "Новый чат"},
                {"title": "Новый чат — ветка"},
                {"title": "Моя история — ветка"},
                {"title": "Авторское название"}
            ],
            "worlds": [{"title": "Новый мир"}, {"title": "Туманный город"}],
        });
        localize_presentation_value(&mut value, UiLocale::English);
        assert_eq!(value["chats"][0]["title"], "New Chat");
        assert_eq!(value["chats"][1]["title"], "New Chat — branch");
        assert_eq!(value["chats"][2]["title"], "Моя история — branch");
        assert_eq!(value["chats"][3]["title"], "Авторское название");
        assert_eq!(value["worlds"][0]["title"], "New World");
        assert_eq!(value["worlds"][1]["title"], "Туманный город");
    }

    #[test]
    fn character_architect_story_context_uses_content_locale() {
        let directory = tempfile::tempdir().expect("tempdir");
        let store = StoryStore::new(directory.path()).expect("open story store");
        let story_id = store.default_story_id();

        let russian = story_public_for_character(&store, story_id, ContentLocale::Russian)
            .expect("russian story context");
        let english = story_public_for_character(&store, story_id, ContentLocale::English)
            .expect("english story context");
        let expected_metadata = store
            .story_metadata_for_locale(story_id, ContentLocale::English)
            .expect("english metadata");
        let expected_seed = store
            .seed_for_locale(story_id, ContentLocale::English)
            .expect("english seed");

        assert_eq!(english["title"], expected_metadata["title"]);
        assert_eq!(english["description"], expected_metadata["description"]);
        assert_eq!(english["story_brief"], expected_seed["story_brief"]);
        assert_eq!(english["public_intro"], expected_seed["public_intro"]);
        assert_ne!(russian["title"], english["title"]);
        assert_ne!(russian["story_brief"], english["story_brief"]);
    }

    #[tokio::test]
    async fn middleware_localizes_http_errors_and_keeps_diagnostic_detail() {
        let app = Router::new()
            .route(
                "/error",
                get(|| async {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &json!({"ok": false, "error": "title is required"}),
                    )
                }),
            )
            .layer(axum::middleware::from_fn(localize_http_error_response));

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/error")
                    .header(header::ACCEPT_LANGUAGE, "en-US")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CONTENT_LANGUAGE).unwrap(),
            "en"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"], "Enter a title.");
        assert_eq!(value["detail"], "title is required");
    }

    #[tokio::test]
    async fn missing_accept_language_preserves_raw_error_contract() {
        let app = Router::new()
            .route(
                "/error",
                get(|| async {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &json!({"ok": false, "error": "title is required"}),
                    )
                }),
            )
            .layer(axum::middleware::from_fn(localize_http_error_response));
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/error")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"], "title is required");
        assert!(value.get("detail").is_none());
    }
}

#[cfg(test)]
mod connector_history_tests {
    use super::*;

    fn binding(connector: &str, model: &str) -> ModelBinding {
        ModelBinding::new(ConnectorId::new(connector).unwrap(), model).unwrap()
    }

    #[test]
    fn architect_state_distinguishes_new_from_legacy_bound_history() {
        let fresh = architect_state_parts(None).unwrap();
        assert!(!fresh.state_exists);

        let legacy = architect_state_parts(Some(json!({"messages": []}))).unwrap();
        assert!(legacy.state_exists);
        assert!(legacy.model_binding.is_none());

        let default = binding("codex", "gpt-test");
        assert_eq!(architect_public_state(None, &default).unwrap().1, None);
        assert_eq!(
            architect_public_state(Some(json!({"messages": []})), &default)
                .unwrap()
                .1,
            Some(default.into())
        );
    }

    #[test]
    fn malformed_architect_binding_is_never_silently_dropped() {
        let result = architect_state_parts(Some(json!({
            "model_binding": {"connector_id": "../xai", "model_id": "grok"}
        })));
        assert!(result.is_err());
    }

    #[test]
    fn architect_model_change_discards_provider_cache_identity() {
        let stored = ArchitectStateParts {
            state_exists: true,
            cache_session_id: Some("session-old".to_string()),
            cache_thread_id: Some("thread-old".to_string()),
            model_binding: Some(binding("xai", "grok-old").into()),
            ..ArchitectStateParts::default()
        };

        assert_eq!(
            architect_cache_ids(&stored, &binding("xai", "grok-old")),
            (
                Some("session-old".to_string()),
                Some("thread-old".to_string())
            )
        );
        assert_eq!(
            architect_cache_ids(&stored, &binding("xai", "grok-new")),
            (None, None)
        );
    }

    #[test]
    fn architect_state_persists_connector_owned_assistant_metadata() {
        let assistant = json!({
            "role": "assistant",
            "content": "done",
            "_gml_xai_reasoning": {
                "items": [{"id": "rs_1", "encrypted_content": "cipher"}]
            }
        });
        let state = architect_state_value(
            Vec::new(),
            vec![
                json!({"role": "user", "content": " next ", "untrusted": true}),
                assistant.clone(),
            ],
            None,
            None,
            &binding("xai", "grok").into(),
        );

        assert_eq!(
            state["model_history"],
            json!([
                {"role": "user", "content": "next"},
                assistant,
            ])
        );
    }
}

#[cfg(test)]
mod chat_concurrency_tests {
    use super::*;
    use gml_mock::MockClient;

    fn test_fingerprint() -> TurnFingerprint {
        TurnFingerprint {
            movement_mode: String::new(),
            text: "Проверка границы сохранения".to_string(),
            legacy_resume: false,
            history: None,
        }
    }

    #[test]
    fn registry_replaces_finished_control_pinned_by_slow_subscriber() {
        let registry = TurnRegistry::default();
        let key = TurnRequestKey::new("shared", "chat", "req");
        let first = match registry.register(key.clone(), test_fingerprint()) {
            TurnRegistration::New(control) => control,
            _ => panic!("first registration must be fresh"),
        };
        // A live duplicate attaches.
        assert!(matches!(
            registry.register(key.clone(), test_fingerprint()),
            TurnRegistration::InFlight(_)
        ));
        // The turn ends without a commit while a subscriber still pins the
        // Arc: a retry must re-execute, not attach to the stale feed.
        first.finish(TurnDone::failed("req".to_string(), true));
        let second = match registry.register(key.clone(), test_fingerprint()) {
            TurnRegistration::New(control) => control,
            _ => panic!("retry after a finished turn must re-register"),
        };
        assert!(!second.is_finished());
        drop(first);
    }

    #[test]
    fn registry_active_for_chat_prefers_latest_live_turn() {
        let registry = TurnRegistry::default();
        let first = match registry.register(
            TurnRequestKey::new("shared", "chat", "req-a"),
            test_fingerprint(),
        ) {
            TurnRegistration::New(control) => control,
            _ => panic!("fresh registration"),
        };
        let second = match registry.register(
            TurnRequestKey::new("shared", "chat", "req-b"),
            test_fingerprint(),
        ) {
            TurnRegistration::New(control) => control,
            _ => panic!("fresh registration"),
        };
        let (active, _) = registry
            .active_for_chat("shared", "chat")
            .expect("two live turns");
        assert_eq!(active, "req-b", "the newest live turn wins");
        second.finish(TurnDone::failed("req-b".to_string(), true));
        let (active, _) = registry
            .active_for_chat("shared", "chat")
            .expect("first turn still live");
        assert_eq!(active, "req-a", "finished turns are not active");
        first.finish(TurnDone::failed("req-a".to_string(), true));
        assert!(registry.active_for_chat("shared", "chat").is_none());
    }

    #[test]
    fn registry_blocks_registration_while_chat_delete_pending() {
        let registry = Arc::new(TurnRegistry::default());
        let guard = registry.begin_chat_delete("shared", "chat");
        assert!(matches!(
            registry.register(
                TurnRequestKey::new("shared", "chat", "req"),
                test_fingerprint()
            ),
            TurnRegistration::ChatDeleting
        ));
        drop(guard);
        assert!(matches!(
            registry.register(
                TurnRequestKey::new("shared", "chat", "req"),
                test_fingerprint()
            ),
            TurnRegistration::New(_)
        ));
    }

    fn state(tmp: &tempfile::TempDir) -> AppState {
        let mut config = Config::from_env();
        config.backend = "mock".to_string();
        config.rag_enabled = false;
        let config = Arc::new(config);
        let settings = Arc::new(RuntimeSettings::new(
            &config,
            tmp.path().join("settings.json"),
        ));
        let factory: gml_orchestrator::ClientFactory =
            Arc::new(|| Arc::new(MockClient::new()) as Arc<dyn Backend>);
        let store = Arc::new(
            DialogStore::new(
                tmp.path().join("dialogs.sqlite3").to_string_lossy(),
                factory,
                config.clone(),
            )
            .unwrap(),
        );
        let library = tmp.path().join("library");
        AppState {
            store,
            world_store: Arc::new(WorldStore::new(&library).unwrap()),
            story_store: Arc::new(std::sync::Mutex::new(StoryStore::new(&library).unwrap())),
            character_store: Arc::new(std::sync::Mutex::new(
                CharacterStore::new(&library).unwrap(),
            )),
            config,
            settings,
            http: reqwest::Client::new(),
            voice_studio: Default::default(),
            image_api: None,
            sidecar: None,
            locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            turn_registry: Arc::new(TurnRegistry::default()),
            architect_registry: Arc::new(ArchitectRegistry::default()),
            bestiary_generations: Default::default(),
            atlas_jobs: Default::default(),
            index_html: Arc::new(None),
        }
    }

    #[tokio::test]
    async fn persisted_story_payload_returns_catalog_in_requested_content_locale() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(&tmp);
        let (story_id, english_catalog, russian_catalog) = {
            let mut store = state.story_store.lock().unwrap();
            let created = store
                .create_bound_story(
                    "Authored Story",
                    "",
                    "authored",
                    StoryWorldRef {
                        id: "test-world".to_string(),
                        version: 1,
                    },
                    Value::Object(Map::new()),
                )
                .unwrap();
            (
                created["id"].as_str().unwrap().to_string(),
                store
                    .list_stories_for_locale(ContentLocale::English)
                    .into_iter()
                    .map(Value::Object)
                    .filter(|row| package_rules::row(row) == Ok(Ruleset::DndLegacy))
                    .collect::<Vec<_>>(),
                store
                    .list_stories_for_locale(ContentLocale::Russian)
                    .into_iter()
                    .map(Value::Object)
                    .filter(|row| package_rules::row(row) == Ok(Ruleset::DndLegacy))
                    .collect::<Vec<_>>(),
            )
        };
        let resolved = ResolvedStoryWorld {
            world_id: "unused-for-existing-story".to_string(),
            world_version: 1,
            lore_block: String::new(),
        };

        let (_, _, stories) = persist_story_payload(
            &state,
            Some(story_id),
            Ruleset::DndLegacy,
            &resolved,
            "",
            None,
            ContentLocale::English,
            None,
        )
        .await
        .unwrap_or_else(|response| panic!("story payload failed: {}", response.status()));

        assert_eq!(stories, english_catalog);
        assert_ne!(stories, russian_catalog);
    }

    #[test]
    fn resource_locks_reuse_live_entries_and_prune_stale_batches() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(&tmp);

        let live = state.resource_lock("chat:live".to_string());
        let same = state.resource_lock("chat:live".to_string());
        assert!(Arc::ptr_eq(&live, &same));
        drop(same);
        drop(live);
        state.locks.lock().unwrap().clear();

        for index in 0..64 {
            drop(state.resource_lock(format!("chat:stale-{index}")));
        }
        assert_eq!(state.locks.lock().unwrap().len(), 64);

        let current = state.resource_lock("chat:current".to_string());
        let locks = state.locks.lock().unwrap();
        assert_eq!(locks.len(), 1);
        let stored = locks.get("chat:current").unwrap().upgrade().unwrap();
        assert!(Arc::ptr_eq(&current, &stored));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancellation_fence_makes_cancel_vs_sqlite_commit_deterministic() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(&tmp);
        let scope = "shared";
        let chat_id = state.store.get_active(scope).unwrap();
        let request_id = "commit-fence-race";
        let mut runtime = state.store.load_chat(scope, &chat_id).unwrap();
        runtime.turn_count += 1;
        runtime.session.turn = runtime.turn_count;
        runtime.transcript.push(json!({
            "turn": runtime.turn_count,
            "request_id": request_id,
            "event": {
                "kind": "player",
                "agent": "Player",
                "data": "Проверка границы сохранения",
            },
        }));

        let control = Arc::new(TurnControl::new(test_fingerprint(), 0));
        let save_control = control.clone();
        let store = state.store.clone();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let save = tokio::task::spawn_blocking(move || {
            save_control.commit(|| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                store.save_owned(runtime)
            })
        });
        tokio::task::spawn_blocking(move || {
            entered_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("save did not acquire commit fence")
        })
        .await
        .unwrap();

        control.request_cancellation();
        let wait_control = control.clone();
        let mut cancel_wait = tokio::task::spawn_blocking(move || wait_control.wait_for_commit());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut cancel_wait)
                .await
                .is_err(),
            "cancel acknowledgement must wait for a save that already owns the fence"
        );

        release_tx.send(()).unwrap();
        match save.await.unwrap() {
            Ok(Ok(())) => {}
            other => panic!("commit winner failed: {other:?}"),
        }
        cancel_wait.await.unwrap();
        let saved = state.store.load_chat(scope, &chat_id).unwrap();
        assert_eq!(
            committed_turn_for_request(&saved.transcript, request_id),
            Some(1),
            "a commit that entered first remains canonical"
        );

        let cancel_winner = TurnControl::new(test_fingerprint(), 0);
        cancel_winner.request_cancellation();
        let save_called = AtomicBool::new(false);
        assert!(cancel_winner
            .commit(|| save_called.store(true, Ordering::Release))
            .is_err());
        assert!(!save_called.load(Ordering::Acquire));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn delete_waits_for_a_detached_chat_write() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(&tmp);
        let scope = chat_scope_id();
        let chat = state.store.get_active(&scope).unwrap();
        let guard = state.chat_lock(&chat).lock_owned().await;
        let runtime = state.store.take_for_update(&scope, &chat).unwrap();
        let mut delete = Box::pin(post_delete_chat(State(state.clone()), AxPath(chat.clone())));
        assert!(tokio::time::timeout(std::time::Duration::from_millis(100), &mut delete)
            .await
            .is_err());
        assert!(state.store.chat_exists(&scope, &chat).unwrap());
        state.store.save_owned(runtime).unwrap();
        drop(guard);
        assert_eq!(delete.await.status(), StatusCode::OK);
        assert!(!state.store.chat_exists(&scope, &chat).unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn debug_mutation_saves_resolved_chat_during_active_switch() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(&tmp);
        let scope = chat_scope_id();
        let chat_a = state
            .store
            .create_chat(&scope, None, None, 0, Some("A"), None, true)
            .unwrap();
        let chat_b = state
            .store
            .create_chat(&scope, None, None, 0, Some("B"), None, false)
            .unwrap();

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mutation_state = state.clone();
        let mutation = tokio::spawn(async move {
            debug_mutate(&mutation_state, move |runtime, _, _| {
                runtime.session.last_player_action = "ACTIVE_SWITCH_SENTINEL".to_string();
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                json!({"ok": true})
            })
            .await
        });

        tokio::task::spawn_blocking(move || started_rx.recv().unwrap())
            .await
            .unwrap();
        let switch_store = state.store.clone();
        let switch_scope = scope.clone();
        let switch = tokio::task::spawn_blocking(move || {
            switch_store
                .activate_chat(&switch_scope, &chat_b)
                .expect("activate B")
        });
        assert!(switch.await.unwrap());
        release_tx.send(()).unwrap();

        let response = mutation.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let saved_a = state.store.load_chat(&scope, &chat_a).unwrap();
        assert_eq!(saved_a.session.last_player_action, "ACTIVE_SWITCH_SENTINEL");
    }
}

#[cfg(test)]
mod dialog_visual_tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{
        decorate_player_state_visuals, decorate_scene_event_with_visual, dialog_visual_asset,
        is_transient_turn_event, normalize_character_portrait_ref, rewrite_character_asset_url,
        safe_dialog_visual_url, scene_visual_key, PLAYER_VISUAL_ID,
    };
    use gml_persistence::{DialogVisualAsset, DialogVisualAssets};
    use gml_types::{event_kind, Event};
    use gml_world::SceneState;
    use serde_json::{json, Value};

    #[test]
    fn saved_generation_response_becomes_dialog_asset() {
        let asset = dialog_visual_asset(&json!({
            "provider": "grok",
            "model": "grok-imagine-image",
            "images": [{"url": "/image-files/run/image_0.jpg"}],
        }))
        .expect("asset");
        assert_eq!(asset.url, "/image-files/run/image_0.jpg");
        assert_eq!(asset.provider, "grok");
        assert_eq!(asset.model, "grok-imagine-image");
    }

    #[test]
    fn character_package_portrait_rewrites_for_ui_and_normalizes_for_storage() {
        let mut character = json!({
            "id": "hero_1",
            "payload": {"player_character": {
                "name": "Ада",
                "portrait_url": "assets/portrait_test.png"
            }}
        });
        rewrite_character_asset_url(&mut character);
        let served = character["payload"]["player_character"]["portrait_url"]
            .as_str()
            .unwrap();
        assert_eq!(served, "/character-assets/hero_1/portrait_test.png");
        assert_eq!(safe_dialog_visual_url(served).as_deref(), Some(served));

        let player = character["payload"]["player_character"]
            .as_object()
            .unwrap();
        let mut player = Value::Object(player.clone());
        normalize_character_portrait_ref("hero_1", &mut player).expect("normalize portrait");
        assert_eq!(player["portrait_url"], "assets/portrait_test.png");
    }

    #[test]
    fn scene_visual_key_prefers_stable_location_id() {
        let scene = SceneState {
            scene_id: "scene-1".to_string(),
            location_id: "place-1".to_string(),
            title: "Площадь".to_string(),
            description: String::new(),
            present_npcs: BTreeSet::new(),
            presence: BTreeMap::new(),
            items: Vec::new(),
            exits: Vec::new(),
            constraints: Vec::new(),
            tension: String::new(),
            player_seen: Vec::new(),
        };
        assert_eq!(scene_visual_key(&scene).as_deref(), Some("place-1"));
    }

    #[test]
    fn scene_update_event_receives_its_persisted_location_visual() {
        let mut assets = DialogVisualAssets::default();
        assets.locations.insert(
            "place-1".to_string(),
            DialogVisualAsset {
                url: "/image-files/run/location.png".to_string(),
                provider: "local".to_string(),
                model: "test".to_string(),
                ..Default::default()
            },
        );
        let mut event = Event::new(
            event_kind::SCENE_UPDATE,
            Some("GM".to_string()),
            json!({
                "scene_id": "scene-1",
                "location_id": "place-1",
                "title": "Сырая келья",
            }),
            None,
        );

        decorate_scene_event_with_visual(&mut event, &assets);

        assert_eq!(
            event.data["image_url"],
            json!("/image-files/run/location.png")
        );
    }

    #[test]
    fn live_state_sync_is_transient_and_receives_persisted_visuals() {
        let mut assets = DialogVisualAssets::default();
        assets.locations.insert(
            "place-1".to_string(),
            DialogVisualAsset {
                url: "/image-files/run/location.png".to_string(),
                provider: "local".to_string(),
                model: "test".to_string(),
                ..Default::default()
            },
        );
        assets.characters.insert(
            PLAYER_VISUAL_ID.to_string(),
            DialogVisualAsset {
                url: "/image-files/run/player.png".to_string(),
                neutral_base: true,
                base: "/image-files/run/reference.png".into(),
                provider: "local".to_string(),
                model: "test".to_string(),
                ..Default::default()
            },
        );
        let mut event = Event::new(
            event_kind::STATE_SYNC,
            Some("state_sync".to_string()),
            json!({
                "seq": 1,
                "call_id": "call-1",
                "state": {
                    "scene": {"location_id": "place-1", "title": "Келья"},
                    "player_character": {"name": "Ада"},
                    "npcs": [],
                    "location_graph": {"nodes": [{
                        "id": "place-1",
                        "name": "Келья",
                        "scene": {"location_id": "place-1", "title": "Келья"}
                    }]}
                }
            }),
            Some("call-1".to_string()),
        );

        assert!(is_transient_turn_event(&event));
        decorate_scene_event_with_visual(&mut event, &assets);
        assert_eq!(
            event.data["state"]["scene"]["image_url"],
            "/image-files/run/location.png"
        );
        assert_eq!(
            event.data["state"]["player_character"]["portrait_url"],
            "/image-files/run/player.png"
        );
        assert_eq!(
            event.data["state"]["player_character"]["portrait_reference_url"],
            "/image-files/run/reference.png"
        );
        assert_eq!(
            event.data["state"]["location_graph"]["nodes"][0]["image_url"],
            "/image-files/run/location.png"
        );

        let mut direct_state = event.data["state"].clone();
        decorate_player_state_visuals(&mut direct_state, &assets);
        assert_eq!(
            direct_state["scene"]["image_url"],
            "/image-files/run/location.png"
        );
    }
}

#[cfg(test)]
mod sidecar_image_path_tests {
    use super::{image_extension_for_media_type, image_extension_from_bytes, sidecar_image_path};

    #[test]
    fn accepts_exactly_two_safe_segments() {
        assert_eq!(
            sidecar_image_path("/image-files/run-123/image_0.png").as_deref(),
            Some("/image-files/run-123/image_0.png")
        );
        assert_eq!(
            sidecar_image_path("/images/run-9/map_0.png").as_deref(),
            Some("/images/run-9/map_0.png")
        );
    }

    #[test]
    fn rejects_traversal_and_remote_urls() {
        // Path traversal — `..` is never a safe segment.
        assert_eq!(sidecar_image_path("/image-files/../../secret"), None);
        assert_eq!(sidecar_image_path("/image-files/run/../secret.png"), None);
        // Absolute remote URL (SSRF) — a scheme/host is rejected outright.
        assert_eq!(
            sidecar_image_path("http://evil.example/image-files/a/b"),
            None
        );
        assert_eq!(
            sidecar_image_path("https://169.254.169.254/image-files/a/b"),
            None
        );
        assert_eq!(sidecar_image_path("//evil.example/image-files/a/b"), None);
        // Wrong segment count.
        assert_eq!(sidecar_image_path("/image-files/run-1"), None);
        assert_eq!(sidecar_image_path("/image-files/run-1/a/b.png"), None);
        // Empty segment.
        assert_eq!(sidecar_image_path("/image-files//b.png"), None);
        assert_eq!(sidecar_image_path("/image-files/run-1/"), None);
        // Query/fragment smuggling.
        assert_eq!(sidecar_image_path("/image-files/run-1/a.png?x=1"), None);
        assert_eq!(sidecar_image_path("/image-files/run-1/a.png#frag"), None);
        // Unknown prefix.
        assert_eq!(sidecar_image_path("/missing/run-1/a.png"), None);
    }

    #[test]
    fn generated_image_formats_preserve_jpeg_and_webp() {
        assert_eq!(image_extension_for_media_type("image/png"), Some("png"));
        assert_eq!(image_extension_for_media_type("image/jpeg"), Some("jpg"));
        assert_eq!(image_extension_for_media_type("image/webp"), Some("webp"));
        assert_eq!(image_extension_for_media_type("image/gif"), None);
        assert_eq!(image_extension_from_bytes(b"\xff\xd8\xffrest"), Some("jpg"));
        assert_eq!(
            image_extension_from_bytes(b"RIFFxxxxWEBPrest"),
            Some("webp")
        );
    }
}

/// Contract tests for the Phase-A per-world RAG cache GC on the server's
/// world-delete and world-import(overwrite) sites. Hermetic: `rag_worlds_dir`
/// points at a tempdir and no HTTP is touched (the cache files are seeded
/// directly via `gml_rag::world_cache_path`).
#[cfg(test)]
mod phase_a_gc_tests {
    use super::*;

    fn world_zip(id: &str) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let manifest = format!(r#"{{"format":"gmlab.world/1","id":"{id}","title":"t"}}"#);
        std::fs::write(dir.path().join("world.json"), manifest.as_bytes()).unwrap();
        share::zip_dir(dir.path(), "").unwrap()
    }

    /// A `.gmstory` zip carrying a baked `world/` subtree whose manifest id is
    /// `world_id` (a safe segment, so it imports verbatim under that id).
    fn baked_story_zip(story_id: &str, world_id: &str) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let story = format!(
            r#"{{"format":"gmlab.story/1","id":"{story_id}","world_embedded":true,"world_ref":{{"id":"{world_id}","version":1}}}}"#
        );
        std::fs::write(dir.path().join("story.json"), story.as_bytes()).unwrap();
        std::fs::create_dir_all(dir.path().join("world")).unwrap();
        let world = format!(r#"{{"format":"gmlab.world/1","id":"{world_id}","title":"t"}}"#);
        std::fs::write(
            dir.path().join("world").join("world.json"),
            world.as_bytes(),
        )
        .unwrap();
        share::zip_dir(dir.path(), "").unwrap()
    }

    fn hermetic_config(worlds_dir: &std::path::Path) -> Config {
        let mut c = Config::from_env();
        c.rag_worlds_dir = worlds_dir.to_string_lossy().into_owned();
        c
    }

    fn seed_cache(config: &Config, world_id: &str) -> std::path::PathBuf {
        let path = gml_rag::world_cache_path(config, world_id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"SEEDED").unwrap();
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        std::fs::write(std::path::PathBuf::from(wal), b"W").unwrap();
        path
    }

    #[test]
    fn world_delete_gcs_the_per_world_cache_file() {
        // Mirror `post_delete_world`'s blocking body: delete_world then GC.
        let tmp = tempfile::tempdir().unwrap();
        let worlds_dir = tmp.path().join("worlds");
        let rag_dir = tmp.path().join("rag_worlds");
        std::fs::create_dir_all(&worlds_dir).unwrap();
        let store = std::sync::Arc::new(WorldStore::new(worlds_dir.clone()).unwrap());
        let config = hermetic_config(&rag_dir);

        // Create a world package on disk + seed its cache (create_world allocates
        // its own id; we use the one it returns).
        let created = store
            .create_world(serde_json::json!({"title": "t"}))
            .unwrap();
        let world_id = created
            .get("id")
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        let cache = seed_cache(&config, &world_id);
        assert!(cache.is_file());

        let result = store.delete_world(&world_id).unwrap();
        assert_eq!(result.get("deleted").and_then(Value::as_bool), Some(true));
        gml_rag::delete_world_cache(&config, &world_id);

        assert!(!cache.is_file(), "per-world cache GC'd on world delete");
        let mut wal = cache.as_os_str().to_os_string();
        wal.push("-wal");
        assert!(!std::path::PathBuf::from(wal).is_file(), "sidecar GC'd too");
    }

    #[test]
    fn import_overwrite_gcs_the_reused_id_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let worlds_dir = tmp.path().join("worlds");
        let rag_dir = tmp.path().join("rag_worlds");
        std::fs::create_dir_all(&worlds_dir).unwrap();
        let config = hermetic_config(&rag_dir);
        let world_id = "reuse-me";

        // First import: creates the package (no existing dir -> no GC).
        let arch = share::Archive::from_zip_bytes(&world_zip(world_id)).unwrap();
        let imported_id = import_world_into(&arch, &worlds_dir, false, &config).unwrap();
        assert_eq!(imported_id, world_id);
        assert!(worlds_dir.join(world_id).join("world.json").is_file());

        // A previous world left a per-world cache under the SAME id.
        let cache = seed_cache(&config, world_id);
        assert!(cache.is_file());

        // Reimport under the same id with overwrite=1 -> the stale cache is GC'd
        // (a reused id must never serve the prior world's cached texts).
        let arch2 = share::Archive::from_zip_bytes(&world_zip(world_id)).unwrap();
        let reimported = import_world_into(&arch2, &worlds_dir, true, &config).unwrap();
        assert_eq!(reimported, world_id);
        assert!(
            !cache.is_file(),
            "import-overwrite must GC the reused id's cache file"
        );
    }

    #[test]
    fn import_baked_story_overwrite_gcs_the_reused_world_id_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let stories_dir = tmp.path().join("stories");
        let worlds_dir = tmp.path().join("worlds");
        let rag_dir = tmp.path().join("rag_worlds");
        std::fs::create_dir_all(&stories_dir).unwrap();
        std::fs::create_dir_all(&worlds_dir).unwrap();
        let config = hermetic_config(&rag_dir);
        let world_id = "baked-reuse";

        // First import: creates the story + baked world (no existing world dir ->
        // no GC).
        let arch = share::Archive::from_zip_bytes(&baked_story_zip("s1", world_id)).unwrap();
        import_story_into(&arch, &stories_dir, &worlds_dir, false, &config).unwrap();
        assert!(worlds_dir.join(world_id).join("world.json").is_file());

        // A previous world left a per-world cache under the SAME baked world id.
        let cache = seed_cache(&config, world_id);
        assert!(cache.is_file());

        // Reimport a baked story reusing the world id with overwrite=1 -> the
        // stale per-world cache is GC'd before the baked-world swap (a reused id
        // must never serve the prior world's cached texts).
        let arch2 = share::Archive::from_zip_bytes(&baked_story_zip("s2", world_id)).unwrap();
        import_story_into(&arch2, &stories_dir, &worlds_dir, true, &config).unwrap();
        assert!(
            !cache.is_file(),
            "baked-story import-overwrite must GC the reused world id's cache file"
        );
    }
}
