import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { biomeColors } from "../worldMapGeometry.js";
import { startMapDraft } from "../worldMapEdits.js";
import Icon from "./Icon.jsx";
import WorldMapViewport from "./WorldMapViewport.jsx";
import WorldMapEditor from "./WorldMapEditor.jsx";
import "./world-map.css";

const limits = { width: [16, 80], height: [12, 60], continents: [1, 8], land_percent: [20, 75], site_density: [1, 30] };

function Generator({ settings, seed, busy, onGenerate }) {
  const { t } = useTranslation("atlas");
  const [values, setValues] = useState(settings);
  const [newSeed, setNewSeed] = useState("");
  function submit(event) {
    event.preventDefault();
    const body = { settings: Object.fromEntries(Object.keys(limits).map(key => [key, Number(values[key])])) };
    if (newSeed !== "") body.seed = Number(newSeed);
    onGenerate(body);
  }
  return <details className="atlas-section" open>
    <summary>{t("generator")}</summary>
    <form className="atlas-generator" onSubmit={submit}>
      <label className="atlas-seed">{t("seed")}
        <input className="control" type="number" disabled={busy} min="0" max="4294967295" step="1"
          value={newSeed} onChange={e => setNewSeed(e.target.value)} placeholder={t("randomSeed")} />
      </label>
      <button type="button" className="atlas-current-seed" disabled={busy} onClick={() => setNewSeed(String(seed))}
        title={t("reuseSeed")}>{t("currentSeed", { seed: String(seed) })}</button>
      {Object.entries(limits).map(([field, [min, max]]) => <label key={field}>{t("fields." + field)}
        <input className="control" type="number" required disabled={busy} min={min} max={max} step="1"
          value={values[field]} onChange={e => setValues(prev => ({ ...prev, [field]: e.target.value }))} />
      </label>)}
      <button type="submit" className="btn primary" disabled={busy}><Icon name="refresh" size={14} />{t("regenerate")}</button>
    </form>
    <p className="atlas-note">{t("generatorScope")}</p>
  </details>;
}

function Toggle({ checked, onChange, children, disabled }) {
  return <label className="atlas-toggle"><input type="checkbox" checked={checked} disabled={disabled}
    onChange={e => onChange(e.target.checked)} />{children}</label>;
}

function Inspector({ atlas, selected, onFocus, onPreview }) {
  const { t, i18n } = useTranslation("atlas");
  const sites = useMemo(() => [...atlas.sites].sort((a, b) => a.name.localeCompare(b.name, i18n.language)), [atlas.sites, i18n.language]);
  const tile = selected && atlas.tiles.find(cell => cell.x === selected.x && cell.y === selected.y);
  const atCell = selected ? sites.filter(site => site.x === selected.x && site.y === selected.y) : [];
  return <section className="atlas-section">
    <h3>{t("inspect")}</h3>
    <select className="control" value={atCell[0]?.place_id || ""} aria-label={t("chooseSite")} onChange={e => {
      const site = sites.find(row => row.place_id === e.target.value);
      if (site) onFocus({ x: site.x, y: site.y });
    }}>
      <option value="">{t("chooseSite")}</option>
      {sites.map(site => <option key={site.place_id} value={site.place_id}>{site.name} · {t("kinds." + site.kind)}</option>)}
    </select>
    {selected ? <>
      <div className="atlas-cell-caption"><code>{selected.x}, {selected.y}</code>
        <span><i style={{ backgroundColor: biomeColors[tile?.biome] }} />{tile ? t("biomes." + tile.biome) : t("unseen")}</span>
      </div>
      {atCell.map(site => <article className="atlas-site" key={site.place_id}>
        <span>{t("kinds." + site.kind)}</span><h4>{site.name}</h4>
        {!!site.floors && <p>{t("floors", { floors: site.floors })}</p>}
        {site.buildings?.length > 0 && <><h5>{t("buildings")}</h5>
          <ul>{site.buildings.map(building => <li key={building}>{t("building." + building, { defaultValue: building })}</li>)}</ul></>}
        {onPreview && <button className="btn small" onClick={() => onPreview({ ...selected, place_id: site.place_id })}>{t("previewSite")}</button>}
      </article>)}
      {onPreview && <button className="btn small" onClick={() => onPreview(selected)}>{t("previewTerrain")}</button>}
    </> : <p className="atlas-note">{t("inspectHint")}</p>}
  </section>;
}

