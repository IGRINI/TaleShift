use super::*;

pub(super) fn execute(
    session: &mut Session,
    name: &str,
    args: &Value,
    sink: &Sink,
) -> Option<ToolExecutionResult> {
    Some(match name {
        "roll_dice" => run_roll_dice(session, args, sink),
        "cast_spell" => run_cast_spell(session, args, sink),
        "long_rest" => run_long_rest(session, args, sink),
        _ => return None,
    })
}

fn run_roll_dice(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let notation = {
        let n = arg_str(args, "notation");
        if n.is_empty() {
            "1d20"
        } else {
            n
        }
    };
    let target_number = args.get("target_number");
    let mut payload = session.world.roll_outcome_payload(
        notation,
        target_number,
        arg_str(args, "target_kind"),
        arg_str(args, "roll_kind"),
    );
    let note = arg_str(args, "modifier_note").trim().to_string();
    if !note.is_empty() && note.to_lowercase() != "none/unknown" {
        if let Value::Object(ref mut m) = payload {
            m.insert("modifier_note".to_string(), Value::String(note));
        }
    }
    let detail = payload
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    sink.emit(ev(event_kind::DICE, Some("GM"), payload.clone(), None));
    session.record_public("gm", "dice", "", &detail);
    tool_result(
        &detail,
        Some(&model_roll_text(&payload)),
        Some(tool_reminder("roll_dice")),
        false,
    )
}

fn run_long_rest(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    const LONG_REST_MINUTES: i64 = 8 * 60;
    let reason = {
        let r = arg_str(args, "reason").trim();
        if r.is_empty() {
            content_text(
                session.world.world_canon.content_locale,
                "долгий отдых",
                "long rest",
            )
            .to_string()
        } else {
            r.to_string()
        }
    };

    let had_concentration = !session
        .world
        .player_character
        .concentration
        .trim()
        .is_empty();
    let mut fields = Map::new();
    if !session.world.player_character.spell_slots_max.is_empty() {
        fields.insert(
            "spell_slots".to_string(),
            Value::Object(session.world.player_character.spell_slots_max.clone()),
        );
    }
    if let Some(max_hp) = session.world.player_character.hp.get("max").cloned() {
        let mut hp = session.world.player_character.hp.clone();
        hp.insert("current".to_string(), max_hp);
        fields.insert("hp".to_string(), Value::Object(hp));
    }
    fields.insert("concentration".to_string(), Value::String(String::new()));

    let update_payload = session
        .world
        .update_player_character(&Value::Object(fields), &reason);
    sink.emit(ev(
        event_kind::PLAYER_CHARACTER_UPDATE,
        Some("GM"),
        update_payload.clone(),
        None,
    ));

    let time_payload = apply_advance_time(session, &json!(LONG_REST_MINUTES), &reason, sink);

    let pc = &session.world.player_character;
    let slots: Vec<String> = pc
        .spell_slots
        .iter()
        .map(|(level, count)| format!("{level}:{}", crate::helpers::clean_text(count)))
        .collect();
    let slots_text = if slots.is_empty() {
        "none".to_string()
    } else {
        slots.join(", ")
    };
    let hp_cur = crate::helpers::clean_text(pc.hp.get("current").unwrap_or(&Value::Null));
    let hp_max = crate::helpers::clean_text(pc.hp.get("max").unwrap_or(&Value::Null));
    let hp_text = if hp_cur.is_empty() && hp_max.is_empty() {
        String::new()
    } else {
        format!(
            ", HP {}/{}",
            nonempty_string(hp_cur, "?"),
            nonempty_string(hp_max, "?")
        )
    };
    let mut restored_line = format!("restored: slots {slots_text}{hp_text}");
    if had_concentration {
        restored_line.push_str("; concentration ended");
    }
    let elapsed = time_payload
        .get("elapsed_minutes")
        .and_then(Value::as_i64)
        .unwrap_or(LONG_REST_MINUTES);
    let model = format!(
        "LONG REST\nTime: {} (+{} min)\n{}",
        session.world.model_time_summary(),
        elapsed,
        restored_line,
    );

    let payload = json!({
        "ok": true,
        "status": "long_rest",
        "reason": reason,
        "elapsed_minutes": elapsed,
        "current": session.world.time_export(),
        "summary": session.world.time_summary(),
        "spell_slots": Value::Object(pc.spell_slots.clone()),
        "hp": Value::Object(pc.hp.clone()),
        "concentration_dropped": had_concentration,
        "restored": update_payload.get("updated").cloned().unwrap_or(json!([])),
        "changes": update_payload.get("changes").cloned().unwrap_or(json!([])),
        "player_character": update_payload
            .get("player_character")
            .cloned()
            .unwrap_or(Value::Null),
        "card_revision": pc.card_revision,
    });
    tool_result(&json_compact(&payload), Some(&model), None, false)
}

fn run_cast_spell(session: &mut Session, args: &Value, sink: &Sink) -> ToolExecutionResult {
    let name = arg_str(args, "name");
    let slot_level = args.get("slot_level").and_then(Value::as_i64);
    let reason = arg_str(args, "reason");
    match session.world.cast_spell(name, slot_level, reason) {
        Ok(payload) => {
            sink.emit(ev(
                event_kind::PLAYER_CHARACTER_UPDATE,
                Some("GM"),
                payload.clone(),
                None,
            ));
            tool_result(
                &json_compact(&payload),
                Some(&model_player_character_update_text(&payload)),
                Some(tool_reminder("cast_spell")),
                false,
            )
        }
        Err(rejection) => {
            let code = rejection.get("code").and_then(Value::as_str).unwrap_or("");
            let message = rejection
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("cast rejected");
            let msg = format!("cast_spell rejected: {message} ({code})");
            sink.emit(ev(event_kind::ERROR, Some("GM"), Value::String(msg), None));
            let mut extra: Vec<(&str, Value)> = Vec::new();
            for key in ["name", "known_spells", "level"] {
                if let Some(value) = rejection.get(key) {
                    extra.push((key, value.clone()));
                }
            }
            tool_error("cast_spell", message, None, code, &extra)
        }
    }
}
