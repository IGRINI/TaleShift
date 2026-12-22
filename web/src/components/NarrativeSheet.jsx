import { useState } from "react";
import { useTranslation } from "react-i18next";
import { playerCanReadFact } from "../narrativeVisibility.js";

const abilities = ["str", "dex", "con", "int", "wis", "cha"];

export function NarrativeFacts({ rows = [], update, scene = false, disabled }) {
  const { t } = useTranslation("narrative");
  function change(index, key, value) {
    const row = { ...rows[index] };
    if (value === undefined) delete row[key]; else row[key] = value;
    update(rows.map((r,i) => i === index ? row : r));
  }
  function changeMultiplier(index, kind, field, value) {
    const values = { ...rows[index][kind] };
    if (value) values[field] = Number(value); else delete values[field];
    change(index, kind, Object.keys(values).length ? values : undefined);
  }
  return <fieldset disabled={disabled} className="world-field"><legend>{t("facts")}</legend>
    {rows.map((row,index) => (scene || playerCanReadFact(row, true)) && <div key={index} className="bestiary-create">
      {scene && <label>{t("subject")}<input value={row.subject || ""} onChange={e => change(index,"subject",e.target.value)} /></label>}
      <label>{t("key")}<input value={row.key || ""} onChange={e => change(index,"key",e.target.value)} /></label>
      <label>{t("description")}<input value={row.text || ""} onChange={e => change(index,"text",e.target.value)} /></label>
      {scene && <label>{t("readers")}<input value={(row.readers || []).join(", ")} onChange={e => change(index,"readers",e.target.value.split(",").map(s => s.trim()))} /></label>}
      <details>
        <summary>{t("factMechanics")}</summary>
        <label>{t("edge")}<input type="number" min="-32768" max="32767" value={row.edge ?? 0} onChange={e => change(index,"edge",Number(e.target.value))} /></label>
        <label>{t("appliesTo")}<input value={(row.applies_to || []).join(", ")} onChange={e => change(index,"applies_to",e.target.value ? e.target.value.split(",").map(s => s.trim()) : [])} /></label>
        {(!scene || row.subject === "player") && <>
          <label>{t("xp_multiplier")}<input type="number" min="1" placeholder="1" value={row.xp_multiplier ?? ""}
            onChange={e => change(index, "xp_multiplier", e.target.value ? Number(e.target.value) : undefined)} /></label>
          {["mana", "stamina"].map(kind => <details key={kind}>
            <summary>{t(kind)}</summary>
            {["capacity_multiplier", "growth_multiplier", "recovery_multiplier"].map(field =>
              <label key={field}>{t(field)}<input type="number" min="1" placeholder="1" value={row[kind]?.[field] ?? ""}
                onChange={e => changeMultiplier(index, kind, field, e.target.value)} /></label>)}
          </details>)}
        </>}
        <label>{t("recovery")}<input value={row.recovery || ""} onChange={e => change(index,"recovery",e.target.value)} /></label>
      </details>
      <button type="button" className="btn" onClick={() => update(rows.filter((_,i) => i !== index))}>{t("remove")}</button>
    </div>)}
    <button className="btn" type="button" onClick={() => update([...rows, {key:"",text:"",...(scene ? {subject:"scene",readers:["public"]} : {})}])}>{t("addFact")}</button>
  </fieldset>;
}

export function NarrativeEditor({ sheet = {}, update, disabled }) {
  const { t } = useTranslation("narrative");
  const [skill, setSkill] = useState("");
  const values = sheet.abilities || {};
  function setSkillType(key, type) {
    const types = { ...sheet.skill_types };
    if (type) types[key] = type; else delete types[key];
    update("skill_types", types);
  }
  function setSkillRank(key,value) {
    const next = { ...sheet.skills };
    if (value === null) delete next[key]; else next[key] = value;
    update("skills",next);
    if (value === null && sheet.skill_types?.[key]) setSkillType(key, "");
    if (value === null && Object.hasOwn(sheet.specialties || {}, key)) {
      const remaining = { ...sheet.specialties };
      delete remaining[key];
      update("specialties",remaining);
    }
  }
  return <fieldset disabled={disabled} className="narrative-editor">
    {["name","background","current_appearance"].map(key => <label key={key} className="world-field">{t(key)}
      <input value={sheet[key] || ""} onChange={e => update(key,e.target.value)} /></label>)}
    <div className="world-field-grid">{abilities.map(key => <label key={key} className="world-field">{t("stats."+key)}
      <input type="number" min="1" max="30" value={values[key] ?? values[key.toUpperCase()] ?? 10} onChange={e => {
        const next = { ...values }; delete next[key.toUpperCase()]; next[key] = Number(e.target.value); update("abilities",next);
      }} /></label>)}</div>
    <fieldset><legend>{t("skills")}</legend>
      {Object.entries(sheet.skills || {}).map(([key,val]) => <div className="bestiary-actions" key={key}>
        <label>{[key, sheet.specialties?.[key]].filter(Boolean).join(" · ")}<input type="number" min="0" max="70" value={val} onChange={e => setSkillRank(key,Number(e.target.value))} /></label>
        <label>{t("skillType")}<select value={sheet.skill_types?.[key] || ""} onChange={e => setSkillType(key, e.target.value)}>
          <option value="">{t("untyped")}</option>
          {["physical", "magical", "hybrid", "intellectual", "social"].map(type =>
            <option key={type} value={type}>{t("types." + type)}</option>)}
        </select></label>
        <button type="button" className="btn" onClick={() => setSkillRank(key,null)}>{t("remove")}</button>
      </div>)}
      <div className="bestiary-actions"><label>{t("skillName")}<input value={skill} onChange={e => setSkill(e.target.value)} /></label>
        <button type="button" className="btn" disabled={!skill.trim() || Object.keys(sheet.skills || {}).some(k => k.toLowerCase() === skill.trim().toLowerCase())}
          onClick={() => {setSkillRank(skill.trim().toLowerCase(),1);setSkill("");}}>{t("add")}</button></div>
    </fieldset>
    <NarrativeFacts rows={sheet.facts} update={rows => update("facts",rows)} />
    {sheet.techniques?.length > 0 && <fieldset>
      <legend>{t("techniques")}</legend>
      <p className="world-bible-hint">{t("techniquesArchitectOnly")}</p>
      {sheet.techniques.map(x => <div key={x.name}>{x.name} · {x.school} — {x.effect}</div>)}
    </fieldset>}
  </fieldset>;
}

export function NarrativeJournal({ state }) {
  const { t } = useTranslation("narrative");
  if (!state?.history?.length) return null;
  return <details className="narrative-journal"><summary>{t("journal")}</summary>
    {[...state.history].reverse().map(d => <details key={d.id}><summary>{[t("outcomes."+d.outcome), d.intent].filter(Boolean).join(" · ")}</summary>
      {d.approach && <p>{d.approach}</p>}
      {[d.assessment?.actor,d.assessment?.opposition].filter(Boolean).map(side => <p key={side.actor}>
        {side.actor} · {t("stats."+side.ability)} {side.ability_score} {side.skill && " · "+side.skill} {side.training} {side.factors?.join(" · ")}
      </p>)}
      {d.assessment?.obstacle && <p>{d.assessment.obstacle}</p>}
      {d.consequences?.map(f => <p key={f.subject+"/"+f.key}>{f.text}</p>)}
    </details>)}
  </details>;
}
