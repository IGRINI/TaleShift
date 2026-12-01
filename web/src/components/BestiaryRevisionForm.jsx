import { useState } from "react";
import { useTranslation } from "react-i18next";

export default function BestiaryRevisionForm({ count, busy, onSubmit }) {
  const { t } = useTranslation("bestiary");
  const [prompt, setPrompt] = useState("");
  return <form className="book-form" onSubmit={event => {
    event.preventDefault();
    if (!busy && count && prompt.trim()) onSubmit(prompt.trim());
  }}>
    <strong>{t("selected", { count })}</strong>
    <label>{t("revisionPrompt")}<textarea autoFocus name="brief" required disabled={busy} maxLength={8000} value={prompt}
      placeholder={t("revisionExample")} onChange={event => setPrompt(event.target.value)} /></label>
    <small>{t("sharedRevision")}</small>
    <button className="btn primary" disabled={busy || !count || !prompt.trim()}>{t("applyRevision")}</button>
  </form>;
}
