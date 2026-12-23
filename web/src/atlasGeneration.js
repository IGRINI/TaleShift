import { biomeColors } from "./worldMapGeometry.js";

export const atlasLimits = {
  width: [16, 160], height: [12, 120], km_per_hex: [1, 10000],
  continents: [1, 8], land_percent: [20, 75], settlement_density: [1, 80], dungeon_density: [0, 100],
  river_density: [0, 3], lake_density: [0, 3], island_density: [0, 3],
};

const defaultSettings = { width: 48, height: 32, km_per_hex: 25, continents: 4, land_percent: 45,
  settlement_density: 8, dungeon_density: 15,
  river_density: 2, lake_density: 2, island_density: 2 };
export const terrainTypes = Object.keys(biomeColors);
const defaultBiomes = terrainTypes.map(terrain => ({ id: terrain, terrain, color: biomeColors[terrain], name: "", description: "" }));

export function atlasGeneration(raw, illustrate = true) {
  const rows = Array.isArray(raw?.biomes) ? raw.biomes : [];
  const usable = rows.length > 0 && rows.every(row => row && typeof row.id === "string" && terrainTypes.includes(row.terrain));
  const factions = Array.isArray(raw?.factions) ? raw.factions.map(({ id, name, culture, architecture }) => ({
    id, name: name ?? "", culture: culture ?? "", architecture: architecture ?? "",
  })) : undefined;
  return {
    settings: { ...defaultSettings, ...raw?.settings },
    seed: raw?.seed ?? "", biomes: usable ? rows.map(row => ({
      id: row.id, terrain: row.terrain, color: row.color || biomeColors[row.terrain],
      name: typeof row.name === "string" ? row.name : "", description: typeof row.description === "string" ? row.description : "",
    })) : defaultBiomes,
    factions, loreFactions: raw?.custom_factions === false ? factions : undefined,
    regions: Array.isArray(raw?.regions) ? raw.regions : undefined,
    illustrate: typeof raw?.illustrate === "boolean" ? raw.illustrate : illustrate,
  };
}

export function customFactions({ factions, loreFactions }) {
  if (!factions || factions === loreFactions) return undefined;
  const trim = ({ id, name, culture, architecture }) => ({
    id, name: name.trim(), culture: culture.trim(), architecture: architecture.trim(),
  });
  const profiles = factions.map(trim);
  if (loreFactions && JSON.stringify(profiles) === JSON.stringify(loreFactions.map(trim))) return undefined;
  return profiles;
}

export function generationPayload(value) {
  const factions = customFactions(value);
  return {
    settings: Object.fromEntries(Object.keys(atlasLimits).map(key => [key, Number(value.settings[key])])),
    ...(value.seed === "" || value.seed == null ? {} : { seed: Number(value.seed) }),
    biomes: value.biomes.map(row => ({ ...row, name: row.name.trim(), description: row.description.trim() })),
    ...(factions && { factions }),
    ...(value.regions && { regions: value.regions }),
    illustrate: value.illustrate,
  };
}

export function generationIssue(value) {
  for (const [key, [min, max]] of Object.entries(atlasLimits)) {
    const n = Number(value.settings[key]);
    if (!Number.isInteger(n) || n < min || n > max) return "invalidSettings";
  }
  if (value.seed !== "" && (!Number.isInteger(Number(value.seed)) || Number(value.seed) < 0 || Number(value.seed) > 4294967295)) return "invalidSeed";
  const water = row => row.terrain === "coast" || row.terrain === "ocean";
  if (!value.biomes.some(water) || !value.biomes.some(row => !water(row))) return "needLandWater";
  if (value.biomes.length > 64 || value.biomes.some(row => (!row.name.trim() && row.id !== row.terrain) ||
    [...row.name].length > 100 || [...row.description].length > 1000)) return "invalidBiome";
  const factions = value.factions || [];
  if (factions.length > 32 || new Set(factions.map(row => row.id)).size !== factions.length ||
    factions.some(row => !/^[a-z0-9_-]{1,64}$/.test(row.id) || !row.name.trim() || [...row.name].length > 100 ||
      [...row.culture].length > 200 || [...row.architecture].length > 500)) return "invalidFaction";
  if (value.regions?.length) {
    if (value.regions.length !== Number(value.settings.continents)) return "regionCount";
    const land = new Set(value.biomes.filter(row => !water(row)).map(row => row.id));
    if (value.regions.some(region => Object.keys(region.biome_weights).some(id => !land.has(id)) ||
      (region.faction_id && value.factions && !factions.some(row => row.id === region.faction_id)))) return "regionReferences";
  }
  return "";
}

export function siteCounts({ settings, regions }) {
  const land = Math.floor(settings.width * settings.height * settings.land_percent / 100);
  const capitals = regions?.filter(region => region.faction_id).length || 0;
  const settlements = Math.max(capitals, Math.ceil(land * settings.settlement_density / 1000));
  const adventures = Math.ceil(land * settings.dungeon_density / 1000);
  return { settlements, dungeons: Math.ceil(adventures / 2), ruins: Math.floor(adventures / 2) };
}

export function worldSpan({ width, height, km_per_hex }) {
  return {
    width: (Number(width) + 0.5) * Number(km_per_hex),
    height: ((Number(height) - 1) * Math.sqrt(3) / 2 + 2 / Math.sqrt(3)) * Number(km_per_hex),
  };
}

export function atlasBiomes(atlas) {
  if (Array.isArray(atlas.biomes)) return atlas.biomes;
  const known = new Set(atlas.tiles.map(tile => tile.biome));
  return defaultBiomes.filter(row => known.has(row.id));
}

export const biomeId = tile => tile?.biome_id || tile?.biome;
export const biomeLabel = (t, row) => row?.name || (row ? t("biomes." + row.terrain) : "");
export const artPending = status => ["queued", "generating"].includes(status?.status);
