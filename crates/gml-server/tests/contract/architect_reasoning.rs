use super::*;

#[tokio::test]
async fn architect_reasoning_round_trips_independently_for_each_studio() {
    let tmp = tempfile::tempdir().unwrap();
    let state = connector_state(&tmp);
    let world = create_world_for_ruleset(&state, "World", "narrative_v1").await;
    let settings = state.settings.get();
    for (kind, effort) in [("world", "low"), ("story", "high"), ("character", "none")] {
        let mut request =
            json!({"ruleset_id":"narrative_v1","message":"Hello","reasoning_effort":effort});
        if kind != "character" {
            request["world_id"] = json!(world);
        }
        let route = format!("/{kind}-architect/chat");
        let (_, body) = post(&state, &route, request.clone()).await;
        let done = architect_result(&body);
        assert_eq!(done["model_binding"]["reasoning_effort"], effort, "{done}");
        let id_field = format!("{kind}_id");
        let id = done[&id_field].as_str().unwrap();
        let restore = match kind {
            "story" => format!("/stories/{id}/draft"),
            "world" => format!("/worlds/{id}/architect"),
            _ => format!("/characters/{id}/architect"),
        };
        request[&id_field] = json!(id);
        request.as_object_mut().unwrap().remove("reasoning_effort");
        let mut invalid = request.clone();
        for unsupported in ["unknown-level", "medium"] {
            invalid["reasoning_effort"] = json!(unsupported);
            let (_, body) = post(&state, &route, invalid.clone()).await;
            assert_eq!(architect_result(&body)["kind"], "architect_error");
        }
        for level in [None, Some("default")] {
            if let Some(level) = level {
                request["reasoning_effort"] = json!(level);
            }
            let (_, body) = post(&state, &route, request.clone()).await;
            let done = architect_result(&body);
            assert_eq!(
                done["model_binding"]["reasoning_effort"],
                level.unwrap_or(effort)
            );
            let (status, body) = get(&state, &restore).await;
            assert_eq!(status, StatusCode::OK);
            let restored: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                restored["architect"]["model_binding"],
                done["model_binding"]
            );
        }
    }
    assert_eq!(state.settings.get(), settings);
}
