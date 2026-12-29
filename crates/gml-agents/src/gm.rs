//! GM message assembly — faithful port of the GM-side functions in `agents.py`.
//!
//! Cache-prefix discipline (PORT_PLAN §4.1): the request is
//! `[system GM_SYSTEM][system player input format][system world_setup (PUBLIC INTRO only)]`
//! `[optional system "STORY SO FAR (compact): "+summary]`
//! `[*append-only gm_messages]`.
//! The live request splices the settings-driven policy blocks (content rating,
//! optional creative mode) in right after `GM_SYSTEM`; see
//! [`gm_policy_request_messages`].
//!
//! Snapshot-once design (GM_CONTEXT_TZ): the full engine-state snapshot is
//! pushed into `gm_messages` ONCE at session start (and FRESH at every
//! compaction) via [`gm_world_snapshot`] / [`gm_snapshot_message`]. Every turn
//! after that appends only the bare player action ([`gm_user_message`]); state
//! deltas arrive in tool results, not re-sent snapshots. This keeps the whole
//! dialogue prefix cacheable between compactions.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use gml_config::ContentRating;
use gml_prompts::{render_prompt, PromptId};
use gml_world::World;

fn render(prompt: PromptId, context: Value) -> String {
    render_prompt(prompt, context)
        .unwrap_or_else(|error| panic!("failed to render prompt {prompt:?}: {error:#}"))
}

/// Header prefix identifying a WORLD SNAPSHOT user message in `gm_messages`.
/// Used to detect whether a (possibly legacy) history already carries a
/// snapshot, and to exclude the snapshot from compaction summaries.
pub const SNAPSHOT_HEADER: &str =
    "WORLD SNAPSHOT (current state at capture time; then follow deltas from tool results)";

/// Stable prefix shared by current and legacy snapshot headers.
pub const SNAPSHOT_PREFIX: &str = "WORLD SNAPSHOT (";

/// Prefix of the append-only player-options toggle notice.
pub const OPTIONS_NOTICE_PREFIX: &str = "PLAYER OPTION SUGGESTIONS: ";

/// Bare player-action header for the per-turn user message.
pub const PLAYER_ACTION_HEADER: &str = "PLAYER ACTION:";

/// `_gm_system(world, summary)` — returns the static GM prompt unchanged.
pub fn gm_system() -> &'static str {
    gml_prompts::GM_SYSTEM
}

/// `_gm_world_setup(world)` — stable public premise (PUBLIC INTRO only).
pub fn gm_world_setup(world: &World) -> String {
    render(
        PromptId::GmWorldSetup,
        json!({"public_intro": world.public}),
    )
}

/// `gm_world_snapshot(world, recent_contact_ids, include_player_options_tool)` —
/// the one-time engine-state snapshot pushed into `gm_messages` at session start
/// and rebuilt fresh at every compaction. Carries TIME / DYNAMIC ROSTER / PUBLIC
/// FACTS / PLAYER CARD / SCENE / CANON / MEMORY / ENTITY REFS / CONSTRAINTS plus
/// the current player-options STATE line. It deliberately does NOT include the
/// turn-resolution checklist or the player-options behavior body (those are
/// standing policy in GM_SYSTEM) nor a PLAYER ACTION block.
///
/// Takes `&mut World` because the entity-reference projection memoizes/derives
/// from world state. Consumes ZERO dice RNG.
pub fn gm_world_snapshot(
    world: &mut World,
    recent_contact_ids: &BTreeSet<String>,
    include_player_options_tool: bool,
) -> String {
    let roster = world.dynamic_roster_context(recent_contact_ids);

    let public_facts: Vec<String> = world
        .fact_records
        .iter()
        .filter(|r| r.kind == "public")
        .map(|r| r.text.clone())
        .collect();

    let public_facts = public_facts
        .iter()
        .take(12)
        .map(|fact| format!("- {fact}"))
        .collect::<Vec<_>>()
        .join("\n");
    let canon_world = world.canon_world_context();
    let memory_context = world.gm_memory_context();
    let open_quests = world.quests.iter().rev()
        .filter(|quest| matches!(quest.status, gml_world::quests::QuestStatus::Offered | gml_world::quests::QuestStatus::Active))
        .take(20)
        .map(|quest| json!({
            "id":quest.terms.id,"title":quest.terms.title,"status":quest.status,
            "destination":quest.terms.destination,"destination_hex":quest.terms.destination_hex,"arrived":quest.arrived,
            "next_objective":quest.objectives.iter().find(|objective| !objective.done).map(|objective| &objective.text)
        }).to_string())
        .collect::<Vec<_>>().join("\n");
    let constraints = world
        .constraints
        .iter()
        .map(|constraint| format!("- {constraint}"))
        .collect::<Vec<_>>()
        .join("\n");
    let time_state = world.time_context();
    let player_card = world.player_character_context();
    let scene_context = world.scene_context();
    let entity_refs = world.entity_reference_context();
    let options_state = if include_player_options_tool {
        "enabled"
    } else {
        "disabled"
    };
    render(
        PromptId::GmWorldSnapshot,
        json!({
            "snapshot_header": SNAPSHOT_HEADER,
            "time_state": time_state,
            "roster": roster,
            "public_facts": public_facts,
            "player_card": player_card,
            "scene_context": scene_context,
            "canon_world": canon_world,
            "memory_context": memory_context,
            "open_quests": open_quests,
            "entity_refs": entity_refs,
            "constraints": constraints,
            "options_state": options_state,
        }),
    )
}

