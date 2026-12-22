import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { uiFetch } from "../api.js";
import Icon from "./Icon.jsx";

const endpoint = "/tts/voicestudio/narrator";

export function voiceChoices(voices) {
  const seen = new Set();
  return ["current", "previous", "latest", "older"].flatMap(slot => {
    const voice = voices?.[slot];
    if (!voice || seen.has(voice.id)) return [];
    seen.add(voice.id);
    return [{ ...voice, slot }];
  });
}

export default function NarratorPicker({ draft, set, model, state, ready, saved, testing, setTesting }) {
  const { t } = useTranslation("settings");
  const [voices, setVoices] = useState(() => draft.voicestudio_narrators?.[model] || null);
  const [error, setError] = useState("");
  const [clip, setClip] = useState("");
  const request = useRef(null);
  const choices = voiceChoices(voices);
  const selected = draft.voicestudio_voice?.id || voices?.current.id || "";
  const prompt = draft.tts_gm_prompt || "";

  useEffect(() => {
    if (!ready) return;
    request.current = null;
    const controller = new AbortController();
    uiFetch(endpoint, { signal: controller.signal }).then(async response => {
      if (!response.ok) throw new Error();
      const data = await response.json();
      if (controller.signal.aborted) return;
      if (data.model !== model || !data.voices?.current) throw new Error();
      setVoices(previous => request.current && previous ? previous : data.voices);
      setError("");
    }).catch(() => {
      if (!controller.signal.aborted) setError("speech.voiceChanged");
    });
    return () => controller.abort();
  }, [model, ready]);

  useEffect(() => () => request.current?.abort(), []);
  useEffect(() => () => { if (clip) URL.revokeObjectURL(clip); }, [clip]);

  function choose(voice, current) {
    set({
      tts_gm_prompt: voice.prompt,
      voicestudio_voice: voice.id === current.id ? undefined : { model, id: voice.id },
    });
  }

  async function play(action, id = selected) {
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    setTesting(true);
    setClip("");
    setError("");
    async function post(url, body) {
      const result = await uiFetch(url, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body), signal: controller.signal,
      });
      if (!result.ok) throw new Error(result.status === 409 ? "changed" : "failed");
      return result;
    }
    try {
      if (action === "generate") {
        const response = await post(endpoint, { action, model, prompt });
        const data = await response.json();
        if (controller.signal.aborted) return;
        setVoices(data.voices);
        choose(data.voices.latest, data.voices.current);
        id = data.voices.latest.id;
      }
      const result = action === "test"
        ? await post("/tts/voicestudio/test", {})
        : await post(endpoint, { action: "listen", model, id });
      if (!result.headers.get("content-type")?.startsWith("audio/")) throw new Error();
      const blob = await result.blob();
      if (!controller.signal.aborted) setClip(URL.createObjectURL(blob));
    } catch (reason) {
      if (!controller.signal.aborted) setError(reason.message === "changed" ? "speech.voiceChanged" : "speech.worker.failed");
    } finally {
      if (!controller.signal.aborted) setTesting(false);
    }
  }

  return (
    <>
      <div className="field">
        <span className="toggle-label" aria-live="polite">
          {testing ? t("speech.studioTesting") : !ready ? t("speech.studioSave")
            : state ? t("speech.worker." + state) : "VoiceStudio"}
        </span>
        <button type="button" className="btn" disabled={!ready || !saved || testing} onClick={() => play("test")}>
          {t("speech.studioTest")}
        </button>
      </div>
      <label className="field speech-prompt">
        <span className="toggle-label">{t("speech.narrator")}
          <small>{t(model === "voxcpm2" ? "speech.voxCasting" : "speech.studioCasting")}</small>
        </span>
        <textarea rows={3} maxLength={2000} value={prompt} disabled={testing}
          onChange={event => { setClip(""); set({ tts_gm_prompt: event.target.value }); }} />
      </label>
      {ready && voices && (
        <div className="field speech-prompt">
          <span>{t("speech.voiceTitle")}<small>{t("speech.voiceHint")}</small></span>
          <div className="narrator-controls">
            <select aria-label={t("speech.voiceTitle")} value={selected} disabled={testing}
              onChange={event => {
                const voice = choices.find(item => item.id === event.target.value);
                choose(voice, voices.current);
                play("listen", voice.id);
              }}>
              {choices.map(voice => <option key={voice.id} value={voice.id}>{t("speech.variants." + voice.slot)}</option>)}
            </select>
            <button type="button" className="btn" title={t("speech.listen")} aria-label={t("speech.listen")}
              disabled={testing} onClick={() => play("listen")}><Icon name="play" size={16} /></button>
            <button type="button" className="btn" disabled={testing || !prompt.trim()} onClick={() => play("generate")}>
              <Icon name="refresh" size={15} />{t("speech.regenerate")}
            </button>
          </div>
        </div>
      )}
      {testing && <small role="status">{t("speech.previewBusy")}</small>}
      {error && <p className="settings-note" role="alert">{t(error)}</p>}
      {clip && ready && <audio key={clip} className="studio-preview" controls autoPlay src={clip} />}
    </>
  );
}
