use super::{architect_result, install_identity_spy, mock_state, post};
use axum::http::StatusCode;
use gml_types::ParsedCall;
use serde_json::{json, Value};

#[tokio::test]
async fn fate_character_edits_preserve_native_fields_and_hide_private_context() {
    let tmp = tempfile::tempdir().unwrap();
    let mut state = mock_state(&tmp);
    let spy = install_identity_spy(&mut state);
    let mode = "fate_condensed_v1";
    let sheet = json!({
        "name":"Marta","inventory":["Tide-sigil"],"equipment":["Blue cloak"],"gm_notes":"Keep the bellmaker secret",
        "skills":{"Notice":1,"Fight":1,"crafts":1,"Empathy":1},"aspects":[{"kind":"concept","name":"Quay courier","local_id":"first","gm_notes":"Unknown ancestor"}],
        "personal_facts":[{"key":"nature","text":"She has night vision","aspect":"Night eyes","journal_ref":"hidden-event-32"},
            {"key":"source","text":"The ledger is a decoy","readers":["gm","npc:doctor"]}],
        "techniques":[{"id":"spark","name":"Spark","school":"ash","skill":"Shoot","action":"attack","effect":"singe","aliases":["Coal rose"]}],
        "extension":{"sealed":"private-addon-value"},"refresh":3
    });
    let (status, response) = post(
        &state,
        "/characters",
        json!({"ruleset_id":mode,"title":"Marta","payload":{"player_character":sheet}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let created: Value = serde_json::from_slice(&response).unwrap();
    let id = created["character"]["id"].as_str().unwrap();
    let (status,response)=post(&state,&format!("/characters/{id}/draft"),json!({"ruleset_id":mode,"player_character":{"background":"New ferry job","skills":{"notice":2}}})).await;
    assert_eq!(status, StatusCode::OK);
    let saved: Value = serde_json::from_slice(&response).unwrap();
    let manual = &saved["character"]["payload"]["player_character"];
    assert_eq!(manual["equipment"], sheet["equipment"]);
    assert_eq!(manual["skills"], json!({"Notice":2,"Fight":1,"crafts":1,"Empathy":1}));
    assert_eq!(manual["personal_facts"], sheet["personal_facts"]);
    {
        let mut capture = spy.lock().unwrap();
        capture.scripted_calls.push_back(ParsedCall::new(
            "read_fate_draft",
            Default::default(),
            "r",
        ));
        let edit = json!({"name":"Marta of the quay","aspects":[{"kind":"concept","name":"Night courier"}],"inventory":[],"skills":{"Crafts":2},
            "personal_facts":[{"key":"nature","text":"She can read by starlight","aspect":"Night eyes"}]});
        capture.scripted_calls.push_back(ParsedCall::new(
            "edit_fate_draft",
            edit.as_object().unwrap().clone(),
            "e",
        ));
    }
    let (status,stream)=post(&state,"/character-architect/chat",json!({"ruleset_id":mode,"character_id":id,"message":"Rename me; change my concept and empty my pack.","draft":{"age":"adult"}})).await;
    assert_eq!(status, StatusCode::OK);
    let result = architect_result(&stream);
    let after = &result["character"]["payload"]["player_character"];
    assert_eq!(after["name"], "Marta of the quay");
    assert_eq!(after["age"], "adult");
    assert_eq!(after["inventory"], json!([]));
    assert_eq!(after["skills"], json!({"Notice":2,"Fight":1,"crafts":2,"Empathy":1}));
    assert_eq!(after["aspects"][0]["name"], "Night courier");
    assert_eq!(after["aspects"][0]["local_id"], "first");
    assert_eq!(after["aspects"][0]["gm_notes"], "Unknown ancestor");
    for key in ["techniques", "equipment", "gm_notes", "extension"] {
        assert_eq!(after[key], sheet[key], "{key}");
    }
    assert_eq!(
        after["personal_facts"][0]["text"],
        "She can read by starlight"
    );
    assert_eq!(after["personal_facts"][0]["journal_ref"], "hidden-event-32");
    assert_eq!(after["personal_facts"][1], sheet["personal_facts"][1]);
    let capture = spy.lock().unwrap();
    let messages = json!(capture.messages).to_string();
    for expected in [
        "Tide-sigil",
        "Night eyes",
        "Quay courier",
        "New ferry job",
        "Coal rose",
    ] {
        assert!(messages.contains(expected), "{expected}");
    }
    for hidden in [
        "Keep the bellmaker secret",
        "Unknown ancestor",
        "The ledger is a decoy",
        "hidden-event-32",
        "private-addon-value",
    ] {
        assert!(!messages.contains(hidden), "{hidden}");
    }
}
