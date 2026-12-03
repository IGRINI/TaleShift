import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { atlasBiomes, biomeId, biomeLabel } from "../atlasGeneration.js";
import { changesMapArt, isSettlement, isWater, mapPatch, newSite, paintCells, putSite, reviseMap, siteAt, siteIssue, siteKinds, undoMapEdit, withKind } from "../worldMapEdits.js";
import { atlasGeography, featuresAt, mapSiteKind } from "../worldMapGeography.js";
import { draftLabels } from "../worldMapLabels.js";
import Icon from "./Icon.jsx";
import WorldMapViewport from "./WorldMapViewport.jsx";

function SiteFields({ site, factions, onChange, onMove, onRemove }) {
  const { t } = useTranslation("atlas");
  const buildings = t("building", { returnObjects: true });
  const codes = new Map(Object.entries(buildings).map(([code, label]) => [label, code]));
  return <div className="atlas-site-fields">
    <label>{t("manual.name")}<input className="control" value={site.name}
      onChange={event => onChange({ ...site, name: event.target.value })} /></label>
    <label>{t("manual.kind")}<select className="control" value={site.kind}
      onChange={event => onChange(withKind(site, event.target.value))}>
      {siteKinds.map(kind => <option value={kind} key={kind}>{t("kinds." + kind)}</option>)}
    </select></label>
    <label>{t("siteDescription")}<textarea className="control" rows={3} value={site.description || ""}
      onChange={event => onChange({ ...site, description: event.target.value })} /></label>
    <fieldset className="atlas-site-notes">
      <legend>{t("siteNotes")}</legend>
      {(site.notes || []).map((note, i) => <div key={i}>
        <textarea className="control" rows={2} aria-label={t("manual.noteNumber", { number: i + 1 })} value={note}
          onChange={event => onChange({ ...site, notes: site.notes.map((row, j) => j === i ? event.target.value : row) })} />
        <button className="btn small" aria-label={t("manual.removeNote", { number: i + 1 })}
          onClick={() => onChange({ ...site, notes: site.notes.filter((_, j) => j !== i) })}><Icon name="trash" size={14} /></button>
      </div>)}
      <button className="btn small" onClick={() => onChange({ ...site, notes: [...(site.notes || []), ""] })}>
        <Icon name="plus" size={14} />{t("manual.addNote")}
      </button>
    </fieldset>
    {isSettlement(site.kind) && factions?.length > 0 && <label>{t("faction")}
      <select className="control" value={site.faction_id || ""} onChange={event => onChange({ ...site, faction_id: event.target.value || null })}>
        <option value="">{t("manual.unassigned")}</option>
        {factions.map(faction => <option key={faction.id} value={faction.id}>{faction.name}</option>)}
      </select>
    </label>}
    {isSettlement(site.kind) && <label>{t("manual.buildings")}
      <textarea className="control" rows={4} value={site.buildings.map(b => Object.hasOwn(buildings, b) ? buildings[b] : b).join("\n")}
        onChange={event => onChange({ ...site, buildings: event.target.value.split("\n").map(line => codes.get(line) ?? line) })} />
    </label>}
    {site.kind === "dungeon" && <label>{t("manual.floors")}
      <input className="control" type="number" min="1" max="255" step="1" value={site.floors ?? ""}
        onChange={event => onChange({ ...site, floors: event.target.value === "" ? null : Number(event.target.value) })} />
    </label>}
    <div className="atlas-editor-actions">
      <button className="btn small" onClick={onMove}><Icon name="target" size={14} />{t("manual.move")}</button>
      <button className="btn small" onClick={onRemove}><Icon name="trash" size={14} />{t("manual.remove")}</button>
    </div>
  </div>;
}

