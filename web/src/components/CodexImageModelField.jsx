import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { codexImageModels, modelIdOf, modelLabel } from "../connectorCatalog.js";

export default function CodexImageModelField({ models, defaultModel, value, loading, load, onChange }) {
  const { t } = useTranslation(["settings", "connectors", "common"]);
  const selected = value || defaultModel;
  const catalog = codexImageModels(models, defaultModel);
  const available = selected === defaultModel || catalog.some(row => modelIdOf(row) === selected);

  useEffect(() => {
    load?.("codex");
  }, [load]);

  return (
    <>
      <label className="field">
        <span className="toggle-label">
          {t("general.codexImageModel")}
          <small>{t("general.codexImageHint")}</small>
        </span>
        <select value={selected} onChange={event => onChange(event.target.value)}>
          <option value={defaultModel}>{defaultModel}</option>
          {!available && (
            <option value={selected} disabled>
              {selected} · {t(loading ? "connectors:picker.loadingModels" : "connectors:picker.unavailable")}
            </option>
          )}
          {catalog.map(row => (
            <option key={row.id} value={row.id}>{modelLabel(row)}</option>
          ))}
        </select>
      </label>
      <div className="connector-settings-actions">
        <button type="button" className="btn small" disabled={loading || !load}
          onClick={() => load("codex", { force: true })}>
          {t(loading ? "connectors:picker.loadingModels" : "common:actions.refresh")}
        </button>
      </div>
    </>
  );
}
