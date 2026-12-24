import { maxCreatureStrength } from "../bestiaryRegistry.js";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { bestiaryProgress, runBestiaryAction, subscribeBestiary } from "../bestiaryActivity.js";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { downloadPack, drawCreature, generateSpecies, imageData, requireOk, reviseSpecies } from "../bestiaryImages.js";
import BestiaryActivity from "./BestiaryActivity.jsx";
import { emptyFilters, PortraitStatus } from "./BestiaryBrowse.jsx";
import { FeedEnd, useCreatureFeed } from "./BestiaryFeed.jsx";
import { creatureLootRows, CreatureTypeField } from "./CreatureLootFields.jsx";
import { maxBestiaryPackSize, maxBestiarySelection, toggleLoadedSelection } from "../bestiaryFeed.js";
import BestiaryRevisionForm from "./BestiaryRevisionForm.jsx";
import Modal from "./Modal.jsx";
import CreatureSizeField from "./CreatureSizeField.jsx";
import "./bestiary.css";

export default function BestiaryPanel({ worlds = [], fixedWorld, binding, onClose }) {
  const { t } = useTranslation("bestiary");
  const [worldId, setWorldId] = useState(fixedWorld?.id || "");
  const [filters, setFilters] = useState(emptyFilters);
  const [selection, setSelection] = useState([]);
  const [revising, setRevising] = useState(false);
  const [target, setTarget] = useState(fixedWorld?.id || "");
  const { busy, error: actionError, saved: didSave, version, activity } = useSyncExternalStore(subscribeBestiary, bestiaryProgress);
  const result = useCreatureFeed("*", filters, version, worldId, 50);
  const { rows: creatures, loading, error } = result;
  const [brief, setBrief] = useState("");
  const [count, setCount] = useState(1);
  const file = useRef(null);
  const packTooLarge = selection.length > maxBestiaryPackSize;
  const revisionTooLarge = selection.length > maxBestiarySelection;
  const revisionFormVisible = revising && selection.length > 0 && !revisionTooLarge;
  useEffect(() => {
    setSelection([]);
    setRevising(false);
  }, [worldId]);
  useEffect(() => {
    function escape(event) { if (event.key === "Escape") onClose(); }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [onClose]);

  function setFilter(key, value) { setFilters(current => ({ ...current, [key]: value })); }
  async function exportSelection() {
    const result = requireOk(await api.exportCreatures({ ids: selection, world_id: worldId || undefined }));
    return result.pack || result;
  }
  const scopeOptions = worlds.map(world => <option key={world.id} value={world.id}>{world.title}</option>);
  return <Modal title={t("title")} wide onClose={onClose} className="bestiary-modal">
    <div className="bestiary-body">
      {fixedWorld ? <strong>{fixedWorld.title}</strong> :
        <label>{t("scope")}<select value={worldId} onChange={e => setWorldId(e.target.value)}>
          <option value="">{t("allWorlds")}</option>{scopeOptions}
        </select></label>}
      <div className="bestiary-filters">
        <CreatureSizeField filter value={filters.size} onChange={value => setFilter("size", value)} />
        <CreatureTypeField filter value={filters.creature_type} onChange={value => setFilter("creature_type", value)} />
        {["q", "biome", "faction", "group"].map(key => <label key={key}>{t(key)}
          <input value={filters[key]} onChange={e => setFilter(key, e.target.value)} />
        </label>)}
        {["min_strength", "max_strength"].map(key => <label key={key}>{t(key)}
          <input type="number" min="1" max={maxCreatureStrength} value={filters[key]} onChange={e => setFilter(key, e.target.value)} />
        </label>)}
        <label>{t("aggression")}<select value={filters.aggression} onChange={e => setFilter("aggression", e.target.value)}>
          <option value="">{t("any")}</option>{[0,1,2,3,4].map(level => <option key={level} value={level}>{t("temper." + level)}</option>)}
        </select></label>
      </div>
      <div className="bestiary-actions">
        <button type="button" className="btn" disabled={busy || loading || !creatures.length}
          onClick={() => setSelection(ids => toggleLoadedSelection(ids, creatures.map(c => c.id)))}>{t("selectLoaded")}</button>
        <button type="button" className="btn" disabled={busy || !selection.length || revisionTooLarge} aria-expanded={revising && !!selection.length && !revisionTooLarge}
          onClick={() => setRevising(!revising)}>{t("reviseSelected")}</button>
        {!!selection.length && <button type="button" className="btn quiet" onClick={() => setSelection([])}>{t("clear")}</button>}
        <button type="button" className="btn" disabled={busy || loading || !selection.length || packTooLarge} onClick={() => runBestiaryAction(async () => downloadPack(await exportSelection()), { writes: false })}>{t("export")} ({selection.length})</button>
        <button type="button" className="btn" disabled={busy} onClick={() => file.current?.click()}>{t("import")}</button>
        <input hidden ref={file} type="file" accept=".json,application/json" onChange={e => {
          const chosen = e.target.files?.[0]; e.target.value = "";
          if (chosen) runBestiaryAction(async () => {
            const json = JSON.parse(await chosen.text());
            const pack = Array.isArray(json) ? { format: "taleshift.bestiary.v1", creatures: json } : json;
            requireOk(await api.importCreatures({ world_id: worldId || undefined, ...(pack.creatures ? { pack } : { creature: pack }) }));
          });
        }} />
      </div>
      {packTooLarge && <small>{t("packLimit", { limit: maxBestiaryPackSize })}</small>}
      {revisionTooLarge && <small>{t("selectionLimit", { limit: maxBestiarySelection })}</small>}
      {revisionFormVisible && <BestiaryRevisionForm count={selection.length} busy={busy} activity={activity} onCancel={() => setRevising(false)} onSubmit={prompt => runBestiaryAction(
        report => reviseSpecies({ ids: selection, prompt, world_id: worldId || undefined, ...binding }, report),
        { activity: { subject: fixedWorld?.title || worlds.find(w => w.id === worldId)?.title || t("entireCatalog") } })} />}
      {worlds.length > 0 && !fixedWorld && <div className="bestiary-actions"><label>{t("destination")}
        <select value={target} onChange={e => setTarget(e.target.value)}><option value="">{t("chooseWorld")}</option>{scopeOptions}</select></label>
        <button className="btn" disabled={busy || loading || !target || !selection.length || packTooLarge} onClick={() => runBestiaryAction(async () =>
          requireOk(await api.importCreatures({ world_id: target, pack: await exportSelection() })))}>{t("assign")}</button></div>}
      <details className="bestiary-create"><summary>{t("generate")}</summary><form onSubmit={e => {
        e.preventDefault();
        runBestiaryAction(async report => {
          const result = await generateSpecies({ brief: brief.trim(), count: Number(count), world_id: worldId || undefined,
            ...binding }, report);
          if (!result.cancelled) setBrief("");
        }, { activity: { subject: fixedWorld?.title || worlds.find(w => w.id === worldId)?.title || t("entireCatalog") } });
      }}><label>{t("brief")}<textarea value={brief} disabled={busy} maxLength={8000} onChange={e => setBrief(e.target.value)} required /></label>
        <label>{t("count")}<input type="number" min="1" max="20" disabled={busy} value={count} onChange={e => setCount(e.target.value)} required /></label>
        <button className="btn primary" disabled={busy || !brief.trim()}>{t("generate")}</button></form></details>
      {(error || (!activity && actionError)) && <p role="alert" className="lib-notice lib-notice--error">{error || actionError}</p>}
      {activity ? <BestiaryActivity revisionFormVisible={revisionFormVisible} /> : (busy || didSave) && <p role="status">{t(busy ? "working" : "saved")}</p>}
      {loading ? <p role="status">{t("loading")}</p> : <div className="bestiary-list">
        {!error && !creatures.length && <p>{t("empty")}</p>}
        {creatures.map(c => <article key={c.id}>
          <label className="bestiary-name"><input type="checkbox" checked={selection.includes(c.id)} onChange={e =>
            setSelection(ids => e.target.checked ? [...ids, c.id] : ids.filter(id => id !== c.id))} />{c.name}</label>
          {c.image && <img loading="lazy" src={c.image.startsWith("/") ? c.image + (c.image.includes("?") ? "&" : "?")+"v="+version : c.image} alt={c.name} />}
          <PortraitStatus status={c.image_status} />
          <p>{c.description}</p>
          <dl><dt>{t("size")}</dt><dd>{t("sizes." + (c.size ?? "medium"))}</dd>
            {creatureLootRows(t, c).filter(([, value]) => value).map(([key, value]) => <div key={key}><dt>{t(key)}</dt><dd>{value}</dd></div>)}
            <dt>{t("strength")}</dt><dd>{c.strength}/{maxCreatureStrength}</dd><dt>{t("aggression")}</dt><dd>{t("temper." + c.aggression)}</dd>
            <dt>{t("initiative")}</dt><dd>{c.initiative}/4</dd><dt>{t("speech")}</dt><dd>{t(c.can_speak ? "yes" : "no")}</dd></dl>
          <details><summary>{t("profile")}</summary>
            <p>{c.behavior}</p><dl>{[["intelligence",c.intelligence],["biome",c.biomes?.join(", ")],["faction",c.factions?.join(", ")],["group",c.groups?.join(", ")],
              ["abilities",Object.entries(c.abilities || {}).map(([k,v]) => k.toUpperCase()+" "+v).join(" · ")],
              ["skills",Object.entries(c.skills || {}).map(([k,v]) => k+" "+v).join(" · ")],["capabilities",c.capabilities?.join(" · ")],["facts",c.facts?.join(" · ")]]
              .filter(([,v]) => v).map(([k,v]) => <div key={k}><dt>{t(k)}</dt><dd>{v}</dd></div>)}</dl>
            <label>{t("imageFile")}<input type="file" accept="image/png,image/jpeg,image/webp" disabled={busy} onChange={e => {
              const blob=e.target.files?.[0]; e.target.value="";
              if (blob) runBestiaryAction(async () => requireOk(await api.setCreatureImage(c.id, await imageData(blob), undefined, worldId)));
            }} /></label>
            <button type="button" className="btn" disabled={busy} onClick={() => runBestiaryAction(report =>
              drawCreature(c, binding, t, undefined, worldId, report), { activity: { subject: c.name } })}>{t("draw")}</button>
          </details>
        </article>)}</div>}
      <FeedEnd result={result} />
    </div>
  </Modal>;
}
