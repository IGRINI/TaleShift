import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import "./save-character.css";

function SaveCharacterControl({ source, name, onSave, saving }) {
  const { t } = useTranslation("game");
  const dialog = useRef(null);
  const title = [source?.title, source?.preview, name].find(value => typeof value === "string" && value.trim())
    || t("scenePanel.sourceFallback");
  const label = t(saving ? "scenePanel.saving" : "scenePanel.saveToLibrary");

  function choose(id) {
    dialog.current.close();
    onSave(id);
  }

  return <>
    <button type="button" className="btn save-character" disabled={saving} aria-busy={saving}
      title={label} aria-label={label} aria-haspopup={source ? "dialog" : undefined}
      onClick={() => source ? dialog.current.showModal() : onSave("")}>
      <Icon name="download" size={15} />
      <span className="save-character-label">{label}</span>
    </button>
    {source && (
      <dialog ref={dialog} className="save-character-dialog" aria-label={label}
        onKeyDown={event => { if (event.key === "Escape") event.stopPropagation(); }}
        onClick={event => { if (event.target === dialog.current) dialog.current.close(); }}>
        <div>
          <h3>{label}</h3>
          <button type="button" className="btn" onClick={() => choose("")}>
            <Icon name="plus" />{t("scenePanel.saveAsNew")}
          </button>
          <button type="button" className="btn" onClick={() => choose(String(source.id))}
            title={t("scenePanel.overwriteTitle", { title })}>
            <Icon name="refresh" />{t("scenePanel.updateSource", { title })}
          </button>
          <button type="button" className="btn ghost" onClick={() => dialog.current.close()}>
            {t("actions.cancel")}
          </button>
        </div>
      </dialog>
    )}
  </>;
}

export default function useSaveCharacterControl(chatId, player, charRef, characters, onSave) {
  const [saving, setSaving] = useState(false);
  if (!chatId || !player) return null;
  const source = charRef?.id == null ? null : characters.find(c => c && String(c.id) === String(charRef.id));

  async function save(id) {
    if (saving) return;
    setSaving(true);
    try {
      await onSave(id);
    } finally {
      setSaving(false);
    }
  }

  return <SaveCharacterControl key={chatId} source={source} name={player.name} onSave={save} saving={saving} />;
}
