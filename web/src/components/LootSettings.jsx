import { useTranslation } from "react-i18next";
import { architectEffortOptions, modelIdOf, modelLabel, modelsForConnector } from "../connectorCatalog.js";

export default function LootSettings({ draft, set, binding, models }) {
  const { t } = useTranslation("settings");
  const connector = binding?.connector_id;
  const enabled = draft.loot_enabled !== false;
  const selected = draft.loot_binding?.connector_id === connector ? draft.loot_binding : null;
  const choices = modelsForConnector(models, connector);
  const levels = [...new Set(["default", ...architectEffortOptions(selected || binding, models)])];
  const effort = levels.includes(draft.loot_reasoning_effort) ? draft.loot_reasoning_effort : "default";
  return (
    <section className="settings-section">
      <h3>{t("loot.title")}</h3>
      <label className="field check-field">
        <span className="toggle-label">{t("loot.enabled")}<small>{t("loot.hint")}</small></span>
        <input type="checkbox" checked={enabled} onChange={event => set({ loot_enabled: event.target.checked })} />
      </label>
      <label className="field">
        <span>{t("loot.model")}</span>
        <select value={selected?.model_id || ""} disabled={!enabled || !connector}
          onChange={event => set({
            loot_binding: event.target.value ? { connector_id: connector, model_id: event.target.value } : null,
            loot_reasoning_effort: "default",
          })}>
          <option value="">{t("loot.inherit")}</option>
          {choices.map(model => <option key={modelIdOf(model)} value={modelIdOf(model)}>{modelLabel(model)}</option>)}
        </select>
      </label>
      <label className="field">
        <span>{t("reasoning.effort")}</span>
        <select disabled={!enabled || levels.length === 1} value={effort}
          onChange={event => set({ loot_reasoning_effort: event.target.value })}>
          {levels.map(value => <option key={value} value={value}>{t("values." + value, { defaultValue: value })}</option>)}
        </select>
      </label>
    </section>
  );
}
