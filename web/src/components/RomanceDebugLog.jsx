import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import useDebugLog from "./useDebugLog.js";

function Block({ label, value, expanded = false }) {
  const { t } = useTranslation("developer", { keyPrefix: "debug.romance" });
  const [feedback, setFeedback] = useState("");
  useEffect(() => {
    if (!feedback) return;
    const timer = window.setTimeout(() => setFeedback(""), 2000);
    return () => window.clearTimeout(timer);
  }, [feedback]);
  if (value == null || value === "") return null;
  const text = typeof value === "string" ? value : JSON.stringify(value, null, 2);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setFeedback("copied");
    } catch {
      setFeedback("copyFailed");
    }
  };
  return <details className="romance-debug-block" open={expanded}>
    <summary>{label}</summary>
    <pre tabIndex={0}>{text}</pre>
    <button className="btn small" type="button" onClick={copy} aria-live="polite">
      {t(feedback || "copy")}
    </button>
  </details>;
}

function EntryDetail({ chatId, entry, refreshKey, t }) {
  const [detail, setDetail] = useState(null);
  const [error, setError] = useState("");
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    api.romanceDebugEntry(chatId, entry.id, signal).then(data => {
      if (signal.aborted) return;
      if (!data.ok) throw new Error(data.error);
      setError("");
      setDetail(data.entry);
    }).catch(e => {
      if (!signal.aborted) setError(String(e?.message || e));
    });
    return () => controller.abort();
  }, [chatId, entry.id, entry.version, refreshKey]);

  if (error) return <div className="image-debug-error" role="alert">{error}</div>;
  if (!detail) return <p className="dbg-hint">{t("loading")}</p>;
  const { context, output, gm, npc_notes, cast, camera, lighting, outcomes, rapport } = detail;
  return <>
    {entry.problem && <p className="image-debug-error">{t(`problem.${entry.problem}`)}</p>}
    {gm && <section className="romance-debug-handoff">
      <h4>{t(entry.status === "ok" ? "saved" : "pending")}</h4>
      <Block label={t("gm")} value={gm} expanded />
      {npc_notes?.map(note => (
        <Block key={note.id} label={t("npc", { name: note.name || note.id })} value={note.text} expanded />
      ))}
      {!npc_notes?.length && <p className="dbg-hint">{t("noNotes")}</p>}
    </section>}
    {context && <section>
      <h4>{t("input")}</h4>
      <Block label={t("transition")} value={context.transition} expanded />
      <Block label={t("player")} value={context.player_input} expanded />
      <Block label={t("context")} value={context} />
      <Block label={t("instructions")} value={detail.instructions} />
      {detail.extra_input?.length > 0 && <Block label={t("extra")} value={detail.extra_input} />}
    </section>}
    {output && <section>
      <h4>{t("reply")}</h4>
      {typeof output.state === "string" && <div className="image-debug-meta">
        <code>state = {output.state}</code>
        {entry.decision && <> → {t(`decision.${entry.decision}`)}</>}
      </div>}
      <Block label={t("lines")} value={output.beats ?? output.narration} expanded />
      <Block label={t("recap")} value={output.recap} expanded />
      <Block label={t("output")} value={output} />
    </section>}
    {cast && <Block label={t("visuals")} value={{ cast, camera, lighting }} />}
    {outcomes && <Block label={t("outcomes")} value={{ rapport, outcomes }} />}
    <div className="image-debug-meta">{t("request", { id: detail.request_id })}</div>
  </>;
}

function Entry({ chatId, entry, refreshKey, t, language }) {
  const [open, setOpen] = useState(false);
  const duration = ms => t("duration", { seconds: (ms / 1000).toFixed(1) });
  return <details className={`image-debug-entry is-${entry.status}`} onToggle={event => {
    if (event.target === event.currentTarget) setOpen(event.currentTarget.open);
  }}>
    <summary>
      <strong>{t("turn", { turn: entry.turn })} · {t(`kind.${entry.kind}`)}</strong>
      <span className="image-debug-status"> · {t(`status.${entry.status}`)}</span>
      <span className="romance-debug-line">
        {[entry.participants?.join(", "), entry.decision && t(`decision.${entry.decision}`)].filter(Boolean).join(" · ")}
      </span>
      <span className="romance-debug-line image-debug-meta">
        {[new Date(entry.at).toLocaleString(language), entry.model, entry.effort,
          entry.status !== "running" && duration(entry.elapsed_ms)].filter(Boolean).join(" · ")}
      </span>
    </summary>
    {open && <>
      {entry.model_ms != null && <div className="image-debug-meta">{t("usage", {
        time: duration(entry.model_ms), input: entry.input_tokens, output: entry.output_tokens, cached: entry.cached_tokens,
      })}</div>}
      <EntryDetail chatId={chatId} entry={entry} refreshKey={refreshKey} t={t} />
    </>}
  </details>;
}

export default function RomanceDebugLog({ chatId, onSettingsChange, refreshKey }) {
  const { t, i18n } = useTranslation("developer", { keyPrefix: "debug.romance" });
  const { t: settings } = useTranslation("settings");
  const { current, error, clearing, clear, newer, older, refresh } =
    useDebugLog(api.romanceDebug, api.romanceDebugClear, refreshKey, chatId);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState("");
  const [confirm, setConfirm] = useState(false);
  const toggle = async () => {
    setSaving(true);
    setSaveError("");
    try {
      await onSettingsChange({ romance_debug: !current.enabled });
      refresh();
    } catch (e) {
      setSaveError(String(e?.message || e));
    } finally {
      setSaving(false);
    }
  };
  return <section className="image-debug romance-debug">
    <div className="image-debug-head">
      <h2>{t("title")}</h2>
      {current?.entries.length > 0 && <button className="btn small" type="button" disabled={clearing}
        onClick={() => setConfirm(!confirm)}>{t(confirm ? "cancel" : "clear")}</button>}
    </div>
    {confirm && current?.entries.length > 0 && <div className="image-debug-head" role="group">
      <span>{t("confirm")}</span>
      <button className="btn small" type="button" disabled={clearing}
        onClick={() => { setConfirm(false); clear(); }}>{t("delete")}</button>
    </div>}
    <label className="romance-debug-switch">
      <input type="checkbox" checked={!!current?.enabled} disabled={!current || saving} onChange={toggle} />
      {settings("general.romanceDebug")}
    </label>
    <p className="dbg-hint">{t("privacy")}</p>
    {(error || saveError) && <div className="image-debug-error" role="alert">{saveError || error}</div>}
    {!current && !error && <p className="image-debug-empty">{t("loading")}</p>}
    {current?.entries.length === 0 && !error && <p className="image-debug-empty">
      {t(current.enabled ? "empty" : "off")}
    </p>}
    <div className="image-debug-entries">
      {current?.entries.map(entry => (
        <Entry key={entry.id} chatId={chatId} entry={entry} refreshKey={refreshKey} t={t} language={i18n.resolvedLanguage} />
      ))}
    </div>
    {(newer || older) && <div className="image-debug-pages">
      <button type="button" className="btn small" disabled={!newer || clearing} onClick={() => { setConfirm(false); newer(); }}>{t("newer")}</button>
      <button type="button" className="btn small" disabled={!older || clearing} onClick={() => { setConfirm(false); older(); }}>{t("older")}</button>
    </div>}
  </section>;
}
