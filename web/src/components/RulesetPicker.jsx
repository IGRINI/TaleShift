import { useTranslation } from "react-i18next";

export const LEGACY = "dnd_legacy";
export const FATE = "fate_condensed_v1";

export default function RulesetPicker({ value, onChange, disabled }) {
  const { t } = useTranslation("game");
  return (
    <label className="world-field ruleset-picker">
      <span>{t("fate.rules")}</span>
      <select value={value} onChange={(event) => onChange(event.target.value)} disabled={disabled}>
        <option value={LEGACY}>DnD</option>
        <option value={FATE}>Fate Condensed</option>
      </select>
      <small>{t(value === FATE ? "fate.summary" : "fate.legacy")}</small>
    </label>
  );
}
