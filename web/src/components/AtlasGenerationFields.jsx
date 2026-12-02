import { useTranslation } from "react-i18next";
import { atlasLimits, biomeLabel, customFactions, generationIssue, terrainTypes, worldSpan } from "../atlasGeneration.js";
import { biomeColors } from "../worldMapGeometry.js";

const presets = {
  region: { width: 32, height: 24, km_per_hex: 5 },
  continent: { width: 80, height: 60, km_per_hex: 50 },
  planet: { width: 160, height: 120, km_per_hex: 250 },
};
const geographyFields = ["river_density", "lake_density", "island_density"];

export function AtlasScale({ settings }) {
  const { t, i18n } = useTranslation("atlas");
  if (!settings?.km_per_hex || !settings.width || !settings.height) return null;
  const span = worldSpan(settings);
  const format = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 0 });
  return <p className="atlas-scale">{t("setup.scale", {
    km: format.format(settings.km_per_hex), width: format.format(span.width), height: format.format(span.height),
  })}</p>;
}

export default function AtlasGenerationFields({ value, onChange, disabled, currentSeed, imageEnabled }) {
  const { t } = useTranslation("atlas");
  const updateSettings = delta => onChange({ ...value, settings: { ...value.settings, ...delta } });
  const updateBiomes = biomes => onChange({ ...value, biomes });
  function updateBiome(id, delta) {
    updateBiomes(value.biomes.map(row => row.id === id ? { ...row, ...delta } : row));
  }
  function addBiome() {
    let number = 1;
    while (value.biomes.some(row => row.id === "biome_" + number)) number++;
    updateBiomes([...value.biomes, { id: "biome_" + number, terrain: "forest", color: biomeColors.forest,
      name: t("setup.newBiome", { number }), description: "" }]);
  }
  const factions = value.factions || [];
  const setFactions = factions => onChange({ ...value, factions });
  function addFaction() {
    let number = 1;
    while (factions.some(row => row.id === "faction_" + number)) number++;
    setFactions([...factions, { id: "faction_" + number, name: t("setup.newFaction", { number }), culture: "", architecture: "" }]);
  }
  const issue = generationIssue(value);
  return <fieldset className="atlas-generation-fields" disabled={disabled}>
    <div className="atlas-size-presets">
      {Object.entries(presets).map(([name, preset]) => <button key={name} type="button" className="btn small"
        onClick={() => updateSettings(preset)}>{t("setup.presets." + name)}</button>)}
    </div>
    <div className="atlas-generator">
      {Object.entries(atlasLimits).filter(([field]) => !geographyFields.includes(field)).map(([field, [min, max]]) => <label key={field}>
        <span>{t("fields." + field)} <small>({min}–{max})</small></span>
        <input className="control" type="number" min={min} max={max} step="1" required
          value={value.settings[field]} onChange={event => updateSettings({ [field]: event.target.value })} />
      </label>)}
      <label>{t("seed")}<input className="control" type="number" min="0" max="4294967295" step="1"
        placeholder={t("randomSeed")} value={value.seed} onChange={event => onChange({ ...value, seed: event.target.value })} /></label>
      {currentSeed != null && <button className="atlas-current-seed" type="button"
        onClick={() => onChange({ ...value, seed: currentSeed })}>{t("currentSeed", { seed: String(currentSeed) })}</button>}
    </div>
    <AtlasScale settings={value.settings} />
    <div className="atlas-generator atlas-geography-settings">
      {geographyFields.map(field => <label key={field}>{t("geography." + field)}
        <select className="control" value={value.settings[field]} onChange={e => updateSettings({ [field]: Number(e.target.value) })}>
          {["none", "sparse", "normal", "frequent"].map((amount, index) => <option key={amount} value={index}>{t("geography.density." + amount)}</option>)}
        </select>
      </label>)}
    </div>
    {!!value.regions?.length && <details className="atlas-biome-catalog">
      <summary>{t("setup.regions", { count: value.regions.length })}</summary>
      {value.regions.map(region => <details className="atlas-biome-row" key={region.id}>
        <summary>{[region.name, factions.find(row => row.id === region.faction_id)?.name].filter(Boolean).join(" · ")}</summary>
        <p>{t("setup.regionPosition", { x: region.center.x, y: region.center.y, size: region.size ?? 100 })}</p>
        <p>{Object.entries(region.biome_weights).sort((a, b) => b[1] - a[1]).map(([id, weight]) =>
          `${biomeLabel(t, value.biomes.find(row => row.id === id)) || id} × ${weight}`).join(", ")}</p>
        {region.visual_style && <p>{region.visual_style}</p>}
      </details>)}
      <button type="button" className="btn small" onClick={() => onChange({ ...value, regions: [] })}>{t("setup.clearRegions")}</button>
    </details>}
    <details className="atlas-biome-catalog">
      <summary>{t("setup.palette", { count: value.biomes.length })}</summary>
      {value.biomes.map(row => <details className="atlas-biome-row" key={row.id}>
        <summary><i style={{ backgroundColor: row.color }} />{biomeLabel(t, row)}</summary>
        <label>{t("setup.biomeName")}<input className="control" value={row.name} maxLength={100} placeholder={t("biomes." + row.terrain)}
          onChange={e => updateBiome(row.id, { name: e.target.value })} /></label>
        <label>{t("setup.terrain")}<select className="control" value={row.terrain} onChange={e => updateBiome(row.id, { terrain: e.target.value })}>
          {terrainTypes.map(type => <option key={type} value={type}>{t("biomes." + type)}</option>)}
        </select></label>
        <label>{t("setup.color")}<input type="color" value={row.color} onChange={e => updateBiome(row.id, { color: e.target.value })} /></label>
        <label>{t("setup.biomeDescription")}<textarea className="control" rows={2} value={row.description} maxLength={1000}
          onChange={e => updateBiome(row.id, { description: e.target.value })} /></label>
        <button type="button" className="btn small" onClick={() => updateBiomes(value.biomes.filter(item => item.id !== row.id))}>{t("setup.removeBiome")}</button>
      </details>)}
      <button type="button" className="btn small" disabled={value.biomes.length >= 64} onClick={addBiome}>{t("setup.addBiome")}</button>
    </details>
    <details className="atlas-biome-catalog">
      <summary>{customFactions(value) ? t("setup.factions", { count: factions.length }) : t("setup.factionsFromLore")}</summary>
      {factions.map(row => <details className="atlas-biome-row" key={row.id}>
        <summary>{row.name || t("faction")}</summary>
        {[["name", "setup.factionName", 100], ["culture", "culture", 200], ["architecture", "architecture", 500]].map(([key, label, max]) =>
          <label key={key}>{t(label)}<textarea className="control" rows={key === "architecture" ? 2 : 1}
            value={row[key]} maxLength={max}
            onChange={event => setFactions(factions.map(item => item.id === row.id ? { ...item, [key]: event.target.value } : item))} />
          </label>)}
        <button type="button" className="btn small" onClick={() => setFactions(factions.filter(item => item.id !== row.id))}>{t("setup.removeFaction")}</button>
      </details>)}
      <button type="button" className="btn small" disabled={factions.length >= 32} onClick={addFaction}>{t("setup.addFaction")}</button>
    </details>
    <label className="atlas-toggle"><input type="checkbox" checked={value.illustrate}
      onChange={e => onChange({ ...value, illustrate: e.target.checked })} />{t("setup.autoArt")}</label>
    {!imageEnabled && <p className="atlas-note">{t("artDisabled")}</p>}
    {issue && <p className="notice notice--error" role="alert">{t("setup." + issue)}</p>}
  </fieldset>;
}
