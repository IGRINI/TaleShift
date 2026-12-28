use super::{arg_str, ev, event_kind, tool_error, tool_result, Session, Sink, ToolExecutionResult};
use gml_prompts::{render_prompt, PromptId};
use serde_json::{json, Value};

pub(super) fn note_politics(session: &mut Session) {
    if let Some(context) = session.world.political_context() {
        note_change(&mut session.gm_messages, "CURRENT POLITICS ", context);
    }
}

pub(super) fn note_conditions(session: &mut Session) {
    note_politics(session);
    if let Some(context) = session.world.reputation_context() {
        note_change(&mut session.gm_messages, "CURRENT REPUTATION ", context);
    }
    note_change(
        &mut session.gm_messages,
        "CURRENT PLAYER wallet ",
        json!({
            "balance": session.world.player_character.wallet,
            "tiers": gml_world::wallet::Wallet::tier_names(session.world.world_canon.content_locale),
        }),
    );
    let Some(state) = &session.world.narrative else {
        return;
    };
    let current = json!({
        "place": session.world.encounter_place_id(),
        "facts": state.scene_facts(&session.world, "gm")
    });
    note_change(&mut session.gm_messages, gml_agents::CONDITIONS, current);
    note_change(
        &mut session.gm_messages,
        "CURRENT NARRATIVE ACTIONS ",
        json!({
            "exchanges": state.exchange_view(&session.world, "gm"),
            "concentration": state.concentration_view("gm"),
        }),
    );
    note_change(
        &mut session.gm_messages,
        "CURRENT PLAYER resources ",
        state.resource_view(&session.world, "gm"),
    );
    let ratings = state.skill_ratings();
    if ratings.as_object().is_some_and(|skills| !skills.is_empty()) {
        let content = render_prompt(
            PromptId::NarrativeSkillRanks,
            json!({"ratings":ratings.to_string()}),
        )
        .expect("embedded skill ranks prompt must render");
        session
            .gm_messages
            .push(json!({"role":"user","content":content}));
    }
}

fn note_change(messages: &mut Vec<Value>, prefix: &str, data: Value) {
    let context = format!("{prefix}{data}");
    let previous = messages
        .iter()
        .rev()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .find(|message| message.starts_with(prefix));
    if previous != Some(context.as_str()) {
        messages.push(json!({"role":"user","content":context}));
    }
}

pub(super) fn execute(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let error = |message: &str| {
        tool_error(
            "narrative_action",
            message,
            None,
            "invalid_narrative_action",
            &[],
        )
    };
    let op = arg_str(args, "op");
    let mut input = args.get("args").cloned().unwrap_or_else(|| json!({}));
    let Some(fields) = input.as_object_mut() else {
        return error("args must be an object");
    };
    let supplied = fields.remove("request_id");
    let request_id = supplied.as_ref().and_then(Value::as_str).or(sink.call_id());
    if op != "inspect" && request_id.is_none_or(|id| id.trim().is_empty()) {
        return error("request_id required");
    }
    let id = format!("gm:{}:{}", session.turn, request_id.unwrap_or("inspect"));
    if let (Some(state), Some(minutes), Some(skill)) = (
        &session.world.narrative,
        input["training_minutes"].as_u64(),
        input["skill"]
            .as_str()
            .or_else(|| input["technique"].as_str()),
    ) {
        let blend = match state.combined_skill(op, &input) {
            Ok(key) => key,
            Err(reason) => return error(&reason),
        };
        let skill = blend.as_deref().unwrap_or(skill);
        if blend.is_none() && !state.classified_skill(skill) {
            return error("Use classify_skill first with skill and skill_type. Then retry training without advancing time again.");
        }
        let elapsed = session
            .turn_time_advances
            .iter()
            .filter_map(|advance| {
                advance
                    .get("training_minutes")
                    .unwrap_or(&advance["minutes"])
                    .as_u64()
            })
            .sum();
        let available =
            state.available_training_minutes(session.turn.max(0) as u64, skill, elapsed);
        if minutes > available {
            return error(&format!("Only {available} minutes are available for this skill this turn. Advance the clock for any unrecorded training time first. Exclude breaks and time spent on other skills."));
        }
    }
    let revision = session.world.narrative.as_ref().map_or(0, |s| s.revision());
    match session
        .world
        .narrative_action(op, &id, &input, session.turn.max(0) as u64)
    {
        Ok(result) => {
            if result["revision"].as_u64().is_some_and(|r| r > revision) {
                emit_practice(session.turn, &result, sink);
            }
            tool_result("Narrative", Some(&result.to_string()), None, false)
        }
        Err(reason) => error(&reason),
    }
}

