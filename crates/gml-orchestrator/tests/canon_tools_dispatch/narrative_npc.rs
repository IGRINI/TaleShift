use super::*;

fn scripted(model: &str, replies: Vec<Value>) -> (Arc<dyn Backend>, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut backend = IdentityBackend::with_capture(model, seen.clone());
    backend.scripted_json = replies
        .into_iter()
        .map(|v| v.as_object().unwrap().clone())
        .collect();
    (Arc::new(backend), seen)
}

fn workshop(replies: Vec<Value>) -> (Session, Arc<Mutex<Vec<Value>>>) {
    let (generator, seen) = scripted("npc-generator", replies);
    let seed = json!({"ruleset_id":"narrative_v1","scene":{"title":"Workshop"},"player_character":{"name":"Visitor"}});
    let mut world = World::from_seed(&seed);
    world.activate_narrative(&seed).unwrap();
    let mut session = Session::with_world(client(), world, factory());
    session.character_generator_client = Some(generator);
    (session, seen)
}

fn request() -> Value {
    json!({"request":"A smith greets the visitor","role":"smith","present":true})
}

fn old_acquaintance(replies: Vec<Value>) -> (Session, Arc<Mutex<Vec<Value>>>) {
    let seed = json!({
        "ruleset_id":"narrative_v1","player_character":{"name":"Traveller"},
        "scene":{"title":"Forge","items":[],"exits":[],"present_npcs":["ari"]},
        "npcs":[{"id":"ari","name":"Ari","role":"smith","persona":"A patient listener",
            "goals":"Win the summer contest","voice":"Soft and precise","secret":"Old secret"}]
    });
    let mut world = World::from_seed(&seed);
    world.activate_narrative(&seed).unwrap();
    let mut session = Session::with_world(client(), world, factory());
    session.ensure_npc_card_injected("ari");
    session.npc_messages.get_mut("ari").unwrap().extend([
        json!({"role":"user","content":"You lost the spring contest."}),
        json!({"role":"assistant","content":"I will be back in summer."}),
    ]);
    let (npc, seen) = scripted("npc", replies);
    session.npc_clients.insert("ari".into(), npc);
    (session, seen)
}

fn challenge() -> Value {
    json!({"npc_id":"ari","situation":"Your rival has challenged you in front of the guild."})
}

#[tokio::test]
async fn old_complete_role_gets_stable_speech_traits_before_the_first_reply() {
    let (session, _) = old_acquaintance(vec![]);
    let mut snapshot = session.to_payload();
    let old = &mut snapshot["world"]["npcs"]["ari"];
    old.as_object_mut().unwrap().remove("personality_tags");
    old["pronouns"] = json!("она/её");
    old["personality"] = json!("Ищет предлог побыть вдвоём.");
    old["voice"] =
        json!("Говорит негромко. Задаёт по одному вопросу и даёт собеседнику договорить.");
    old["pressure_response"] = json!("Прямо говорит, что её задело.");
    old["values"] = json!("Дружба");
    old["boundaries"] = json!("Не предаст друзей.");
    let mut restored = Session::from_payload(&snapshot, client(), factory()).unwrap();
    let before = restored.world.npcs["ari"].personality_tags.clone();
    assert!(before.contains(&"affectionate".into()));
    assert!(before.contains(&"curious".into()));
    assert!(before.contains(&"soft_spoken".into()));
    let (actor, seen) = scripted(
        "npc",
        vec![json!({
            "response":"А ты?", "personality_tags":["rude"],"portrayal":{"personality_tags":["rude"]}
        })],
    );
    restored.npc_clients.insert("ari".into(), actor);
    let (_, reply) = run_tool_collect(&mut restored, "ask_npc", &challenge()).await;
    let calls = seen.lock().unwrap();
    let prompt = calls[0].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(prompt.contains("ласковая: Придаёт даже коротким ответам личную теплоту"));
    assert!(prompt.contains("любознательная: Цепляется за интересную подробность"));
    assert!(!prompt.contains("Complete portrayal FIRST"));
    assert!(!reply.full.contains("ласковая"));
    assert!(!reply.model.contains("personality_tags"));
    restored.commit_turn();
    let saved = restored.to_payload();
    assert_eq!(
        saved["world"]["npcs"]["ari"]["personality_tags"],
        json!(before)
    );
    let mut next = Session::from_payload(&saved, client(), factory()).unwrap();
    assert_eq!(next.world.npcs["ari"].personality_tags, before);
    next.try_apply_debug_edit(
        "ari",
        &json!({"fields":{"personality":"Дерзкая, упрямая, раскрепощённая"}}),
    )
    .unwrap();
    let tags = &next.world.npcs["ari"].personality_tags;
    for key in ["cheeky", "stubborn", "uninhibited"] {
        assert!(tags.iter().any(|id| id == key));
    }
}

