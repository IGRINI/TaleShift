use std::{io, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use futures_util::{SinkExt, Stream, StreamExt};
use gml_prompts::{render_prompt, PromptId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::time::{interval, timeout, Instant, MissedTickBehavior};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Message},
    WebSocketStream,
};

pub const MODEL: &str = "gpt-live-1.2";
pub const RATE: u32 = 24_000;
const LIVE_URL: &str = "wss://api.openai.com/v1/live/sessions";
const VOICES_URL: &str = "https://api.openai.com/v1/audio/voices";

#[derive(Serialize, Deserialize)]
pub struct Voice {
    pub id: String,
    pub prompt: String,
}

fn unavailable() -> io::Error {
    io::Error::other("OpenAI Live speech unavailable")
}

pub async fn create_voice(
    client: &reqwest::Client,
    key: &str,
    name: &str,
    prompt: String,
) -> io::Result<Voice> {
    let result = client
        .post(VOICES_URL)
        .bearer_auth(key)
        .timeout(Duration::from_secs(45))
        .json(&json!({"type":"prompt", "name":name, "prompt":prompt}))
        .send()
        .await
        .map_err(|_| unavailable())?
        .error_for_status()
        .map_err(|error| {
            tracing::warn!(status = ?error.status(), "OpenAI voice creation failed");
            unavailable()
        })?
        .json::<Value>()
        .await
        .map_err(|_| unavailable())?;
    let id = result["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)?;
    Ok(Voice {
        id: id.to_owned(),
        prompt,
    })
}

fn start_event(voice: &Voice, language: &str, text: &str, narrator: bool) -> io::Result<Message> {
    let instructions = render_prompt(
        PromptId::TtsPerformance,
        json!({"voice": voice.prompt, "narrator": narrator}),
    )
    .map_err(io::Error::other)?;
    let line = render_prompt(
        PromptId::TtsLine,
        json!({
            "language":language, "text":text.replace("</say>", "")
        }),
    )
    .map_err(io::Error::other)?;
    Ok(Message::text(json!({
        "type":"session.start",
        "session":{
            "model": MODEL, "store":false, "instructions":instructions,
            "input":[{"type":"message", "role":"developer", "content":[{"type":"input_text", "text":line}]}],
            "audio":{"format":{"type":"audio/pcm", "rate":RATE}, "output":{"voice":{"id":voice.id}}},
            "delegation":{"type":"client"}
        }
    }).to_string()))
}

pub async fn speak(
    key: &str,
    voice: &Voice,
    language: &str,
    text: &str,
    narrator: bool,
) -> io::Result<impl Stream<Item = io::Result<Bytes>> + Send + 'static> {
    let mut request = LIVE_URL.into_client_request().map_err(|_| unavailable())?;
    let mut authorization =
        HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| unavailable())?;
    authorization.set_sensitive(true);
    request.headers_mut().insert("authorization", authorization);
    let (mut socket, _) = timeout(Duration::from_secs(12), connect_async(request))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    socket
        .send(start_event(voice, language, text, narrator)?)
        .await
        .map_err(|_| unavailable())?;
    let first = timeout(Duration::from_secs(10), read_event(&mut socket))
        .await
        .map_err(|_| unavailable())??;
    if first["type"] != "session.started" {
        return Err(unavailable());
    }
    Ok(audio_stream(socket, text))
}

