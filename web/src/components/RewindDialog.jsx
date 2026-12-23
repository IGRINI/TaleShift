import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { rewindChoices } from "../rewind.js";
import { localizeServerMessage } from "../serverMessages.js";
import PlayerTextInput from "./PlayerTextInput.jsx";
import "./chapters.css";

export default function RewindDialog({ messages, request, busy, onCancel, onSend, onBranch }) {
  const { t } = useTranslation("game");
  const dialog = useRef(null);
  const [turn, setTurn] = useState(null);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const choices = rewindChoices(messages);
  const selected = choices.find(m => m.turn === turn);
  const command = request.toLowerCase() === "/rewind";

  useEffect(() => {
    const node = dialog.current;
    node.showModal();
    return () => node.close();
  }, []);

  useEffect(() => {
    if (pending && busy) onCancel();
  }, [pending, busy, onCancel]);

  async function branch() {
    if (!selected || !draft.trim() || pending || busy) return;
    setPending(true);
    try {
      await onBranch(turn, draft.trim());
    } catch (reason) {
      setError(localizeServerMessage(reason, t, { fallbackText: t("message.history.changeFailed") }));
      setPending(false);
    }
  }

  return createPortal(
    <dialog className="chapter-dialog rewind-dialog" ref={dialog} aria-labelledby="rewind-title"
      onCancel={event => { event.preventDefault(); onCancel(); }}>
      <header className="dbg-modal-head">
        <div className="dbg-modal-title"><h3 id="rewind-title">{t("rewind.title")}</h3></div>
      </header>
      <div className="chapter-note">
        {t(choices.length ? "rewind.guide" : "rewind.empty")}
        {!command && <blockquote>{request}</blockquote>}
        {choices.length > 0 && (
          <label className="field">
            {t("rewind.from")}
            <select value={turn ?? ""} disabled={busy || pending} onChange={event => {
              const next = choices.find(m => m.turn === Number(event.target.value));
              setTurn(next.turn);
              setDraft(next.text);
              setError("");
            }}>
              <option value="" disabled>{t("rewind.choose")}</option>
              {choices.map(m => <option key={m.turn} value={m.turn}>
                {m.turn} · {m.text.slice(0, 100)}
              </option>)}
            </select>
          </label>
        )}
        {selected && (
          <div className="player-message-editor">
            <PlayerTextInput rows={4} value={draft} onValueChange={setDraft} disabled={busy || pending}
              aria-label={t("message.history.branchInputAria")} />
            <div className="player-message-editor-note">{t("rewind.hint")}</div>
          </div>
        )}
        {error && <div role="alert" className="player-message-editor-error">{error}</div>}
      </div>
      <div className="dbg-modal-foot">
        <button type="button" className="btn ghost" onClick={onCancel}>{t("actions.cancel")}</button>
        {!command && <button type="button" className="btn ghost" disabled={busy || pending} onClick={onSend}>
          {t("rewind.send")}
        </button>}
        {choices.length > 0 && <button type="button" className="btn primary" onClick={branch}
          disabled={!selected || !draft.trim() || busy || pending}>
          {t(pending ? "message.history.preparing" : "message.history.createBranch")}
        </button>}
      </div>
    </dialog>,
    document.body
  );
}
