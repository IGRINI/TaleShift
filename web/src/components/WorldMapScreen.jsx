import { useContext, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { atlasCommand, movementLabel } from "../movement.js";
import { api } from "../api.js";
import { atlasBiomes, artPending, biomeId, biomeLabel } from "../atlasGeneration.js";
import { VisibilityContext } from "../devSettings.js";
import { questMarkers } from "../questMap.js";
import { startMapDraft } from "../worldMapEdits.js";
import { atlasGeography, atlasStates, featuresAt, mapSiteKind } from "../worldMapGeography.js";
import { AtlasScale } from "./AtlasGenerationFields.jsx";
import AtlasArtFiles from "./AtlasArtFiles.jsx";
import AtlasArtStatus from "./AtlasArtStatus.jsx";
import Icon from "./Icon.jsx";
import WorldMapViewport, { QuestBadge } from "./WorldMapViewport.jsx";
import WorldMapEditor from "./WorldMapEditor.jsx";
import "./world-map.css";

function Toggle({ checked, onChange, children, disabled }) {
  return <label className="atlas-toggle"><input type="checkbox" checked={checked} disabled={disabled}
    onChange={e => onChange(e.target.checked)} />{children}</label>;
}

function useTravelPreview(chatId, selected, revision, mode) {
  const [result, setResult] = useState(null);
  const [retry, setRetry] = useState(0);
  const { x, y } = selected || {};
  const key = JSON.stringify([chatId, x, y, mode, revision, retry]);
  useEffect(() => {
    if (!chatId || x == null || y == null) return;
    const controller = new AbortController();
    api.atlasTravel(chatId, { x, y, mode }, controller.signal).then(data => {
      if (!controller.signal.aborted) setResult({ key, data: data.ok ? data : { error: true } });
    }).catch(() => {
      if (!controller.signal.aborted) setResult({ key, data: { error: true } });
    });
    return () => controller.abort();
  }, [chatId, x, y, key, mode]);
  return { preview: result?.key === key ? result.data : null, retry: () => setRetry(n => n + 1) };
}

function TravelAction({ onReturn, busy, preview, retry, landing, onLanding, depart }) {
  const { t } = useTranslation("atlas");
  if (!preview) return <p className="atlas-note" role="status">{t("travel.planning")}</p>;
  if (preview.error) return <button className="btn small" onClick={retry}>{t("retry")}</button>;
  const { unavailable, gateway, landings } = preview;
  const trip = landing || preview.trip;
  const picker = landings?.length > 0 && <label className="atlas-landing">
    {t("travel.landing")}
    <select className="control" disabled={busy} value={landing?.place_id || ""}
      onChange={event => onLanding(landings.find(place => place.place_id === event.target.value))}>
      {preview.trip && <option value="">{t("travel.defaultDestination")}</option>}
      {landings.map(place => <option key={place.place_id} value={place.place_id}>{place.name}</option>)}
    </select>
  </label>;
  if (!trip) return <>
    {picker}
    <p className="atlas-note">{picker ? t("travel.chooseLanding") : t("travel." + unavailable, { name: gateway?.title })}</p>
    {unavailable === "gateway" && gateway && <button className="btn small" disabled={busy}
      onClick={() => onReturn(gateway)}>{t("travel.return", { name: gateway.title })}</button>}
  </>;
  const method = movementLabel(t, { id: trip.mode, transport: trip.transport });
  const teleport = trip.mode === "teleport";
  const duration = teleport ? t("travel.instant") : t("travel.duration", { hours: Math.floor(trip.minutes / 60), minutes: trip.minutes % 60 });
  return <div className="atlas-trip">
    {picker}
    <strong>{method}</strong>
    <span>{t("travel.distance", { km: trip.kilometers })} · {duration}</span>
    <button type="button" className="btn" disabled={busy} onClick={depart}><Icon name={trip.mode === "walk" ? "walk" : "map"} size={15} />{t(landing ? "travel.fly" : teleport ? "travel.teleportGo" : "travel.go")}</button>
  </div>;
}

function TerritorySummary({ area, inspect }) {
  const { t } = useTranslation("atlas");
  const { name, color, reputation, state, house } = area;
  return <span className="atlas-state">
    <i aria-hidden="true" style={{ backgroundColor: color }} />
    <span>{inspect ? t(state ? "politics.estate" : "politics.state", { name }) : name}</span>
    {reputation && <small>{t("politics.reputation", {
      standing: reputation.standing > 0 ? "+" + reputation.standing : reputation.standing,
      fame: reputation.fame,
    })}</small>}
    {state && !inspect && <small>{[house?.name, state.name].filter(Boolean).join(" · ")}</small>}
  </span>;
}

function PoliticalDetails({ state, estate }) {
  const { t } = useTranslation("atlas");
  const { government, ruler } = state;
  const person = row => row?.id === "player" ? t("politics.player") : [row?.title, row?.name].filter(Boolean).join(" ");
  const fields = pairs => <dl className="atlas-government">
    {pairs.filter(([, value]) => value).map(([field, value]) => <div key={field}>
      <dt>{t("politics." + field)}</dt><dd>{value}</dd>
    </div>)}
  </dl>;
  return <div className="atlas-politics">
    <TerritorySummary area={state} inspect />
    {government && fields([
      ["form", government.form && t("politics.forms." + government.form, { defaultValue: government.form })],
      ["ruler", person(ruler)], ["capital", government.capital],
    ])}
    {estate && <>
      <TerritorySummary area={estate} inspect />
      {fields([
        ["title", estate.title], ["holder", person(estate.holder)], ["house", estate.house?.name],
        ["head", estate.head?.id !== estate.holder?.id && person(estate.head)],
        ["overlord", estate.overlord?.name], ["seat", estate.house?.seat],
      ])}
    </>}
  </div>;
}

function PoliticalLegend({ territories, showHoldings, selected, onFocus }) {
  const { t } = useTranslation("atlas");
  const [query, setQuery] = useState("");
  const areas = showHoldings ? territories.holdings : territories.states;
  const active = showHoldings ? territories.estateAt(selected) : territories.at(selected);
  const search = areas.length > 8 && query.trim().toLowerCase();
  const searchLabel = t(showHoldings ? "politics.search" : "politics.searchStates");
  const matches = search ? areas.filter(area =>
    [area.name, area.house?.name, area.state?.name].some(value => value?.toLowerCase().includes(search))) : areas;
  return <details className="atlas-section" open>
    <summary>{t(showHoldings ? "politics.holdings" : "politics.legend")}</summary>
    {showHoldings && <p className="atlas-note">{t("politics.holdingsHint")}</p>}
    {areas.length > 8 && <input type="search" className="control atlas-state-filter" value={query}
      placeholder={searchLabel} aria-label={searchLabel} onChange={event => setQuery(event.target.value)} />}
    {!matches.length && <p className="atlas-note">{t("politics.noMatch")}</p>}
    <div className="atlas-states">
      {matches.map(area => <button key={area.id} type="button" aria-current={active === area}
        title={t("politics.locate", { name: area.name })} onClick={() => onFocus(area.focus)}>
        <TerritorySummary area={area} />
        <Icon name="target" size={14} />
      </button>)}
    </div>
  </details>;
}

function Inspector({ atlas, geography, state, estate, selected, onFocus, onPreview, travel, quests }) {
  const { t, i18n } = useTranslation("atlas");
  const sites = useMemo(() => [...atlas.sites].sort((a, b) => a.name.localeCompare(b.name, i18n.language)), [atlas.sites, i18n.language]);
  const factions = useMemo(() => new Map((atlas.factions || []).map(row => [row.id, row])), [atlas.factions]);
  const tile = selected && atlas.tiles.find(cell => cell.x === selected.x && cell.y === selected.y);
  const biome = tile && atlasBiomes(atlas).find(row => row.id === biomeId(tile));
  const region = tile?.region_id && atlas.regions?.find(row => row.id === tile.region_id);
  const atCell = selected ? sites.filter(site => site.x === selected.x && site.y === selected.y) : [];
  return <section className="atlas-section">
    <h3>{t("inspect")}</h3>
    <select className="control" value={atCell[0]?.place_id || ""} aria-label={t("chooseSite")} onChange={e => {
      const site = sites.find(row => row.place_id === e.target.value);
      if (site) onFocus({ x: site.x, y: site.y });
    }}>
      <option value="">{t("chooseSite")}</option>
      {sites.map(site => <option key={site.place_id} value={site.place_id}>
        {[site.name, t("kinds." + mapSiteKind(site, geography)), factions.get(site.faction_id)?.name].filter(Boolean).join(" · ")}
      </option>)}
    </select>
    {selected ? <>
      <div className="atlas-cell-caption"><code>{selected.x}, {selected.y}</code>
        <span><i style={{ backgroundColor: biome?.color }} />{tile ? biomeLabel(t, biome) : t("unseen")}</span>
        {tile && featuresAt(geography, tile).map(feature => <span key={feature}>{t("geography." + feature)}</span>)}
      </div>
      {state && <PoliticalDetails state={state} estate={estate} />}
      {quests?.map(quest => <div key={quest.id} className="atlas-quest">
        <svg aria-hidden="true" viewBox="-4 -4 8 8"><QuestBadge /></svg>
        <span>{quest.title} · {t("game:questJournal.status." + quest.status)}</span>
      </div>)}
      {travel && <TravelAction key={selected.x + ":" + selected.y} selected={selected} {...travel} />}
      {region && <p>{region.name}</p>}
      {biome?.description && <p className="atlas-note">{biome.description}</p>}
      {atCell.map(site => {
        const faction = factions.get(site.faction_id);
        return <article className="atlas-site" key={site.place_id}>
          <span>{t("kinds." + mapSiteKind(site, geography))}</span><h4>{site.name}</h4>
          {site.description && <p className="atlas-site-prose">{site.description}</p>}
          {site.notes?.length > 0 && <><h5>{t("siteNotes")}</h5>
            <ul>{site.notes.map((note, i) => <li className="atlas-site-prose" key={i}>{note}</li>)}</ul></>}
          {faction && (faction.id !== state?.id || faction.culture || faction.architecture) && <dl className="atlas-site-faction">
            {faction.id !== state?.id && <><dt>{t("faction")}</dt><dd>{faction.name}</dd></>}
            {faction.culture && <><dt>{t("culture")}</dt><dd>{faction.culture}</dd></>}
            {faction.architecture && <><dt>{t("architecture")}</dt><dd>{faction.architecture}</dd></>}
          </dl>}
          {!!site.floors && <p>{t("floors", { floors: site.floors })}</p>}
          {site.buildings?.length > 0 && <><h5>{t("buildings")}</h5>
            <ul>{site.buildings.map(building => <li key={building}>{t("building." + building, { defaultValue: building })}</li>)}</ul></>}
          {onPreview && <button className="btn small" onClick={() => onPreview({ ...selected, place_id: site.place_id })}>{t("previewSite")}</button>}
        </article>;
      })}
      {onPreview && <button className="btn small" onClick={() => onPreview(selected)}>{t("previewTerrain")}</button>}
    </> : <p className="atlas-note">{t("inspectHint")}</p>}
  </section>;
}

function AtlasPanel({ scope, id, turnRevision, imageEnabled, binding, onWorldUpdated, canEdit, draft, setDraft, travel, quests, initialHex }) {
  const { t } = useTranslation("atlas");
  const isWorld = scope === "world";
  const [fog, setFog] = useState(!isWorld), [dungeonFog, setDungeonFog] = useState(!isWorld);
  const [preview, setPreview] = useState(null);
  const [grid, setGrid] = useState(true), [markers, setMarkers] = useState(true);
  const [showLabels, setShowLabels] = useState(true);
  const [showGeography, setShowGeography] = useState(true);
  const [showStates, setShowStates] = useState(true);
  const [holdingsMode, setHoldingsMode] = useState(false);
  const [showArt, setShowArt] = useState(true);
  const [selected, setSelected] = useState(initialHex), [focus, setFocus] = useState(initialHex);
  const [showQuests, setShowQuests] = useState(true);
  const [revision, setRevision] = useState(0);
  const [result, setResult] = useState(null);
  const [pending, setPending] = useState("");
  const [actionError, setActionError] = useState("");
  const [conflict, setConflict] = useState(false);
  const campaignRevision = isWorld ? null : (travel?.busy ? "pending" : turnRevision);
  const requestKey = JSON.stringify([id, scope, fog, dungeonFog, preview, revision]);
  const current = result?.key === requestKey ? result : null;
  const data = current?.data;
  const atlas = data?.atlas;
  const campaign = !isWorld && atlas && current.campaignRevision === campaignRevision ? travel : null;
  const route = useTravelPreview(campaign?.chatId, selected, campaignRevision, campaign?.movementMode);
  const plan = campaign && route.preview?.plan;
  const [pickedLanding, setPickedLanding] = useState(null);
  const landing = route.preview?.landings?.includes(pickedLanding) ? pickedLanding
    : !route.preview?.trip ? route.preview?.landings?.[0] : null;
  const trip = landing ? { ...plan, ...landing } : route.preview?.trip;
  function depart() {
    if (campaign && trip) campaign.onTravel(atlasCommand(t, trip, landing));
  }
  const geography = useMemo(() => atlasGeography(atlas), [atlas]);
  const territories = useMemo(() => atlasStates(atlas, geography.tiles, data?.reputation, {
    politics: data?.politics, estates: data?.estates,
  }), [atlas, geography, data?.reputation, data?.politics, data?.estates]);
  const hasHoldings = territories.holdings.length > 0;
  const showHoldings = showStates && hasHoldings && holdingsMode;
  const targets = useMemo(() => questMarkers(quests, geography.tiles), [quests, geography]);
  const selectedTarget = selected && targets.find(({ hex }) => hex.x === selected.x && hex.y === selected.y);
  const full = !fog && !dungeonFog;
  const artUrl = showArt && data?.art_url && !isWorld && fog
    ? data.art_url + "&turn=" + encodeURIComponent(current.campaignRevision)
    : showArt ? data?.art_url : "";
  const editing = canEdit && isWorld && Boolean(draft);
  useEffect(() => {
    if (editing) return;
    const controller = new AbortController();
    api.worldAtlas(scope, id, { fog, dungeonFog, preview }, controller.signal).then(data => {
      if (!controller.signal.aborted) setResult({ key: requestKey, campaignRevision, data: data.ok ? data : null, error: data.ok ? "" : data.error });
    }).catch(error => {
      if (!controller.signal.aborted) setResult({ key: requestKey, error: error.message });
    });
    return () => controller.abort();
  }, [scope, id, fog, dungeonFog, preview, requestKey, editing, campaignRevision]);
  const rendering = artPending(data?.art_status);
  useEffect(() => {
    if (!isWorld || !rendering || editing) return;
    const controller = new AbortController();
    let timer;
    async function poll() {
      try {
        const summary = await api.worldAtlasSummary(id, controller.signal);
        if (controller.signal.aborted) return;
        if (!summary.ok) throw new Error(summary.error);
        if (artPending(summary.art_status)) {
          setResult(old => old?.key === requestKey ? { ...old, data: { ...old.data, art_status: summary.art_status } } : old);
          timer = setTimeout(poll, 2000);
        } else setRevision(n => n + 1);
      } catch (error) {
        if (!controller.signal.aborted) {
          setActionError(error.message);
          timer = setTimeout(poll, 5000);
        }
      }
    }
    timer = setTimeout(poll, 1500);
    return () => { controller.abort(); clearTimeout(timer); };
  }, [isWorld, id, rendering, editing, requestKey]);

  function resetSelection() { setSelected(null); setFocus(null); }
  function focusHex({ x, y }) { setSelected({ x, y }); setFocus({ x, y }); }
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
  async function draw() {
    if (!isWorld || pending) return;
    setPending("drawing");
    setActionError("");
    try {
      const response = await api.drawAtlas(id, { seed: data.seed, settings: data.settings, base_revision: data.revision, ...binding });
      if (response.httpStatus === 409) { setConflict(true); return; }
      if (!response.ok) throw new Error(response.error);
      setShowArt(true);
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
    onReload={reloadDraft} grid={grid} setGrid={setGrid} showGeography={showGeography} setShowGeography={setShowGeography}
    showLabels={showLabels} setShowLabels={setShowLabels} />;
  return <div className="atlas-layout">
    <div className="atlas-map-panel">
      {atlas ? <WorldMapViewport key={`${atlas.width}:${atlas.height}:${data.seed ?? ""}`} atlas={atlas}
        geography={geography} showGeography={showGeography} grid={grid} markers={markers} showLabels={showLabels} artUrl={artUrl}
        territories={showStates ? territories : undefined} showHoldings={showHoldings}
        selected={selected} onSelect={setSelected} focus={focus} currentHex={data.current_hex}
        questTargets={showQuests ? targets : []}
        selectionAction={campaign && trip && <button className="btn primary" type="button" disabled={campaign.busy}
          onClick={depart} title={landing?.name || movementLabel(t, { id: trip.mode, transport: trip.transport })}><Icon name={landing ? "map" : "walk"} size={15} />{t(landing ? "travel.fly" : "travel.go")}</button>} />
        : <div className="atlas-placeholder" role="status">{current ? (current.error || t("noAtlas")) : t("loading")}
          {current?.error && <button className="btn" onClick={() => setRevision(n => n + 1)}>{t("retry")}</button>}</div>}
      {atlas && <div className="atlas-map-footer">
        <span>{t("tileCount", { visible: atlas.tiles.length, total: atlas.width * atlas.height })}</span>
        <span>{t("siteCount", { total: atlas.sites.length })}</span>
        <span>{atlas.width} × {atlas.height}</span>
        <AtlasScale settings={atlas} />
        {data.current_hex && <button className="btn small" onClick={() => { setSelected(data.current_hex); setFocus({ ...data.current_hex }); }}>
          <Icon name="target" size={14} />{t("currentHex")}</button>}
      </div>}
    </div>
    <aside className="atlas-sidebar" aria-label={t("controls")}>
      <details className="atlas-section" open>
        <summary>{t("layers")}</summary>
        <Toggle checked={grid} onChange={setGrid}>{t("grid")}</Toggle>
        <Toggle checked={markers} onChange={setMarkers}>{t("markers")}</Toggle>
        {targets.length > 0 && <Toggle checked={showQuests} onChange={setShowQuests}>
          <svg aria-hidden="true" width="16" height="16" viewBox="-4 -4 8 8"><QuestBadge /></svg>{t("questTargets")}
        </Toggle>}
        <Toggle checked={showLabels} onChange={setShowLabels}>{t("labels")}</Toggle>
        {territories.states.length > 0 && <Toggle checked={showStates} onChange={setShowStates}>{t("politics.layer")}</Toggle>}
        {showStates && hasHoldings && <div className="atlas-tool-switch" role="group" aria-label={t("politics.layer")}>
          <button type="button" className="btn small" aria-pressed={!showHoldings} onClick={() => setHoldingsMode(false)}>{t("politics.legend")}</button>
          <button type="button" className="btn small" aria-pressed={showHoldings} onClick={() => setHoldingsMode(true)}>{t("politics.holdings")}</button>
        </div>}
        {geography.hasFeatures && <Toggle checked={showGeography} onChange={setShowGeography}>{t("geography.layer")}</Toggle>}
        {data?.art_url && <Toggle checked={showArt} onChange={setShowArt}>{t("illustration")}</Toggle>}
      </details>
      {atlas && <Inspector atlas={atlas} geography={geography} state={territories.at(selected)} estate={territories.estateAt(selected)}
        selected={selected} onFocus={focusHex}
        quests={selectedTarget?.quests}
        travel={campaign && { ...campaign, ...route, landing, onLanding: setPickedLanding, depart }}
        onPreview={isWorld && !pending ? previewDiscovery : null} />}
      {showStates && territories.states.length > 0 && <PoliticalLegend key={String(showHoldings)} territories={territories}
        showHoldings={showHoldings} selected={selected} onFocus={focusHex} />}
      <details className="atlas-section">
        <summary>{t("debug")}</summary>
        <Toggle checked={fog} disabled={!!pending} onChange={value => changeFog(setFog, value)}>{t("fog")}</Toggle>
        <Toggle checked={dungeonFog} disabled={!!pending} onChange={value => changeFog(setDungeonFog, value)}>{t("dungeonFog")}</Toggle>
        <p className="atlas-note">{t(isWorld ? "previewHint" : "debugHint")}</p>
        {isWorld && preview && <button className="btn small" onClick={() => { resetSelection(); setPreview(null); }}>{t("resetPreview")}</button>}
        {canEdit && isWorld && full && data?.revision && <>
          <button type="button" className="btn" disabled={!!pending || conflict} onClick={() => {
            setActionError(""); setDraft(startMapDraft(data));
          }}><Icon name="pen" size={14} />{t("manual.open")}</button>
          <p className="atlas-note">{t("manual.scope")}</p>
        </>}
      </details>
      {isWorld && atlas && <section className="atlas-section">
        <h3>{t("illustration")}</h3>
        <button className="btn" disabled={!imageEnabled || !full || !!pending || conflict || rendering} onClick={draw}>
          <Icon name="image" size={14} />{t("draw")}
        </button>
        <p className="atlas-note">{t(!full ? "artFogHint" : imageEnabled ? "artHint" : "artDisabled")}</p>
        {full && data.revision && <AtlasArtFiles id={id} revision={data.revision} binding={binding}
          disabled={!!pending || conflict} onBusy={setPending} onError={setActionError} onConflict={() => setConflict(true)}
          onUploaded={response => {
            setShowArt(true);
            setResult({ key: requestKey, data: response });
            onWorldUpdated?.();
          }} />}
        <AtlasArtStatus state={data?.art_status} suppressFailure={pending || actionError || conflict} />
      </section>}
      {(pending || actionError) && <p className={actionError ? "notice notice--error" : "atlas-note"} role={actionError ? "alert" : "status"}>
        {actionError || t(pending)}</p>}
      {conflict && <div className="atlas-edit-error" role="alert">
        <p>{t("manual.updated")}</p>
        <button className="btn small" onClick={() => { setConflict(false); setRevision(n => n + 1); }}>{t("manual.reload")}</button>
      </div>}
      {atlas && <details className="atlas-section">
        <summary>{t("legend")}</summary>
        <ul className="atlas-legend">{atlasBiomes(atlas).map(row => <li key={row.id} title={row.description}>
          <i style={{ backgroundColor: row.color }} />{biomeLabel(t, row)}</li>)}
          {geography.rivers.size > 0 && <li><svg aria-hidden="true" viewBox="0 0 16 12"><path d="M1 10Q5 10 6 6T15 2" fill="none" stroke={geography.waterColor} strokeWidth="2.7" /></svg>{t("geography.river")}</li>}
          {geography.roads.size > 0 && <li><svg aria-hidden="true" viewBox="0 0 16 12"><path d="M1 9Q8 9 15 3" fill="none" stroke="#ebcf96" strokeWidth="2" /></svg>{t("geography.road")}</li>}
          {geography.bridges.size > 0 && <li><svg aria-hidden="true" viewBox="0 0 16 12"><path d="M5 0Q7 6 11 12" fill="none" stroke={geography.waterColor} strokeWidth="3" /><path d="M2 5h12v3H2z" fill="#f3d9aa" stroke="#765638" /></svg>{t("geography.bridge")}</li>}
          {geography.lakes.size > 0 && <li><svg aria-hidden="true" viewBox="0 0 16 12"><ellipse cx="8" cy="6" rx="7" ry="4.3" fill={geography.waterColor} stroke="#c6d9db" /><path d="M4 6q2 1.4 4 0t4 0" fill="none" stroke="white" /></svg>{t("geography.lake")}</li>}
          {geography.islands.size > 0 && <li><svg aria-hidden="true" viewBox="0 0 16 12"><path d="m2 6 3-4 6 1 3 4-4 3-6-1Z" fill="#728474" stroke="#f5e8c9" /></svg>{t("geography.island")}</li>}
        </ul>
      </details>}
    </aside>
  </div>;
}

export default function WorldMapScreen({ chatId, chatTitle, chatWorldId, chatWorldTitle, worlds, initialWorldId, quests, initialHex, initialCampaign, loading, imageEnabled,
  turnRevision, onOpenLibrary, binding, onWorldUpdated, drafts, setDrafts, onTravel, onReturn, busy, movementMode }) {
  const { t } = useTranslation("atlas");
  const { mapEditor } = useContext(VisibilityContext);
  const [choice, setChoice] = useState(() => {
    if (initialHex || initialCampaign) return "chat:" + chatId;
    const worldId = initialWorldId || (mapEditor && drafts.keys().next().value);
    return worldId ? "world:" + worldId : "";
  });
  const mapWorlds = chatId && chatWorldId && !worlds.some(world => world.id === chatWorldId)
    ? [{ id: chatWorldId, title: chatWorldTitle }, ...worlds] : worlds;
  const choices = [
    ...(chatId ? [{ key: "chat:" + chatId, id: chatId, scope: "chat", title: t("campaign", { title: chatTitle || t("activeChat") }) }] : []),
    ...mapWorlds.map(world => ({ key: "world:" + world.id, id: world.id, scope: "world", title: t("libraryWorld", { title: world.title || world.id }) })),
  ];
  const source = choices.find(item => item.key === choice) || ((!loading || (!choice && chatId)) && choices[0]);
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
        {choices.map(item => <option key={item.key} value={item.key}>{item.title}{mapEditor && item.scope === "world" && drafts.has(item.id) ? " · " + t("manual.draft") : ""}</option>)}
      </select>}
      {source?.scope === "chat" && chatWorldId && <button className="btn small" type="button" onClick={() => setChoice("world:" + chatWorldId)}>
        {t("setup.openWorld")}
      </button>}
    </div>
    {source ? <AtlasPanel key={source.key} canEdit={mapEditor} scope={source.scope} id={source.id} imageEnabled={imageEnabled}
      quests={source.scope === "chat" ? quests : []} initialHex={source.scope === "chat" ? initialHex : null}
      travel={onTravel && { chatId, onTravel, onReturn, busy, movementMode }}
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
        {!loading && onOpenLibrary && <button className="btn" onClick={onOpenLibrary}>{t("library")}</button>}</div>}
  </main>;
}
