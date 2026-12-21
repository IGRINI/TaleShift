import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";

const keyApis = {
  images: [api.imageKeyStatus, api.updateImageKey],
  rag: [api.ragKeyStatus, api.updateRagKey],
  tts: [api.ttsKeyStatus, api.updateTtsKey],
};

export function useOpenAIKey(enabled, scope = "images") {
  const [status, update] = keyApis[scope];
  const [source, setSource] = useState("");
  const [key, setKey] = useState("");
  const [remove, setRemove] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setSource("");
    setKey("");
    setRemove(false);
    setError("");
    if (!enabled) return;
    let active = true;
    status().then(result => {
      if (active) setSource(result.ok ? result.source : "unavailable");
    }).catch(() => {
      if (active) setSource("unavailable");
    });
    return () => { active = false; };
  }, [enabled, status]);

  async function save(requireKey) {
    if (source === "environment" || (!remove && !key.trim() && (source === "file" || !requireKey))) return true;
    if (!remove && !key.trim()) {
      setError("keyRequired");
      return false;
    }
    setBusy(true);
    try {
      const result = await update(remove ? null : key.trim());
      if (!result.ok) throw new Error();
      setSource(result.source);
      setKey("");
      setRemove(false);
      return true;
    } catch {
      setError("keyFailed");
      return false;
    } finally {
      setBusy(false);
    }
  }

  return { source, key, setKey, remove, setRemove, busy, error, setError, save };
}

export default function OpenAIKeyFields({ credentials, model, models = [], onChange, modelLabel, billing, removeLabel }) {
  const { t } = useTranslation("settings", { keyPrefix: "openaiImages" });
  const { source, key, setKey, remove, setRemove, busy, error, setError } = credentials;
  return (
    <>
      {models.length > 0 && <label className="field">
        <span className="toggle-label">{modelLabel || t("model")}<small>{billing || t("billing")}</small></span>
        <select value={model || models[0]} onChange={event => onChange(event.target.value)} disabled={busy}>
          {models.map(id => <option key={id} value={id}>{id}</option>)}
        </select>
      </label>}
      {source === "environment" ? <p className="settings-note">{t("environment")}</p> : (
        <label className="field">
          <span className="toggle-label">{t("key")}<small>{t("storage")}</small></span>
          <input type="password" autoComplete="new-password" spellCheck={false} maxLength={4096}
            value={key} disabled={!source || busy || remove || source === "unavailable"}
            placeholder={source === "file" ? t("saved") : "sk-…"}
            onChange={event => { setKey(event.target.value); setError(""); }} />
        </label>
      )}
      {source === "file" && (
        <label className="field check-field">
          <span>{removeLabel || t("remove")}</span>
          <input type="checkbox" checked={remove} disabled={busy}
            onChange={event => { setRemove(event.target.checked); setKey(""); setError(""); }} />
        </label>
      )}
      {(source === "unavailable" || error) && (
        <p className="settings-note" role="alert">{t(source === "unavailable" ? "keyFailed" : error)}</p>
      )}
    </>
  );
}
