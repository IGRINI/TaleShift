use super::{make_book, ok};
use crate::{get, mock_state, post};
use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn selected_legacy_cards_gain_loot_without_replacing_existing_fields_or_art() {
    let tmp = tempfile::tempdir().unwrap();
    let app = mock_state(&tmp);
    let book = make_book(&app, "Forest", "").await;
    let path = format!("/bestiaries/{book}/creatures");
    let mut legacy = ok(get(&app, "/bestiary/deer").await)["creature"].clone();
    for field in ["creature_type", "loot_type", "loot_quality", "loot_notes"] {
        legacy.as_object_mut().unwrap().remove(field);
    }
    for id in ["birch_deer", "aspen_deer", "silver_deer"] {
        legacy["id"] = json!(id);
        if id == "silver_deer" {
            legacy["loot_type"] = json!("none");
            legacy["creature_type"] = json!("living_mirage");
        }
        ok(post(&app, &path, legacy.clone()).await);
    }
    let edit = json!({"prompt":"Fill missing loot and type properties","collection_id":book,"ids":["birch_deer","silver_deer"]});
    let result = ok(post(&app, "/bestiary/actions/revise", edit.clone()).await);
    assert_eq!(result["ids"], edit["ids"]);
    assert_eq!(result["changed_count"], 2);
    let unchanged = ok(post(&app, "/bestiary/actions/revise", edit.clone()).await);
    assert_eq!(unchanged["changed_count"], 0);
    let card = |id| format!("/bestiary/{id}");
    let birch = ok(get(&app, &card("birch_deer")).await);
    assert_eq!(birch["creature"]["loot_quality"], "common");
    assert_eq!(birch["creature"]["loot_type"], "natural_trophy");
    assert_eq!(birch["creature"]["image"], legacy["image"]);
    assert_eq!(birch["creature"]["description"], legacy["description"]);
    let silver = ok(get(&app, &card("silver_deer")).await);
    assert_eq!(silver["creature"]["creature_type"], "living_mirage");
    assert_eq!(silver["creature"]["loot_type"], "none");
    assert!(ok(get(&app, &card("aspen_deer")).await)["creature"]
        .get("loot_type")
        .is_none());
    let types = ok(get(&app, "/bestiary/taxonomy/types").await);
    assert!(types["creature_types"]
        .as_array()
        .unwrap()
        .contains(&json!("living_mirage")));
    let filtered = ok(get(&app, &format!("{path}?creature_type=living_mirage")).await);
    assert_eq!(filtered["creatures"].as_array().unwrap().len(), 1);
    let foreign_id = json!({"prompt":"Fill gaps","collection_id":book,"ids":["birch_deer","deer"]});
    assert_eq!(
        post(&app, "/bestiary/actions/revise", foreign_id).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_concurrent_manual_edit_rolls_back_the_whole_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let app = mock_state(&tmp);
    let ids = ["deer".to_string(), "dragon".to_string()];
    let cards = app
        .store
        .bestiary_revision_selection(None, Some("default"), &ids)
        .unwrap();
    let changes = cards
        .iter()
        .map(|before| {
            let mut after = before.clone();
            after.name.push_str(" revised");
            (before.clone(), after)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        app.store
            .revise_bestiary_selection_if(None, Some("default"), &changes, || false)
            .unwrap(),
        None
    );
    assert_eq!(
        app.store
            .bestiary_revision_selection(None, Some("default"), &ids)
            .unwrap(),
        cards
    );
    let mut manual = cards[1].clone();
    manual.name = "Manually edited".into();
    app.store
        .update_bestiary_member_if_current_with_prompt("default", &manual, Some(&cards[1]), None)
        .unwrap();
    assert!(matches!(
        app.store
            .revise_bestiary_selection(None, Some("default"), &changes),
        Err(gml_persistence::bestiary::BestiaryError::Conflict(_))
    ));
    let after = app
        .store
        .bestiary_revision_selection(None, Some("default"), &ids)
        .unwrap();
    assert_eq!(after, [cards[0].clone(), manual]);
}
