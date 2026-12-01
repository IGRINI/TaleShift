import { useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import CreatureSizeField from "./CreatureSizeField.jsx";
import { creatureLootRows, creatureTypeLabel, CreatureTypeField } from "./CreatureLootFields.jsx";
import { FeedEnd, useCreatureFeed } from "./BestiaryFeed.jsx";
import { maxBestiarySelection } from "../bestiaryFeed.js";

export const emptyFilters = { q: "", biome: "", faction: "", group: "", min_strength: "", max_strength: "", aggression: "", size: "", creature_type: "" };

export function MemberFilters({ filters, onChange }) {
  const { t } = useTranslation("bestiary");
  const [open, setOpen] = useState(false);
  const change = (key, value) => onChange({ ...filters, [key]: value });
  return <>
    <div className="book-search">
      <label><Icon name="search" /><input type="search" value={filters.q} aria-label={t("q")} placeholder={t("searchCreatures")} onChange={e => change("q", e.target.value)} /></label>
      <button className="btn" aria-expanded={open} onClick={() => setOpen(!open)}><Icon name="sliders" size={14} />{t("filters")}</button>
    </div>
    {open && <div className="book-filter-fields">
      <CreatureSizeField filter value={filters.size} onChange={value => change("size", value)} />
      <CreatureTypeField filter value={filters.creature_type} onChange={value => change("creature_type", value)} />
      {["biome", "faction", "group", "min_strength", "max_strength"].map(key =>
        <label key={key}>{t(key)}<input type={key.includes("strength") ? "number" : "text"} min="1" max="10" value={filters[key]} onChange={e => change(key, e.target.value)} /></label>)}
      <label>{t("aggression")}<select value={filters.aggression} onChange={e => change("aggression", e.target.value)}>
        <option value="">{t("any")}</option>{[0,1,2,3,4].map(n => <option key={n} value={n}>{t("temper." + n)}</option>)}
      </select></label>
    </div>}
  </>;
}

export function portraitUrl(image, version) {
  return image?.startsWith("/") ? image + (image.includes("?") ? "&" : "?") + "v=" + version : image;
}

export function PortraitStatus({ status }) {
  const { t } = useTranslation("bestiary");
  if (status === "pending") return <small>{t("portraitPending")}</small>;
  if (status === "failed") return <small>{t("portraitFailed")}</small>;
  return null;
}

export function CreatureCard({ card, selected, version, onToggle, onOpen }) {
  const { t } = useTranslation("bestiary");
  return <article className={"book-card" + (selected ? " selected" : "")}>
    <label className="book-card-check"><input type="checkbox" checked={selected} aria-label={t("selectSpecies", { name: card.name })} onChange={onToggle} /></label>
    <button className="book-card-content" onClick={onOpen}>
      {card.image ? <img loading="lazy" src={portraitUrl(card.image, version)} alt="" /> : <PortraitStatus status={card.image_status} />}
      <div><h3>{card.name}</h3><p>{card.description}</p>
        <span className="book-card-stats">{card.creature_type && <span>{creatureTypeLabel(t, card.creature_type)}</span>}<span>{t("sizes." + (card.size ?? "medium"))}</span><span>{t("strength")} {card.strength}</span><span>{t("temper." + card.aggression)}</span></span>
        {(card.loot_type || card.loot_quality) && <span className="book-card-stats">{t("loot")}{card.loot_type && " · " + t("lootTypes." + card.loot_type)}{card.loot_quality && " · " + t("qualities." + card.loot_quality)}</span>}
      </div>
    </button>
  </article>;
}

export function CreatureDetails({ card, version, busy, imageEnabled, prompt, promptChanged, onPromptChange,
  onSavePrompt, onResetPrompt, onEdit, onDuplicate, onDraw, onUpload, onRemove }) {
  const { t } = useTranslation("bestiary");
  const rows = [
    ...creatureLootRows(t, card),
    ["size", t("sizes." + (card.size ?? "medium"))],
    ["strength", card.strength + "/10"], ["aggression", t("temper." + card.aggression)], ["initiative", card.initiative + "/4"],
    ["speech", t(card.can_speak ? "yes" : "no")], ["behavior", card.behavior], ["intelligence", card.intelligence],
    ["biome", card.biomes?.join(", ")], ["faction", card.factions?.join(", ")], ["group", card.groups?.join(", ")],
    ["abilities", Object.entries(card.abilities).map(([k, v]) => k.toUpperCase() + " " + v).join(" · ")],
    ["skills", Object.entries(card.skills || {}).map(([k, v]) => k + " " + v).join(" · ")],
    ["capabilities", card.capabilities?.join(" · ")], ["facts", card.facts?.join(" · ")]
  ];
  return <div className="book-details">
    {card.image ? <img src={portraitUrl(card.image, version)} alt={card.name} /> : <PortraitStatus status={card.image_status} />}
    <p>{card.description}</p>
    <div className="book-tools">
      <button className="btn primary" disabled={busy} onClick={onEdit}>{t("editSpecies")}</button>
      <button className="btn" disabled={busy} onClick={onDuplicate}>{t("duplicate")}</button>
    </div>
    <div className="book-art-editor">
      <label>{t("imagePrompt")}<textarea name="image_prompt" value={prompt} maxLength={4000} disabled={busy}
        aria-describedby="book-prompt-hint" onChange={e => onPromptChange(e.target.value)} /></label>
      <small id="book-prompt-hint">{t("imagePromptHint")}</small>
      <div className="book-tools">
        <button className="btn" disabled={busy || !imageEnabled} onClick={onDraw}><Icon name="image" size={14} />{t(card.image ? "redraw" : "draw")}</button>
        <button className="btn" disabled={busy || !promptChanged} onClick={onSavePrompt}>{t("savePrompt")}</button>
        <button className="btn quiet" disabled={busy || (!promptChanged && !card.image_prompt)} onClick={onResetPrompt}>{t("resetPrompt")}</button>
        <label className="btn book-upload">{t("imageFile")}<input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} onChange={e => {
          const file = e.target.files?.[0]; e.target.value = ""; if (file) onUpload(file);
        }} /></label>
      </div>
    </div>
    <dl>{rows.filter(([, value]) => value).map(([key, value]) => <div key={key}><dt>{t(key)}</dt><dd>{value}</dd></div>)}</dl>
    <button className="btn danger" disabled={busy} onClick={onRemove}>{t("removeMember")}</button>
  </div>;
}

