use super::*;

async fn launch(state: &AppState, hero: Option<&str>) -> String {
    let mut request = json!({"story_id":"narrative-ferry", "activate":true});
    if let Some(id) = hero {
        request["character_id"] = json!(id);
    }
    let (status, body) = post(state, "/chats", request).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    format!("/chats/{}/notes", response["chat"]["id"].as_str().unwrap())
}

async fn read(state: &AppState, path: &str) -> Value {
    let (status, body) = get(state, path).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn notes_follow_the_library_character_without_entering_the_game() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let hero = create_test_character(&state).await;
    let first = launch(&state, Some(&hero)).await;
    let second = launch(&state, Some(&hero)).await;
    let other = create_test_character(&state).await;
    let third = launch(&state, Some(&other)).await;
    let text = "  Секрет 🗝\n\n<em>Проверить мельницу</em>  ";
    let edit = json!({"text":text,"revision":0});
    assert_eq!(post(&state, &first, edit.clone()).await.0, StatusCode::OK);
    assert_eq!(post(&state, &first, edit).await.0, StatusCode::OK);
    assert_eq!(read(&state, &third).await["text"], "");
    assert_eq!(
        read(&state, &second).await,
        json!({"ok":true,"text":text,"revision":1})
    );
    let active = launch(&state, Some(&hero)).await;
    assert_eq!(read(&state, &active).await["text"], text);
    assert!(!read(&state, "/export").await.to_string().contains("Секрет"));
    let stale = json!({"text":"old","revision":0});
    assert_eq!(post(&state, &second, stale).await.0, StatusCode::CONFLICT);
    assert_eq!(read(&state, &first).await["text"], text);
    let clear = json!({"text":"","revision":1});
    assert_eq!(post(&state, &second, clear).await.0, StatusCode::OK);
    assert_eq!(read(&state, &first).await["text"], "");
}

#[tokio::test]
async fn story_heroes_without_a_library_id_keep_separate_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let state = mock_state(&tmp);
    let first = launch(&state, None).await;
    let second = launch(&state, None).await;
    let edit = json!({"text":"Visit port","revision":0});
    assert_eq!(post(&state, &first, edit.clone()).await.0, StatusCode::OK);
    assert_eq!(read(&state, &second).await["text"], "");
    assert_eq!(read(&state, &first).await["text"], "Visit port");
    let missing = "/chats/missing/notes";
    assert_eq!(get(&state, missing).await.0, StatusCode::NOT_FOUND);
    assert_eq!(post(&state, missing, edit).await.0, StatusCode::NOT_FOUND);
}