function AtlasPanel({ scope, id, turnRevision, imageEnabled, binding, onWorldUpdated, draft, setDraft }) {
  const { t } = useTranslation("atlas");
  const isWorld = scope === "world";
  const [fog, setFog] = useState(!isWorld), [dungeonFog, setDungeonFog] = useState(!isWorld);
  const [preview, setPreview] = useState(null);
  const [grid, setGrid] = useState(true), [markers, setMarkers] = useState(true);
  const [showArt, setShowArt] = useState(false);
  const [selected, setSelected] = useState(null), [focus, setFocus] = useState(null);
  const [revision, setRevision] = useState(0);
  const [result, setResult] = useState(null);
  const [pending, setPending] = useState("");
  const [actionError, setActionError] = useState("");
  const [conflict, setConflict] = useState(false);
  const requestKey = JSON.stringify([id, scope, fog, dungeonFog, preview, revision, isWorld ? null : turnRevision]);
  const current = result?.key === requestKey ? result : null;
  const data = current?.data;
  const atlas = data?.atlas;
  const full = !fog && !dungeonFog;
  const artUrl = showArt ? data?.art_url : "";
  const editing = isWorld && Boolean(draft);
  useEffect(() => {
    if (editing) return;
    const controller = new AbortController();
    api.worldAtlas(scope, id, { fog, dungeonFog, preview }, controller.signal).then(data => {
      if (!controller.signal.aborted) setResult({ key: requestKey, data: data.ok ? data : null, error: data.ok ? "" : data.error });
    }).catch(error => {
      if (!controller.signal.aborted) setResult({ key: requestKey, error: error.message });
    });
    return () => controller.abort();
  }, [scope, id, fog, dungeonFog, preview, requestKey, editing]);

  function resetSelection() { setSelected(null); setFocus(null); }
  function changeFog(setter, value) {
    setConflict(false); setActionError("");
    resetSelection();
    setter(value);
  }
  function previewDiscovery(cell) {
    resetSelection();
    setPreview(cell);
    setFog(true);
    setDungeonFog(true);
  }
  async function mutate(kind, body) {
    if (!isWorld || pending) return;
    setPending(kind);
    setActionError("");
    try {
      const request = { ...body, base_revision: data?.revision };
      const response = kind === "drawing" ? await api.drawAtlas(id, request) : await api.regenerateAtlas(id, request);
      if (response.httpStatus === 409) { setConflict(true); return; }
      if (!response.ok) throw new Error(response.error);
      if (kind === "drawing") setShowArt(true);
      else {
        resetSelection();
        setShowArt(false);
        setPreview(null);
        onWorldUpdated?.();
      }
      setRevision(n => n + 1);
    } catch (error) {
      setActionError(error.message);
    } finally { setPending(""); }
  }
  async function saveEdits(patch) {
    if (!editing || draft.saving) return;
    setDraft(current => ({ ...current, saving: true, error: "" }));
    try {
      const response = await api.editAtlas(id, patch);
      if (response.httpStatus === 409) {
        setDraft(current => ({ ...current, saving: false, conflict: true }));
        return;
      }
      if (!response.ok) throw new Error(response.error);
      setResult({ key: requestKey, data: response });
      setDraft(null);
      onWorldUpdated?.();
    } catch (error) {
      setDraft(current => ({ ...current, saving: false, error: error.message }));
    }
  }
  async function reloadDraft() {
    setDraft(current => ({ ...current, saving: true }));
    try {
      const fresh = await api.worldAtlas("world", id, { fog: false, dungeonFog: false });
      if (!fresh.ok) throw new Error(fresh.error);
      setResult({ key: requestKey, data: fresh });
      setDraft(startMapDraft(fresh));
    } catch (error) {
      setDraft(current => ({ ...current, saving: false, error: error.message }));
    }
  }
  if (editing) return <WorldMapEditor draft={draft} setDraft={setDraft} onSave={saveEdits} onClose={() => setDraft(null)}
    onReload={reloadDraft} grid={grid} setGrid={setGrid} />;
  return <div className="atlas-layout">
    <div className="atlas-map-panel">
      {atlas ? <WorldMapViewport key={`${atlas.width}:${atlas.height}:${data.seed ?? ""}`} atlas={atlas}
        grid={grid} markers={markers} artUrl={artUrl} selected={selected} onSelect={setSelected} focus={focus} currentHex={data.current_hex} />
        : <div className="atlas-placeholder" role="status">{current ? (current.error || t("noAtlas")) : t("loading")}
          {current?.error && <button className="btn" onClick={() => setRevision(n => n + 1)}>{t("retry")}</button>}</div>}
      {atlas && <div className="atlas-map-footer">
        <span>{t("tileCount", { visible: atlas.tiles.length, total: atlas.width * atlas.height })}</span>
        <span>{t("siteCount", { total: atlas.sites.length })}</span>
        <span>{atlas.width} × {atlas.height}</span>
        {data.current_hex && <button className="btn small" onClick={() => { setSelected(data.current_hex); setFocus({ ...data.current_hex }); }}>
          <Icon name="target" size={14} />{t("currentHex")}</button>}
      </div>}
    </div>
    <aside className="atlas-sidebar" aria-label={t("controls")}>
      {isWorld && full && data?.revision && <section className="atlas-section">
        <button className="btn primary" disabled={!!pending || conflict} onClick={() => {
          setActionError(""); setDraft(startMapDraft(data));
        }}><Icon name="pen" size={14} />{t("manual.open")}</button>
      </section>}
      <details className="atlas-section" open>
        <summary>{t("layers")}</summary>
        <Toggle checked={grid} onChange={setGrid}>{t("grid")}</Toggle>
        <Toggle checked={markers} onChange={setMarkers}>{t("markers")}</Toggle>
        {data?.art_url && <Toggle checked={showArt} onChange={setShowArt}>{t("illustration")}</Toggle>}
      </details>
      {atlas && <Inspector atlas={atlas} selected={selected} onFocus={cell => { setSelected(cell); setFocus(cell); }}
        onPreview={isWorld && !pending ? previewDiscovery : null} />}
      <details className="atlas-section" open={isWorld}>
        <summary>{t("debug")}</summary>
        <Toggle checked={fog} disabled={!!pending} onChange={value => changeFog(setFog, value)}>{t("fog")}</Toggle>
        <Toggle checked={dungeonFog} disabled={!!pending} onChange={value => changeFog(setDungeonFog, value)}>{t("dungeonFog")}</Toggle>
        <p className="atlas-note">{t(isWorld ? "previewHint" : "debugHint")}</p>
        {isWorld && preview && <button className="btn small" onClick={() => { resetSelection(); setPreview(null); }}>{t("resetPreview")}</button>}
      </details>
      {isWorld && data?.settings && <Generator key={JSON.stringify([data.seed, data.settings])} settings={data.settings}
        seed={data.seed} busy={!!pending || conflict} onGenerate={body => mutate("generating", body)} />}
      {isWorld && atlas && <section className="atlas-section">
        <h3>{t("illustration")}</h3>
        <button className="btn" disabled={!imageEnabled || !full || !!pending || conflict} onClick={() => mutate("drawing", { seed: data.seed, settings: data.settings, ...binding })}>
          <Icon name="image" size={14} />{t("draw")}
        </button>
        <p className="atlas-note">{t(!imageEnabled ? "artDisabled" : full ? "artHint" : "artFogHint")}</p>
      </section>}
      {(pending || actionError) && <p className={actionError ? "notice notice--error" : "atlas-note"} role={actionError ? "alert" : "status"}>
        {actionError || t(pending)}</p>}
      {conflict && <div className="atlas-edit-error" role="alert">
        <p>{t("manual.updated")}</p>
        <button className="btn small" onClick={() => { setConflict(false); setRevision(n => n + 1); }}>{t("manual.reload")}</button>
      </div>}
      {atlas && <details className="atlas-section">
        <summary>{t("legend")}</summary>
        <ul className="atlas-legend">{Object.entries(biomeColors).map(([biome, color]) => <li key={biome}>
          <i style={{ backgroundColor: color }} />{t("biomes." + biome)}</li>)}</ul>
      </details>}
    </aside>
  </div>;
}