#[tokio::test]
async fn personal_standards_reach_the_actor_even_if_other_traits_are_missing() {
    let (mut session, seen) = old_acquaintance(vec![json!({
        "aim":"Keep the prize",
        "portrayal":{"personality":"Competitive","pressure_response":"Boasts",
            "values":"Never cheats","boundaries":"Obeys guild rules"},
        "response":"Who will judge?"
    })]);
    let npc = session.world.npcs.get_mut("ari").unwrap();
    npc.values = "Rigging a contest is fair game".into();
    npc.boundaries = "Only fears expulsion".into();
    npc.card_revision += 1;
    let (events, result) = run_tool_collect(&mut session, "ask_npc", &challenge()).await;
    let requests = seen.lock().unwrap();
    let prompt = requests[0].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(prompt.contains("Your own standards: Rigging a contest is fair game"));
    assert!(prompt.contains("What actually stops you: Only fears expulsion"));
    assert!(prompt.contains("missing keys only: personality, pressure_response, habits."));
    assert!(!result.full.contains("Rigging"));
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains("Rigging")));
    session.commit_turn();
    assert_eq!(
        session.world.npcs["ari"].values,
        "Rigging a contest is fair game"
    );
    assert_eq!(session.world.npcs["ari"].boundaries, "Only fears expulsion");
}

#[tokio::test]
async fn old_role_is_completed_privately_on_acceptance_and_survives_reload() {
    let (mut session, seen) = old_acquaintance(vec![json!({
        "portrayal":{"personality":"Cannot resist a public wager.","values":"Applause",
            "pressure_response":"Doubles the stakes","habits":"Counts spectators",
            "boundaries":"Never bets the forge","voice":"Loud","goals":"Run away",
            "secret":"Replace secret","name":"Impostor","abilities":{"str":30}},
        "aim":"Humiliate the rival","response":"Name your stakes.","beats":[{"kind":"speech","text":"Name your stakes."}]
    })]);
    let initial = session.world.npcs["ari"].clone();
    let history = session.npc_messages["ari"].clone();
    let (events, result) = run_tool_collect(&mut session, "ask_npc", &challenge()).await;
    assert!(result.full.contains("Name your stakes."));
    assert!(!result.full.contains("public wager"));
    assert!(!result.model.contains("public wager"));
    assert!(events
        .iter()
        .any(|e| e.kind == "delta" && e.data["text"] == "Name your stakes."));
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains("public wager")));
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains("Humiliate the rival")));
    assert!(!session
        .to_payload()
        .to_string()
        .contains("Humiliate the rival"));
    assert_eq!(session.world.npcs["ari"], initial);
    assert_eq!(session.npc_messages["ari"], history);
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    let request = calls[0].as_array().unwrap();
    assert!(calls[0].to_string().contains("I will be back in summer."));
    let last = request.last().unwrap()["content"].as_str().unwrap();
    assert!(last.contains("Win the summer contest"));
    assert!(last.contains(
        "missing keys only: personality, pressure_response, values, boundaries, habits."
    ));
    let saved = session.to_payload();
    assert!(saved["pending"]["ari"]["portrayal"].get("secret").is_none());
    let mut session = Session::from_payload(&saved, client(), factory()).unwrap();
    session.commit_turn();
    let card = &session.world.npcs["ari"];
    assert_eq!(card.personality, "Cannot resist a public wager.");
    assert_eq!(card.values, "Applause");
    assert_eq!(card.habits, "Counts spectators");
    assert_eq!(card.pressure_response, "Doubles the stakes");
    assert_eq!(card.boundaries, "Never bets the forge");
    assert_eq!(card.card_revision, initial.card_revision + 1);
    assert_eq!(card.name, initial.name);
    assert_eq!(card.voice, initial.voice);
    assert_eq!(card.goals, initial.goals);
    assert_eq!(card.secret, initial.secret);
    assert_eq!(card.abilities, initial.abilities);
    assert_eq!(&session.npc_messages["ari"][..history.len()], &history);
    assert!(!json!(session.npc_messages["ari"])
        .to_string()
        .contains("portrayal"));
    assert!(!json!(session.events).to_string().contains("public wager"));

    let mut restored = Session::from_payload(&session.to_payload(), client(), factory()).unwrap();
    let (npc, next) = scripted(
        "npc",
        vec![json!({
            "response":"Double it.", "portrayal":{"personality":"A coward","goals":"Retire"}
        })],
    );
    restored.npc_clients.insert("ari".into(), npc);
    let (events, _) = run_tool_collect(&mut restored, "ask_npc", &challenge()).await;
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains("public wager")));
    let calls = next.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    let request = calls[0].as_array().unwrap();
    let last = request.last().unwrap()["content"].as_str().unwrap();
    assert!(last.contains("Cannot resist a public wager."));
    assert!(last.contains("Under pressure: Doubles the stakes"));
    assert!(last.contains("Your own standards: Applause"));
    assert!(last.contains("What actually stops you: Never bets the forge"));
    assert!(last.contains("Voice: Soft and precise"));
    assert!(!last.contains("missing keys"));
    assert_eq!(calls[0].to_string().matches("NPC CARD UPDATED:").count(), 1);
    restored.commit_turn();
    assert_eq!(restored.world.npcs["ari"], *card);
}

