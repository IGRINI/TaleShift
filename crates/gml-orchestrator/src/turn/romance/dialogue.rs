use super::{ev, Session, Sink};
use gml_types::{event_kind, NpcBeat};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

pub(super) enum Line {
    Narration(String),
    Character { id: String, data: Value },
}

fn character_data(id: &str, response: &str, beats: &[NpcBeat]) -> Value {
    let mut data = gml_agents::norm_npc(&json!({"response":response,"beats":beats}));
    data.remove("reasoning");
    data.insert("npc_id".into(), json!(id));
    Value::Object(data)
}

fn spoken_words(text: &str) -> &str {
    let text = text.strip_prefix("— ").unwrap_or(text).trim();
    let quoted = text.strip_suffix('.').unwrap_or(text);
    for (start, end) in [('«', '»'), ('“', '”'), ('"', '"')] {
        if let Some(inner) = quoted.strip_prefix(start).and_then(|s| s.strip_suffix(end)) {
            return inner.trim();
        }
    }
    text
}

fn quoted_speech(text: &str, russian: bool) -> String {
    if !russian {
        return format!("“{text}”");
    }
    match text.strip_suffix('.') {
        Some(body) if !body.ends_with('.') => format!("«{body}»."),
        _ => format!("«{text}»"),
    }
}

pub fn legacy_dialogue(id: &str, text: &str) -> Option<Value> {
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"«[^«»\n]+»|“[^“”\n]+”|"[^"\n]+""#).unwrap());
    let mut beats = Vec::new();
    let mut end = 0;
    let action = |beats: &mut Vec<NpcBeat>, text: &str| {
        let text = text.trim_start_matches(['.', ',']).trim();
        let text = text.trim_end_matches(['—', '–']).trim_end();
        if text.chars().any(char::is_alphanumeric) {
            beats.push(NpcBeat {
                kind: "action".into(),
                text: text.into(),
            });
        }
    };
    for quote in QUOTED.find_iter(text) {
        let before = &text[end..quote.start()];
        if !before.trim().is_empty()
            && !before.trim_end().ends_with([':', '—', '–'])
            && !before.trim_end_matches([' ', '\t']).ends_with('\n')
        {
            continue;
        }
        action(&mut beats, before);
        beats.push(NpcBeat {
            kind: "speech".into(),
            text: spoken_words(quote.as_str()).into(),
        });
        end = quote.end();
    }
    if end == 0 {
        return None;
    }
    action(&mut beats, &text[end..]);
    Some(character_data(id, text, &beats))
}

pub(super) fn read(
    data: &Map<String, Value>,
    actors: &[String],
    russian: bool,
) -> Option<Vec<Line>> {
    let Some(raw) = data.get("beats") else {
        let text = data.get("narration")?.as_str()?.trim();
        return (!text.is_empty()).then(|| vec![prose(text, actors)]);
    };
    let beats = raw.as_array()?;
    let mut lines = Vec::new();
    for group in beats.chunk_by(|a, b| a["npc_id"] == b["npc_id"]) {
        if group[0]["npc_id"].is_null() {
            for beat in group {
                let text = beat["text"].as_str()?.trim();
                if beat["kind"] != "narration" || text.is_empty() {
                    return None;
                }
                lines.push(prose(text, actors));
            }
            continue;
        }
        let id = group[0]["npc_id"].as_str()?;
        if !actors.iter().any(|actor| actor == id) {
            return None;
        }
        let mut visible = Vec::new();
        let mut parts = Vec::new();
        for beat in group {
            let kind = beat["kind"].as_str()?;
            let text = beat["text"].as_str()?.trim();
            let text = match kind {
                "speech" => spoken_words(text),
                "action" => text,
                _ => return None,
            };
            if text.is_empty() {
                return None;
            }
            visible.push(match kind {
                "speech" => quoted_speech(text, russian),
                _ => text.into(),
            });
            parts.push(NpcBeat {
                kind: kind.into(),
                text: text.into(),
            });
        }
        lines.push(Line::Character {
            id: id.into(),
            data: character_data(id, &visible.join(" "), &parts),
        });
    }
    (!lines.is_empty()).then_some(lines)
}

fn prose(text: &str, actors: &[String]) -> Line {
    if let [id] = actors {
        if let Some(data) = legacy_dialogue(id, text) {
            return Line::Character {
                id: id.clone(),
                data,
            };
        }
    }
    Line::Narration(text.into())
}

pub(super) fn publish(lines: Vec<Line>, session: &mut Session, sink: &Sink) -> String {
    let mut transcript = Vec::new();
    for line in lines {
        let sid = session.next_sid();
        match line {
            Line::Narration(text) => {
                sink.emit(ev(
                    event_kind::GM_NARRATION,
                    Some("GM"),
                    json!(text),
                    Some(&sid),
                ));
                transcript.push(text);
            }
            Line::Character { id, data } => {
                let label = session.world.npc_player_label(&id, "player");
                session.mark_npc_contact(&id);
                transcript.push(format!("[{label}] {}", data["response"].as_str().unwrap()));
                sink.emit(ev(
                    event_kind::NPC_START,
                    Some(&label),
                    json!({"npc_id":id}),
                    Some(&sid),
                ));
                sink.emit(ev(event_kind::NPC_SPEECH, Some(&label), data, Some(&sid)));
            }
        }
    }
    transcript.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speakers_must_belong_to_the_scene_and_keep_their_own_lines() {
        let actors = ["ivy".to_string(), "ada".to_string()];
        let mut reply = json!({"beats":[
            {"kind":"speech","npc_id":"ivy","text":"— Привет."},
            {"kind":"speech","npc_id":"ada","text":"«Привет!»"}
        ]});
        let lines = read(reply.as_object().unwrap(), &actors, true).unwrap();
        assert_eq!(lines.len(), 2);
        for ((line, speaker), rendered) in lines.iter().zip(&actors).zip(["«Привет».", "«Привет!»"])
        {
            let Line::Character { id, data } = line else {
                panic!()
            };
            assert_eq!(id, speaker);
            assert_eq!(data["npc_id"], *speaker);
            assert_eq!(data["response"], rendered);
        }
        for id in [json!("player"), json!("visitor"), Value::Null] {
            reply["beats"][1]["npc_id"] = id;
            assert!(read(reply.as_object().unwrap(), &actors, true).is_none());
        }
    }
}
