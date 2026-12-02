import { textValue } from "./architectShared.jsx";

export const DEFAULT_WORLD_DRAFT = {
  title: "",
  genre: "fantasy",
  tone: "tense",
  worldSize: "",
  population: "",
  publicPremise: "",
  worldLore: null,
};

export const LORE_PREVIEW_FIELDS = [
  ["dogmas", "dogmas"],
  ["world_laws", "worldLaws"],
  ["inhabitants", "inhabitants"],
  ["creatures", "creatures"],
  ["power_sources", "powerSources"],
  ["technologies", "technologies"],
  ["taboos", "taboos"],
  ["conflicts", "conflicts"],
  ["inspirations", "inspirations"],
  ["regions", "regions"],
  ["power_centers", "powerCenters"],
  ["religions", "religions"],
  ["gods", "gods"],
  ["cultures", "cultures"],
  ["history", "history"],
  ["economy", "economy"],
  ["daily_life", "dailyLife"],
  ["story_hooks", "storyHooks"],
  ["hidden_secrets", "hiddenSecrets"],
  ["location_rules", "locationRules"],
  ["prohibited_elements", "prohibitedElements"],
];

export const VISUAL_PROMPT_FIELDS = [
  [
    "world_image_prompt_en",
    "worldImage",
    "world_image_url",
  ],
];
export const VISUAL_OUTPUT_FIELDS = [["world_image_url"], ["world_map_url"]];

export function cleanWorldDraft(draft) {
  return {
    bestiary_collection_ids: draft.bestiary_collection_ids || [],
    title: textValue(draft.title),
    genre: textValue(draft.genre),
    tone: textValue(draft.tone),
    worldSize: textValue(draft.worldSize),
    population: textValue(draft.population),
    publicPremise: textValue(draft.publicPremise),
    worldLore: draft.worldLore && typeof draft.worldLore === "object" ? draft.worldLore : null,
  };
}

export function worldDraftFromSaved(world, defaults, defaultTitles) {
  if (!world || typeof world !== "object") return { ...defaults };
  const isDraft = textValue(world.status) === "draft";
  const savedTitle = textValue(world.title);
  const title = isDraft && defaultTitles.has(savedTitle) ? "" : savedTitle;
  return {
    bestiary_collection_ids: world.bestiary_collection_ids || [],
    title: title || textValue(world.world_lore?.name),
    genre: textValue(world.genre) || defaults.genre,
    tone: textValue(world.tone) || defaults.tone,
    worldSize: textValue(world.world_size),
    population: textValue(world.population),
    publicPremise: textValue(world.public_premise) || textValue(world.world_lore?.public_premise),
    worldLore: world.world_lore && typeof world.world_lore === "object" ? world.world_lore : null,
  };
}

export function mergeArchitectDraft(current, draft) {
  if (!draft || typeof draft !== "object") return current;
  const lore = draft.world_lore && typeof draft.world_lore === "object" ? draft.world_lore : null;
  return {
    ...current,
    title: textValue(draft.title) || current.title,
    genre: textValue(draft.genre) || current.genre,
    tone: textValue(draft.tone) || current.tone,
    worldSize: textValue(draft.world_size) || current.worldSize,
    population: textValue(draft.population) || current.population,
    publicPremise: textValue(draft.public_premise) || current.publicPremise,
    worldLore: lore ? normalizeWorldLore(lore, draft) : current.worldLore,
  };
}

function normalizeWorldLore(lore, draft) {
  const next = { ...lore };
  if (!textValue(next.name)) next.name = textValue(draft.title);
  if (!textValue(next.genre)) next.genre = textValue(draft.genre);
  if (!textValue(next.tone)) next.tone = textValue(draft.tone);
  if (!textValue(next.world_size)) next.world_size = textValue(draft.world_size);
  if (!textValue(next.population)) next.population = textValue(draft.population);
  if (!textValue(next.public_premise)) next.public_premise = textValue(draft.public_premise);
  return next;
}

export function loreArray(value) {
  return Array.isArray(value) ? value.map(textValue).filter(Boolean) : [];
}

export function applyPresetValues(current, preset) {
  return {
    ...current,
    ...preset.values,
  };
}

export function loreHasContent(lore) {
  if (!lore || typeof lore !== "object") return false;
  if (textValue(lore.public_premise) || textValue(lore.hidden_premise)) return true;
  return LORE_PREVIEW_FIELDS.some(([field]) => loreArray(lore[field]).length > 0);
}

export function loreFieldText(lore, field) {
  if (Array.isArray(lore?.[field])) return lore[field].join("\n");
  if (typeof lore?.[field] === "string") return lore[field];
  return "";
}

export function finalizeWorldLore(payload) {
  const source = payload.worldLore && typeof payload.worldLore === "object" ? payload.worldLore : {};
  const lore = { ...source };
  for (const [field] of LORE_PREVIEW_FIELDS) {
    if (field in lore) {
      const items = loreArray(lore[field]);
      if (items.length) lore[field] = items;
      else delete lore[field];
    }
  }
  delete lore.open_questions;
  const hidden = textValue(lore.hidden_premise);
  if (hidden) lore.hidden_premise = hidden;
  else delete lore.hidden_premise;
  for (const [field] of VISUAL_PROMPT_FIELDS) {
    const prompt = textValue(lore[field]);
    if (prompt) lore[field] = prompt;
    else delete lore[field];
  }
  for (const [field] of VISUAL_OUTPUT_FIELDS) {
    const url = textValue(lore[field]);
    if (url) lore[field] = url;
    else delete lore[field];
  }
  if (!textValue(lore.public_premise) && textValue(payload.publicPremise)) {
    lore.public_premise = textValue(payload.publicPremise);
  }
  if (!textValue(lore.name)) lore.name = textValue(payload.title);
  if (!textValue(lore.genre)) lore.genre = textValue(payload.genre);
  if (!textValue(lore.tone)) lore.tone = textValue(payload.tone);
  if (!textValue(lore.world_size)) lore.world_size = textValue(payload.worldSize);
  if (!textValue(lore.population)) lore.population = textValue(payload.population);
  return lore;
}