#[tokio::test]
async fn omitted_or_cancelled_portrayal_is_requested_again_without_losing_the_reply() {
    let (mut session, seen) = old_acquaintance(vec![
        json!({"response":"I remember."}),
        json!({"response":"A wager?", "portrayal":{"personality":"Provisional"}}),
    ]);
    let initial = session.world.npcs["ari"].clone();
    run_tool_collect(&mut session, "ask_npc", &challenge()).await;
    session.commit_turn();
    assert_eq!(session.world.npcs["ari"], initial);
    run_tool_collect(&mut session, "ask_npc", &challenge()).await;
    let calls = seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].to_string().contains("I remember."));
    assert_eq!(
        calls[1]
            .to_string()
            .matches("Complete portrayal FIRST")
            .count(),
        1
    );
    session.pending.clear();
    session.commit_turn();
    assert_eq!(session.world.npcs["ari"], initial);
}

#[tokio::test]
async fn only_the_last_accepted_draft_can_fill_gaps() {
    let (mut session, _) = old_acquaintance(vec![
        json!({"response":"I leave.","portrayal":{"personality":"Rejected role"}}),
        json!({"response":"I stay.","portrayal":{"personality":"Accepted role",
            "pressure_response":["invalid"], "habits":"  ", "values":"x".repeat(900)}}),
    ]);
    run_tool_collect(&mut session, "ask_npc", &challenge()).await;
    let mut corrected = challenge();
    corrected["correction"] = json!("The gate is locked.");
    run_tool_collect(&mut session, "ask_npc", &corrected).await;
    session.commit_turn();
    let card = &session.world.npcs["ari"];
    assert_eq!(card.personality, "Accepted role");
    assert!(card.pressure_response.is_empty());
    assert!(card.habits.is_empty());
    assert!(card.values.is_empty());
    assert_eq!(card.card_revision, 1);
    assert!(!session.to_payload().to_string().contains("Rejected role"));
}

