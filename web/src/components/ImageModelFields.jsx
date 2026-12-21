import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { changeComfyFamily, changeComfyModel, changeComfyPort, comfyModelDefaults } from "../comfySettings.js";

function AssetSelect({ label, value, options = [], empty, available, onChange }) {
  const { t } = useTranslation("settings");
  return (
    <label className="field">
      <span>{label}</span>
      <select value={value || ""} onChange={event => onChange(event.target.value)}>
        <option value="">{empty}</option>
        {value && !options.includes(value) && (
          <option value={value}>{available ? t("general.unavailableAsset", { name: value }) : value}</option>
        )}
        {options.map(name => <option key={name}>{name}</option>)}
      </select>
    </label>
  );
}

export default function ImageModelFields({ draft, set, maxSteps, onPortEdit }) {
  const { t } = useTranslation("settings");
  const family = draft.image_family || "h3";
  const savedPort = draft.image_comfy_port ?? 8189;
  const [portInput, setPortInput] = useState(null);
  const port = Number(portInput ?? savedPort);
  const validPort = Number.isInteger(port) && port > 0 && port <= 65535;
  const [preview, setPreview] = useState(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    onPortEdit(validPort && port !== savedPort);
    return () => onPortEdit(false);
  }, [onPortEdit, port, savedPort, validPort]);

  useEffect(() => {
    if (!validPort) return;
    const controller = new AbortController();
    const timer = window.setTimeout(async () => {
      let catalog = null;
      try {
        const result = await api.imageCatalog(family, port, controller.signal);
        if (result.ok && !result.catalog?.error) catalog = result.catalog;
      } catch {
        if (controller.signal.aborted) return;
      }
      if (!controller.signal.aborted) setPreview({ family, port, attempt, catalog });
    }, 250);
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [family, port, validPort, attempt]);

  const current = preview?.family === family && preview.port === port && preview.attempt === attempt ? preview : null;
  const catalog = current?.catalog;
  const managed = catalog?.family === "managed";
  const model = draft.image_model || "";
  const defaults = comfyModelDefaults(catalog, model);
  const stepsLimit = Math.min(100, catalog?.max_steps || maxSteps || 100);
  const automatic = name => [t("general.automaticImageModel"), name && `(${name})`].filter(Boolean).join(" ");
  const commitPort = () => {
    if (validPort && port !== savedPort) set(changeComfyPort(port));
    if (validPort) setPortInput(null);
  };

  return (
    <>
      <label className="field">
        <span>{t("general.comfyPort")}</span>
        <input type="number" min="1" max="65535" step="1" required
          value={portInput ?? savedPort} onChange={event => setPortInput(event.target.value)}
          onBlur={commitPort} onKeyDown={event => {
            if (event.key === "Enter" && portInput !== null && validPort) {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }} />
      </label>
      {!managed && <label className="field">
        <span>{t("general.imageFamily")}</span>
        <select value={family} onChange={event => set(changeComfyFamily(draft, event.target.value))}>
          <option value="h3">MiniMax-H3-Image / P-Image-OSS</option>
          <option value="qwen21">Qwen-Image 2.1</option>
        </select>
      </label>}
      {validPort && (!catalog || (!managed && !catalog.diffusion_models?.length)) && (
        <div className="connector-model-retry" role="status">
          {current ? <>
            <span>{t(catalog ? "general.imageCatalogEmpty" : "general.imageCatalogUnavailable")}</span>
            <button type="button" className="btn small" onClick={() => setAttempt(n => n + 1)}>
              {t("common:actions.retry")}
            </button>
          </> : t("general.imageCatalogLoading")}
        </div>
      )}
      <AssetSelect label={t("general.diffusionModel")} value={model}
        options={managed ? catalog.models : catalog?.diffusion_models} available={!!catalog}
        empty={automatic(catalog?.default_model)} onChange={name => set(changeComfyModel(catalog, model, name))} />
      {!managed && <>
        <AssetSelect label={t("general.textEncoder")} value={draft.image_text_encoder}
          options={defaults.text_encoders ?? catalog?.text_encoders} available={!!catalog} empty={automatic(defaults.text_encoder)}
          onChange={name => set({ image_text_encoder: name })} />
        <AssetSelect label="VAE" value={draft.image_vae}
          options={defaults.vaes ?? catalog?.vaes} available={!!catalog} empty={automatic(defaults.vae)}
          onChange={name => set({ image_vae: name })} />
        {family === "h3" ? (
          <label className="field">
            <span>{t("general.imageMegapixels")}</span>
            <select value={draft.image_megapixels ?? 16} onChange={event => set({ image_megapixels: Number(event.target.value) })}>
              {Array.from({ length: 16 }, (_, index) => <option key={index + 1}>{index + 1}</option>)}
            </select>
          </label>
        ) : (
          <label className="field">
            <span className="toggle-label">
              {t("general.imageSteps")}
              <small>{t("general.imageStepsHint", { steps: Math.min(catalog?.default_steps || 25, stepsLimit) })}</small>
            </span>
            <input type="number" min="0" max={stepsLimit} step="1" value={draft.image_steps ?? 0}
              onChange={event => set({ image_steps: Math.max(0, Math.min(stepsLimit, parseInt(event.target.value, 10) || 0)) })} />
          </label>
        )}
        <AssetSelect label="LoRA" value={draft.image_lora} options={catalog?.loras} available={!!catalog}
          empty={t("general.noLora")} onChange={name => set({ image_lora: name, image_lora_trigger: "" })} />
        {draft.image_lora && <>
          <label className="field">
            <span>{t("general.loraStrength")}</span>
            <div className="image-lora-strength">
              <input type="range" min="0" max="1" step="0.01" value={draft.image_lora_strength ?? 1}
                onChange={event => set({ image_lora_strength: Number(event.target.value) })} />
              <span aria-hidden="true">{draft.image_lora_strength ?? 1}</span>
            </div>
          </label>
          <label className="field">
            <span className="toggle-label">{t("general.loraTrigger")}<small>{t("general.loraTriggerHint")}</small></span>
            <input type="text" value={draft.image_lora_trigger || ""}
              onChange={event => set({ image_lora_trigger: event.target.value })} />
          </label>
        </>}
      </>}
      <label className="field check-field">
        <span className="toggle-label">
          {t("general.downscaleToRequested")}
          <small>{t("general.downscaleToRequestedHint")}</small>
        </span>
        <input type="checkbox" checked={draft.image_downscale_to_requested === true}
          onChange={event => set({ image_downscale_to_requested: event.target.checked })} />
      </label>
    </>
  );
}
