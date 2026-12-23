use gml_agents::{gm_history_projection, npc_history_projection, npc_user_message};
use serde_json::{json, Value};

fn fact(key: &str, text: &str) -> Value {
    json!({"subject":"ranger", "key":key, "text":text})
}

fn scene(place: &str, facts: Vec<Value>) -> Value {
    json!({"role":"user","content":format!("CURRENT NARRATIVE CONDITIONS {}",json!({"place":place,"facts":facts}))})
}

#[test]
fn same_place_sends_only_changes_without_rewriting_persisted_messages_or_the_prefix() {
    let repeated = fact("name", &"Long stable name ".repeat(120));
    let before = scene(
        "inn",
        vec![
            repeated.clone(),
            fact("wound", "open"),
            fact("ring", "gold"),
        ],
    );
    let after = scene(
        "inn",
        vec![
            repeated.clone(),
            fact("wound", "healed"),
            fact("token", "silver"),
        ],
    );
    let elsewhere = scene("street", vec![repeated.clone()]);
    let history = vec![before.clone(), after.clone(), elsewhere.clone()];
    let projected = gm_history_projection(&history).collect::<Vec<_>>();
    assert_eq!(*projected[0], before);
    assert_eq!(*projected[2], elsewhere);
    let delta = projected[1]["content"].as_str().unwrap();
    assert!(delta.contains("healed") && delta.contains("silver"));
    assert!(delta.contains("no_longer_in_view") && delta.contains("ring"));
    assert!(!delta.contains("Long stable name"));
    assert_eq!(history[1], after);
    assert_eq!(*gm_history_projection(&history[1..]).next().unwrap(), after);
    assert_eq!(
        projected[..2],
        gm_history_projection(&history[..2]).collect::<Vec<_>>()
    );
}

#[test]
fn changing_places_keeps_the_full_scene_without_repeating_old_skill_trials() {
    let player = |key: &str, text: &str| json!({"subject":"player","key":key,"text":text});
    let trial = player("trial", &"Only a droplet was tested. ".repeat(100));
    let npc = fact("companion", "Traveling together");
    let before = scene(
        "inn",
        vec![
            trial.clone(),
            npc.clone(),
            player("condition", "wet"),
            player("injury", "sprain"),
        ],
    );
    let after = scene(
        "bridge",
        vec![
            trial,
            npc,
            player("condition", "dry"),
            player("ability.flight.magic", "Flight"),
        ],
    );
    let history = [before, after.clone()];
    let projected = gm_history_projection(&history).collect::<Vec<_>>();
    let moved = projected[1]["content"].as_str().unwrap();
    assert!(moved.contains("bridge") && moved.contains("Traveling together"));
    assert!(moved.contains("dry") && moved.contains("ability.flight.magic"));
    assert!(moved.contains("no_longer_in_view") && moved.contains("injury"));
    assert!(!moved.contains("droplet"));
    assert_eq!(*gm_history_projection(&history[1..]).next().unwrap(), after);
}

#[test]
fn npc_projection_keeps_visible_changes_corrections_and_claims() {
    let stable = fact("title", &"stable ".repeat(70));
    let first = |facts: Vec<Value>| {
        npc_user_message(
            "A question",
            "I heard a whistle",
            "Repeated recap",
            Some("Try again"),
            &["A closed door".into()],
            &format!(
                "You are in: Port\nNarrative: {}",
                json!({"known_facts":facts})
            ),
        )
    };
    let before = first(vec![stable.clone(), fact("wound", "open")]);
    let after = first(vec![stable.clone(), fact("wound", "healed")]);
    let reply = json!({"role":"assistant","content":json!({"response":"Yes, tomorrow.",
        "speech":"Yes, tomorrow.","claims":["the ship is here"],"reasoning":"scratch","beats":[{"text":"Yes, tomorrow."}]}).to_string()});
    let history = vec![before, reply, after];
    let projected = npc_history_projection(&history);
    let view = json!(&projected).to_string();
    for marker in [
        "A question",
        "I heard a whistle",
        "Try again",
        "A closed door",
        "open",
        "healed",
        "the ship is here",
    ] {
        assert!(view.contains(marker), "{marker}");
    }
    assert_eq!(view.matches("Yes, tomorrow.").count(), 1);
    assert!(!view.contains("Repeated recap"));
    assert!(!view.contains("scratch"));
    assert!(!projected[2]["content"].as_str().unwrap().contains("stable"));
    assert!(history[2]["content"].as_str().unwrap().contains("stable"));
    let legacy = json!({"role":"user","content":"unstructured dialogue"});
    assert_eq!(
        npc_history_projection(std::slice::from_ref(&legacy)),
        [legacy]
    );
}
