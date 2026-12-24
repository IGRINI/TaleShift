import { maxCreatureStrength } from "../bestiaryRegistry.js";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import CreatureSizeField from "./CreatureSizeField.jsx";
import { CreatureTypeField } from "./CreatureLootFields.jsx";
import { FeedEnd, useCreatureFeed } from "./BestiaryFeed.jsx";
import { maxBestiarySelection } from "../bestiaryFeed.js";

export const emptyFilters = { q: "", biome: "", faction: "", group: "", min_strength: "", max_strength: "", aggression: "", size: "", creature_type: "" };

export function MemberFilters({ filters, onChange, onReset, registry }) {
  const { t } = useTranslation("bestiary");
  const [open, setOpen] = useState(false);
  const active = Object.entries(filters).filter(([key, value]) => value && key !== "q" && !(registry && key === "creature_type")).length;
  const change = (key, value) => onChange({ ...filters, [key]: value });
  return <>
    <div className="book-search">
      <label><Icon name="search" /><input type="search" value={filters.q} aria-label={t("q")} placeholder={t("searchCreatures")} onChange={e => change("q", e.target.value)} /></label>
      <button className="btn" aria-expanded={open} onClick={() => setOpen(!open)}><Icon name="sliders" size={14} />{t("filters")}{active > 0 && " (" + active + ")"}</button>
    </div>
    {open && <div className="book-filter-fields">
      <CreatureSizeField filter value={filters.size} onChange={value => change("size", value)} />
      {!registry && <CreatureTypeField filter value={filters.creature_type} onChange={value => change("creature_type", value)} />}
      {["biome", "faction", "group", "min_strength", "max_strength"].map(key =>
        <label key={key}>{t(key)}<input type={key.includes("strength") ? "number" : "text"} min="1" max={maxCreatureStrength} value={filters[key]} onChange={e => change(key, e.target.value)} /></label>)}
      <label>{t("aggression")}<select value={filters.aggression} onChange={e => change("aggression", e.target.value)}>
        <option value="">{t("any")}</option>{[0,1,2,3,4].map(n => <option key={n} value={n}>{t("temper." + n)}</option>)}
      </select></label>
      {registry && <button className="btn quiet" onClick={onReset}>{t("resetFilters")}</button>}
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
