import { biomeColors, hexCenter, hexPath } from "./worldMapGeometry.js";
import { isWater } from "./worldMapEdits.js";

const key = ({ x, y }) => x + "," + y;

function neighbors({ x, y }) {
  const odd = y % 2;
  return [
    { x: x + odd, y: y - 1 }, { x: x + 1, y }, { x: x + odd, y: y + 1 },
    { x: x + odd - 1, y: y + 1 }, { x: x - 1, y }, { x: x + odd - 1, y: y - 1 },
  ];
}

function shore(cell, tiles, waterOutside) {
  const center = hexCenter(cell.x, cell.y);
  const half = Math.sqrt(3) * 5;
  const corners = [[0, -10], [half, -5], [half, 5], [0, 10], [-half, 5], [-half, -5]];
  const point = i => (center.x + corners[i][0]).toFixed(2) + "," + (center.y + corners[i][1]).toFixed(2);
  return neighbors(cell).map((other, i) => {
    const tile = tiles.get(key(other));
    return tile && isWater(tile.biome) === waterOutside ? "M" + point(i) + "L" + point((i + 1) % 6) : "";
  }).join("");
}

function riverCurve(from, to) {
  const a = hexCenter(from.x, from.y), b = hexCenter(to.x, to.y);
  const side = (from.x + from.y + to.x * 2 + to.y * 3) % 2 ? 1 : -1;
  const bend = side * (0.18 + (from.x * 3 + from.y * 7 + to.x + to.y) % 4 * 0.035);
  const cx = (a.x + b.x) / 2 - (b.y - a.y) * bend;
  const cy = (a.y + b.y) / 2 + (b.x - a.x) * bend;
  return `M${a.x.toFixed(2)},${a.y}Q${cx.toFixed(2)},${cy.toFixed(2)} ${b.x.toFixed(2)},${b.y}`;
}

function riverStrokes(outgoing, inbound) {
  const main = new Set();
  for (const [junction, count] of inbound) {
    if (count < 2) continue;
    let id = junction;
    while (outgoing.has(id) && !main.has(id)) {
      main.add(id);
      id = key(outgoing.get(id).to);
    }
  }
  const streams = [], channels = [];
  for (const [id, edge] of outgoing) {
    const paths = main.has(id) ? channels : streams;
    paths.push(riverCurve(edge.from, edge.to));
  }
  return [{ width: 1.15, d: streams.join("") }, { width: 2.45, d: channels.join("") }].filter(stroke => stroke.d);
}

export function atlasGeography(atlas) {
  const tiles = new Map((atlas?.tiles || []).map(tile => [key(tile), tile]));
  const geography = atlas?.geography;
  const lakes = new Set(), islands = new Set(), rivers = new Set();
  const inbound = new Map(), outgoing = new Map(), mouths = new Set();
  const lakePaths = [], lakeRipples = [], islandCoast = [], lakeCoast = [];
  for (const cell of geography?.lakes || []) {
    const id = key(cell);
    if (!isWater(tiles.get(id)?.biome)) continue;
    lakes.add(id);
    lakePaths.push(hexPath(cell.x, cell.y));
    lakeCoast.push(shore(cell, tiles, false));
    const p = hexCenter(cell.x, cell.y);
    lakeRipples.push(`M${p.x.toFixed(2)},${p.y}m-3,-.6q1.5,1.3 3,0t3,0`);
  }
  for (const cell of geography?.islands || []) {
    const tile = tiles.get(key(cell));
    if (!tile || isWater(tile.biome)) continue;
    islands.add(key(cell));
    islandCoast.push(shore(cell, tiles, true));
  }
  for (const edge of geography?.rivers || []) {
    const { from, to } = edge;
    const source = tiles.get(key(from)), dest = tiles.get(key(to));
    if (!source || !dest || isWater(source.biome)) continue;
    outgoing.set(key(from), edge);
    rivers.add(key(from));
    rivers.add(key(to));
    inbound.set(key(to), (inbound.get(key(to)) || 0) + 1);
    if (isWater(dest.biome)) mouths.add(key(from));
  }
  const water = atlas?.biomes?.find(b => b.terrain === "coast") || atlas?.biomes?.find(b => isWater(b.terrain));
  return {
    tiles, lakes, islands, rivers, inbound, mouths, width: atlas?.width, height: atlas?.height,
    ports: Array.isArray(atlas?.port_ids) ? new Set(atlas.port_ids) : null,
    hasFeatures: lakes.size + islands.size + rivers.size > 0,
    lakePath: lakePaths.join(""), lakeRipples: lakeRipples.join(""), lakeCoast: lakeCoast.join(""),
    islandCoast: islandCoast.join(""), riverStrokes: riverStrokes(outgoing, inbound),
    waterColor: atlas?.river_color || water?.color || biomeColors.coast,
  };
}

export function featuresAt(geography, cell) {
  const id = key(cell), features = [];
  if (geography.lakes.has(id)) features.push("lake");
  if (geography.islands.has(id)) features.push("island");
  if (geography.rivers.has(id) && !isWater(geography.tiles.get(id)?.biome)) {
    const mouth = geography.mouths.has(id), confluence = geography.inbound.get(id) > 1;
    if (mouth) features.push("mouth");
    if (confluence) features.push("confluence");
    if (!mouth && !confluence) features.push("river");
  }
  return features;
}

export function mapSiteKind(site, geography) {
  if (geography.ports) return geography.ports.has(site.place_id) ? "port" : site.kind;
  if (site.kind !== "city" || !site.buildings?.includes("harbor") || !site.buildings.includes("shipyard")) return site.kind;
  const mayReachSea = neighbors(site).some(cell => {
    if (cell.x < 0 || cell.y < 0 || cell.x >= geography.width || cell.y >= geography.height) return false;
    const tile = geography.tiles.get(key(cell));
    return tile && isWater(tile.biome) && !geography.lakes.has(key(cell));
  });
  return mayReachSea ? "port" : "city";
}
