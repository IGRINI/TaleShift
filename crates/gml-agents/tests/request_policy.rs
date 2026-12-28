//! GM request policy blocks: the settings-driven system messages that follow
//! the byte-stable GM system prompt (content rating, optional creative mode).

use serde_json::Value;

use gml_agents::{gm_policy_request_messages, gm_request_messages, GmRequestPolicy};
use gml_config::ContentRating;
use gml_world::World;

fn world() -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = gml_stories::StoryStore::with_legacy_catalog(dir.path()).expect("open store");
    World::from_seed_with_dice_seed(&store.seed("turnvale-murder").expect("Turnvale D&D fixture"), 424242)
}

fn content(message: &Value) -> &str {
    message["content"].as_str().expect("string content")
}

#[test]
fn both_rulesets_receive_the_player_notation_as_system_guidance() {
    let input = "Киваю. «Входи». [Перейдём к утру.]";
    let action = gml_agents::gm_user_message(input);
    for campaign in [world(), World::new_campaign_for_locale(gml_types::ContentLocale::Russian)] {
        let messages = gm_policy_request_messages(
            &campaign,
            std::slice::from_ref(&action),
            "",
            GmRequestPolicy::default(),
        );
        let messages = messages.as_array().unwrap();
        assert!(messages.iter().any(|message| message["role"] == "system"
            && content(message).contains("character's exact speech")
            && content(message).contains("out-of-character request")
            && content(message).contains("Only the app can rewind committed turns")
            && content(message).contains("Branch on the original player message")));
        assert_eq!(messages.last().unwrap()["content"], format!("PLAYER ACTION:\n{input}"));
    }
}

#[test]
fn map_guidance_follows_the_image_setting_in_both_rulesets() {
    for campaign in [
        world(),
        World::new_campaign_for_locale(gml_types::ContentLocale::Russian),
    ] {
        for creative_mode in [true, false] {
            for pictures in [true, false] {
                let policy = GmRequestPolicy {
                    creative_mode,
                    pictures,
                    ..Default::default()
                };
                let messages = gm_policy_request_messages(&campaign, &[], "", policy);
                let guidance = messages.as_array().unwrap().iter().any(|message| {
                    message["role"] == "system"
                        && content(message).contains("call show_illustration")
                        && content(message).contains("floor plan")
                        && content(message).contains("Keep unknown areas blank")
                });
                assert_eq!(guidance, pictures);
            }
        }
    }
}

#[test]
fn both_rulesets_leave_the_answer_to_the_npc() {
    for campaign in [
        world(),
        World::new_campaign_for_locale(gml_types::ContentLocale::Russian),
    ] {
        let messages = gm_policy_request_messages(&campaign, &[], "", GmRequestPolicy::default());
        assert!(messages.as_array().unwrap().iter().any(|message| {
            message["role"] == "system"
                && content(message).contains("who wants what from whom")
                && content(message).contains("separate from the player's goal")
        }));
        let tools = gml_agents::rules::tools(campaign.ruleset(), true, None, false, false);
        let ask = tools
            .iter()
            .find(|t| t["function"]["name"] == "ask_npc")
            .unwrap();
        let fields = &ask["function"]["parameters"]["properties"];
        let situation = fields["situation"]["description"].as_str().unwrap();
        assert!(situation.contains("exact addressed words"));
        assert!(situation.contains("Never coach the reply"));
        assert!(situation.contains("Do not narrow the question to the NPC's profession"));
        assert!(fields["correction"]["description"]
            .as_str()
            .unwrap()
            .contains("polish wording or steer the answer"));
    }
}

#[test]
fn npc_keeps_a_previous_suggestion_separate_from_a_new_goal() {
    let campaign = world();
    let npc = &campaign.npcs["borin"];
    let history = [
        gml_agents::npc_card_message(npc),
        gml_agents::npc_user_message("What can I learn here?", "", "", None, &[], ""),
        serde_json::json!({"role": "assistant", "content": "You could learn my trade."}),
    ];
    let current = gml_agents::npc_user_message("I want to study magic.", "", "", None, &[], "");
    let messages = gml_agents::npc_request_messages(npc, &history, "", &current);
    let policy = content(&messages[0]);
    assert!(policy.contains("player's latest question or clarification"));
    assert!(policy.contains("even if the brief suggests an answer"));
    assert!(policy.contains("Query the current subject in the player's terms"));
    assert!(content(&messages[2]).contains("PREVIOUS NPC SITUATION"));
    assert_eq!(messages[3], history[2]);
    assert_eq!(messages.last(), Some(&current));
}

#[test]
fn both_rulesets_prompt_for_unaddressed_witnesses() {
    for campaign in [world(), World::new_campaign_for_locale(gml_types::ContentLocale::Russian)] {
        let messages = gm_policy_request_messages(&campaign, &[], "", GmRequestPolicy::default());
        assert!(messages.as_array().unwrap().iter().any(|message| {
            message["role"] == "system"
                && content(message).contains("call ask_npc for the relevant present named witness even if nobody addressed them")
                && content(message).contains("without knowing how it happened")
        }));
    }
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
    assert_eq!(messages[3]["role"], "system");
    assert!(content(&messages[3]).contains("out-of-character request"));
    assert!(content(&messages[4]).starts_with("WORLD SETUP"));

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
