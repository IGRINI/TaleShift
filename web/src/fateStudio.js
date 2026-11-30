const skills = ["Academics", "Athletics", "Burglary", "Contacts", "Crafts", "Deceive", "Drive",
  "Empathy", "Fight", "Investigate", "Lore", "Notice", "Physique", "Provoke", "Rapport",
  "Resources", "Shoot", "Stealth", "Will"];

export function fateSkillRows(ratings = {}) {
  const rows = new Map(skills.map((name) => [name.toLowerCase(), { name, key: name.toLowerCase() }]));
  for (const key of Object.keys(ratings)) {
    const id = key.toLowerCase();
    rows.set(id, { name: rows.get(id)?.name || key, key });
  }
  return [...rows.values()];
}

export function updateFateSkill(ratings = {}, key, score) {
  const updated = { ...ratings };
  for (const other of Object.keys(updated)) {
    if (other !== key && other.toLowerCase() === key.toLowerCase()) delete updated[other];
  }
  updated[key] = score;
  return updated;
}

export function supportedFateSkills(ratings = {}) {
  const counts = Array(9).fill(0);
  const keys = new Set();
  for (const [name, value] of Object.entries(ratings)) {
    const key = name.trim().toLowerCase();
    if (!key || keys.has(key) || !Number.isInteger(value) || value < 0 || value > 8) return false;
    keys.add(key);
    counts[value]++;
  }
  return counts.slice(2).every((count, i) => count <= counts[i + 1]);
}

export function fateWorldReady(draft, loreFilled) {
  const lore = draft.worldLore;
  return Boolean((draft.title || lore?.name?.trim()) &&
    (draft.publicPremise || lore?.public_premise?.trim() || loreFilled));
}

export function fateHeroReady(sheet) {
  return Boolean(sheet?.name?.trim() && supportedFateSkills(sheet.skills) && sheet.aspects?.length &&
    sheet.aspects.every((row) => (typeof row === "string" ? row : row?.name)?.trim()));
}

export function fateConcept(aspects) {
  const aspect = aspects?.find((row) => row?.kind === "concept") ?? aspects?.[0];
  return typeof aspect === "string" ? aspect : aspect?.name || "";
}

export function factText(entry) {
  return typeof entry === "string" ? entry : entry?.text || entry?.id || "";
}

export function fateStorySeed(plot, draft) {
  return {
    ...plot,
    description: draft.description.trim(),
    story_brief: draft.story_brief.trim(),
    public_intro: draft.public_intro.trim(),
    hidden_truth: draft.hidden_truth.trim(),
    public_facts: draft.public_facts,
    ...(draft.fate && { fate: draft.fate }),
  };
}
