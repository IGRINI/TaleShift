use super::{assistant_plain, toolmsg};
use gml_llm::ChatOutput;
use gml_types::ParsedCall;
use serde_json::{json, Map, Value};

fn hero() -> Value {
    json!({"name":"Robin","background":"A guide at the river crossing.",
        "abilities":{"wis":14,"dex":12},"skills":{"rivercraft":5},
        "current_appearance":"A wool coat and well-worn river boots."})
}

fn story() -> Value {
    json!({"title":"The river crossing","story_brief":"A traveler waits for the last ferry.",
        "public_intro":"The boat is moored, but the river is rising.",
        "player_character":hero(),
        "npcs":[{"id":"ferryman","name":"Ellis","role":"Ferryman","persona":"Watchful and patient","skills":{"rivercraft":6}}],
        "scene":{"id":"landing","location_id":"landing","title":"Ferry landing","present_npcs":["ferryman"],
            "description":"The rope sways in the rising water.","items":[],"exits":[]}})
}

fn plain(content: &str) -> ChatOutput {
    ChatOutput {
        thinking: String::new(),
        content: content.into(),
        calls: vec![],
        assistant_msg: assistant_plain(content),
    }
}

fn call(name: &str, data: Value) -> ChatOutput {
    let calls = vec![ParsedCall::new(
        name,
        data.as_object().unwrap().clone(),
        "mock0",
    )];
    ChatOutput {
        thinking: String::new(),
        content: String::new(),
        assistant_msg: toolmsg(&calls),
        calls,
    }
}

pub(super) fn chat(prompt: &str, messages: &Value) -> Option<ChatOutput> {
    let tool_result = messages.as_array()?.last()?.get("role")? == "tool";
    if prompt.contains("Game Master of a diceless Narrative campaign") {
        return Some(if tool_result {
            plain("You have a moment to take in your surroundings. What do you do?")
        } else {
            call("narrative_action", json!({"op":"inspect","args":{}}))
        });
    }
    if !prompt.contains("Design content for TaleShift's diceless Narrative rules") {
        return None;
    }
    if tool_result {
        return Some(plain("The draft is ready."));
    }
    let draft = if prompt.contains("You are the character architect") {
        hero()
    } else {
        story()
    };
    Some(call("edit_narrative_draft", draft))
}

pub(super) fn json_reply(prompt: &str) -> Option<Map<String, Value>> {
    let result = if prompt.contains("Generate one named NPC for the diceless Narrative ruleset") {
        json!({"id":"ferryman","name":"Ellis","role":"Ferryman","public_label":"a ferryman",
            "current_appearance":"A weathered coat with brass buttons.","persona":"Watchful and patient",
            "narrative":{"abilities":{"wis":14},"skills":{"rivercraft":6}}})
    } else if prompt.contains("Design content for TaleShift's diceless Narrative rules") {
        story()
    } else {
        return None;
    };
    result.as_object().cloned()
}
