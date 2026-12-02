import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";

export default function ImageModelFields({ draft, set, image: status, workflows }) {
  const { t } = useTranslation("settings");
  const variant = draft.image_workflow || "turbo";
  const hasLiveCatalog = status?.provider === "local" && status.workflow === variant
    && !status.error && status.models?.length > 0;
  const [preview, setPreview] = useState(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (hasLiveCatalog) return;
    const controller = new AbortController();
    setPreview(null);
    async function load() {
      try {
        const result = await api.imageCatalog(variant, controller.signal);
        if (!controller.signal.aborted) setPreview({ variant, catalog: result.ok ? result.catalog : null });
      } catch {
        if (!controller.signal.aborted) setPreview({ variant, catalog: null });
      }
    }
    load();
    return () => controller.abort();
  }, [variant, hasLiveCatalog, attempt]);

  const currentPreview = preview?.variant === variant ? preview : null;
  const image = hasLiveCatalog ? status : currentPreview?.catalog;
  const models = image?.models || [];
  const diffusion = image?.diffusion_models || [];
  const encoders = image?.text_encoders || [];
  const model = draft.image_model || "";
  const encoder = draft.image_text_encoder || "";
  const automaticModel = image?.default_model;
  const selected = model || models[0];
  const workflow = models.length === 0 || diffusion.includes(selected);

  return (
    <>
      {!image && (
        <div className="connector-model-retry" role="status">
          {currentPreview ? (
            <>
              <span>{t("general.imageCatalogUnavailable")}</span>
              <button type="button" className="btn small" onClick={() => setAttempt(n => n + 1)}>
                {t("common:actions.retry")}
              </button>
            </>
          ) : t("general.imageCatalogLoading")}
        </div>
      )}
      {(workflow || (!model && variant === "standard")) && (
        <label className="field">
          <span>{t("general.imageWorkflow")}</span>
          <select value={variant} onChange={(e) => set({ image_workflow: e.target.value })}>
            {workflows.map((name) => <option key={name} value={name}>{t(`general.imageWorkflows.${name}`)}</option>)}
          </select>
        </label>
      )}
      <label className="field">
        <span className="toggle-label">
          {t(workflow ? "general.diffusionModel" : "general.localImageModel")}
          {workflow && <small>{t("general.diffusionModelHint")}</small>}
          {image?.comfy_url && <small>{image.comfy_url}</small>}
        </span>
        <select value={model} onChange={(e) => set({ image_model: e.target.value })}>
          <option value="">{t("general.automaticImageModel")}{automaticModel && ` (${automaticModel})`}</option>
          {model && !models.includes(model) && <option value={model}>{model}</option>}
          {models.map((name) => <option key={name}>{name}</option>)}
        </select>
      </label>
      {workflow && (
        <>
          <label className="field">
            <span>{t("general.textEncoder")}</span>
            <select value={encoder} onChange={(e) => set({ image_text_encoder: e.target.value })}>
              <option value="">{t("general.automaticImageModel")}{image?.default_text_encoder && ` (${image.default_text_encoder})`}</option>
              {encoder && !encoders.includes(encoder) && <option value={encoder}>{encoder}</option>}
              {encoders.map((name) => <option key={name}>{name}</option>)}
            </select>
          </label>
          <label className="field check-field">
            <span className="toggle-label">
              {t("general.autoPrompt")}
              <small>{t("general.autoPromptHint")}</small>
            </span>
            <input type="checkbox" checked={draft.image_auto_prompt === true}
              onChange={(e) => set({ image_auto_prompt: e.target.checked })} />
          </label>
        </>
      )}
    </>
  );
}
