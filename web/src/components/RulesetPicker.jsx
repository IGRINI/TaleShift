import { useTranslation } from "react-i18next";

export const LEGACY = "dnd_legacy";
export const NARRATIVE = "narrative_v1";

export default function RulesetPicker({ value, onChange, disabled }) {
  const { t } = useTranslation("game");
  return (
    <label className="world-field ruleset-picker">
      <span>{t("ruleset.label")}</span>
      <select value={value} onChange={(event) => onChange(event.target.value)} disabled={disabled}
        title={t(value === NARRATIVE ? "narrative:summary" : "ruleset.dnd")}>
        <option value={NARRATIVE}>{t("narrative:title")}</option>
        <option value={LEGACY}>DnD</option>
      </select>
      <small>{t(value === NARRATIVE ? "narrative:summary" : "ruleset.dnd")}</small>
    </label>
  );
}
