import { useTranslation } from "react-i18next";
import { modelIdOf, modelsForConnector } from "../connectorCatalog.js";
import ConnectorModelPicker from "./ConnectorModelPicker.jsx";

export default function ImagePromptFields({ draft, set, binding, settingsOptions, ...picker }) {
  const { t } = useTranslation("settings");
  const selected = draft.image_prompt_binding;
  const disabled = draft.image_enabled === false;

  function effortsFor(target) {
    const model = modelsForConnector(picker.models, target?.connector_id)
      .find(row => modelIdOf(row) === target?.model_id);
    const levels = model?.supported_reasoning_efforts ?? settingsOptions.reasoning_efforts ?? [];
    return ["default", ...levels];
  }

  const levels = effortsFor(selected || binding);
  const savedEffort = draft.image_prompt_reasoning_effort || "default";
  const effort = levels.includes(savedEffort) ? savedEffort : levels[0];

  function selectModel(next) {
    const nextLevels = effortsFor(next || binding);
    set({
      image_prompt_binding: next,
      image_prompt_reasoning_effort: nextLevels.includes(savedEffort) ? savedEffort : nextLevels[0],
    });
  }

  return <section className="settings-section">
    <h3>{t("imagePrompt.title")}</h3>
    <label className="field check-field">
      <span className="toggle-label">{t("imagePrompt.customModel")}
        <small>{t("imagePrompt.modelHint")}</small>
      </span>
      <input type="checkbox" checked={!!selected} disabled={disabled}
        onChange={event => selectModel(event.target.checked ? binding : null)} />
    </label>
    {selected && <ConnectorModelPicker {...picker} value={selected} onChange={selectModel}
      disabled={disabled} ariaLabel={t("imagePrompt.title")} />}
    <label className="field">
      <span>{t("imagePrompt.effort")}</span>
      <select value={effort} disabled={disabled || levels.length === 1}
        onChange={event => set({ image_prompt_reasoning_effort: event.target.value })}>
        {levels.map(value => <option key={value} value={value}>{t("values." + value, { defaultValue: value })}</option>)}
      </select>
    </label>
  </section>;
}
