import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { bestiaryProgress, cancelBestiaryJob, setBestiaryDebug, subscribeBestiary } from "../bestiaryActivity.js";
import "./bestiary-activity.css";

function stageText(event, t) {
  if (event.stage === "image_step") {
    let stage = t(`settings:imageDebug.stages.${event.step}`, { defaultValue: event.step });
    if (event.part === "style") stage = t("settings:imageDebug.styleStage", { stage });
    if (event.attempt > 1) stage = t("settings:imageDebug.retry", { stage, attempt: event.attempt });
    return stage;
  }
  if (event.stage === "failed") return event.message;
  const range = event.first === event.last ? event.first : `${event.first}–${event.last}`;
  const text = t(`progress.${event.stage}`, { ...event, range, names: event.names?.join(", ") });
  return event.received ? `${text} · ${t("progress.received", { value: event.received })}` : text;
}

export default function BestiaryActivity({ revisionFormVisible = false }) {
  const { t } = useTranslation("bestiary");
  const { activity, busy, debug } = useSyncExternalStore(subscribeBestiary, bestiaryProgress);
  const [now, setNow] = useState(Date.now);
  const log = useRef(null);
  useEffect(() => {
    if (!busy) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [busy]);
  useEffect(() => {
    if (debug && log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [activity, debug]);
  if (!activity) return null;
  const { events, started, subject } = activity;
  const current = events.at(-1) || { stage: "start" };
  const failed = current.stage === "failed";
  const previous = failed && events.at(-2);
  const elapsed = busy ? Math.max(0, now - started) : current.elapsed || 0;
  const drawing = events.findLast(event => event.stage === "drawing");
  const revision = activity.operation === "revision";
  const showCancel = busy && (revision ? !revisionFormVisible : !!activity.job);
  return <section className="bestiary-activity" aria-label={t("progress.title")}>
    <header>
      <strong>{subject || t("progress.title")}</strong>
      {activity.total != null && <span>{t("progress.tally", { current: activity.published || 0, total: activity.total })}</span>}
      <span>{t("progress.seconds", { seconds: Math.floor(elapsed / 1000) })}</span>
      {showCancel && <button type="button" className="btn" disabled={activity.cancelling}
        onClick={cancelBestiaryJob}>{t(activity.cancelling ? "progress.stopping" : revision ? "common:actions.cancel" : "progress.cancel")}</button>}
      <button type="button" className="btn quiet" aria-expanded={debug}
        onClick={() => setBestiaryDebug(!debug)}>{t("progress.debug")}</button>
    </header>
    {busy && activity.cancelError && <p role="alert">{t("progress.cancelFailed")}</p>}
    {drawing && drawing !== current && current.stage !== "image_saved" && <small>{stageText(drawing, t)}</small>}
    <p role={failed ? "alert" : "status"}>
      {busy && <i className="bestiary-activity-pulse" aria-hidden="true" />}
      {previous && <span>{stageText(previous, t)} · </span>}{stageText(current, t)}
    </p>
    {debug && events.length > 0 && <ol ref={log} aria-label={t("progress.debug")}>
      {events.map((event, index) => <li key={index}>
        <time>{t("progress.seconds", { seconds: Math.floor(event.elapsed / 1000) })}</time>
        <div>{stageText(event, t)}
          {event.model && <small>{event.model} · {event.effort && `${event.effort} · `}{t("progress.attempt", event)}</small>}
          {event.stage === "created" && <small>{event.names.join(", ")}</small>}
          {event.note && <small>{event.note}</small>}
          {(event.reason || event.status) && <small>{event.status && `HTTP ${event.status} · `}{event.reason}</small>}
        </div>
      </li>)}
    </ol>}
  </section>;
}