fn emit_practice(turn: i64, result: &Value, sink: &Sink) {
    let practice = &result["practice"];
    if practice["counted"] == true {
        let progress = &practice["progress"];
        let (kind, mut data) = match result.get("skill_gain") {
            Some(gain) => (event_kind::SKILL_GAIN, gain.clone()),
            None => (
                event_kind::SKILL_XP,
                json!({
                    "turn": turn, "skill": practice["skill"],
                    "discipline": progress["discipline"], "stage": progress["stage"],
                    "rank": progress["rank"], "max_rank": progress["max_rank"]
                }),
            ),
        };
        data["revision"] = result["revision"].clone();
        data["skill_type"] = progress["skill_type"].clone();
        data["xp_earned"] = practice["xp_earned"].clone();
        data["xp"] = progress["xp"].clone();
        data["xp_per_level"] = progress["xp_per_level"].clone();
        if let Some(parents) = progress.get("parents") {
            data["parents"] = parents.clone();
            data["effective_rank"] = progress["effective_rank"].clone();
            data["discovered"] = json!(practice["discovered"] == true);
        }
        sink.emit(ev(kind, None, data, None));
    }
}

pub(super) fn downtime(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let before = session.world.player_character.wallet;
    let mut result = match session
        .world
        .resolve_downtime(args, session.turn.max(0) as u64)
    {
        Ok(value) => value,
        Err(reason) => {
            return tool_error("resolve_downtime", &reason, None, "invalid_downtime", &[])
        }
    };
    let time = &result["time"];
    let mut active = 0;
    let mut skills = Vec::new();
    for row in result["training"].as_array().unwrap() {
        let practice = &row["practice"];
        active += row["active_minutes"].as_u64().unwrap_or_default();
        let mut summary = json!({
            "skill":practice["skill"], "minutes":row["active_minutes"],
            "rank":practice["progress"]["rank"], "stage":practice["progress"]["stage"],
            "xp_earned":practice["xp_earned"],
            "mana_spent":row["mana_spent"], "stamina_spent":row["stamina_spent"]
        });
        if let Some(rank) = practice["progress"].get("effective_rank") {
            summary["effective_rank"] = rank.clone();
            summary["max_spell_power"] = practice["progress"]["max_spell_power"].clone();
            summary["discovered"] = json!(practice["discovered"] == true);
        }
        skills.push(summary);
    }
    if result["replayed"] != true {
        session.turn_time_advances.push(json!({
            "minutes": time["elapsed_minutes"], "reason": time["reason"], "training_minutes":active,
        }));
        sink.emit(ev(event_kind::TIME, Some("GM"), time.clone(), None));
        for row in result["training"].as_array().unwrap() {
            emit_practice(session.turn, row, sink);
        }
        let after = session.world.player_character.wallet;
        if before != after {
            sink.emit(ev(
                event_kind::PLAYER_CHARACTER_UPDATE,
                Some("GM"),
                json!({
                    "ok":true, "updated":["wallet"],
                    "changes":[{"field":"wallet","before":before,"after":after}],
                    "player_character":session.world.player_character_export(true)
                }),
                None,
            ));
        }
    }
    result["time"] = json!({"elapsed_minutes":time["elapsed_minutes"],"now":time["summary"]});
    result["training"] = json!(skills);
    tool_result("Downtime", Some(&result.to_string()), None, false)
}
