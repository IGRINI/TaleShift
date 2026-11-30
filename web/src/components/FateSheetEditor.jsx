import { useTranslation } from "react-i18next";
import { fateSkillRows, supportedFateSkills, updateFateSkill } from "../fateStudio.js";
import FateFactEditor from "./FateFactEditor.jsx";
import { PronounsSelect } from "./sheetEditors.jsx";

export default function FateSheetEditor({ sheet, update, disabled }) {
  const { t } = useTranslation("game");
  const skills = fateSkillRows(sheet.skills);
  const actions = ["overcome", "create_advantage", "attack", "defend"];
  const actionSelect = (row, set) => <select aria-label={t("fate.action")} value={row.action || ""} onChange={(e) => set("action", e.target.value)}>
    <option value="">—</option>{actions.map((action) => <option key={action} value={action}>{t("fate." + action)}</option>)}</select>;
  const skillSelect = (row, set) => <select aria-label={t("fate.skillLines")} value={row.skill?.toLowerCase() || ""} onChange={(e) => set("skill", e.target.value)}>
    <option value="">—</option>{skills.map(({ key, name }) => <option key={key} value={key.toLowerCase()}>{name}</option>)}</select>;
  const setRow = (field, index, value) => {
    const next = [...(sheet[field] || [])];
    next[index] = value;
    update(field, next);
  };
  const rows = (field, label, render) => <fieldset disabled={disabled}>
    <legend>{t(label)}</legend>
    {(sheet[field] || []).map((raw, index) => {
      const row = typeof raw === "string" ? { name: raw } : raw;
      const set = (key, value) => setRow(field, index, { ...row, [key]: value });
      return <div key={index} className="fate-editor-row">
        <input aria-label={t("fate.name")} value={row.name || row.label || ""} onChange={(e) => set("name", e.target.value)} />
        {render?.(row, set)}
        <button type="button" aria-label={t("fate.remove")} onClick={() => update(field, sheet[field].filter((_, i) => i !== index))}>−</button>
      </div>;
    })}
    <button type="button" onClick={() => update(field, [...(sheet[field] || []), { name: "" }])}>{t("fate.addRow")}</button>
  </fieldset>;
  return <div className="fate-sheet-editor">
    <label className="world-field"><span>{t("fate.name")}</span>
      <input value={sheet.name || ""} disabled={disabled} onChange={(e) => update("name", e.target.value)} />
    </label>
    <details><summary>{t("studio:worldDetail.character.about")}</summary>
      <label className="world-field"><span>{t("studio:character.fields.pronouns.label")}</span>
        <PronounsSelect value={sheet.pronouns} disabled={disabled} onChange={(value) => update("pronouns", value)} />
      </label>
      {[["background", "background"], ["age", "age"], ["physical_type", "appearance"],
        ["current_appearance", "currentAppearance"], ["distinctive_features", "features"],
        ["personality", "personality"], ["values", "values"]].map(([key, label]) =>
        <label key={key} className="world-field"><span>{t("studio:character.fields." + label + ".label")}</span>
          <input value={sheet[key] ?? ""} disabled={disabled} onChange={(e) => update(key, e.target.value)} />
        </label>)}
      {[["condition", "condition"], ["life_status_note", "statusNote"]].map(([key, label]) =>
        <label key={key} className="world-field"><span>{t("studio:worldDetail.character." + label)}</span>
          <input value={sheet[key] ?? ""} disabled={disabled} onChange={(e) => update(key, e.target.value)} />
        </label>)}
      {["inventory", "equipment"].map((key) => <label className="world-field" key={key}>
        <span>{t("studio:worldDetail.character." + key)}</span>
        <textarea disabled={disabled} rows={2} value={(sheet[key] || []).join("\n")}
          onChange={(e) => update(key, e.target.value.split("\n"))} />
      </label>)}
    </details>
    {rows("aspects", "fate.aspects")}
    <details><summary>{t("fate.skillLines")}</summary><div className="fate-skill-grid">
      {skills.map(({ key, name }) => <label key={key}>{name} <input type="number" disabled={disabled}
        min="0" max="8" value={sheet.skills?.[key] || 0}
        onChange={(e) => update("skills", updateFateSkill(sheet.skills, key, Number(e.target.value)))} /></label>)}
    </div></details>
    {!supportedFateSkills(sheet.skills) && <p role="status">{t("studio:fateStudio.skillColumns")}</p>}
    {rows("stunts", "fate.stunts", (row, set) => <>
      <input aria-label={t("fate.condition")} placeholder={t("fate.condition")} value={row.condition || ""} onChange={(e) => set("condition", e.target.value)} />
      {skillSelect(row, set)}{actionSelect(row, set)}
      <label>+2 <input type="checkbox" checked={row.bonus === 2} onChange={(e) => set("bonus", e.target.checked ? 2 : 0)} /></label>
      <label>{t("fate.zone")} <input type="checkbox" checked={!!row.zone_attack} onChange={(e) => set("zone_attack", e.target.checked)} /></label>
    </>)}
    <label className="world-field"><span>{t("fate.refresh")}</span>
      <input type="number" min="1" max="20" value={sheet.refresh ?? 3} disabled={disabled}
        onChange={(e) => update("refresh", Number(e.target.value))} />
    </label>
    <FateFactEditor kind="personalFacts" rows={sheet.personal_facts} disabled={disabled} onChange={(value) => update("personal_facts", value)} />
    {rows("techniques", "studio:fateStudio.techniques", (row, set) => <>
      {["school", "effect", "permission", "targets", "conditions"].map((key) => <label key={key} className="world-field">
        <span>{t("studio:fateStudio." + key)}</span><input value={row[key] || ""} onChange={(e) => set(key, e.target.value)} />
      </label>)}
      {skillSelect(row, set)}{actionSelect(row, set)}
    </>)}
  </div>;
}
