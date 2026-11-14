import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";

// The prompts that went out to image generation and how each request ended,
// newest first. Filled only while the debug setting is on and saved.
export default function ImageDebugLog() {
  const { t } = useTranslation("settings");
  const [entries, setEntries] = useState([]);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    try {
      const data = await api.imageDebug();
      setEntries(Array.isArray(data?.entries) ? data.entries : []);
      setError("");
    } catch (e) {
      setError(String(e?.message || e));
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(load, 3000);
    return () => window.clearInterval(timer);
  }, [load]);

  const clear = async () => {
    try {
      await api.imageDebugClear();
    } finally {
      void load();
    }
  };

  return (
    <div className="image-debug">
      <div className="image-debug-head">
        <b>{t("imageDebug.title")}</b>
        <button type="button" className="btn small" onClick={clear}>{t("imageDebug.clear")}</button>
      </div>
      {error && <div className="image-debug-error">{error}</div>}
      {entries.length === 0 && !error && <p className="image-debug-empty">{t("imageDebug.empty")}</p>}
      {entries.map((entry) => (
        <details key={entry.id} className={"image-debug-entry is-" + entry.status}>
          <summary>
            <span className="image-debug-status">{t(`imageDebug.status.${entry.status}`, entry.status)}</span>
            {" · "}
            {new Date(entry.at).toLocaleTimeString()}
            {entry.elapsed_ms != null ? ` · ${(entry.elapsed_ms / 1000).toFixed(1)} s` : ""}
            {entry.http_status ? ` · HTTP ${entry.http_status}` : ""}
            {entry.status === "check" && entry.score != null ? ` · ${Number(entry.score).toFixed(1)}/10` : ""}
            {entry.references ? ` · ${t("imageDebug.references", { count: entry.references })}` : ""}
          </summary>
          <div className="image-debug-meta">
            {[entry.provider, entry.model, entry.width && entry.height ? `${entry.width}×${entry.height}` : ""]
              .filter(Boolean)
              .join(" · ")}
          </div>
          {entry.error && <div className="image-debug-error">{entry.error}</div>}
          {Array.isArray(entry.problems) && entry.problems.length > 0 && (
            <ul className="image-debug-problems">
              {entry.problems.map((problem) => <li key={problem}>{problem}</li>)}
            </ul>
          )}
          {Array.isArray(entry.image_urls) && entry.image_urls.length > 0 && (
            <div className="image-debug-images">
              {entry.image_urls.map((url) => (
                <a key={url} href={url} target="_blank" rel="noreferrer">
                  <img src={url} alt="" loading="lazy" />
                </a>
              ))}
            </div>
          )}
          <pre>{entry.prompt}</pre>
          {entry.negative_prompt && <pre>{t("imageDebug.negative")}: {entry.negative_prompt}</pre>}
        </details>
      ))}
    </div>
  );
}
