import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { bestiaryProgress, runBestiaryAction, subscribeBestiary } from "../bestiaryActivity.js";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { downloadPack, drawCreature, imageData, requireOk } from "../bestiaryImages.js";
import Modal from "./Modal.jsx";
import CreatureSizeField from "./CreatureSizeField.jsx";
import "./bestiary.css";

const initialFilters = { q: "", biome: "", faction: "", group: "", min_strength: "", max_strength: "", aggression: "", size: "" };

export default function BestiaryPanel({ worlds = [], fixedWorld, binding, onClose }) {
  const { t } = useTranslation("bestiary");
  const [worldId, setWorldId] = useState(fixedWorld?.id || "");
  const [filters, setFilters] = useState(initialFilters);
  const [creatures, setCreatures] = useState([]);
  const [selection, setSelection] = useState([]);
  const [target, setTarget] = useState(fixedWorld?.id || "");
  const { busy, error: actionError, saved: didSave, version } = useSyncExternalStore(subscribeBestiary, bestiaryProgress);
  const [offset, setOffset] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [brief, setBrief] = useState("");
  const [count, setCount] = useState(1);
  const file = useRef(null);
  useEffect(() => {
    let active = true;
    const controller = new AbortController();
    setLoading(true);
    setSelection([]);
    const timer = setTimeout(async () => {
      try {
        const data = requireOk(await api.bestiary({ ...filters, world_id: worldId, offset, limit: 50 }, controller.signal));
        if (active) { setCreatures(data.creatures); setHasMore(Boolean(data.has_more)); setError(""); }
      } catch (e) {
        if (active) { setError(e.message); setCreatures([]); }
      } finally { if (active) setLoading(false); }
    }, 140);
    return () => { active = false; clearTimeout(timer); controller.abort(); };
  }, [worldId, filters, version, offset]);
  useEffect(() => {
    function escape(event) { if (event.key === "Escape") onClose(); }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [onClose]);

  function setFilter(key, value) { setOffset(0); setFilters(current => ({ ...current, [key]: value })); }
  async function exportSelection() {
    const result = requireOk(await api.exportCreatures({ ids: selection, world_id: worldId || undefined }));
    return result.pack || result;
  }
  const scopeOptions = worlds.map(world => <option key={world.id} value={world.id}>{world.title}</option>);
  return <Modal title={t("title")} wide onClose={onClose} className="bestiary-modal">
    <div className="bestiary-body">
      {fixedWorld ? <strong>{fixedWorld.title}</strong> :
        <label>{t("scope")}<select value={worldId} onChange={e => { setOffset(0); setWorldId(e.target.value); }}>
          <option value="">{t("allWorlds")}</option>{scopeOptions}
        </select></label>}
      <div className="bestiary-filters">
        <CreatureSizeField filter value={filters.size} onChange={value => setFilter("size", value)} />
        {["q", "biome", "faction", "group"].map(key => <label key={key}>{t(key)}
          <input value={filters[key]} onChange={e => setFilter(key, e.target.value)} />
        </label>)}
        {["min_strength", "max_strength"].map(key => <label key={key}>{t(key)}
          <input type="number" min="1" max="10" value={filters[key]} onChange={e => setFilter(key, e.target.value)} />
        </label>)}
        <label>{t("aggression")}<select value={filters.aggression} onChange={e => setFilter("aggression", e.target.value)}>
          <option value="">{t("any")}</option>{[0,1,2,3,4].map(level => <option key={level} value={level}>{t("temper." + level)}</option>)}
        </select></label>
      </div>
      <div className="bestiary-actions">
        <button type="button" className="btn" disabled={busy || loading || !creatures.length}
          onClick={() => setSelection(selection.length === creatures.length ? [] : creatures.map(c => c.id))}>{t("selectResults")}</button>
        <button type="button" className="btn" disabled={busy || loading || !selection.length} onClick={() => runBestiaryAction(async () => downloadPack(await exportSelection()), { writes: false })}>{t("export")} ({selection.length})</button>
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
      {worlds.length > 0 && !fixedWorld && <div className="bestiary-actions"><label>{t("destination")}
        <select value={target} onChange={e => setTarget(e.target.value)}><option value="">{t("chooseWorld")}</option>{scopeOptions}</select></label>
        <button className="btn" disabled={busy || loading || !target || !selection.length} onClick={() => runBestiaryAction(async () =>
          requireOk(await api.importCreatures({ world_id: target, pack: await exportSelection() })))}>{t("assign")}</button></div>}
      <details className="bestiary-create"><summary>{t("generate")}</summary><form onSubmit={e => {
        e.preventDefault();
        runBestiaryAction(async () => {
          requireOk(await api.generateCreatures({ brief: brief.trim(), count: Number(count), world_id: worldId || undefined,
            connector_id: binding?.connector_id || undefined, model_id: binding?.model_id || undefined }));
          setBrief("");
        });
      }}><label>{t("brief")}<textarea value={brief} onChange={e => setBrief(e.target.value)} required /></label>
        <label>{t("count")}<input type="number" min="1" max="20" value={count} onChange={e => setCount(e.target.value)} required /></label>
        <button className="btn primary" disabled={busy || !brief.trim()}>{t("generate")}</button></form></details>
      {(error || actionError) && <p role="alert" className="lib-notice lib-notice--error">{error || actionError}</p>}
      {busy && <p role="status">{t("working")}</p>}
      {didSave && <p role="status">{t("saved")}</p>}
      {loading ? <p role="status">{t("loading")}</p> : <div className="bestiary-list">
        {!creatures.length && <p>{t("empty")}</p>}
        {creatures.map(c => <article key={c.id}>
          <label className="bestiary-name"><input type="checkbox" checked={selection.includes(c.id)} onChange={e =>
            setSelection(ids => e.target.checked ? [...ids, c.id] : ids.filter(id => id !== c.id))} />{c.name}</label>
          {c.image && <img loading="lazy" src={c.image.startsWith("/") ? c.image + (c.image.includes("?") ? "&" : "?")+"v="+version : c.image} alt={c.name} />}
          <p>{c.description}</p>
          <dl><dt>{t("size")}</dt><dd>{t("sizes." + (c.size ?? "medium"))}</dd>
            <dt>{t("strength")}</dt><dd>{c.strength}/10</dd><dt>{t("aggression")}</dt><dd>{t("temper." + c.aggression)}</dd>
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
            <button type="button" className="btn" disabled={busy} onClick={() => runBestiaryAction(() => drawCreature(c, binding, t, undefined, worldId))}>{t("draw")}</button>
          </details>
        </article>)}</div>}
      {(offset > 0 || hasMore) && <div className="bestiary-actions">
        <button type="button" className="btn" disabled={loading || offset === 0} onClick={() => setOffset(offset - 50)}>{t("previous")}</button>
        <button type="button" className="btn" disabled={loading || !hasMore} onClick={() => setOffset(offset + 50)}>{t("next")}</button>
      </div>}
    </div>
  </Modal>;
}
