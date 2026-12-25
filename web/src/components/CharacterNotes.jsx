import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import Icon from "./Icon.jsx";
import "./character-notes.css";

function NotesEditor({ chatId, name, onClose }) {
  const { t } = useTranslation("game");
  const dialog = useRef(null);
  const titleId = useId();
  const [saved, setSaved] = useState(null);
  const [text, setText] = useState("");
  const [saving, setSaving] = useState(false);
  const [closing, setClosing] = useState(false);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const dirty = saved && text !== saved.text;

  const dismiss = useCallback(() => {
    dialog.current.close();
    onClose();
  }, [onClose]);

  useEffect(() => {
    dialog.current.showModal();
  }, []);

  useEffect(() => {
    if (!dirty && !saving) return;
    function warn(event) {
      event.preventDefault();
      event.returnValue = true;
    }
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [dirty, saving]);

  useEffect(() => {
    const request = new AbortController();
    api.characterNotes(chatId, request.signal).then(result => {
      if (request.signal.aborted) return;
      if (!result?.ok) throw new Error();
      setSaved(result);
      setText(result.text);
    }).catch(() => {
      if (!request.signal.aborted) setError("loadError");
    });
    return () => request.abort();
  }, [chatId, attempt]);

  useEffect(() => {
    if (saving || error) return;
    if (!dirty) {
      if (closing) dismiss();
      return;
    }
    const timer = setTimeout(async () => {
      setSaving(true);
      try {
        const result = await api.saveCharacterNotes(chatId, text, saved.revision);
        if (!result?.ok) throw result;
        setSaved({ text, revision: result.revision });
      } catch (failure) {
        setClosing(false);
        setError(failure?.code === "notes_changed" ? "conflict" : "saveError");
      } finally {
        setSaving(false);
      }
    }, closing ? 0 : 600);
    return () => clearTimeout(timer);
  }, [chatId, saved, text, dirty, saving, closing, error, dismiss]);

  function close() {
    if (!saving && !dirty) dismiss();
    else if (!error) setClosing(true);
  }

  function retry() {
    setError("");
    if (!saved) setAttempt(value => value + 1);
    else setClosing(true);
  }

  const status = error || (!saved ? "loading" : saving || dirty ? "saving" : saved.revision ? "saved" : "");
  return (
    <dialog ref={dialog} className="character-notes" aria-labelledby={titleId}
      onCancel={event => { event.preventDefault(); close(); }}
      onClick={event => { if (event.target === dialog.current) close(); }}>
      <div className="notes-page">
        <header>
          <Icon name="pen" size={18} />
          <h2 id={titleId}>{t("notes.title")}{name && <span> · {name}</span>}</h2>
          <button type="button" className="icon-btn" aria-label={t("common.closeAria")}
            disabled={closing || !!(dirty && error)} onClick={close}><Icon name="x" size={16} /></button>
        </header>
        {saved ? <textarea autoFocus value={text} readOnly={closing} aria-labelledby={titleId}
          placeholder={t("notes.placeholder")} onChange={event => setText(event.target.value)} />
          : <div />}
        <footer>
          <span role="status" className={error ? "notes-error" : ""}>{status && t("notes." + status)}</span>
          {error && saved && <button type="button" className="btn danger" onClick={dismiss}>
            {t("notes.discard")}
          </button>}
          {error !== "conflict" && <button type="button" className="btn" disabled={closing}
            onClick={error ? retry : close}>{t(error ? "actions.retry" : "notes.done")}</button>}
        </footer>
      </div>
    </dialog>
  );
}

export default function CharacterNotes({ chatId, name, compact = false }) {
  const { t } = useTranslation("game");
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  return (
    <section className="scene-group">
      <button type="button" className={compact ? "icon-btn" : "notes-launch"} aria-haspopup="dialog"
        aria-label={t("notes.title")} title={t("notes.title")} onClick={() => setOpen(true)}>
        {compact ? <Icon name="scroll" size={18} /> : <><Icon name="pen" size={16} />{t("notes.title")}<Icon name="chevron-right" size={14} /></>}
      </button>
      {open && <NotesEditor chatId={chatId} name={name} onClose={close} />}
    </section>
  );
}