export default function WorldMapEditor({ draft, setDraft, onSave, onClose, onReload, grid, setGrid, showGeography, setShowGeography, showLabels, setShowLabels }) {
  const { t, i18n } = useTranslation("atlas");
  const [tool, setTool] = useState("places");
  const [biome, setBiome] = useState("forest");
  const [selected, setSelected] = useState(null);
  const [focus, setFocus] = useState(null);
  const [movingId, setMovingId] = useState(null);
  const [issue, setIssue] = useState("");
  const { atlas } = draft;
  const catalog = useMemo(() => atlasBiomes(atlas), [atlas.biomes, draft.base]);
  const brush = catalog.find(row => row.id === biome) || catalog[0];
  const patch = useMemo(() => mapPatch(draft), [draft]);
  const changes = patch.tiles.length + patch.sites.length + patch.removed_sites.length;
  const topologyChanged = useMemo(() => {
    if (patch.tiles.some(tile => draft.base.tiles[tile.y * atlas.width + tile.x].biome !== tile.biome)) return true;
    if (atlas.sites === draft.base.sites) return false;
    const position = site => site.y * atlas.width + site.x;
    const previous = new Set(draft.base.sites.filter(site => isSettlement(site.kind)).map(position));
    const towns = atlas.sites.filter(site => isSettlement(site.kind));
    return towns.length !== previous.size || towns.some(site => !previous.has(position(site)));
  }, [patch.tiles, atlas.width, atlas.sites, draft.base]);
  const labels = useMemo(() => draftLabels(atlas, draft.base), [atlas, draft.base]);
  const portIds = atlas === draft.base ? atlas.port_ids : undefined;
  const geography = useMemo(() => atlasGeography({ ...atlas, port_ids: portIds }),
    [atlas.tiles, atlas.biomes, atlas.geography, atlas.width, atlas.height, atlas.river_color, atlas.surveyed_paths, atlas.path_bends, portIds]);
  const site = siteAt(atlas, selected);
  const tile = selected && atlas.tiles[selected.y * atlas.width + selected.x];
  const moving = movingId && atlas.sites.find(row => row.place_id === movingId);
  const siteOptions = useMemo(() => [...atlas.sites].sort((a, b) => a.name.localeCompare(b.name, i18n.language)), [atlas.sites, i18n.language]);

  function change(map) {
    setIssue("");
    setDraft(current => reviseMap(current, map));
  }
  function switchTool(value) {
    setIssue("");
    setMovingId(null);
    setTool(value);
  }
  function paint(cells) {
    if (draft.saving || !cells.length) return;
    if (!brush) return;
    const occupied = isWater(brush.terrain) ? new Set(atlas.sites.map(row => row.y * atlas.width + row.x)) : null;
    const valid = occupied ? cells.filter(cell => !occupied.has(cell.y * atlas.width + cell.x)) : cells;
    change(paintCells(atlas, valid, brush.terrain, brush.id));
    if (valid.length !== cells.length) setIssue("occupiedWater");
    setSelected(cells.at(-1));
  }
  function activate(cell) {
    if (draft.saving || !cell) return;
    setIssue("");
    const target = siteAt(atlas, cell);
    if (moving) {
      if (target && target.place_id !== moving.place_id) { setIssue("occupied"); return; }
      if (isWater(atlas.tiles[cell.y * atlas.width + cell.x].biome)) { setIssue("landRequired"); return; }
      if (cell.x !== moving.x || cell.y !== moving.y) change(putSite(atlas, { ...moving, ...cell }));
      setMovingId(null);
    } else if (tool === "paint") {
      paint([cell]);
      return;
    }
    setSelected(cell);
  }
  function save() {
    if (atlas.sites.length >= atlas.tiles.filter(cell => !isWater(cell.biome)).length) {
      setIssue("freeLand"); return;
    }
    for (const updated of patch.sites) {
      const problem = siteIssue(updated);
      if (problem) {
        switchTool("places");
        const cell = { x: updated.x, y: updated.y };
        setSelected(cell); setFocus(cell); setIssue(problem);
        return;
      }
    }
    onSave(patch);
  }
  return <div className="atlas-layout">
    <div className="atlas-map-panel">
      <WorldMapViewport atlas={atlas} labels={labels} showLabels={showLabels} geography={geography} showGeography={showGeography} grid={grid} markers selected={selected} onSelect={setSelected} onActivate={activate}
        onPaintStroke={tool === "paint" && !draft.saving ? paint : undefined} paintColor={brush?.color} focus={focus} />
      <div className="atlas-map-footer">
        <span>{moving ? t("manual.moveHint", { name: moving.name }) : t(tool === "paint" ? "manual.paintHint" : "manual.placeHint")}</span>
      </div>
    </div>
    <aside className="atlas-sidebar" aria-label={t("manual.title")}>
      <section className="atlas-section">
        <h3>{t("manual.title")}</h3>
        <div className="atlas-editor-actions">
          <button className="btn primary" disabled={!changes || draft.saving || draft.conflict} onClick={save}>
            <Icon name="check" size={14} />{t(draft.saving ? "manual.saving" : "manual.save")}
          </button>
          <button className="btn small" disabled={!draft.history.length || draft.saving} onClick={() => {
            setMovingId(null); setIssue(""); setDraft(undoMapEdit);
          }}>{t("manual.undo")}</button>
          <button className="btn small" disabled={draft.saving} onClick={onClose}>{t(changes ? "manual.discard" : "manual.done")}</button>
        </div>
        <p className="atlas-note" role="status">{t("manual.changeCount", { value: changes })}</p>
        <p className="atlas-note">{t("generatorScope")}</p>
        {draft.hasIllustration && changes > 0 && changesMapArt(draft.base, patch) && <p className="atlas-note">{t("manual.redraw")}</p>}
        {topologyChanged && <p className="atlas-note">{t("geography.afterPaint")}</p>}
        {draft.conflict && <div className="atlas-edit-error" role="alert">
          <p>{t("manual.conflict")}</p>
          <button className="btn small" disabled={draft.saving} onClick={onReload}>{t("manual.reloadDiscard")}</button>
        </div>}
        {(issue || draft.error) && <p className="notice notice--error" role="alert">{issue ? t("manual." + issue) : draft.error}</p>}
      </section>
      <fieldset className="atlas-editor-fields" disabled={draft.saving}>
        <section className="atlas-section">
          <div className="atlas-tool-switch" role="group" aria-label={t("manual.tools")}>
            {["places", "paint"].map(value => <button key={value} className="btn small" aria-pressed={tool === value}
              onClick={() => switchTool(value)}>{t("manual." + value)}</button>)}
          </div>
          {tool === "paint" && <div className="atlas-palette" role="group" aria-label={t("manual.biome")}>
            {catalog.map(row => <button key={row.id} className="btn small" title={row.description}
              aria-pressed={brush?.id === row.id} onClick={() => setBiome(row.id)}>
              <i style={{ backgroundColor: row.color }} />{biomeLabel(t, row)}</button>)}
          </div>}
          <label className="atlas-toggle"><input type="checkbox" checked={grid} onChange={event => setGrid(event.target.checked)} />{t("grid")}</label>
          <label className="atlas-toggle"><input type="checkbox" checked={showLabels} onChange={e => setShowLabels(e.target.checked)} />{t("labels")}</label>
          {geography.hasFeatures && <label className="atlas-toggle"><input type="checkbox" checked={showGeography} onChange={e => setShowGeography(e.target.checked)} />{t("geography.layer")}</label>}
        </section>
        {tool === "places" && <section className="atlas-section">
          <h3>{t("manual.place")}</h3>
          <select className="control" aria-label={t("chooseSite")} value={site?.place_id || ""} onChange={event => {
            const row = atlas.sites.find(s => s.place_id === event.target.value);
            if (row) {
              const cell = { x: row.x, y: row.y };
              setMovingId(null); setIssue(""); setSelected(cell); setFocus(cell);
            }
          }}>
            <option value="">{t("chooseSite")}</option>
            {siteOptions.map(row => <option key={row.place_id} value={row.place_id}>{row.name} · {t("kinds." + mapSiteKind(row, geography))}</option>)}
          </select>
          {moving ? <div className="atlas-editor-move">
            <p>{t("manual.moveHint", { name: moving.name })}</p>
            <button className="btn small" onClick={() => { setMovingId(null); setIssue(""); }}>{t("manual.cancelMove")}</button>
          </div> : tile && <div className="atlas-editor-place">
            <div className="atlas-cell-caption"><code>{tile.x}, {tile.y}</code><span>{biomeLabel(t, catalog.find(row => row.id === biomeId(tile)))}</span>
              {featuresAt(geography, tile).map(feature => <span key={feature}>{t("geography." + feature)}</span>)}
            </div>
            {site ? <SiteFields site={site} factions={atlas.factions} onChange={row => change(putSite(atlas, row))} onMove={() => { setMovingId(site.place_id); setIssue(""); }}
              onRemove={() => change({ ...atlas, sites: atlas.sites.filter(row => row.place_id !== site.place_id) })} />
              : <button className="btn small" disabled={isWater(tile.biome)}
                onClick={() => change(putSite(atlas, newSite(selected, t("manual.untitled"))))}>
                <Icon name="plus" size={14} />{t("manual.add")}</button>}
          </div>}
        </section>}
      </fieldset>
    </aside>
  </div>;
}
