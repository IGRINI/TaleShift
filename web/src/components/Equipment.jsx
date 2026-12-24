import { useState } from "react";
import { useTranslation } from "react-i18next";
import { equipChoices, equippedItems, equipmentSlots, handSlots, itemName, occupiedSlots, slotEntries } from "../equipment.js";
import { GoodDetails } from "./Goods.jsx";
import Icon from "./Icon.jsx";
import "./equipment.css";

function EquipForm({ choices, slots, onTurn }) {
  const { t } = useTranslation("game");
  const [picked, setPicked] = useState("");
  const [selectedSlot, setSelectedSlot] = useState("");
  const choice = choices.find(item => item.name === picked);
  const available = choice?.slots || [];
  const automatic = available.find(key => !occupiedSlots(slots, key).length);
  const slot = available.includes(selectedSlot) ? selectedSlot
    : choice?.unknown ? "" : automatic || (available.length === 1 ? available[0] : "");
  const displaced = occupiedSlots(slots, slot).map(key => slots[key].name).filter(name => name !== picked);
  function equip() {
    if (!choice || !slot) return;
    const intent = choice.assign ? "assign" : choice.grip ? "grip" : handSlots.includes(slot) ? slot : "wear";
    onTurn(t("gear.intent." + intent, { item: choice.name, slot: t("gear.slots." + slot) }));
  }
  return <div className="gear-form">
    <select value={choice?.name || ""} aria-label={t("gear.pickItem")} onChange={event => {
      setPicked(event.target.value);
      setSelectedSlot("");
    }}>
      <option value="">{t("gear.pickItem")}</option>
      {choices.map(({ name, grip, assign }) => <option key={name} value={name}>
        {grip ? t("gear.changeGrip") + " · " : assign ? t("gear.assign") + " · " : ""}{name}
      </option>)}
    </select>
    <select value={slot} aria-label={t("gear.pickSlot")} disabled={!choice}
      onChange={event => setSelectedSlot(event.target.value)}>
      {!slot && <option value="">{t("gear.pickSlot")}</option>}
      {available.map(key => <option key={key} value={key}>{t("gear.slots." + key)}</option>)}
    </select>
    <button type="button" className="btn small primary" disabled={!slot} onClick={equip}>
      {t(handSlots.includes(slot) ? "gear.wield" : "gear.equip")}
    </button>
    <small>{displaced.length > 0 && t("gear.stow", { items: displaced.join(", ") }) + " "}{t("gear.turn")}</small>
  </div>;
}

function GearRow({ slot, item, good, onTurn }) {
  const { t } = useTranslation("game");
  const canOpen = item && (item.description || good || onTurn);
  const value = <>
    <span>{t("gear.slots." + slot)}</span>
    {item ? <b>{item.name}</b> : <span className="gear-empty">—</span>}
    {canOpen && <Icon name="chevron-down" size={13} />}
  </>;
  const className = "gear-row gear-" + slot;
  if (!canOpen) return <div className={className}>{value}</div>;
  return <details className={className}>
    <summary>{value}</summary>
    {item.description && <p>{item.description}</p>}
    <GoodDetails good={good} />
    {onTurn && <div className="gear-remove">
      <button type="button" className="btn small"
        onClick={() => onTurn(t("gear.intent.remove", { item: item.name }))}>
        {t("gear.remove")}
      </button>
      <small>{t("gear.turn")}</small>
    </div>}
  </details>;
}

export default function Equipment({ pc, onTurn }) {
  const { t } = useTranslation("game");
  const [editing, setEditing] = useState(false);
  const { slots, other } = equippedItems(pc);
  const choices = onTurn ? equipChoices(pc, slots, other) : [];
  const goods = new Map((pc.goods || []).map(g => [g.name, g]));
  const hands = slots.both_hands ? ["both_hands"] : ["main_hand", "off_hand"];
  const rows = [...hands, "head", "amulet", "body", "gloves", "legs", "feet", "ring_1", "ring_2",
    ...["back", "shirt"].filter(key => slots[key])];
  return <section className="sheet-gear">
    <div className="gear-heading">
      <h4><Icon name="shield" size={15} />{t("gear.title")}</h4>
      {choices.length > 0 && <button type="button" className="gear-toggle" aria-expanded={editing}
        onClick={() => setEditing(!editing)}>
        <Icon name={editing ? "x" : "swap"} size={14} />{t(editing ? "gear.close" : "gear.change")}
      </button>}
    </div>
    {editing && choices.length > 0 && <EquipForm choices={choices} slots={slots} onTurn={onTurn} />}
    <div className="gear-grid">
      {rows.map(slot => <GearRow key={slot} slot={slot} item={slots[slot]}
        good={goods.get(slots[slot]?.name)} onTurn={onTurn} />)}
      {other.map(item => <GearRow key={"other-" + item.name} slot="other" item={item}
        good={goods.get(item.name)} onTurn={onTurn} />)}
    </div>
  </section>;
}

export function EquipmentSlotSelect({ entry, slots, onChange, disabled }) {
  const { t } = useTranslation("game");
  const name = itemName(entry);
  const worn = slotEntries(slots);
  const selected = equipmentSlots.find(key => worn[key]?.toLowerCase() === name.toLowerCase());
  if (selected) delete worn[selected];
  return <select className="gear-slot-select" aria-label={t("gear.pickSlot")}
    disabled={disabled || !name} value={selected || ""}
    onChange={event => onChange(event.target.value ? { ...worn, [event.target.value]: name } : worn)}>
    <option value="">{t("gear.auto")}</option>
    {equipmentSlots.map(key => <option key={key} value={key} disabled={occupiedSlots(worn, key).length > 0}>
      {t("gear.slots." + key)}
    </option>)}
  </select>;
}
