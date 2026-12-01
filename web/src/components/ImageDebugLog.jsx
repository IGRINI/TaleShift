import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { ZoomableImage } from "./ImagePreview.jsx";

function LogEntry({ entry, gallery, t, language }) {
  const Entry = gallery ? "article" : "details";
  const Heading = gallery ? "header" : "summary";
  return (
    <Entry className={`image-debug-entry is-${entry.status}`}>
      <Heading>
        <span className="image-debug-status">{t(`imageDebug.status.${entry.status}`, entry.status)}</span>
        {" · "}
        {new Date(entry.at).toLocaleString(language)}
        {entry.elapsed_ms != null ? ` · ${t("studio:imageLab.elapsed", { seconds: (entry.elapsed_ms / 1000).toFixed(1) })}` : ""}
        {entry.http_status ? ` · HTTP ${entry.http_status}` : ""}
        {entry.status === "check" && entry.score != null ? ` · ${Number(entry.score).toFixed(1)}/10` : ""}
        {entry.references ? ` · ${t("imageDebug.references", { count: entry.references })}` : ""}
      </Heading>
      <div className="image-debug-meta">
        {[entry.provider, entry.model, entry.text_encoder, entry.auto_prompt && t("general.autoPrompt"),
          entry.width && entry.height ? `${entry.width}×${entry.height}` : ""]
          .filter(Boolean)
          .join(" · ")}
      </div>
      {entry.error && <div className="image-debug-error">{entry.error}</div>}
      {entry.problems?.length > 0 && (
        <ul className="image-debug-problems">
          {entry.problems.map((problem) => <li key={problem}>{problem}</li>)}
        </ul>
      )}
      {entry.image_urls?.length > 0 && (
        <div className="image-debug-images">
          {entry.image_urls.map((url) => gallery ? (
            <ZoomableImage key={url} src={url} alt={t("studio:imageLab.generatedAlt")} loading="lazy" />
          ) : (
            <a key={url} href={url} target="_blank" rel="noreferrer">
              <img src={url} alt={t("studio:imageLab.generatedAlt")} loading="lazy" />
            </a>
          ))}
        </div>
      )}
      <pre>{entry.prompt}</pre>
    </Entry>
  );
}

export default function ImageDebugLog({ gallery = false, refreshKey }) {
  const { t, i18n } = useTranslation("settings");
  const [cursors, setCursors] = useState([null]);
  const [page, setPage] = useState(null);
  const [error, setError] = useState("");
  const [clearing, setClearing] = useState(false);
  const before = cursors.at(-1);
  const current = page?.before === before ? page : null;

  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const cursor = cursors.at(-1);
    let timer;
    async function load() {
      try {
        const data = await api.imageDebug({ before: cursor, signal });
        if (signal.aborted) return;
        if (!data.ok) throw new Error(data.error);
        setPage({ before: cursor, entries: Array.isArray(data.entries) ? data.entries : [], next: data.next_before });
        setError("");
      } catch (e) {
        if (!signal.aborted) setError(String(e?.message || e));
      }
      if (!signal.aborted) timer = window.setTimeout(load, 3000);
    }
    void load();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [cursors, refreshKey]);

  const clear = async () => {
    setClearing(true);
    try {
      const data = await api.imageDebugClear();
      if (!data.ok) throw new Error(data.error);
      setPage(null);
      setCursors([null]);
    } catch (e) {
      setError(String(e?.message || e));
    } finally {
      setClearing(false);
    }
  };

  return (
    <section className={gallery ? "image-debug image-debug-gallery" : "image-debug"}>
      <div className="image-debug-head">
        <h2>{t(gallery ? "imageDebug.history" : "imageDebug.title")}</h2>
        {!gallery && <button type="button" className="btn small" disabled={clearing} onClick={clear}>{t("imageDebug.clear")}</button>}
      </div>
      {error && <div className="image-debug-error" role="alert">{error}</div>}
      {current?.entries.length === 0 && !error && <p className="image-debug-empty">{t("imageDebug.empty")}</p>}
      <div className="image-debug-entries">
        {current?.entries.map((entry) => (
          <LogEntry key={entry.id} entry={entry} gallery={gallery} t={t} language={i18n.resolvedLanguage} />
        ))}
      </div>
      {(before != null || current?.next != null) && (
        <div className="image-debug-pages">
          <button type="button" className="btn small" disabled={before == null}
            onClick={() => setCursors(cursors.slice(0, -1))}>{t("imageDebug.newer")}</button>
          <button type="button" className="btn small" disabled={current?.next == null}
            onClick={() => setCursors([...cursors, current.next])}>{t("imageDebug.older")}</button>
        </div>
      )}
    </section>
  );
}