export function CatalogPicker({ book, books, busy, version, onAdd }) {
  const { t } = useTranslation("bestiary");
  const [source, setSource] = useState("*");
  const [filters, setFilters] = useState(emptyFilters);
  const [selected, setSelected] = useState([]);
  const result = useCreatureFeed(source, filters, version);
  return <div className="book-form"><label>{t("source")}<select value={source} onChange={e => { setSource(e.target.value); setSelected([]); }}>
    <option value="*">{t("entireCatalog")}</option>{books.filter(b => b.id !== book.id).map(b => <option value={b.id} key={b.id}>{b.name}</option>)}
  </select></label>
    <MemberFilters filters={filters} onChange={setFilters} />
    {result.error && <p role="alert">{result.error}</p>}
    {result.loading ? <p role="status">{t("loading")}</p> : <div className="book-pick-list">
      {!result.error && !result.rows.length && <p>{t("empty")}</p>}
      {result.rows.map(card => <label key={card.id}><input type="checkbox" checked={selected.includes(card.id)}
        onChange={e => setSelected(e.target.checked ? [...selected, card.id] : selected.filter(id => id !== card.id))} />
        {card.image && <img alt="" src={portraitUrl(card.image, version)} />}<span>{card.name}</span></label>)}
    </div>}
    <button className="btn primary" disabled={busy || !selected.length || selected.length > maxBestiarySelection} onClick={() => onAdd(selected, source)}>{t("addSelected", { count: selected.length })}</button>
    {selected.length > maxBestiarySelection && <small>{t("selectionLimit", { limit: maxBestiarySelection })}</small>}
    <FeedEnd result={result} />
  </div>;
}
