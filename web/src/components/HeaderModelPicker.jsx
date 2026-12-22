import { useId, useLayoutEffect, useRef, useState } from "react";
import { autoUpdate, computePosition, flip, offset, shift } from "@floating-ui/dom";
import { useTranslation } from "react-i18next";
import { connectorName, connectorIdOf } from "../connectorCatalog.js";
import { gameSpeedOptions, headerModelGroups, headerProviders } from "../headerModels.js";
import Icon from "./Icon.jsx";
import "./header-model-picker.css";

const speedNames = { standard: "Standard", fast: "Fast", ultrafast: "Ultrafast" };

function PickerMenu({ label, title, buttonClass, triggerContent, disabled, onOpen, children }) {
  const trigger = useRef(null);
  const menu = useRef(null);
  const menuId = useId();
  const [open, setOpen] = useState(false);

  useLayoutEffect(() => {
    if (!open) return;
    const panel = menu.current;
    if (disabled) {
      panel.hidePopover();
      return;
    }
    const anchor = trigger.current.parentElement;
    let active = true;
    const update = () => computePosition(anchor, panel, {
      strategy: "fixed",
      placement: "bottom-end",
      middleware: [offset(6), flip({ padding: 8 }), shift({ padding: 8 })],
    }).then(({ x, y }) => {
      if (!active) return;
      Object.assign(panel.style, { left: x + "px", top: y + "px", visibility: "visible" });
      if (!panel.contains(document.activeElement) || document.activeElement === panel) {
        const item = panel.querySelector('[aria-checked="true"]') || panel.querySelector("button");
        (item || panel).focus({ preventScroll: true });
        item?.scrollIntoView({ block: "nearest" });
      }
    });
    const stop = autoUpdate(anchor, panel, update);
    return () => {
      active = false;
      stop();
      panel.style.visibility = "hidden";
    };
  }, [open, disabled]);

  function navigate(event) {
    const items = Array.from(menu.current.querySelectorAll("button"));
    if (!items.length) return;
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

  return <>
    <button ref={trigger} type="button" className={buttonClass}
      aria-label={label} title={title || label} aria-haspopup="menu" aria-expanded={open}
      popoverTarget={menuId} disabled={disabled}
      onKeyDown={event => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "F4") {
          event.preventDefault();
          menu.current.showPopover();
        }
      }}>
      {triggerContent}
    </button>
    <div id={menuId} ref={menu} className="header-picker-menu" popover="auto"
      role="menu" tabIndex={-1} aria-label={label} onKeyDown={navigate}
      onToggle={event => {
        const showing = event.newState === "open";
        setOpen(showing);
        if (showing) onOpen?.();
      }}
      onClick={event => {
        if (!event.target.closest("button")) return;
        menu.current.hidePopover();
        trigger.current.focus();
      }}
      onBlur={event => {
        if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget) && event.relatedTarget !== trigger.current) {
          event.currentTarget.hidePopover();
        }
      }}>
      {children}
    </div>
  </>;
}

export default function HeaderModelPicker({ binding, connectors, models, loadingIds = [], busy, speed, onChange, onRefresh }) {
  const { t } = useTranslation("common");
  const [refreshing, setRefreshing] = useState(false);
  const groups = headerModelGroups(connectors, models);
  const speeds = gameSpeedOptions(binding, models, speed);
  const current = groups.find(group => group.id === binding.connector_id)?.choices.find(model => model.id === binding.model_id);
  const name = current?.label || binding.model_id || t("model.label");
  const loading = refreshing || headerProviders(connectors).some(item => loadingIds.includes(connectorIdOf(item)));
  async function refresh() {
    if (loading || !onRefresh) return;
    setRefreshing(true);
    try {
      await onRefresh();
    } finally {
      setRefreshing(false);
    }
  }

  return <div className="header-model-picker">
    {speeds.options.length > 1 && (
      <PickerMenu buttonClass={"model-speed " + speeds.value} disabled={busy || loadingIds.includes(binding.connector_id)}
        label={t("model.speed") + " · " + speedNames[speeds.value]} triggerContent={<Icon name="bolt" size={17} />}>
        {speeds.options.map(value => (
          <button key={value} type="button" role="menuitemradio" aria-checked={speeds.value === value}
            tabIndex={-1} onClick={() => { if (value !== speeds.value) onChange({ ...binding, game_speed: value }); }}>
            <span>{speedNames[value]}<small>{t("model.speedDescription." + value)}</small></span>
            {value === speeds.value && <Icon name="check" size={17} />}
          </button>
        ))}
        <p>{t("model.speedHint")}</p>
      </PickerMenu>
    )}
    <PickerMenu buttonClass="model-select" disabled={busy} onOpen={refresh} label={t("model.label") + " · " + name}
      title={t("model.tooltip")} triggerContent={<><span>{name}</span><Icon name="chevron-down" size={14} /></>}>
      {loading && <small role="status">{t("connectors:picker.loadingModels")}</small>}
      {!loading && !groups.length && <small role="status">{t("connectors:picker.noModel")}</small>}
      {groups.map(group => <div key={group.id} role="group" aria-label={connectorName(group.connector)}>
        <small>{connectorName(group.connector)}</small>
        {group.choices.map(model => (
          <button key={model.id} type="button" role="menuitemradio" aria-checked={model === current} tabIndex={-1}
            onClick={() => { if (model !== current) onChange({ connector_id: group.id, model_id: model.id }); }}>
            <span>{model.label}</span>
            {model === current && <Icon name="check" size={17} />}
          </button>
        ))}
      </div>)}
      {groups.some(group => group.id !== binding.connector_id) && <p>{t("model.changeNote")}</p>}
    </PickerMenu>
  </div>;
}
