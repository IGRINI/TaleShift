import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import { useImageViewerPortal } from "./ImagePreview.jsx";
import RegenerateButton from "./RegenerateButton.jsx";

export default function CharacterReference({
  character,
  characterId = character?.id,
  actions,
  onChanged,
  className = "portrait-reference-actions",
}) {
  const { t } = useTranslation("studio");
  const input = useRef(null);
  const [uploading, setUploading] = useState(false);
  const url = character?.portrait_reference_url;
  const label = t("worldDetail.character.identityReference");
  const { openViewer, viewer } = useImageViewerPortal(url, label, label);
  const showReference = url && (actions || url !== character.portrait_url);
  if (!showReference && !actions) return null;

  const replace = async (event) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file || uploading) return;
    setUploading(true);
    try {
      if (await actions.replace(characterId, file)) await onChanged?.();
    } finally {
      setUploading(false);
    }
  };

  return (
    <div className={className}>
      {showReference && <button type="button" className="btn small" onClick={openViewer}>{label}</button>}
      {actions?.redraw && (
        <RegenerateButton
          showLabel
          disabled={uploading}
          label={t("worldDetail.character.regenerateBase")}
          onRegenerate={async () => {
            if (await actions.redraw(characterId)) await onChanged?.();
          }}
        />
      )}
      {actions?.replace && (
        <>
          <button type="button" className="btn small" disabled={uploading} aria-busy={uploading} onClick={() => input.current.click()}>
            <Icon name="upload" size={13} />
            {t(uploading ? "worldDetail.character.uploadingBase" : "worldDetail.character.replaceBase")}
          </button>
          <input hidden ref={input} type="file" accept="image/png,image/jpeg,image/webp" onChange={replace} />
        </>
      )}
      {viewer}
    </div>
  );
}
