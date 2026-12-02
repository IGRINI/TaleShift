import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { AtlasReferenceLink } from "./AtlasArtStatus.jsx";
import Icon from "./Icon.jsx";

const imageTypes = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp" };
const maxMiB = 32;

export default function AtlasArtFiles({ id, revision, artDirection, binding, dirty, disabled, onBusy, onError, onConflict, onUploaded }) {
  const { t } = useTranslation("atlas");
  const active = useRef(false);
  const blocked = disabled || dirty || !revision;

  function fail(status, message) {
    if (status === 409) onConflict();
    else onError(message);
  }

  async function transfer(file) {
    if (blocked || active.current) return;
    let mediaType;
    if (file) {
      if (file.size > maxMiB * 1024 * 1024) {
        onError(t("server:messages.atlas_file_too_large", { mib: maxMiB }));
        return;
      }
      const extension = file.name.split(".").pop().toLowerCase();
      mediaType = Object.values(imageTypes).includes(file.type) ? file.type : imageTypes[extension];
      if (!file.size || !Object.values(imageTypes).includes(mediaType)) {
        onError(t("server:messages.invalid_atlas_image"));
        return;
      }
    }
    active.current = true;
    onError("");
    onBusy(file ? "artFiles.uploading" : "artFiles.exporting");
    try {
      if (file) {
        const result = await api.uploadAtlasArt(id, revision, file, mediaType);
        if (!result.ok) fail(result.httpStatus, result.error);
        else onUploaded(result);
      } else {
        await api.exportAtlasArt(id, {
          base_revision: revision, art_direction: artDirection,
          connector_id: binding?.connector_id || undefined, model_id: binding?.model_id || undefined,
        });
      }
    } catch (error) {
      fail(error.httpStatus, error.message);
    } finally {
      active.current = false;
      onBusy("");
    }
  }

  return <div className="atlas-art-files">
    {!dirty && <AtlasReferenceLink id={id} revision={revision} />}
    <div className="atlas-setup-actions">
      <button type="button" className="btn" disabled={blocked} onClick={() => transfer()}>
        <Icon name="download" size={14} />{t("artFiles.export")}
      </button>
      <label className="btn atlas-art-upload">
        <Icon name="upload" size={14} />{t("artFiles.upload")}
        <input type="file" name="atlas-illustration" aria-label={t("artFiles.upload")}
          accept="image/png,image/jpeg,image/webp,.png,.jpg,.jpeg,.webp" disabled={blocked} onChange={event => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) transfer(file);
          }} />
      </label>
    </div>
    <p className="atlas-note">{dirty ? t("artFiles.unsaved") : t("artFiles.hint", { mib: maxMiB })}</p>
  </div>;
}
