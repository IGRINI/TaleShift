import { useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { bestiaryProgress, subscribeBestiary } from "../bestiaryActivity.js";

const standardTypes = ["aberration", "beast", "celestial", "construct", "dragon", "elemental", "fey", "fiend", "giant", "humanoid", "monstrosity", "ooze", "plant", "undead"];
export const qualities = ["junk", "common", "uncommon", "rare", "epic", "legendary", "divine"];
const lootTypes = ["none", "natural_trophy", "equipment", "artifact", "material", "treasure"];

export function creatureTypeLabel(t, type) {
  return standardTypes.includes(type) ? t("creatureTypes." + type) : type;
}

export function creatureLootRows(t, card) {
  return [
    ["creatureType", creatureTypeLabel(t, card.creature_type) || t("unspecified")],
    ["lootQuality", card.loot_quality ? t("qualities." + card.loot_quality) : t("unspecified")],
    ["lootType", card.loot_type ? t("lootTypes." + card.loot_type) : t("unspecified")],
    ["lootNotes", card.loot_notes],
  ];
}

export function CreatureTypeField({ value = "", onChange, filter = false }) {
  const { t } = useTranslation("bestiary");
  const [types, setTypes] = useState([]);
  const [custom, setCustom] = useState(false);
  const version = useSyncExternalStore(subscribeBestiary, () => bestiaryProgress().version);
  useEffect(() => {
    const controller = new AbortController();
    api.creatureTypes(controller.signal).then(result => {
      if (!controller.signal.aborted && result.ok) setTypes(result.creature_types);
    }).catch(() => {});
    return () => controller.abort();
  }, [version]);
  const options = [...new Set([...standardTypes, ...types, ...(!custom && value ? [value] : [])])];
  return <>
    <label>{t("creatureType")}<select name="creature_type" value={custom ? "+" : value || ""} onChange={e => {
      const creating = e.target.value === "+";
      setCustom(creating);
      onChange(creating ? "" : e.target.value);
    }}>
      <option value="">{t(filter ? "any" : "unspecified")}</option>
      {options.map(type => <option value={type} key={type}>{creatureTypeLabel(t, type)}</option>)}
      {!filter && <option value="+">{t("newCreatureType")}</option>}
    </select></label>
    {custom && <label>{t("newTypeId")}<input name="new_type_id" required maxLength={64} pattern="[a-z][a-z0-9]*(_[a-z0-9]+)*"
      placeholder="clockwork_spirit" value={value || ""} onChange={e => onChange(e.target.value)} />
      <small>{t("typeIdHint")}</small></label>}
  </>;
}

export function CreatureLootFields({ card, set }) {
  const { t } = useTranslation("bestiary");
  return <>
    <div className="book-fields">
      <CreatureTypeField value={card.creature_type} onChange={value => set("creature_type", value || undefined)} />
      <label>{t("lootQuality")}<select name="loot_quality" value={card.loot_quality || ""} onChange={e => set("loot_quality", e.target.value || undefined)}>
        <option value="">{t("unspecified")}</option>
        {qualities.map(key => <option key={key} value={key}>{t("qualities." + key)}</option>)}
      </select></label>
      <label>{t("lootType")}<select name="loot_type" value={card.loot_type || ""} onChange={e => set("loot_type", e.target.value || undefined)}>
        <option value="">{t("unspecified")}</option>
        {lootTypes.map(key => <option key={key} value={key}>{t("lootTypes." + key)}</option>)}
      </select></label>
    </div>
    <label>{t("lootNotes")}<textarea name="loot_notes" maxLength={600} value={card.loot_notes || ""} placeholder={t("lootNotesExample")}
      onChange={e => set("loot_notes", e.target.value)} /></label>
  </>;
}