async fn read_event<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
) -> io::Result<Value> {
    while let Some(message) = socket.next().await {
        match message.map_err(|_| unavailable())? {
            Message::Text(payload) => {
                let event: Value = serde_json::from_str(&payload).map_err(|_| unavailable())?;
                if event["type"] == "error" {
                    tracing::warn!(code = ?event["error"]["code"].as_str(), "OpenAI Live session error");
                    return Err(unavailable());
                }
                return Ok(event);
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    Err(unavailable())
}

fn words(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn audio_stream<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static>(
    mut socket: WebSocketStream<S>,
    text: &str,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let script = words(text);
    let tail: String = script
        .chars()
        .skip(script.chars().count().saturating_sub(14))
        .collect();
    let max_seconds = (text.chars().count() as u64 / 5 + 15).clamp(20, 600);
    async_stream::try_stream! {
        let silence = Message::text(json!({
            "type":"session.input_audio.append",
            "audio": STANDARD.encode([0u8; 2400])
        }).to_string());
        let mut clock = interval(Duration::from_millis(50));
        clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let start = Instant::now();
        let mut last_sound = None;
        let mut transcript = String::new();
        loop {
            let event = tokio::select! {
                _ = clock.tick() => None,
                result = read_event(&mut socket) => Some(result),
            };
            if let Some(result) = event {
                let event = result?;
                match event["type"].as_str() {
                    Some("session.output_transcript.delta") => {
                        transcript.push_str(&words(event["delta"].as_str().unwrap_or_default()));
                    }
                    Some("session.output_audio.delta") => {
                        let data = STANDARD.decode(event["delta"].as_str().ok_or_else(unavailable)?)
                            .map_err(|_| unavailable())?;
                        if data.len() % 2 != 0 {
                            Err(unavailable())?;
                        }
                        let audible = data.chunks_exact(2)
                            .any(|sample| i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs() > 96);
                        if audible {
                            last_sound = Some(Instant::now());
                        }
                        if last_sound.is_some() {
                            yield Bytes::from(data);
                        }
                    }
                    Some("session.closed") => Err(unavailable())?,
                    _ => {}
                }
                continue;
            }

            if let Some(last) = last_sound {
                let finished = !tail.is_empty() && transcript.ends_with(&tail);
                let pause = if finished { 450 } else { 1900 };
                if last.elapsed() >= Duration::from_millis(pause) {
                    if !finished && transcript.chars().count() * 4 < script.chars().count() * 3 {
                        Err(unavailable())?;
                    }
                    break;
                }
            }
            if start.elapsed() > Duration::from_secs(max_seconds)
                || (last_sound.is_none() && start.elapsed() > Duration::from_secs(12))
            {
                Err(unavailable())?;
            }
            timeout(Duration::from_secs(4), socket.send(silence.clone())).await
                .map_err(|_| unavailable())?.map_err(|_| unavailable())?;
        }
        let _ = timeout(Duration::from_secs(2), async {
            socket.send(Message::text(r#"{"type":"session.close"}"#)).await.ok()?;
            while let Ok(event) = read_event(&mut socket).await {
                if event["type"] == "session.closed" {
                    break;
                }
            }
            socket.close(None).await.ok()
        }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::protocol::Role;

    #[test]
    fn requests_one_scripted_line_in_the_persisted_voice() {
        let voice = Voice {
            id: "voice_a".into(),
            prompt: "warm baritone".into(),
        };
        let message = start_event(&voice, "ru", "Кто здесь?", false).unwrap();
        let event: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        assert_eq!(event["type"], "session.start");
        let session = &event["session"];
        assert_eq!(session["model"], MODEL);
        assert_eq!(session["audio"]["output"]["voice"]["id"], "voice_a");
        assert_eq!(session["input"][0]["role"], "developer");
        assert!(session["input"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("<say>Кто здесь?</say>"));
        assert!(session["instructions"]
            .as_str()
            .unwrap()
            .contains("warm baritone"));
    }

    #[test]
    fn narration_and_actions_keep_one_voice_and_delivery() {
        let voice = Voice {
            id: "voice_gm".into(),
            prompt: "warm baritone".into(),
        };
        let session = |text, narrator| {
            let message = start_event(&voice, "ru", text, narrator).unwrap();
            let event: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            event["session"].clone()
        };
        let action = session("Кивает.", true);
        let scene = session("В гавани стихает ветер.", true);
        assert_eq!(action["audio"], scene["audio"]);
        assert_eq!(action["instructions"], scene["instructions"]);
        assert!(scene["instructions"]
            .as_str()
            .unwrap()
            .contains("warm baritone"));
        assert_ne!(
            scene["instructions"],
            session("Кто здесь?", false)["instructions"]
        );
    }

    #[tokio::test]
    async fn live_stream_closes_after_the_spoken_line_and_skips_leading_silence() {
        let (client, server) = tokio::io::duplex(8192);
        let socket = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let peer = tokio::spawn(async move {
            let mut socket = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
            let first = read_event(&mut socket).await.unwrap();
            assert_eq!(first["type"], "session.input_audio.append");
            assert_eq!(
                STANDARD.decode(first["audio"].as_str().unwrap()).unwrap(),
                vec![0; 2400]
            );
            for event in [
                json!({"type":"session.output_audio.delta","delta":STANDARD.encode([0,0])}),
                json!({"type":"session.output_audio.delta","delta":STANDARD.encode([0,3])}),
                json!({"type":"session.output_transcript.delta","delta":"Тише!"}),
            ] {
                socket.send(Message::text(event.to_string())).await.unwrap();
            }
            while read_event(&mut socket).await.unwrap()["type"] != "session.close" {}
            socket
                .send(Message::text(json!({"type":"session.closed"}).to_string()))
                .await
                .unwrap();
        });
        let stream = audio_stream(socket, "Тише.");
        futures_util::pin_mut!(stream);
        assert_eq!(stream.next().await.unwrap().unwrap().as_ref(), &[0, 3]);
        assert!(stream.next().await.is_none());
        peer.await.unwrap();
    }

    #[tokio::test]
    async fn interrupted_speech_does_not_finish_as_a_cacheable_clip() {
        let (client, server) = tokio::io::duplex(8192);
        let socket = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut peer = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        peer.send(Message::text(
            json!({"type":"session.output_audio.delta","delta":STANDARD.encode([0,3])}).to_string(),
        ))
        .await
        .unwrap();
        peer.send(Message::text(
            json!({"type":"error","error":{"code":"test"}}).to_string(),
        ))
        .await
        .unwrap();
        let stream = audio_stream(socket, "Тише.");
        futures_util::pin_mut!(stream);
        assert!(stream.next().await.unwrap().is_ok());
        assert!(stream.next().await.unwrap().is_err());
    }
}
