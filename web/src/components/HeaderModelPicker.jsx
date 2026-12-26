import { useId, useLayoutEffect, useRef, useState } from "react";
import { autoUpdate, computePosition, flip, offset, shift } from "@floating-ui/dom";
import { useTranslation } from "react-i18next";
import { connectorName, connectorIdOf } from "../connectorCatalog.js";
import { gameSpeedOptions, headerModelGroups, headerProviders } from "../headerModels.js";
import Icon from "./Icon.jsx";
import "./header-model-picker.css";

const speedNames = { standard: "Standard", fast: "Fast", ultrafast: "Ultrafast" };
const shortSpeeds = { standard: "Std", fast: "Fast", ultrafast: "Ultra" };

function RailLabel({ name, speed }) {
  const label = name.split(" · ")[0].split("/").at(-1).replace(/^gpt[- ](?=\d+\.\d+[- ])/i, "");
  const [first, ...rest] = label.split(/[- ]+/);
  return <>
    <b>{first}</b>
    {rest.length > 0 && <span>{rest.join(" ")}</span>}
    <small className={speed}><Icon name="bolt" size={11} />{shortSpeeds[speed]}</small>
  </>;
}

function PickerMenu({ label, title, buttonClass, triggerContent, disabled, onOpen, rail, children }) {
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
    const anchor = rail ? trigger.current : trigger.current.parentElement;
    let active = true;
    const update = () => computePosition(anchor, panel, {
      strategy: "fixed",
      placement: rail ? "right" : "bottom-end",
      middleware: [offset(6), flip({ padding: 8 }), shift({ padding: 8 })],
    }).then(({ x, y }) => {
      if (!active) return;
      Object.assign(panel.style, { left: x + "px", top: y + "px", visibility: "visible" });
      if (!panel.contains(document.activeElement) || document.activeElement === panel) {
        const item = panel.querySelector('[aria-checked="true"]:enabled') || panel.querySelector("button:enabled");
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
  }, [open, disabled, rail]);

  function navigate(event) {
    const items = Array.from(menu.current.querySelectorAll("button:enabled"));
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

export default function HeaderModelPicker({ binding, connectors, models, loadingIds = [], busy, speed, onChange, onRefresh, rail = false }) {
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

  const speedBusy = busy || loadingIds.includes(binding.connector_id);
  const speedLabel = t("model.speed") + " · " + speedNames[speeds.value];
  const modelLabel = t("model.label") + " · " + name;
  const speedButtons = speeds.options.map(value => (
    <button key={value} type="button" role="menuitemradio" aria-checked={speeds.value === value}
      disabled={speedBusy} title={t("model.speedDescription." + value)}
      tabIndex={-1} onClick={() => { if (value !== speeds.value) onChange({ ...binding, game_speed: value }); }}>
      <span>{speedNames[value]}{!rail && <small>{t("model.speedDescription." + value)}</small>}</span>
      {!rail && value === speeds.value && <Icon name="check" size={17} />}
    </button>
  ));
  const modelMenu = (
    <PickerMenu rail={rail} buttonClass={rail ? "rail-model" : "model-select"} disabled={busy} onOpen={refresh}
      label={rail ? modelLabel + " · " + speedNames[speeds.value] : modelLabel}
      title={rail ? name + " · " + speedNames[speeds.value] : t("model.tooltip")}
      triggerContent={rail ? <RailLabel name={name} speed={speeds.value} />
        : <><span>{name}</span><Icon name="chevron-down" size={14} /></>}>
      {rail && <div className="rail-model-current">
        <b>{name}</b>
        {speeds.options.length > 1 ? <>
          <div className="rail-speeds" role="group" aria-label={t("model.speed")}>{speedButtons}</div>
          <small>{t("model.speedHint")}</small>
        </> : <small>{speedLabel}</small>}
      </div>}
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
  );
  if (rail) return modelMenu;
  return <div className="header-model-picker">
    {speeds.options.length > 1 && (
      <PickerMenu buttonClass={"model-speed " + speeds.value} disabled={speedBusy}
        label={speedLabel} triggerContent={<Icon name="bolt" size={17} />}>
        {speedButtons}
        <p>{t("model.speedHint")}</p>
      </PickerMenu>
    )}
    {modelMenu}
  </div>;
}
