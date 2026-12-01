import { useTranslation } from "react-i18next";

export default function ImageModelFields({ draft, set, image, workflows }) {
  const { t } = useTranslation("settings");
  const models = image?.provider === "local" ? image.models || [] : [];
  const diffusion = image?.diffusion_models || [];
  const encoders = image?.text_encoders || [];
  const model = draft.image_model || "";
  const encoder = draft.image_text_encoder || "";
  const variant = draft.image_workflow || "turbo";
  const currentCatalog = (image?.workflow || "turbo") === variant;
  const automaticModel = image?.workflow ? image.default_model : models[0];
  const selected = model || models[0];
  const workflow = models.length === 0 || diffusion.includes(selected);

  return (
    <>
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
          <option value="">{t("general.automaticImageModel")}{currentCatalog && automaticModel && ` (${automaticModel})`}</option>
          {model && !models.includes(model) && <option value={model}>{model}</option>}
          {models.map((name) => <option key={name}>{name}</option>)}
        </select>
      </label>
      {workflow && (
        <>
          <label className="field">
            <span>{t("general.textEncoder")}</span>
            <select value={encoder} onChange={(e) => set({ image_text_encoder: e.target.value })}>
              <option value="">{t("general.automaticImageModel")}{currentCatalog && image?.default_text_encoder && ` (${image.default_text_encoder})`}</option>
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
