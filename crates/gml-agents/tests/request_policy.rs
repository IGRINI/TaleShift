//! GM request policy blocks: the settings-driven system messages that follow
//! the byte-stable GM system prompt (content rating, optional creative mode).

use serde_json::Value;

use gml_agents::{gm_policy_request_messages, gm_request_messages, GmRequestPolicy};
use gml_config::ContentRating;
use gml_world::World;

fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = gml_stories::StoryStore::new(dir.path()).expect("open store");
    World::from_seed_with_dice_seed(&store.seed("turnvale-murder").expect("Turnvale D&D fixture"), 424242)
}

fn content(message: &Value) -> &str {
    message["content"].as_str().expect("string content")
}

#[test]
fn default_policy_adds_only_the_rating_block() {
    let world = world();
    let messages = gm_policy_request_messages(&world, &[], "", GmRequestPolicy::default());
    let messages = messages.as_array().expect("message array");

    assert_eq!(messages[0]["role"], "system");
    assert_eq!(content(&messages[0]), gml_prompts::GM_SYSTEM);
    assert!(content(&messages[1]).starts_with("GM content rating is Safe."));
    assert!(
        !messages
            .iter()
            .any(|message| content(message).contains("CREATIVE MODE")),
        "creative mode is off by default"
    );

    let plain = gm_request_messages(&world, &[], "");
    assert_eq!(messages.len(), plain.len() + 1);
}

#[test]
fn creative_mode_follows_the_rating_and_leaves_the_rest_of_the_request_alone() {
    let world = world();
    let summary = "Краткое содержание прошлых сцен.";
    let policy = GmRequestPolicy {
        content_rating: ContentRating::Adult,
        creative_mode: true,
        ..GmRequestPolicy::default()
    };
    let messages = gm_policy_request_messages(&world, &[], summary, policy);
    let messages = messages.as_array().expect("message array");

    assert_eq!(
        content(&messages[0]),
        gml_prompts::GM_SYSTEM,
        "the static prompt stays the first byte-stable prefix"
    );
    assert!(content(&messages[1]).starts_with("GM content rating is Adult."));
    assert_eq!(messages[2]["role"], "system");
    assert!(content(&messages[2]).starts_with("CREATIVE MODE is ON."));
    assert!(content(&messages[2]).contains("FREE ROLEPLAY POLICY"));
    assert!(content(&messages[3]).starts_with("WORLD SETUP"));

    let plain = gm_request_messages(&world, &[], summary);
    assert_eq!(messages.len(), plain.len() + 2);
    assert_eq!(&messages[3..], &plain[1..], "nothing else shifts");
}

#[test]
fn creative_mode_is_independent_of_the_content_rating() {
    let world = world();
    let policy = GmRequestPolicy {
        content_rating: ContentRating::Safe,
        creative_mode: true,
        ..GmRequestPolicy::default()
    };
    let messages = gm_policy_request_messages(&world, &[], "", policy);
    let messages = messages.as_array().expect("message array");
    assert!(content(&messages[1]).starts_with("GM content rating is Safe."));
    assert!(content(&messages[2]).starts_with("CREATIVE MODE is ON."));
}
