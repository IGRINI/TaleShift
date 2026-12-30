import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import useDebugLog from "./useDebugLog.js";
import { ZoomableImage } from "./ImagePreview.jsx";

function ReferenceDisclosure({ label, children }) {
  const [open, setOpen] = useState(false);
  return <details className="image-debug-disclosure" onToggle={event => {
    if (event.target === event.currentTarget) setOpen(event.currentTarget.open);
  }}>
    <summary>{label}</summary>
    {open && children}
  </details>;
}

function ReferenceStrip({ urls, label, t }) {
  return <ol className="image-debug-reference-list" aria-label={label}>
    {urls.map((url, index) => {
      const name = t("imageDebug.referenceImage", { number: index + 1 });
      return <li key={`${index}-${url}`}>
        <ZoomableImage src={url} alt={name} title={`${label} · ${name}`} loading="lazy" />
        {urls.length > 1 && <span aria-hidden="true">{index + 1}</span>}
      </li>;
    })}
  </ol>;
}

function SentReferences({ attempts, t }) {
  const title = t("imageDebug.sentReferences");
  const groups = attempts.map(({ attempt, provider, urls, prepared_urls: prepared }) => {
    const retried = attempts.length > 1 || attempt > 1;
    const heading = [retried && t("imageDebug.referenceAttempt", { attempt }),
      prepared?.length ? t("imageDebug.comfyReferences") : retried && provider].filter(Boolean).join(" · ");
    const originals = t("imageDebug.originalReferences");
    return <div key={attempt} className="image-debug-reference-attempt">
      {heading && <div className="image-debug-media-label">{heading}</div>}
      <ReferenceStrip urls={prepared?.length ? prepared : urls} label={heading || title} t={t} />
      {prepared?.length > 0 && urls?.length > 0 && <ReferenceDisclosure label={originals}>
        <ReferenceStrip urls={urls} label={originals} t={t} />
      </ReferenceDisclosure>}
    </div>;
  });
  return <section aria-label={title}><h3 className="image-debug-media-label">{title}</h3>{groups}</section>;
}

