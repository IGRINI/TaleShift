export const siteKinds = ["city", "village", "forest", "cave", "dungeon", "temple", "ruin", "shrine", "landmark"];

export function isSettlement(kind) {
  return kind === "city" || kind === "village";
}

export function isWater(biome) {
  return biome === "ocean" || biome === "coast";
}

export function siteAt(atlas, cell) {
  return cell && atlas.sites.find(site => site.x === cell.x && site.y === cell.y);
}

export function startMapDraft(data) {
  return { base: data.atlas, atlas: data.atlas, revision: data.revision, hasIllustration: Boolean(data.art_url),
    history: [], saving: false, conflict: false };
}

export function reviseMap(draft, atlas) {
  if (atlas === draft.atlas) return draft;
  return { ...draft, atlas, history: [...draft.history.slice(-99), draft.atlas] };
}

export function undoMapEdit(draft) {
  if (!draft.history.length) return draft;
  return { ...draft, atlas: draft.history.at(-1), history: draft.history.slice(0, -1) };
}

export function paintCells(atlas, cells, biome, id = biome) {
  const tiles = atlas.tiles.slice();
  let changed = false;
  for (const cell of cells) {
    const index = cell.y * atlas.width + cell.x;
    if (tiles[index].biome === biome && (tiles[index].biome_id || biome) === id) continue;
    const tile = { ...tiles[index], biome };
    if (isWater(biome)) delete tile.region_id;
    if (id === biome) delete tile.biome_id;
    else tile.biome_id = id;
    tiles[index] = tile;
    changed = true;
  }
  return changed ? { ...atlas, tiles } : atlas;
}

export function putSite(atlas, site) {
  const index = atlas.sites.findIndex(row => row.place_id === site.place_id);
  const sites = atlas.sites.slice();
  if (index < 0) sites.push(site);
  else sites[index] = site;
  return { ...atlas, sites };
}

export function withKind(site, kind) {
  const updated = {
    ...site, kind, buildings: isSettlement(kind) ? (site.buildings.length ? site.buildings : ["market"]) : [],
    floors: kind === "dungeon" ? (site.floors ?? 1) : null,
  };
  if (!isSettlement(kind)) delete updated.faction_id;
  return updated;
}

export function newSite(cell, name) {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  const id = Array.from(bytes, value => value.toString(16).padStart(2, "0")).join("");
  return { place_id: "atlas_" + id, name, kind: "landmark", x: cell.x, y: cell.y, buildings: [], floors: null };
}

function normalized(site) {
  const updated = { ...site, name: site.name.trim(), buildings: site.buildings.map(s => s.trim()).filter(Boolean) };
  if (site.description !== undefined) updated.description = site.description.trim();
  if (site.notes) updated.notes = site.notes.map(note => note.trim()).filter(Boolean);
  return updated;
}

function sameMapMark(a, b) {
  return a.name === b.name && a.kind === b.kind && a.x === b.x && a.y === b.y && a.floors === b.floors &&
    (a.faction_id ?? null) === (b.faction_id ?? null) &&
    a.buildings.length === b.buildings.length && a.buildings.every((value, i) => value === b.buildings[i]);
}

function sameSite(a, b) {
  const notes = a.notes || [], otherNotes = b.notes || [];
  return sameMapMark(a, b) && (a.description || "") === (b.description || "") &&
    notes.length === otherNotes.length && notes.every((note, i) => note === otherNotes[i]);
}

export function changesMapArt(base, patch) {
  if (patch.tiles.length || patch.removed_sites.length) return true;
  const originals = new Map(base.sites.map(site => [site.place_id, site]));
  return patch.sites.some(site => {
    const original = originals.get(site.place_id);
    return !original || !sameMapMark(site, original);
  });
}

export function mapPatch(draft) {
  const { base, atlas } = draft;
  const originals = new Map(base.sites.map(site => [site.place_id, site]));
  const sites = [];
  for (const site of atlas.sites) {
    const original = originals.get(site.place_id);
    originals.delete(site.place_id);
    if (original === site) continue;
    const updated = normalized(site);
    if (!original || !sameSite(original, updated)) sites.push(updated);
  }
  return {
    base_revision: draft.revision,
    tiles: atlas.tiles.filter((tile, i) => tile.biome !== base.tiles[i].biome || (tile.biome_id || tile.biome) !== (base.tiles[i].biome_id || base.tiles[i].biome)),
    sites, removed_sites: [...originals.keys()],
  };
}

export function siteIssue(site) {
  const bytes = value => new TextEncoder().encode(value).length;
  if (!site.name || bytes(site.name) > 200) return "nameError";
  if ([...(site.description || "")].length > 4000) return "descriptionError";
  if (site.notes && (site.notes.length > 32 || site.notes.some(note => [...note].length > 1000))) return "notesError";
  if (isSettlement(site.kind) && (!site.buildings.length || site.buildings.length > 64 ||
    site.buildings.some(value => bytes(value) > 200))) return "buildingError";
  if (site.kind === "dungeon" && (!Number.isInteger(site.floors) || site.floors < 1 || site.floors > 255)) return "floorError";
  return "";
}
