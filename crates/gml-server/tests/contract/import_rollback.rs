use super::{create_saved_world, get, mock_state, post, post_bytes, AppState};
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Arc;

async fn baked_story(state: &AppState) -> (String, String, Vec<u8>) {
    let world = create_saved_world(state, "Archive World").await;
    let (status, body) = post(
        state,
        "/stories",
        json!({"kind":"procedural","world_id":world,"title":"Archive Story"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let story = serde_json::from_slice::<Value>(&body).unwrap()["story"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, archive) = get(state, &format!("/stories/{story}/export?bake=1")).await;
    assert_eq!(status, StatusCode::OK);
    (world, story, archive)
}

fn isolated(tmp: &tempfile::TempDir) -> AppState {
    let mut state = mock_state(tmp);
    Arc::make_mut(&mut state.config).rag_worlds_dir =
        tmp.path().join("rag").to_string_lossy().into_owned();
    state
}

fn assert_no_staging(root: &Path) {
    for dir in ["worlds", "stories"] {
        assert!(fs::read_dir(root.join("library").join(dir))
            .unwrap()
            .all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".import-")));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn locked_story_preserves_local_world_bestiary_and_rag_until_successful_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let state = isolated(&tmp);
    let (world, story, archive) = baked_story(&state).await;
    let world_file = state.world_store.world_dir(&world).join("world.json");
    state
        .world_store
        .update_world(&world, json!({"title":"Local changes"}))
        .unwrap();
    let before = fs::read(&world_file).unwrap();
    let (_, bytes) = get(&state, "/bestiary/export?id=deer").await;
    let mut local = serde_json::from_slice::<Value>(&bytes).unwrap()["creatures"][0].clone();
    local["id"] = json!("local_deer");
    assert_eq!(
        post(
            &state,
            "/bestiary/import",
            json!({"world_id":world,"creature":local})
        )
        .await
        .0,
        StatusCode::OK
    );
    let species = format!("/bestiary/local_deer?world_id={world}");
    let cache = gml_rag::world_cache_path(&state.config, &world);
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"local cache").unwrap();
    let story_file = state
        .story_store
        .lock()
        .unwrap()
        .story_dir(&story)
        .join("story.json");
    let previous_story = fs::read(&story_file).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&story_file)
        .unwrap();
    let endpoint = "/library/import?overwrite=1";
    let (status, body) = post_bytes(&state, endpoint, "application/zip", archive.clone()).await;
    drop(lock);
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(fs::read(&world_file).unwrap() == before);
    assert!(fs::read(story_file).unwrap() == previous_story);
    assert_eq!(get(&state, &species).await.0, StatusCode::OK);
    assert_eq!(fs::read(&cache).unwrap(), b"local cache");
    assert_no_staging(tmp.path());

    let (status, body) = post_bytes(&state, endpoint, "application/zip", archive).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(
        state.world_store.get_world(&world).unwrap()["title"],
        "Archive World"
    );
    assert_eq!(get(&state, &species).await.0, StatusCode::NOT_FOUND);
    assert!(!cache.exists());
    assert_no_staging(tmp.path());
}

#[tokio::test]
async fn failed_story_rescan_removes_new_world_and_story() {
    let src = tempfile::tempdir().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (world, story, archive) = baked_story(&isolated(&src)).await;
    let state = isolated(&tmp);
    let invalid = state.story_store.lock().unwrap().story_dir("unreadable");
    fs::create_dir_all(&invalid).unwrap();
    fs::write(invalid.join("story.json"), b"broken").unwrap();
    let (status, body) = post_bytes(&state, "/library/import", "application/zip", archive).await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(String::from_utf8_lossy(&body).contains("rescan"));
    assert!(!state.world_store.world_dir(&world).exists());
    let stories = state.story_store.lock().unwrap();
    assert!(!stories.story_dir(&story).exists());
    assert!(!stories.story_ids().contains(&story));
    assert_eq!(fs::read(invalid.join("story.json")).unwrap(), b"broken");
    assert_no_staging(tmp.path());
}

#[tokio::test]
async fn failed_bestiary_commit_rolls_back_world_story_and_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let state = isolated(&tmp);
    let (world, story, archive) = baked_story(&state).await;
    let delete = format!("/stories/{story}/delete");
    assert_eq!(post(&state, &delete, json!({})).await.0, StatusCode::OK);
    assert!(!state
        .story_store
        .lock()
        .unwrap()
        .story_ids()
        .contains(&story));
    state
        .world_store
        .update_world(&world, json!({"title":"Local changes"}))
        .unwrap();
    let file = state.world_store.world_dir(&world).join("world.json");
    let before = fs::read(&file).unwrap();
    let db = rusqlite::Connection::open(state.store.db_path()).unwrap();
    db.execute(
        "INSERT INTO bestiary_scopes(creature_id,scope) VALUES ('deer',?1)",
        [&world],
    )
    .unwrap();
    db.execute_batch(
        "CREATE TABLE preserve_local_deer (
            creature_id TEXT, scope TEXT,
            FOREIGN KEY (creature_id,scope) REFERENCES bestiary_scopes(creature_id,scope)
            DEFERRABLE INITIALLY DEFERRED
        );",
    )
    .unwrap();
    db.execute(
        "INSERT INTO preserve_local_deer VALUES ('deer',?1)",
        [&world],
    )
    .unwrap();
    let (status, body) = post_bytes(
        &state,
        "/library/import?overwrite=1",
        "application/zip",
        archive,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(
        String::from_utf8_lossy(&body).contains("FOREIGN KEY"),
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(fs::read(file).unwrap() == before);
    let stories = state.story_store.lock().unwrap();
    assert!(!stories.story_dir(&story).exists());
    assert!(!stories.story_ids().contains(&story));
    let scoped: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bestiary_scopes WHERE scope=?1 AND creature_id='deer')",
            [&world],
            |row| row.get(0),
        )
        .unwrap();
    assert!(scoped);
    assert_no_staging(tmp.path());
}

#[tokio::test]
async fn baked_world_import_waits_for_world_writer_after_starting_bestiary_transaction() {
    use std::time::Duration;
    let tmp = tempfile::tempdir().unwrap();
    let state = isolated(&tmp);
    let (world, _, archive) = baked_story(&state).await;
    let store = state.world_store.clone();
    store
        .update_world(&world, json!({"title":"Local changes"}))
        .unwrap();
    let db = rusqlite::Connection::open(state.store.db_path()).unwrap();
    db.busy_timeout(Duration::ZERO).unwrap();
    let (ready, locked) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let writer = tokio::task::spawn_blocking(move || {
        let _guard = store.lock_for_import();
        ready.send(()).unwrap();
        let _ = wait.recv_timeout(Duration::from_secs(10));
    });
    locked.await.unwrap();
    let app = state.clone();
    let mut import = tokio::spawn(async move {
        post_bytes(
            &app,
            "/library/import?overwrite=1",
            "application/zip",
            archive,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Err(error) = db.execute_batch("BEGIN IMMEDIATE; ROLLBACK;") {
                assert_eq!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy)
                );
                break;
            }
            assert!(!import.is_finished());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("import should take the SQLite lock before the world lock");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut import)
            .await
            .is_err()
    );
    assert_eq!(
        state.world_store.get_world(&world).unwrap()["title"],
        "Local changes"
    );
    release.send(()).unwrap();
    writer.await.unwrap();
    assert_eq!(import.await.unwrap().0, StatusCode::OK);
    assert_eq!(
        state.world_store.get_world(&world).unwrap()["title"],
        "Archive World"
    );
}
