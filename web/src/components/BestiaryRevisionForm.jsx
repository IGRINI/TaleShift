import { useState } from "react";
import { useTranslation } from "react-i18next";
import { cancelBestiaryJob } from "../bestiaryActivity.js";

export default function BestiaryRevisionForm({ count, busy, activity, onSubmit, onCancel }) {
  const { t } = useTranslation("bestiary");
  const [prompt, setPrompt] = useState("");
  const running = busy && activity?.operation === "revision";
  const stopping = running && activity.cancelling;
  return <form className="book-form" onSubmit={event => {
    event.preventDefault();
    if (!busy && count && prompt.trim()) onSubmit(prompt.trim());
  }}>
    <strong>{t("selected", { count })}</strong>
    <label>{t("revisionPrompt")}<textarea autoFocus name="brief" required disabled={busy} maxLength={8000} value={prompt}
      placeholder={t("revisionExample")} onChange={event => setPrompt(event.target.value)} /></label>
    <small>{t("sharedRevision")}</small>
    <div className="book-tools">
      <button className="btn primary" disabled={busy || !count || !prompt.trim()}>{t("applyRevision")}</button>
      <button className="btn" type="button" disabled={stopping} onClick={running ? cancelBestiaryJob : onCancel}>
        {t(stopping ? "progress.stopping" : "common:actions.cancel")}
      </button>
    </div>
  </form>;
}
