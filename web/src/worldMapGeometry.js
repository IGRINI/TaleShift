const RADIUS = 10;
const HEX_WIDTH = Math.sqrt(3) * RADIUS;
const HALF_WIDTH = HEX_WIDTH / 2;
const ROW_STEP = RADIUS * 1.5;
const PLAYER_ZOOM = 5;

export const biomeColors = {
  ocean: "#355e72", coast: "#56858a", plains: "#a1af7b", forest: "#557e65",
  desert: "#d2b37a", wetlands: "#77988b", hills: "#aa9e75",
  mountains: "#928d84", tundra: "#b2c4be",
};

export function hexCenter(x, y) {
  return { x: (x + (y % 2) / 2) * HEX_WIDTH + HALF_WIDTH, y: y * ROW_STEP + RADIUS };
}

export function selectionAnchor(cell, camera, viewport, scale) {
  if (!cell || !scale) return null;
  const center = hexCenter(cell.x, cell.y);
  const x = viewport.w / 2 + (center.x - camera.x) * scale;
  const y = viewport.h / 2 + (center.y - camera.y) * scale;
  if (x < 0 || y < 0 || x > viewport.w || y > viewport.h) return null;
  const gap = Math.min(RADIUS * scale + 8, viewport.h / 4);
  const above = y >= gap + 52;
  return { left: x, top: above ? y - gap : y + gap, above };
}

export function mapBounds(width, height, currentHex) {
  const bounds = { w: (width + (height > 1 ? 0.5 : 0)) * HEX_WIDTH, h: (height - 1) * ROW_STEP + 2 * RADIUS };
  if (currentHex) bounds.player = hexCenter(currentHex.x, currentHex.y);
  return bounds;
}

export function hitHex(px, py, width, height) {
  const row = (py - RADIUS) / ROW_STEP;
  const col = (px - HALF_WIDTH) / HEX_WIDTH - row / 2;
  const third = -col - row;
  let q = Math.round(col), r = Math.round(row);
  const dq = Math.abs(q - col), dr = Math.abs(r - row), ds = Math.abs(Math.round(third) - third);
  if (dq > dr && dq > ds) q = -r - Math.round(third);
  else if (dr > ds) r = -q - Math.round(third);
  const x = q + Math.floor(r / 2);
  return x >= 0 && x < width && r >= 0 && r < height ? { x: x || 0, y: r || 0 } : null;
}

export function extendBrushStroke(cells, from, to, width, height) {
  const start = from || to;
  const dx = to.x - start.x, dy = to.y - start.y;
  const steps = Math.max(1, Math.ceil(Math.hypot(dx, dy) / (RADIUS / 2)));
  const initialSize = cells.size;
  for (let i = 1; i <= steps; i++) {
    const hex = hitHex(start.x + dx * i / steps, start.y + dy * i / steps, width, height);
    if (hex) cells.set(hex.y * width + hex.x, hex);
  }
  return cells.size !== initialSize;
}

const hexShape = `l${HALF_WIDTH.toFixed(3)},5v10l-${HALF_WIDTH.toFixed(3)},5l-${HALF_WIDTH.toFixed(3)},-5v-10Z`;

export function hexPath(x, y) {
  const center = hexCenter(x, y);
  return `M${center.x.toFixed(2)},${center.y - RADIUS}${hexShape}`;
}

const terrainMarks = {
  mountains: "m-4,2 3,-5 3,5m0,-2 1,-2 2,4",
  hills: "m-4,2q3,-5 6,-1m-1,-1q2,-2 4,1",
  forest: "m-4,2 2,-4 2,4zm4,-1 2,-4 2,4z",
  ocean: "m-4,0q2,2 4,0t4,0",
  wetlands: "m-4,2h8m-6,-1 -1,-3m3,3 1,-4",
  desert: "m-4,1q3,-3 7,0",
  tundra: "m-3,1 2,-2 2,2",
  plains: "m-2,1 -1,-2m3,2 1,-3",
};

export function atlasLayers(tiles) {
  const byBiome = new Map();
  for (const tile of tiles) {
    const id = tile.biome_id || tile.biome;
    let layer = byBiome.get(id);
    if (!layer) {
      layer = { biome: id, terrain: tile.biome, cells: [], marks: [] };
      byBiome.set(id, layer);
    }
    layer.cells.push(hexPath(tile.x, tile.y));
    if ((tile.x * 13 + tile.y * 19 + tile.x * tile.y) % 7 === 0 && terrainMarks[tile.biome]) {
      const { x, y } = hexCenter(tile.x, tile.y);
      layer.marks.push(`M${x.toFixed(2)},${y}${terrainMarks[tile.biome]}`);
    }
  }
  return [...byBiome.values()].map(({ biome, terrain, cells, marks }) => ({
    biome, terrain, cells: cells.join(""), marks: marks.join(""),
  }));
}

export function initialCamera(bounds, focus) {
  if (focus) return clampCamera({ ...hexCenter(focus.x, focus.y), zoom: 2 }, bounds);
  if (bounds.player) return { ...bounds.player, zoom: PLAYER_ZOOM };
  return { x: bounds.w / 2, y: bounds.h / 2, zoom: 1 };
}

function clampZoom(zoom) {
  return Math.min(10, Math.max(1, zoom));
}

export function clampCamera(camera, { w, h, player }) {
  const zoom = clampZoom(camera.zoom);
  function limit(value, size, home = size / 2) {
    const inset = size / (2 * zoom);
    const focus = size / 2 + (home - size / 2) * Math.min(1, (zoom - 1) / (PLAYER_ZOOM - 1));
    const min = Math.min(inset, focus), max = Math.max(size - inset, focus);
    return Math.max(min, Math.min(max, value));
  }
  return { zoom, x: limit(camera.x, w, player?.x), y: limit(camera.y, h, player?.y) };
}

export function zoomCamera(camera, bounds, factor, anchor, point = anchor) {
  const zoom = clampZoom(camera.zoom * factor);
  const ratio = camera.zoom / zoom;
  return clampCamera({
    zoom, x: anchor.x + (camera.x - point.x) * ratio, y: anchor.y + (camera.y - point.y) * ratio,
  }, bounds);
}
