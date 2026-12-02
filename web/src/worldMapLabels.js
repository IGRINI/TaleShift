import { hexCenter } from "./worldMapGeometry.js";

const priority = ["continent", "city", "region", "forest", "landmark", "temple", "ruin"];
const cellKey = ({ x, y }) => x + "," + y;

export function siteLabels(sites) {
  return sites.filter(site => site.name.trim() && priority.includes(site.kind))
    .map(({ x, y, kind, name }) => ({ hex: { x, y }, kind, text: name }))
    .sort((a, b) => priority.indexOf(a.kind) - priority.indexOf(b.kind));
}

export function draftLabels(atlas, base) {
  if (atlas.sites === base.sites && atlas.tiles === base.tiles) return base.labels;
  const changedBiomes = new Set();
  if (atlas.tiles !== base.tiles) base.tiles.forEach((tile, index) => {
    const before = tile.biome_id || tile.biome, after = atlas.tiles[index].biome_id || atlas.tiles[index].biome;
    if (before !== after) { changedBiomes.add(before); changedBiomes.add(after); }
  });
  const regions = (base.labels || []).filter(({ kind, hex }) => {
    if (kind === "continent") {
      const tile = atlas.tiles[hex.y * atlas.width + hex.x];
      return tile.region_id && tile.biome !== "ocean" && tile.biome !== "coast";
    }
    if (kind !== "region") return false;
    const tile = base.tiles[hex.y * atlas.width + hex.x];
    return !changedBiomes.has(tile.biome_id || tile.biome);
  });
  return [...regions, ...siteLabels(atlas.sites)].sort((a, b) => priority.indexOf(a.kind) - priority.indexOf(b.kind));
}

export function knownLabels(labels, sites, tiles) {
  const visibleSites = new Map(sites.map(site => [cellKey(site), site]));
  return (labels ?? siteLabels(sites)).filter(({ hex, text, kind }) => {
    const cell = cellKey(hex);
    if (!text.trim() || !tiles.has(cell)) return false;
    if (kind === "region" || kind === "continent") return true;
    const site = visibleSites.get(cell);
    return site?.kind === kind && site.name === text;
  });
}

function boxIndex(size) {
  const buckets = new Map();
  function* keys(box) {
    for (let x = Math.floor(box.left / size); x <= Math.floor(box.right / size); x++) {
      for (let y = Math.floor(box.top / size); y <= Math.floor(box.bottom / size); y++) yield x + "," + y;
    }
  }
  return {
    add(box, essential) {
      const entry = { ...box, essential };
      for (const id of keys(box)) {
        if (!buckets.has(id)) buckets.set(id, []);
        buckets.get(id).push(entry);
      }
    },
    overlaps(box, essentialOnly) {
      for (const id of keys(box)) {
        for (const other of buckets.get(id) || []) {
          if ((!essentialOnly || other.essential) && box.left < other.right && box.right > other.left &&
            box.top < other.bottom && box.bottom > other.top) return true;
        }
      }
      return false;
    },
  };
}

function splitLabel(text, width) {
  if (width <= 160) return [text];
  const spaces = [...text.matchAll(/\s+/gu)];
  if (!spaces.length) return [text];
  const center = text.length / 2;
  const split = spaces.reduce((best, space) => Math.abs(space.index - center) < Math.abs(best.index - center) ? space : best);
  return [text.slice(0, split.index), text.slice(split.index + split[0].length)];
}

export function layoutLabels(labels, markers, bounds, scale, measure) {
  if (scale <= 0) return [];
  const result = [], index = boxIndex(Math.max(16, 40 / scale));
  for (const { site, x, y, scale: markerScale } of markers) {
    const r = 5.8 * markerScale;
    index.add({ left: x - r, right: x + r, top: y - r, bottom: y + r }, site.kind === "city");
  }
  for (const label of labels) {
    const continent = label.kind === "continent", city = label.kind === "city";
    const region = continent || label.kind === "region";
    const size = continent ? 15 : region ? 13 : city ? 12 : 11;
    const weight = city || continent ? 700 : 550, style = region ? "italic" : "normal";
    const font = `${style} ${weight} ${size}px system-ui, sans-serif`;
    const width = measure(label.text, font);
    const lines = splitLabel(label.text, width);
    const maxWidth = lines.length === 1 ? width : Math.max(...lines.map(line => measure(line, font)));
    const fontSize = size / scale, step = fontSize * 1.16;
    const halfWidth = (maxWidth / 2 + 2.5) / scale, halfHeight = (step * lines.length) / 2 + 1 / scale;
    if (2 * halfWidth > bounds.w || 2 * halfHeight > bounds.h) continue;
    const { x, y } = hexCenter(label.hex.x, label.hex.y);
    const gap = 6 + 1 / scale;
    const withinX = Math.max(halfWidth, Math.min(bounds.w - halfWidth, x));
    const withinY = Math.max(halfHeight, Math.min(bounds.h - halfHeight, y));
    const centers = [
      [x + gap + halfWidth, withinY], [x - gap - halfWidth, withinY],
      [withinX, y - gap - halfHeight], [withinX, y + gap + halfHeight],
    ];
    if (region) centers.unshift([withinX, withinY]);
    const boxes = centers.map(([cx, cy]) => ({
      left: cx - halfWidth, right: cx + halfWidth, top: cy - halfHeight, bottom: cy + halfHeight,
    })).filter(b => b.left >= 0 && b.right <= bounds.w && b.top >= 0 && b.bottom <= bounds.h);
    const box = boxes.find(b => !index.overlaps(b, false)) ||
      ((city || region) && boxes.find(b => !index.overlaps(b, true)));
    if (!box) continue;
    index.add(box, true);
    result.push({ ...label, box, lines, weight, style, fontSize, step,
      x: (box.left + box.right) / 2, y: (box.top + box.bottom - (lines.length - 1) * step) / 2 });
  }
  return result;
}
