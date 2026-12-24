import { coinTiers } from "./sceneInventory.js";
import { slotEntries } from "./equipment.js";
const profileFields = [
  "name", "background", "origin_site_id", "pronouns", "age", "physical_type", "distinctive_features",
  "current_appearance", "life_status", "life_status_note", "condition", "personality",
  "values", "portrait_url", "portrait_reference_url",
];

export function playerCanReadFact(fact, personal = false) {
  if (!fact || typeof fact !== "object" || Array.isArray(fact)) return false;
  if (!Object.hasOwn(fact, "readers")) return personal;
  return Array.isArray(fact.readers) && fact.readers.some(id => id === "player" || id === "public");
}

function strings(value) {
  return value.filter(entry => typeof entry === "string");
}

function textFields(source, keys) {
  return Object.fromEntries(keys.filter(key => typeof source?.[key] === "string").map(key => [key, source[key]]));
}

function publicFact(fact) {
  const row = textFields(fact, ["subject", "key", "text", "recovery"]);
  if (Number.isInteger(fact.xp_multiplier)) row.xp_multiplier = fact.xp_multiplier;
  for (const kind of ["mana", "stamina"]) {
    const values = ["capacity_multiplier", "growth_multiplier", "recovery_multiplier"]
      .filter(field => Number.isInteger(fact[kind]?.[field]));
    if (values.length) row[kind] = Object.fromEntries(values.map(field => [field, fact[kind][field]]));
  }
  if (Number.isInteger(fact.edge)) row.edge = fact.edge;
  if (typeof fact.portable === "boolean") row.portable = fact.portable;
  if (Array.isArray(fact.applies_to)) row.applies_to = strings(fact.applies_to);
  if (Array.isArray(fact.readers)) row.readers = [fact.readers.includes("public") ? "public" : "player"];
  return row;
}

export function narrativePlayerSheet(sheet = {}) {
  const result = textFields(sheet, profileFields);
  if (sheet.equipment_slots) result.equipment_slots = slotEntries(sheet.equipment_slots);
  if (sheet.wallet && typeof sheet.wallet === "object") {
    result.wallet = Object.fromEntries(coinTiers
      .filter(tier => Number.isSafeInteger(sheet.wallet[tier]) && sheet.wallet[tier] >= 0)
      .map(tier => [tier, sheet.wallet[tier]]));
  }
  for (const key of ["inventory", "equipment"]) {
    if (Array.isArray(sheet[key])) result[key] = strings(sheet[key]);
  }
  for (const key of ["skills", "abilities", "specialties", "skill_types"]) {
    if (sheet[key] && typeof sheet[key] === "object" && !Array.isArray(sheet[key])) {
      result[key] = Object.fromEntries(Object.entries(sheet[key]).filter(([, value]) =>
        key === "specialties" || key === "skill_types" ? typeof value === "string" : Number.isInteger(value)));
    }
  }
  if (Array.isArray(sheet.facts)) result.facts = sheet.facts.filter(fact => playerCanReadFact(fact, true)).map(publicFact);
  if (Array.isArray(sheet.techniques)) {
    result.techniques = sheet.techniques.filter(row => row && typeof row === "object").map(technique => {
      const row = textFields(technique, ["name", "school", "effect", "spell_power", "exertion"]);
      if (technique.unique === true) row.unique = true;
      if (Array.isArray(technique.aliases)) row.aliases = strings(technique.aliases);
      return row;
    });
  }
  return result;
}
