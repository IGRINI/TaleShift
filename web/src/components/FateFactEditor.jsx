import { useTranslation } from "react-i18next";
import { factText } from "../fateStudio.js";

export default function FateFactEditor({ rows = [], onChange, kind, disabled }) {
  const { t } = useTranslation("studio");
  const label = (name) => t("fateStudio." + name);
  const set = (index, row) => onChange(rows.map((prior, i) => i === index ? row : prior));
  const add = () => {
    const row = kind === "publicFacts" ? "" : kind === "personalFacts"
      ? { key: "", text: "" } : { subject: "", key: "", text: "", readers: ["player"] };
    onChange([...rows, row]);
  };
  return <fieldset className="fate-sheet-editor" disabled={disabled}>
    <legend>{label(kind)}</legend>
    <p className="world-bible-hint">{label(kind + "Help")}</p>
    {rows.map((entry, i) => {
      const field = (key) => <label className="world-field" key={key}>
        <span>{label(key)}</span><input value={entry[key] || ""}
          onChange={(e) => set(i, { ...entry, [key]: e.target.value })} />
      </label>;
      return <div key={i} className="fate-editor-row">
        {kind === "seedFacts" && field("subject")}
        {kind !== "publicFacts" && field("key")}
        <label className="world-field"><span>{label("factText")}</span>
          <input value={factText(entry)} onChange={(e) =>
            set(i, typeof entry === "string" ? e.target.value : { ...entry, text: e.target.value })} />
        </label>
        {kind !== "publicFacts" && field("aspect")}
        {kind === "seedFacts" && <label className="world-field"><span>{label("readers")}</span>
          <input value={(entry.readers || []).join(",")} onChange={(e) =>
            set(i, { ...entry, readers: e.target.value.split(",") })} onBlur={() =>
            set(i, { ...entry, readers: (entry.readers || []).map((s) => s.trim()).filter(Boolean) })} />
        </label>}
        <button type="button" aria-label={t("game:fate.remove")}
          onClick={() => onChange(rows.filter((_, n) => n !== i))}>−</button>
      </div>;
    })}
    <button type="button" onClick={add}>{t("game:fate.addRow")}</button>
  </fieldset>;
}
