import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import "./chapters.css";

export function CompactProgress({ value }) {
  const { t } = useTranslation("game");
  const [seconds, setSeconds] = useState(null);
  useEffect(() => {
    const estimate = value.eta_seconds;
    setSeconds(estimate);
    if (!estimate) return;
    const end = Date.now() + estimate * 1000;
    const timer = setInterval(() => {
      const left = Math.ceil((end - Date.now()) / 1000);
      setSeconds(left);
      if (left <= 0) clearInterval(timer);
    }, 1000);
    return () => clearInterval(timer);
  }, [value]);
  const label = t("compaction." + value.scope);
  const time = seconds > 0
    ? t("compaction.eta", { time: Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0") })
    : t(value.completed === value.total ? "compaction.finishing" : "compaction.estimating");
  return (
    <div className="compact-progress">
      <div role="status">{label} · {value.completed}/{value.total}</div>
      <span>{time}</span>
      <progress aria-label={label} value={value.completed} max={value.total} />
    </div>
  );
}

function Recap({ chapter }) {
  const { t } = useTranslation("game");
  return (
    <div className="chapter-recap">
      <p>{chapter.recap}</p>
      {["consequences", "threads"].map(field => chapter[field]?.length > 0 && (
        <section key={field}>
          <h4>{t("chapters." + field)}</h4>
          <ul>{chapter[field].map((line, i) => <li key={i}>{line}</li>)}</ul>
        </section>
      ))}
    </div>
  );
}

export function ChapterIntro({ chapter }) {
  const { t } = useTranslation("game");
  return (
    <section className="scene chapter-intro">
      <div className="scene-title">{t("chapters.number", { number: chapter.number + 1 })}</div>
      <p className="scene-desc">{chapter.scene}</p>
      <details>
        <summary>{t("chapters.previously", { title: chapter.title })}</summary>
        <Recap chapter={chapter} />
      </details>
    </section>
  );
}

export function ChapterDialog({ finishing, chapters, chats, locked, onFinish, onOpenSave, onClose }) {
  const { t } = useTranslation("game");
  const dialog = useRef(null);
  const [progress, setProgress] = useState(null);
  useEffect(() => {
    const node = dialog.current;
    node.showModal();
    return () => node.close();
  }, []);
  const close = () => { if (!locked || !finishing) onClose(); };
  return createPortal(
    <dialog className="chapter-dialog" aria-labelledby="chapter-title" ref={dialog}
      onCancel={event => { event.preventDefault(); close(); }}
      onClick={event => { if (event.target === dialog.current) close(); }}>
      <div>
        <header className="dbg-modal-head">
          <div className="dbg-modal-title">
            <h3 id="chapter-title">{t(finishing ? "chapters.confirm" : "chapters.chronicle")}</h3>
          </div>
          <button type="button" className="icon-btn" onClick={close} disabled={finishing && locked}
            aria-label={t("common.closeAria")}>×</button>
        </header>
        {finishing ? (
          <>
            <div className="chapter-note">
              {locked && progress ? <CompactProgress value={progress} /> :
                <span role="status">{t(locked ? "chapters.preparing" : "chapters.note")}</span>}
            </div>
            <div className="dbg-modal-foot">
              <button type="button" className="btn" disabled={locked} onClick={close}>
                {t("actions.cancel")}
              </button>
              <button type="button" className="btn primary" disabled={locked}
                onClick={async () => {
                  setProgress(null);
                  if (await onFinish(setProgress)) onClose();
                }}>
                {t("chapters.finish")}
              </button>
            </div>
          </>
        ) : (
          <div className="chapter-list">
            {[...chapters].reverse().map((chapter, index) => (
              <details key={chapter.number} open={index === 0}>
                <summary>{t("chapters.number", { number: chapter.number })} · {chapter.title}</summary>
                <Recap chapter={chapter} />
                <h4>{t("chapters.scene")}</h4>
                <p>{chapter.scene}</p>
                {chats.some(chat => chat.id === chapter.source_chat_id) && (
                  <button type="button" disabled={locked} className="btn"
                    onClick={() => { onClose(); onOpenSave(chapter.source_chat_id); }}>
                    {t("chapters.openSave")}
                  </button>
                )}
              </details>
            ))}
          </div>
        )}
      </div>
    </dialog>,
    document.body
  );
}
