function idOf(reference) {
  return String(reference?.id ?? "").trim();
}

function collection() {
  return { stories: [], characters: [] };
}

export function buildLibraryCatalog(worlds, stories, characters) {
  const classics = collection();
  const loose = collection();
  const lost = collection();
  const byWorld = new Map();
  const byStory = new Map();
  const storyOwners = new Map();

  for (const world of worlds) {
    byWorld.set(idOf(world), { world, ...collection() });
  }
  for (const story of stories) {
    const storyId = idOf(story);
    if (storyId === "procedural") continue;
    const worldId = idOf(story.world_ref);
    const owner = worldId ? byWorld.get(worldId) ?? lost : classics;
    owner.stories.push(story);
    storyOwners.set(storyId, owner);
    byStory.set(storyId, []);
  }
  for (const character of characters) {
    const storyId = idOf(character.story_ref);
    const worldId = idOf(character.world_ref);
    const storyOwner = storyOwners.get(storyId);
    const world = byWorld.get(worldId);
    const fallback = world ?? (worldId || storyId ? lost : loose);
    const owner = storyOwner && storyOwner !== lost ? storyOwner : fallback;
    owner.characters.push(character);
    if (storyOwner === owner) byStory.get(storyId).push(character);
  }
  return { worlds: Array.from(byWorld.values()), byWorld, byStory, classics, loose, lost };
}

function packageImageUrl(entity, kind, url) {
  const id = idOf(entity);
  if (!/^[\w-]+$/.test(id) || typeof url !== "string") return "";
  const prefix = `/${kind}-assets/${id}/`;
  const source = url.startsWith("assets/") ? "assets/" : prefix;
  if (!url.startsWith(source)) return "";
  const file = url.slice(source.length);
  if (!/^[\w-]+\.(?:png|jpe?g|webp)$/i.test(file)) return "";
  const revision = entity.updated_at || entity.version;
  return prefix + file + (revision ? `?v=${encodeURIComponent(revision)}` : "");
}

export function worldCoverUrl(world) {
  return packageImageUrl(world, "world", world?.world_lore?.world_image_url);
}

export function characterPortraitUrl(character) {
  return packageImageUrl(character, "character", character?.payload?.player_character?.portrait_url);
}
