import Icon from "./Icon.jsx";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import ImageThumbnail from "./ImagePreview.jsx";
import ImageDebugLog from "./ImageDebugLog.jsx";
import { localizeServerMessage } from "../serverMessages.js";
import { ImageReferenceError, prepareImageReferences } from "../imageReferences.js";

function textValue(value) {
  return typeof value === "string" ? value.trim() : "";
}

function statusLabel(sidecarStatus, t) {
  const image = sidecarStatus?.components?.image || {};
  if (image.enabled === false) return t("imageLab.status.disabled");
  if (image.up) return t("imageLab.status.ready");
  if (image.error || sidecarStatus?.state === "failed") return t("imageLab.status.failed");
  if (image.runtime_ready) return t("imageLab.status.warming");
  return t("imageLab.status.loading");
}

function isImageReady(sidecarStatus) {
  const image = sidecarStatus?.components?.image || {};
  return image.enabled !== false && image.up === true;
}

export default function ImageLabPanel({ locked, sidecarStatus, historyEnabled, onGenerateImage }) {
  const { t } = useTranslation("studio");
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState(null);
  const [editPicture, setEditPicture] = useState(true);
  const [pictures, setPictures] = useState([]);

  const imageStatus = sidecarStatus?.components?.image;
  const maxPictures = imageStatus?.max_references || 0;
  const local = imageStatus?.provider === "local";
  const supportsEdit = (local || ["codex", "openai"].includes(imageStatus?.provider)) && maxPictures > 0;
  const withPictures = supportsEdit && pictures.length > 0;
  const imageReady = isImageReady(sidecarStatus);
  const imageError = error || (withPictures && pictures.length > maxPictures && t("imageLab.errors.pictureLimit", { count: maxPictures }))
    || (!imageReady && sidecarStatus?.components?.image?.error);
  const promptText = textValue(prompt);
  const canGenerate = !!promptText && !busy && !locked
    && (!withPictures || pictures.length <= maxPictures) && imageReady && typeof onGenerateImage === "function";
  const label = useMemo(() => statusLabel(sidecarStatus, t), [sidecarStatus, t]);

  const addPictures = (event) => {
    const next = [...pictures, ...event.target.files];
    event.target.value = "";
    if (next.length > maxPictures) {
      setError(t("imageLab.errors.pictureLimit", { count: maxPictures }));
      return;
    }
    setPictures(next);
    setError("");
  };

  const submit = async (event) => {
    event.preventDefault();
    if (!canGenerate) return;
    setBusy(true);
    setError("");
    try {
      const data = await onGenerateImage({
        prompt: promptText,
        width: 1024,
        height: 1024,
        apply_style: false,
        ...(withPictures && { edit_picture: !local || editPicture, references: await prepareImageReferences(pictures) }),
      });
      if (!data?.ok) {
        setError(localizeServerMessage(data, t, {
          fallbackText: t("imageLab.errors.notGenerated"),
        }));
        return;
      }
      const image = Array.isArray(data.images) ? data.images.find((item) => textValue(item?.url)) : null;
      const url = textValue(image?.url);
      if (!url) {
        setError(t("imageLab.errors.missingUrl"));
        return;
      }
      setResult({
        url,
        seed: data.seed,
        elapsed: Number(data.elapsed_seconds) || 0,
        bytes: Number(image?.bytes) || 0,
      });
    } catch (err) {
      setError(err instanceof ImageReferenceError ? t("imageLab.errors.unreadablePicture", { name: err.message }) : localizeServerMessage(err, t, {
        fallbackText: t("imageLab.errors.failed"),
      }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="image-lab">
      <header className="image-lab-head">
        <div className="image-lab-id">
          <span className="image-lab-emblem" aria-hidden="true"><Icon name="image" size={18} /></span>
          <div className="image-lab-title">
            <span className="image-lab-kicker">{t("imageLab.kicker")}</span>
            <b>{t("imageLab.title")}</b>
          </div>
        </div>
        <span className={`image-lab-chip${imageReady ? " ready" : ""}`}>{label}</span>
      </header>

      <form className="image-lab-body" onSubmit={submit}>
        <label className="image-lab-prompt">
          <span>{t("imageLab.promptLabel")}</span>
          <textarea
            value={prompt}
            onChange={(event) => setPrompt(event.target.value)}
            placeholder={t("imageLab.promptPlaceholder")}
            rows={7}
            disabled={locked || busy}
          />
        </label>

        {supportsEdit && (
          <>
            <label className="image-lab-prompt">
              <span>{t("imageLab.editPictures", { count: maxPictures })}</span>
              <input type="file" accept="image/png,image/jpeg,image/webp" multiple
                disabled={locked || busy || pictures.length >= maxPictures} onChange={addPictures} />
            </label>
            {pictures.length > 0 && (
              <>
                {local && (
                  <label className="field check-field">
                    <span>{t("imageLab.editPicture")}</span>
                    <input type="checkbox" checked={editPicture} disabled={locked || busy}
                      onChange={(e) => setEditPicture(e.target.checked)} />
                  </label>
                )}
                <ol>
                  {pictures.map((file, index) => (
                    <li key={`${index}-${file.name}`}>
                      {file.name}{" "}
                      <button type="button" className="icon-btn" disabled={locked || busy}
                        aria-label={t("imageLab.removePicture", { name: file.name })}
                        onClick={() => setPictures(pictures.filter((_, i) => i !== index))}>
                        <Icon name="x" size={14} />
                      </button>
                    </li>
                  ))}
                </ol>
              </>
            )}
          </>
        )}
        <div className="image-lab-actions">
          <button type="submit" className="btn primary" disabled={!canGenerate}>
            {busy ? t("imageLab.generating") : t("imageLab.generate")}
          </button>
          {result?.seed != null && <span className="image-lab-meta">{t("imageLab.seed", { value: result.seed })}</span>}
          {result?.elapsed > 0 && (
            <span className="image-lab-meta">
              {t("imageLab.elapsed", { seconds: result.elapsed.toFixed(1) })}
            </span>
          )}
        </div>

        {imageError && <div className="image-lab-error">{imageError}</div>}

        <div className="image-lab-output" aria-live="polite">
          {result?.url ? (
            <ImageThumbnail
              src={result.url}
              alt={t("imageLab.generatedAlt")}
              caption={t("imageLab.generatedCaption")}
              className="image-lab-thumb"
            />
          ) : (
            <div className="image-lab-empty">{t("imageLab.empty")}</div>
          )}
        </div>
      </form>
      {historyEnabled && <ImageDebugLog gallery refreshKey={result} />}
    </div>
  );
}
