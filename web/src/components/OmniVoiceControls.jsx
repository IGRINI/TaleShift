import { useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";

const emotions = ["neutral", "calm", "happy", "sad", "angry", "afraid", "surprised"];
const reactions = ["none", "sigh", "laughter", "confirmation-en", "question-en", "question-ah",
  "question-oh", "question-ei", "question-yi", "surprise-ah", "surprise-oh", "surprise-wa",
  "surprise-yo", "dissatisfaction-hnn"];

function Panel({ title, children }) {
  return (
    <details className="settings-disclosure">
      <summary>{title}<Icon name="chevron-down" size={15} /></summary>
      <section className="settings-section">{children}</section>
    </details>
  );
}

export function VoiceStyle({ draft, set, testing, ready, saved, play, state }) {
  const { t } = useTranslation("settings");
  const [reaction, setReaction] = useState("none");
  const [text, setText] = useState("");
  const style = { speed: 1, whisper: false, emotion: "neutral", ...draft.omnivoice_style };
  const change = patch => set({ omnivoice_style: { ...style, ...patch } });
  return (
    <Panel title={t("speech.delivery")}>
      <label className="field">
        <span>{t("speech.speed")}<small>{t("speech.allVoices")}</small></span>
        <div className="speech-speed">
          <input type="range" min="0.65" max="1.5" step="0.05" disabled={testing} value={style.speed}
            onChange={event => change({ speed: Number(event.target.value) })} />
          <output>{style.speed.toFixed(2)}×</output>
        </div>
      </label>
      <label className="field">
        <span>{t("speech.emotion")}<small>{t("speech.emotionHint")}</small></span>
        <select value={style.emotion} disabled={testing} onChange={event => change({ emotion: event.target.value })}>
          {emotions.map(id => <option key={id} value={id}>{t("speech.emotions." + id)}</option>)}
        </select>
      </label>
      <label className="field check-field">
        <span>{t("speech.whisper")}</span>
        <input type="checkbox" checked={style.whisper} disabled={testing}
          onChange={event => change({ whisper: event.target.checked })} />
      </label>
      <label className="field speech-prompt">
        <span>{t("speech.lexicon")}<small>{t("speech.lexiconHint")}</small></span>
        <textarea rows={2} maxLength={4096} value={draft.omnivoice_lexicon || ""}
          placeholder={t("speech.lexiconExample")} spellCheck={false} disabled={testing}
          onChange={event => set({ omnivoice_lexicon: event.target.value })} />
      </label>
      <label className="field">
        <span>{t("speech.reaction")}<small>{t("speech.previewOnly")}</small></span>
        <select value={reaction} disabled={testing} onChange={event => setReaction(event.target.value)}>
          {reactions.map(id => <option key={id} value={id}>{t("speech.reactions." + id)}</option>)}
        </select>
      </label>
      <label className="field speech-prompt">
        <span>{t("speech.testLine")}</span>
        <textarea rows={2} maxLength={400} value={text} placeholder={t("speech.example")}
          disabled={testing} onChange={event => setText(event.target.value)} />
      </label>
      <div className="speech-actions">
        <button type="button" className="btn" disabled={testing || !ready || !saved}
          onClick={() => play("test", undefined, { text, style: { ...style, reaction } })}>
          <Icon name="play" size={15} />{t("speech.tryStyle")}
        </button>
        <button type="button" className="btn" disabled={testing || !ready || state !== "ready"}
          onClick={() => play("unload")}>{t("speech.unload")}</button>
      </div>
      {ready && !saved && <small>{t("speech.studioSave")}</small>}
    </Panel>
  );
}

export function CloneVoice({ testing, localStt, play }) {
  const { t } = useTranslation("settings");
  const [sample, setSample] = useState(null);
  const [transcript, setTranscript] = useState("");
  const [name, setName] = useState("");
  const invalid = sample && (sample.size > 3900000 || sample.size < 44);
  return (
    <Panel title={t("speech.clone")}>
      <label className="field speech-prompt">
        <span>{t("speech.sample")}<small>{t("speech.sampleHint")}</small></span>
        <input type="file" accept=".wav,audio/wav" disabled={testing}
          onChange={event => setSample(event.target.files?.[0] || null)} />
      </label>
      {invalid && <p className="settings-note" role="alert">{t("speech.invalidSample")}</p>}
      <label className="field">
        <span>{t("speech.cloneName")}</span>
        <input type="text" maxLength={80} value={name} disabled={testing}
          onChange={event => setName(event.target.value)} placeholder={t("speech.cloneDefault")} />
      </label>
      <label className="field speech-prompt">
        <span>{t("speech.transcript")}<small>{t(localStt ? "speech.autoTranscript" : "speech.manualTranscript")}</small></span>
        <textarea rows={3} maxLength={600} disabled={testing} value={transcript}
          onChange={event => setTranscript(event.target.value)} />
      </label>
      <button type="button" className="btn"
        disabled={testing || !sample || invalid || (!transcript.trim() && !localStt)}
        onClick={() => play("clone", undefined, { sample, transcript, prompt: name.trim() || t("speech.cloneDefault") })}>
        {t("speech.makeClone")}
      </button>
    </Panel>
  );
}

export function readWav(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("sample"));
    reader.onload = () => resolve(reader.result.split(",")[1]);
    reader.readAsDataURL(file);
  });
}
