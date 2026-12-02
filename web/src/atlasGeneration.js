import { biomeColors } from "./worldMapGeometry.js";

export const atlasLimits = {
  width: [16, 160], height: [12, 120], km_per_hex: [1, 10000],
  continents: [1, 8], land_percent: [20, 75], site_density: [1, 30],
  river_density: [0, 3], lake_density: [0, 3], island_density: [0, 3],
};

const defaultSettings = { width: 48, height: 32, km_per_hex: 25, continents: 4, land_percent: 45, site_density: 10,
  river_density: 2, lake_density: 2, island_density: 2 };
export const terrainTypes = Object.keys(biomeColors);
const defaultBiomes = terrainTypes.map(terrain => ({ id: terrain, terrain, color: biomeColors[terrain], name: "", description: "" }));

export function atlasGeneration(raw, illustrate = true) {
  const rows = Array.isArray(raw?.biomes) ? raw.biomes : [];
  const usable = rows.length > 0 && rows.every(row => row && typeof row.id === "string" && terrainTypes.includes(row.terrain));
  return {
    settings: { ...defaultSettings, ...raw?.settings },
    seed: raw?.seed ?? "", biomes: usable ? rows.map(row => ({
      id: row.id, terrain: row.terrain, color: row.color || biomeColors[row.terrain],
      name: typeof row.name === "string" ? row.name : "", description: typeof row.description === "string" ? row.description : "",
    })) : defaultBiomes,
    illustrate: typeof raw?.illustrate === "boolean" ? raw.illustrate : illustrate,
  };
}

export function generationPayload(value) {
  return {
    settings: Object.fromEntries(Object.keys(atlasLimits).map(key => [key, Number(value.settings[key])])),
    ...(value.seed === "" || value.seed == null ? {} : { seed: Number(value.seed) }),
    biomes: value.biomes.map(row => ({ ...row, name: row.name.trim(), description: row.description.trim() })),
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
  return "";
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
