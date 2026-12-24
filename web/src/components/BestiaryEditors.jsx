import { maxCreatureStrength } from "../bestiaryRegistry.js";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import CreatureSizeField from "./CreatureSizeField.jsx";
import { CreatureLootFields } from "./CreatureLootFields.jsx";
import { creatureMetadata } from "../bestiaryImages.js";

const abilities = ["str", "dex", "con", "int", "wis", "cha"];

function ListField({ label, values, onChange, multiline }) {
  const { t } = useTranslation("bestiary");
  const Field = multiline ? "textarea" : "input";
  return <fieldset className="book-repeat"><legend>{label}</legend>
    {values.map((value, i) => <div key={i}>
      <Field aria-label={label + " " + (i + 1)} value={value}
        onChange={event => onChange(values.map((old, n) => n === i ? event.target.value : old))} />
      <button type="button" className="icon-btn" aria-label={t("removeRow")} onClick={() => onChange(values.filter((_, n) => n !== i))}><Icon name="x" /></button>
    </div>)}
    <button className="btn quiet" type="button" onClick={() => onChange([...values, ""])}>+ {t("addRow")}</button>
  </fieldset>;
}

export function CollectionForm({ book, busy, onSubmit }) {
  const { t } = useTranslation("bestiary");
  const [name, setName] = useState(book?.name || "");
  const [description, setDescription] = useState(book?.description || "");
  const [style, setStyle] = useState(book?.style_override || "");
  return <form className="book-form" onSubmit={event => { event.preventDefault(); onSubmit({ name: name.trim(), description: description.trim(), style_override: style.trim() }); }}>
    <label>{t("name")}<input autoFocus required maxLength={160} value={name} onChange={e => setName(e.target.value)} /></label>
    <label>{t("description")}<textarea maxLength={4000} value={description} onChange={e => setDescription(e.target.value)} /></label>
    <label>{t("style")}<input name="style_override" maxLength={240} value={style} onChange={e => setStyle(e.target.value.replace(/\t/g, " "))} aria-describedby="book-style-hint" /></label>
    <small id="book-style-hint">{t("styleHint")}</small>
    <button className="btn primary" disabled={busy || !name.trim()}>{t("save")}</button>
  </form>;
}

export function CreatureForm({ creature, duplicate, busy, onSubmit }) {
  const { t } = useTranslation("bestiary");
  const [card, setCard] = useState(() => {
    if (creature) {
      const rest = { ...creatureMetadata(creature), size: creature.size ?? "medium" };
      return duplicate ? { ...rest, id: "" } : rest;
    }
    return { id: "", name: "", description: "", behavior: "", intelligence: "", can_speak: false,
      size: "medium", strength: 1, aggression: 0, initiative: 0, abilities: Object.fromEntries(abilities.map(key => [key, 10])),
      biomes: [], factions: [], groups: [], facts: [], capabilities: [] };
  });
  const [skills, setSkills] = useState(() => Object.entries(card.skills || {}));
  const [error, setError] = useState("");
  function set(key, value) { setCard(old => ({ ...old, [key]: value })); }
  function submit(e) {
    e.preventDefault();
    const entries = skills.map(([key, value]) => [key.trim(), Number(value)]).filter(([key]) => key);
    if (new Set(entries.map(([name]) => name.toLowerCase())).size !== entries.length) {
      setError(t("duplicateSkill")); return;
    }
    const cleaned = { ...card, skills: Object.fromEntries(entries) };
    cleaned.loot_notes = card.loot_notes?.trim() || undefined;
    for (const key of ["biomes", "factions", "groups", "facts", "capabilities"]) cleaned[key] = (card[key] || []).map(s => s.trim()).filter(Boolean);
    setError("");
    onSubmit(cleaned);
  }
  return <form className="book-form" onSubmit={submit}>
    {creature && <small>{t(duplicate ? "variantHint" : "sharedSpecies")}</small>}
    <div className="book-fields"><label>{t("name")}<input autoFocus required maxLength={160} value={card.name} onChange={e => set("name", e.target.value)} /></label>
      <label>{t("speciesId")}<input required readOnly={!!creature && !duplicate} maxLength={64} pattern="[a-z0-9_\-]+" placeholder="forest_spirit" value={card.id} onChange={e => set("id", e.target.value)} /></label></div>
    <CreatureSizeField value={card.size} onChange={value => set("size", value)} />
    <CreatureLootFields card={card} set={set} />
    {[["description", 4000], ["behavior", 2000], ["intelligence", 240]].map(([key, max]) =>
      <label key={key}>{t(key)}<textarea required maxLength={max} value={card[key]} onChange={e => set(key, e.target.value)} /></label>)}
    <div className="book-fields book-scores">
      <label>{t("strength")}<input type="number" min="1" max={maxCreatureStrength} required aria-describedby="strength-guide" value={card.strength} onChange={e => set("strength", e.target.value === "" ? "" : Number(e.target.value))} /><small id="strength-guide">{t("strengthGuide")}</small></label>
      <label>{t("aggression")}<select value={card.aggression} onChange={e => set("aggression", Number(e.target.value))}>
        {[0,1,2,3,4].map(n => <option key={n} value={n}>{t("temper." + n)}</option>)}</select></label>
      <label>{t("initiative")}<input type="number" min="0" max="4" required value={card.initiative} onChange={e => set("initiative", e.target.value === "" ? "" : Number(e.target.value))} /></label>
    </div>
    <label className="book-inline"><input type="checkbox" checked={card.can_speak} onChange={e => set("can_speak", e.target.checked)} />{t("speech")}</label>
    <fieldset><legend>{t("abilities")}</legend><div className="book-abilities">
      {abilities.map(key => <label key={key}>{key.toUpperCase()}<input type="number" required min="1" max="30" value={card.abilities[key]}
        onChange={e => set("abilities", { ...card.abilities, [key]: e.target.value === "" ? "" : Number(e.target.value) })} /></label>)}
    </div></fieldset>
    <fieldset className="book-repeat"><legend>{t("skills")}</legend>
      {skills.map(([name, value], i) => <div key={i}>
        <input aria-label={t("name")} value={name} maxLength={80}
          onChange={e => setSkills(skills.map((row, n) => i === n ? [e.target.value, value] : row))} />
        <input className="book-rank" aria-label={t("rank")} type="number" min="0" max="10" required value={value}
          onChange={e => setSkills(skills.map((row, n) => i === n ? [name, e.target.value] : row))} />
        <button className="icon-btn" type="button" aria-label={t("removeRow")} onClick={() => setSkills(skills.filter((_, n) => n !== i))}><Icon name="x" /></button>
      </div>)}
      <button className="btn quiet" type="button" onClick={() => setSkills([...skills, ["", 0]])}>+ {t("addRow")}</button></fieldset>
    {[["biomes","biome"],["factions","faction"],["groups","group"],["capabilities","capabilities"],["facts","facts"]].map(([key, label]) =>
      <ListField key={key} label={t(label)} values={card[key] || []} multiline={key === "facts"} onChange={v => set(key, v)} />)}
    {error && <p role="alert" className="lib-notice lib-notice--error">{error}</p>}
    <button className="btn primary" disabled={busy}>{t("save")}</button>
  </form>;
}
