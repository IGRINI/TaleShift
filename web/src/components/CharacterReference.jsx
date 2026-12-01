import { useTranslation } from "react-i18next";
import { useImageViewerPortal } from "./ImagePreview.jsx";
import RegenerateButton from "./RegenerateButton.jsx";

export default function CharacterReference({
  character,
  characterId = character?.id,
  onRegenerateBase,
  className = "portrait-reference-actions",
}) {
  const { t } = useTranslation("studio");
  const url = character?.portrait_reference_url;
  const label = t("worldDetail.character.identityReference");
  const { openViewer, viewer } = useImageViewerPortal(url, label, label);
  const showReference = url && (onRegenerateBase || url !== character.portrait_url);
  if (!showReference && !onRegenerateBase) return null;

  return (
    <div className={className}>
      {showReference && <button type="button" className="btn small" onClick={openViewer}>{label}</button>}
      {onRegenerateBase && (
        <RegenerateButton
          showLabel
          label={t("worldDetail.character.regenerateBase")}
          onRegenerate={() => onRegenerateBase(characterId)}
        />
      )}
      {viewer}
    </div>
  );
}