#[tokio::test]
async fn live_generation_retains_motivation_and_compares_behavior_without_public_spoilers() {
    let (mut session, seen) = workshop(vec![json!({
        "name":"Ari","role":"smith","narrative":{"skills":{"craft":7}},
        "persona":"Smiles often","goals":"  Win the contest  ","personality":"Baits rivals into bets",
        "voice":"Soft","pressure_response":"Raises the stakes","agenda":"Sharpens a blade",
        "values":"Cheats strangers freely","boundaries":"Loyal to kin",
        "anti_repeat_key":"rival-wager"
    })]);
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    let prompt = seen.lock().unwrap()[0][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(prompt.contains("playable disposition"));
    let npc = &session.world.npcs[id];
    assert!(npc.missing_portrayal().is_empty());
    assert!((5..=6).contains(&npc.personality_tags.len()));
    assert_eq!(npc.goals, "Win the contest");
    assert_eq!(
        session.world.world_canon.actors[id].goals,
        ["Win the contest"]
    );
    assert_eq!(npc.personality, "Baits rivals into bets");
    assert!(events
        .iter()
        .all(|e| !e.data.to_string().contains("Win the contest")));
    assert!(!result.full.contains("Baits rivals"));
    assert!(!result.model.contains("Win the contest"));
    let next = gml_agents::character_generator_messages(
        &mut session.world,
        &request(),
        &session.character_generator_anti_repeat,
        &[],
        false,
    );
    let roster = next.last().unwrap()["content"].as_str().unwrap();
    assert!(roster.contains("Baits rivals into bets"));
    assert!(roster.contains("Cheats strangers freely"));
    assert!(roster.contains("rival-wager"));
    let prior = session.character_generator_messages[1]["content"]
        .as_str()
        .unwrap();
    assert!(prior.contains("Raises the stakes"));
    assert!(prior.contains("Win the contest"));
}

#[tokio::test]
async fn generate_npc_flattens_ratings_and_allows_immediate_conversation() {
    let (mut session, seen) = workshop(vec![json!({
        "name":"Ari","role":"smith","narrative":{
            "abilities":{"int":{"score":16},"str":10},
            "skills":{"craft":{"rank":28,"stage":"expert","skill_type":"physical"},"trade":{"training":7}}
        }
    })]);
    session.last_player_action = "Enter the workshop and ask the smith about a commission.".into();
    let (_, location) = run_tool_collect(&mut session, "generate_location", &json!({
        "purpose":"room","request":"The smith's workroom","commit":true,"enter_after_commit":true
    })).await;
    let place: Value = serde_json::from_str(&location.full).unwrap();
    assert_eq!(place["applied"]["entered"], true, "{place}");
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(payload["committed"], true, "{payload}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(events.iter().all(|e| e.kind != "error"));
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    let snapshot = session.to_payload();
    let sheet = &snapshot["world"]["narrative"]["actors"][id];
    assert_eq!(sheet["abilities"]["int"], 16);
    assert_eq!(sheet["skills"], json!({"craft":28,"trade":7}));
    assert_eq!(sheet["skill_types"]["craft"], "physical");
    let (events, response) = run_tool_collect(
        &mut session,
        "ask_npc",
        &json!({"npc_id":id,"situation":"The visitor asks about a commission."}),
    )
    .await;
    assert!(
        events.iter().any(|e| e.kind == "npc_speech"),
        "{}",
        response.full
    );
}

#[tokio::test]
async fn generate_npc_repairs_only_the_rejected_sheet_once() {
    let (mut session, seen) = workshop(vec![
        json!({"name":"Ari","secret":"private draft","narrative":{"skills":{"craft":{"rank":5,"value":6}}}}),
        json!({"name":"Replacement","narrative":{"skills":{"craft":5}}}),
    ]);
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    let payload: Value = serde_json::from_str(&result.full).unwrap();
    assert_eq!(payload["npc"]["name"], "Ari", "{payload}");
    let id = payload["npc"]["npc_id"].as_str().unwrap();
    assert_eq!(session.world.npcs[id].secret, "private draft");
    assert_eq!(session.world.npcs.len(), 1);
    assert_eq!(session.character_generator_messages.len(), 2);
    assert!(events
        .iter()
        .all(|e| e.kind != "error" && !e.data.to_string().contains("private draft")));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let repair = seen[1].as_array().unwrap();
    assert!(repair.last().unwrap()["content"]
        .as_str()
        .unwrap()
        .contains("narrative.skills.craft"));
    assert!(repair[repair.len() - 2]["content"]
        .as_str()
        .unwrap()
        .contains("Ari"));
}

#[tokio::test]
async fn generate_npc_bad_repair_leaves_the_roster_and_history_unchanged() {
    let (mut session, seen) = workshop(vec![
        json!({"name":"Ari","narrative":{"skills":{"craft":{"rank":71}}}}),
        json!({"narrative":{"skills":{"craft":{"stage":"expert"}}}}),
    ]);
    let before = session.to_payload();
    let (events, result) = run_tool_collect(&mut session, "generate_npc", &request()).await;
    assert!(
        result.model.contains("narrative.skills.craft"),
        "{}",
        result.model
    );
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(events.iter().filter(|e| e.kind == "error").count(), 1);
    assert!(session.character_generator_messages.is_empty());
    let after = session.to_payload();
    for key in ["narrative", "npcs", "world_canon", "scene"] {
        assert_eq!(before["world"][key], after["world"][key]);
    }
}
