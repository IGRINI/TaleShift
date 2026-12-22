import { useTranslation } from "react-i18next";
import { connectorName, connectorIdOf } from "../connectorCatalog.js";
import { gameSpeedOptions, headerModelGroups, headerProviders } from "../headerModels.js";
import Icon from "./Icon.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";

export default function HeaderModelPicker({ binding, connectors, models, loadingIds, busy, speed, onChange, onRefresh }) {
  const { t } = useTranslation("common");
  const providers = headerProviders(connectors);
  const groups = headerModelGroups(providers, models);
  const speeds = gameSpeedOptions(binding, models, speed);
  const current = JSON.stringify([binding.connector_id, binding.model_id]);
  const listed = groups.some((group) => group.id === binding.connector_id
    && group.choices.some((model) => model.id === binding.model_id));
  return (
    <>
      <Tooltip className="tooltip-wrap" tipClassName="ui-tip-wrap" focusable={false}
        content={<TipContent title={t("model.label")} subtitle={t("model.tooltip")} note={t("model.changeNote")} />}>
        <select className="model-select" aria-label={t("model.label")} value={current}
          disabled={busy || !binding.connector_id || !groups.length}
          onChange={(event) => {
            const [connector_id, model_id] = JSON.parse(event.target.value);
            onChange({ connector_id, model_id });
          }}>
          {!listed && <option value={current} disabled hidden>{binding.model_id || t("model.label")}</option>}
          {groups.map((group) => (
            <optgroup key={group.id} label={connectorName(group.connector)}>
              {group.choices.map((model) => (
                <option key={model.id} value={JSON.stringify([group.id, model.id])}>{model.label}</option>
              ))}
            </optgroup>
          ))}
        </select>
      </Tooltip>
      {speeds.options.length > 1 && (
        <Tooltip className="tooltip-wrap game-speed" tipClassName="ui-tip-wrap" focusable={false}
          content={<TipContent title={t("model.speed")} subtitle={t("model.speedHint")} note={t("model.speedUsage")} />}>
          <select className="game-speed-select" aria-label={t("model.speed")}
            value={speeds.value} disabled={busy || loadingIds.includes(binding.connector_id)}
            onChange={event => onChange({ ...binding, game_speed: event.target.value })}>
            <option value="standard">Standard</option>
            <option value="fast" disabled={!speeds.options.includes("fast")}>Fast</option>
            <option value="ultrafast" disabled={!speeds.options.includes("ultrafast")}>Ultrafast</option>
          </select>
        </Tooltip>
      )}
      {providers.length > 0 && (
        <Tooltip className="tooltip-wrap" tipClassName="ui-tip-wrap" focusable={false}
          content={<TipContent title={t("model.refresh")} note={t("model.refreshNote")} />}>
          <button type="button" className="icon-btn" aria-label={t("model.refresh")}
            disabled={providers.some((item) => loadingIds.includes(connectorIdOf(item)))}
            onClick={onRefresh}>
            <Icon name="refresh" size={15} />
          </button>
        </Tooltip>
      )}
    </>
  );
}
