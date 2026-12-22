import { useId, useLayoutEffect, useRef, useState } from "react";
import { autoUpdate, computePosition, flip, offset, shift } from "@floating-ui/dom";
import { useTranslation } from "react-i18next";
import { connectorName, connectorIdOf } from "../connectorCatalog.js";
import { gameSpeedOptions, headerModelGroups, headerProviders } from "../headerModels.js";
import Icon from "./Icon.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import "./header-model-picker.css";

const speedNames = { standard: "Standard", fast: "Fast", ultrafast: "Ultrafast" };

function SpeedPicker({ speeds, disabled, onSelect }) {
  const { t } = useTranslation("common");
  const trigger = useRef(null);
  const menu = useRef(null);
  const menuId = useId();
  const [open, setOpen] = useState(false);
  const label = t("model.speed") + " · " + speedNames[speeds.value];

  useLayoutEffect(() => {
    if (!open) return;
    const panel = menu.current;
    if (disabled) {
      panel.hidePopover();
      return;
    }
    const anchor = trigger.current.parentElement;
    let initial = true;
    const update = () => computePosition(anchor, panel, {
      strategy: "fixed",
      placement: "bottom-end",
      middleware: [offset(6), flip({ padding: 8 }), shift({ padding: 8 })],
    }).then(({ x, y }) => {
      Object.assign(panel.style, { left: x + "px", top: y + "px", visibility: "visible" });
      if (initial) panel.querySelector('[aria-checked="true"]')?.focus({ preventScroll: true });
      initial = false;
    });
    const stop = autoUpdate(anchor, panel, update);
    return () => {
      stop();
      panel.style.visibility = "hidden";
    };
  }, [open, disabled]);

  function navigate(event) {
    const items = Array.from(menu.current.querySelectorAll("button"));
    const index = items.indexOf(event.target);
    const next = {
      ArrowDown: (index + 1) % items.length,
      ArrowUp: (index + items.length - 1) % items.length,
      Home: 0,
      End: items.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    items[next].focus();
  }

  return (
    <>
      <button ref={trigger} type="button" className={"model-speed " + speeds.value}
        aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open}
        popoverTarget={menuId} disabled={disabled}
        onKeyDown={event => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            menu.current.showPopover();
          }
        }}>
        <Icon name="bolt" size={17} />
      </button>
      <div id={menuId} ref={menu} className="model-speed-menu" popover="auto"
        role="menu" aria-label={t("model.speed")} onKeyDown={navigate}
        onToggle={event => setOpen(event.newState === "open")}
        onBlur={event => {
          if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget) && event.relatedTarget !== trigger.current) {
            event.currentTarget.hidePopover();
          }
        }}>
        {speeds.options.map(value => (
          <button key={value} type="button" role="menuitemradio" aria-checked={speeds.value === value}
            tabIndex={-1}
            onClick={() => {
              menu.current.hidePopover();
              trigger.current.focus();
              if (value !== speeds.value) onSelect(value);
            }}>
            <span>{speedNames[value]}<small>{t("model.speedDescription." + value)}</small></span>
            {value === speeds.value && <Icon name="check" size={17} />}
          </button>
        ))}
        <p>{t("model.speedHint")}</p>
      </div>
    </>
  );
}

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
      <div className="header-model-picker">
        {speeds.options.length > 1 && (
          <SpeedPicker key={current} speeds={speeds} disabled={busy || loadingIds.includes(binding.connector_id)}
            onSelect={game_speed => onChange({ ...binding, game_speed })} />
        )}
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
      </div>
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
