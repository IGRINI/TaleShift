import { useTranslation } from "react-i18next";

const skills = ["Academics", "Athletics", "Burglary", "Contacts", "Crafts", "Deceive", "Drive",
  "Empathy", "Fight", "Investigate", "Lore", "Notice", "Physique", "Provoke", "Rapport",
  "Resources", "Shoot", "Stealth", "Will"];

export default function FateSheetEditor({ sheet, update, disabled }) {
  const { t } = useTranslation("game");
  const skillNames = [...new Set([...skills, ...Object.keys(sheet.skills || {})])];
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
    {rows("aspects", "fate.aspects")}
    <details><summary>{t("fate.skillLines")}</summary><div className="fate-skill-grid">
      {skillNames.map((name) => <label key={name}>{name} <input type="number" disabled={disabled}
        min="0" max="8" value={sheet.skills?.[name] || 0}
        onChange={(e) => update("skills", { ...sheet.skills, [name]: Number(e.target.value) })} /></label>)}
    </div></details>
    {rows("stunts", "fate.stunts", (row, set) => <>
      <input aria-label={t("fate.condition")} placeholder={t("fate.condition")} value={row.condition || ""} onChange={(e) => set("condition", e.target.value)} />
      <select aria-label={t("fate.skillLines")} value={row.skill || ""} onChange={(e) => set("skill", e.target.value)}>
        <option value="">—</option>{skillNames.map((s) => <option key={s}>{s}</option>)}</select>
      <select aria-label={t("fate.action")} value={row.action || ""} onChange={(e) => set("action", e.target.value)}>
        <option value="">—</option>{["overcome","create_advantage","attack","defend"].map((s) => <option key={s} value={s}>{t("fate." + s)}</option>)}</select>
      <label>+2 <input type="checkbox" checked={row.bonus === 2} onChange={(e) => set("bonus", e.target.checked ? 2 : 0)} /></label>
      <label>{t("fate.zone")} <input type="checkbox" checked={!!row.zone_attack} onChange={(e) => set("zone_attack", e.target.checked)} /></label>
    </>)}
    <label className="world-field"><span>{t("fate.refresh")}</span>
      <input type="number" min="1" max="10" value={sheet.refresh ?? 3} disabled={disabled}
        onChange={(e) => update("refresh", Number(e.target.value))} />
    </label>
  </div>;
}