/// Wrap a snapshot string as the `role:"user"` snapshot message.
pub fn gm_snapshot_message(snapshot: &str) -> Value {
    json!({"role": "user", "content": snapshot})
}

/// True when a message is a WORLD SNAPSHOT user message.
pub fn is_snapshot_message(message: &Value) -> bool {
    message.get("role").and_then(Value::as_str) == Some("user")
        && message
            .get("content")
            .and_then(Value::as_str)
            .map(|c| c.starts_with(SNAPSHOT_PREFIX))
            .unwrap_or(false)
}

/// True when `gm_messages` already contains a WORLD SNAPSHOT message. A legacy
/// save (pre-snapshot history) returns false → the caller injects one lazily.
pub fn gm_messages_have_snapshot(gm_messages: &[Value]) -> bool {
    gm_messages.iter().any(is_snapshot_message)
}

/// Append-only player-options toggle notice (`role:"user"`), emitted only when
/// the setting changes mid-session. Cache-safe (append, never rewrite).
pub fn gm_options_notice_message(include_player_options_tool: bool) -> Value {
    let state = if include_player_options_tool {
        "enabled"
    } else {
        "disabled"
    };
    json!({
        "role": "user",
        "content": render(
            PromptId::GmOptionsNotice,
            json!({"prefix": OPTIONS_NOTICE_PREFIX, "state": state}),
        ),
    })
}

/// `gm_user_message(player_text)` — the bare per-turn player action message.
pub fn gm_user_message(player_text: &str) -> Value {
    json!({
        "role": "user",
        "content": render(
            PromptId::GmPlayerAction,
            json!({"header": PLAYER_ACTION_HEADER, "player_text": player_text.trim()}),
        ),
    })
}

/// `_gm_request_messages(world, gm_messages, summary)`.
pub fn gm_request_messages(world: &World, gm_messages: &[Value], summary: &str) -> Vec<Value> {
    let mut messages = vec![
        json!({"role": "system", "content": crate::rules::system(world.ruleset())}),
        json!({"role": "system", "content": render(PromptId::GmPlayerInputFormat, json!({}))}),
        json!({"role": "system", "content": gm_world_setup(world)}),
    ];
    if world.world_canon.atlas.is_some() {
        messages.push(json!({"role":"system","content":render(PromptId::GmAtlas, json!({}))}));
    }
    if !summary.is_empty() {
        messages.push(json!({
            "role": "system",
            "content": render(PromptId::GmStorySummary, json!({"summary": summary})),
        }));
    }
    messages.extend(crate::gm_history_projection(gm_messages).map(|message| message.into_owned()));
    messages
}

/// Runtime-settings policy blocks the GM receives right after the static system
/// prompt. They ride as separate system messages so the byte-stable
/// `GM_SYSTEM` prefix never changes; a default policy adds only the rating.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GmRequestPolicy {
    pub chapters: usize,
    pub bestiary: bool,
    pub content_rating: ContentRating,
    pub creative_mode: bool,
    pub mode_21_plus: bool,
    pub lustful_cheat: bool,
    pub romance: bool,
    /// Enables the picture tools and their usage guidance.
    pub pictures: bool,
}

/// [`gm_request_messages`] with the policy blocks spliced in at index 1:
/// `[system][content rating][creative mode?][pictures?][player input format][world setup]...`.
pub fn gm_policy_request_messages(
    world: &World,
    gm_messages: &[Value],
    summary: &str,
    policy: GmRequestPolicy,
) -> Value {
    let mut messages = gm_request_messages(world, gm_messages, summary);
    messages.splice(1..1, gm_policy_messages(policy, world));
    Value::Array(messages)
}

fn gm_policy_messages(policy: GmRequestPolicy, world: &World) -> Vec<Value> {
    let mut messages = gm_content_messages(policy, world);
    if policy.creative_mode {
        messages.push(if world.narrative.is_some() {
            json!({"role":"system","content":"Collaborate with the player's worldbuilding. Apply established Narrative facts consistently to contested actions."})
        } else {
            gm_creative_mode_message()
        });
    }
    if policy.pictures {
        messages.push(json!({"role":"system","content":render(PromptId::GmPictures, json!({}))}));
    }
    messages
}

pub(crate) fn gm_content_messages(policy: GmRequestPolicy, world: &World) -> Vec<Value> {
    let mut messages = vec![json!({
        "role": "system",
        "content": render(PromptId::GmContentRating, json!({"rating": policy.content_rating.as_str()})).trim(),
    })];
    if policy.mode_21_plus {
        let actors = world.adult_scene_ids();
        if !actors.is_empty() {
            messages.push(json!({
                "role": "system",
                "content": render(PromptId::GmMode21Plus, json!({
                    "actors": actors.join(", "), "lustful": policy.lustful_cheat, "romance": policy.romance,
                })),
            }));
        }
    }
    messages
}

fn gm_creative_mode_message() -> Value {
    json!({
        "role": "system",
        "content": render(PromptId::GmCreativeMode, json!({})).trim(),
    })
}