function LogEntry({ entry, t, language, receivedAt }) {
  const [now, setNow] = useState(receivedAt);
  const [expanded, setExpanded] = useState(false);
  const attempts = (entry.reference_attempts || []).filter(item => item.urls?.length || item.prepared_urls?.length);
  const running = entry.status === "running";
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(performance.now()), 500);
    return () => window.clearInterval(timer);
  }, [running]);
  const elapsed = (entry.elapsed_ms || 0) + (running ? Math.max(0, now - receivedAt) : 0);
  const stages = entry.stages || [];
  const duration = ms => ms < 1000
    ? t("imageDebug.milliseconds", { value: Math.max(0, Math.round(ms)) })
    : t("imageDebug.elapsed", { seconds: (ms / 1000).toFixed(1) });
  const label = step => {
    let text = t(`imageDebug.stages.${step.name}`, { defaultValue: step.name });
    if (step.part === "style") text = t("imageDebug.styleStage", { stage: text });
    if (step.attempt > 1) text = t("imageDebug.retry", { stage: text, attempt: step.attempt });
    return text;
  };
  return (
    <details className={`image-debug-entry is-${entry.status}`} onToggle={event => {
      if (event.target === event.currentTarget) setExpanded(event.currentTarget.open);
    }}>
      <summary>
        <span className="image-debug-status">{running && stages.length ? label(stages.at(-1)) : t(`imageDebug.status.${entry.status}`, entry.status)}</span>
        {entry.source && ` · ${t(`imageDebug.sources.${entry.source}`, { defaultValue: entry.source })}`}
        {entry.subject && ` · ${entry.subject}`}
        {" · "}
        {new Date(entry.at).toLocaleString(language)}
        {entry.elapsed_ms != null ? ` · ${duration(elapsed)}` : ""}
        {entry.http_status ? ` · HTTP ${entry.http_status}` : ""}
        {entry.status === "check" && entry.score != null ? ` · ${Number(entry.score).toFixed(1)}/10` : ""}
        {entry.references ? ` · ${t("imageDebug.references", { count: entry.references })}` : ""}
      </summary>
      <div className="image-debug-meta">
        {[entry.provider, entry.model, entry.workflow, entry.steps && t("imageDebug.steps", { count: entry.steps }), entry.text_encoder, entry.vae, entry.lora,
          entry.width && entry.height ? `${entry.width}×${entry.height}` : ""]
          .filter(Boolean)
          .join(" · ")}
      </div>
      {entry.prompt_model && <div className="image-debug-meta">
        {t("imageDebug.promptModel", { model: [entry.prompt_connector, entry.prompt_model].filter(Boolean).join(" / "), effort: entry.prompt_effort || "default" })}
      </div>}
      {attempts.length > 0 && expanded && <SentReferences attempts={attempts} t={t} />}
      {entry.references > 0 && !running && !attempts.length && expanded &&
        <p className="image-debug-meta">{t("imageDebug.referenceCountOnly")}</p>}
      {stages.length > 0 && <ol className="image-debug-stages">
        {stages.map((step, index) => <li key={index}>
          <span>{label(step)}
            {step.input_chars > 0 && <small className="image-debug-reason">{t("imageDebug.inputChars", { value: step.input_chars })}</small>}
            {step.reason && <small className="image-debug-reason">{step.reason}</small>}
          </span>
          <time>{duration((stages[index + 1]?.offset_ms ?? elapsed) - step.offset_ms)}</time>
        </li>)}
      </ol>}
      {entry.comfy_execution_ms != null && <div className="image-debug-meta">
        {t("imageDebug.comfyExecution", { time: duration(entry.comfy_execution_ms) })}
      </div>}
      {entry.error && <div className="image-debug-error">{entry.error}</div>}
      {entry.problems?.length > 0 && (
        <ul className="image-debug-problems">
          {entry.problems.map((problem) => <li key={problem}>{problem}</li>)}
        </ul>
      )}
      {attempts.length > 0 && entry.image_urls?.length > 0 && <h3 className="image-debug-media-label">{t("imageDebug.generatedImages")}</h3>}
      {entry.image_urls?.length > 0 && (
        <div className="image-debug-images">
          {entry.image_urls.map((url) => (
            <a key={url} href={url} target="_blank" rel="noreferrer">
              <img src={url} alt={t("imageDebug.generatedAlt")} loading="lazy" />
            </a>
          ))}
        </div>
      )}
      {entry.prompt && <pre>{entry.prompt}</pre>}
    </details>
  );
}

export default function ImageDebugLog({ refreshKey }) {
  const { t, i18n } = useTranslation("settings");
  const { current, clearing, clear, error, newer, older } = useDebugLog(api.imageDebug, api.imageDebugClear, refreshKey);

  return (
    <section className="image-debug">
      <div className="image-debug-head">
        <h2>{t("imageDebug.title")}</h2>
        <button type="button" className="btn small" disabled={clearing} onClick={clear}>{t("imageDebug.clear")}</button>
      </div>
      {error && <div className="image-debug-error" role="alert">{error}</div>}
      {current?.entries.length === 0 && !error && <p className="image-debug-empty">{t("imageDebug.empty")}</p>}
      <div className="image-debug-entries">
        {current?.entries.map((entry) => (
          <LogEntry key={entry.id} entry={entry} t={t} language={i18n.resolvedLanguage} receivedAt={current.receivedAt} />
        ))}
      </div>
      {(newer || older) && (
        <div className="image-debug-pages">
          <button type="button" className="btn small" disabled={!newer} onClick={newer}>{t("imageDebug.newer")}</button>
          <button type="button" className="btn small" disabled={!older} onClick={older}>{t("imageDebug.older")}</button>
        </div>
      )}
    </section>
  );
}