export default function WorldMapScreen({ chatId, chatTitle, chatWorldId, chatWorldTitle, worlds, initialWorldId, loading, imageEnabled,
  turnRevision, onOpenLibrary, binding, onWorldUpdated, drafts, setDrafts }) {
  const { t } = useTranslation("atlas");
  const [choice, setChoice] = useState(() => {
    const worldId = initialWorldId || drafts.keys().next().value;
    return worldId ? "world:" + worldId : "";
  });
  const mapWorlds = chatId && chatWorldId && !worlds.some(world => world.id === chatWorldId)
    ? [{ id: chatWorldId, title: chatWorldTitle }, ...worlds] : worlds;
  const choices = [
    ...(chatId ? [{ key: "chat:" + chatId, id: chatId, scope: "chat", title: t("campaign", { title: chatTitle || t("activeChat") }) }] : []),
    ...mapWorlds.map(world => ({ key: "world:" + world.id, id: world.id, scope: "world", title: t("editor", { title: world.title || world.id }) })),
  ];
  const source = choices.find(item => item.key === choice) || (!loading && choices[0]);
  const sourceKey = source?.key;
  useEffect(() => {
    if (sourceKey && sourceKey !== choice) setChoice(sourceKey);
  }, [sourceKey, choice]);
  return <main className="atlas-screen">
    <div className="atlas-heading">
      <h2><Icon name="map" size={21} />{t("title")}</h2>
      {!!choices.length && <select className="control" aria-label={t("source")} value={source?.key || ""}
        onChange={e => setChoice(e.target.value)}>
        {!source && <option value="">{t("loading")}</option>}
        {choices.map(item => <option key={item.key} value={item.key}>{item.title}{item.scope === "world" && drafts.has(item.id) ? " · " + t("manual.draft") : ""}</option>)}
      </select>}
    </div>
    {source ? <AtlasPanel key={source.key} scope={source.scope} id={source.id} imageEnabled={imageEnabled}
      turnRevision={turnRevision} binding={binding} onWorldUpdated={onWorldUpdated} draft={source.scope === "world" && drafts.get(source.id)}
      setDraft={update => setDrafts(previous => {
        const next = new Map(previous);
        if (typeof update === "function") {
          if (previous.has(source.id)) next.set(source.id, update(previous.get(source.id)));
        } else if (update === null) next.delete(source.id);
        else next.set(source.id, update);
        return next;
      })} />
      : <div className="atlas-placeholder" role="status">{t(loading ? "loading" : "noWorld")}
        {!loading && <button className="btn" onClick={onOpenLibrary}>{t("library")}</button>}</div>}
  </main>;
}
