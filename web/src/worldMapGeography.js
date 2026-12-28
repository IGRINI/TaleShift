import { biomeColors, hexCenter, hexPath } from "./worldMapGeometry.js";
import { isWater } from "./worldMapEdits.js";
import { crossingMark, riverCurve, roadCurve, segmentPath, visibleBends } from "./worldMapPaths.js";

const key = ({ x, y }) => x + "," + y;

function neighbors({ x, y }) {
  const odd = y % 2;
  return [
    { x: x + odd, y: y - 1 }, { x: x + 1, y }, { x: x + odd, y: y + 1 },
    { x: x + odd - 1, y: y + 1 }, { x: x - 1, y }, { x: x + odd - 1, y: y - 1 },
  ];
}

function hexEdges(cell, include) {
  const center = hexCenter(cell.x, cell.y);
  const half = Math.sqrt(3) * 5;
  const corners = [[0, -10], [half, -5], [half, 5], [0, 10], [-half, 5], [-half, -5]];
  const point = i => (center.x + corners[i][0]).toFixed(2) + "," + (center.y + corners[i][1]).toFixed(2);
  return neighbors(cell).map((other, i) => include(key(other)) ? "M" + point(i) + "L" + point((i + 1) % 6) : "").join("");
}

function shore(cell, tiles, waterOutside) {
  return hexEdges(cell, id => tiles.has(id) && isWater(tiles.get(id).biome) === waterOutside);
}

function stateColor(id) {
  let hash = 0x811c9dc5;
  for (const c of id) hash = Math.imul(hash ^ c.charCodeAt(0), 0x01000193);
  const hue = (Math.imul(hash, 0x9e3779b1) >>> 0) * 360 / 2 ** 32;
  return `hsl(${hue.toFixed(2)} 78% 57%)`;
}

function territoryShape(tiles, owners, hexes, entry, states) {
  const cells = [];
  for (const cell of hexes) {
    const id = key(cell);
    const tile = tiles.get(id);
    if (!tile || isWater(tile.biome)) continue;
    if (states && states.get(id)?.id !== entry.state.id) continue;
    entry.focus ??= cell;
    owners.set(id, entry);
    cells.push(hexPath(cell.x, cell.y));
  }
  entry.path = cells.join("");
  return cells.length > 0;
}

function territoryBorders(tiles, owners, internal) {
  const borders = [];
  for (const [id, owner] of owners) {
    const path = hexEdges(tiles.get(id), other => {
      const next = owners.get(other);
      if (internal) return next && next.state === owner.state && owner.id < next.id;
      return next ? owner.id < next.id : tiles.has(other);
    });
    if (path) borders.push(path);
  }
  return borders.join("");
}

export function atlasStates(atlas, tiles, reputation, { politics, estates } = {}) {
  const scores = new Map((reputation?.states || []).map(row => [row.id, row]));
  const governments = new Map((politics?.governments || []).map(row => [row.id, row]));
  const people = new Map((politics?.people || []).map(row => [row.id, row]));
  const houses = new Map((politics?.houses || []).map(row => [row.id, row]));
  const person = id => id === "player" ? { id } : people.get(id);
  const owners = new Map(), states = [];
  for (const { id, name, hexes } of atlas?.states || []) {
    const government = governments.get(id);
    const state = { id, name, color: stateColor(id), reputation: scores.get(id), government, ruler: person(government?.ruler_id) };
    if (territoryShape(tiles, owners, hexes, state)) states.push(state);
  }
  for (const site of atlas?.sites || []) {
    const state = owners.get(key(site));
    if (!state || state.id !== site.faction_id) continue;
    const capital = state.government?.capital;
    if (capital && state.focus.name === capital) continue;
    if (site.name === capital || !state.focus.kind || (site.kind === "city" && state.focus.kind !== "city")) state.focus = site;
  }
  const byId = new Map(states.map(state => [state.id, state]));
  const holdings = [], local = new Map();
  for (const row of estates || []) {
    const state = byId.get(row.state_id);
    if (!state) continue;
    const house = houses.get(row.house_id);
    const estate = {
      id: row.id, name: row.name, title: row.title, state, house, holder: person(row.holder_id),
      head: person(house?.head_id), overlord: houses.get(house?.overlord_id),
      color: stateColor(row.house_id || row.id),
    };
    if (!territoryShape(tiles, local, row.hexes, estate, owners)) continue;
    if (row.hex && local.get(key(row.hex)) === estate) estate.focus = row.hex;
    holdings.push(estate);
  }
  return {
    states, borders: territoryBorders(tiles, owners, false), at: cell => cell && owners.get(key(cell)),
    holdings, internal: territoryBorders(tiles, local, true), estateAt: cell => cell && local.get(key(cell)),
  };
}

function roadNetwork(geography, tiles, outgoing, corners) {
  const roads = new Set(), bridges = new Set(), curves = new Map(), bridgeMarks = [];
  const edgeKey = ({ from, to }) => key(from) + ":" + key(to);
  for (const edge of geography?.roads || []) {
    const from = tiles.get(key(edge.from)), to = tiles.get(key(edge.to));
    if (!from || !to || isWater(from.biome) || isWater(to.biome)) continue;
    roads.add(key(from));
    roads.add(key(to));
    curves.set(edgeKey(edge), roadCurve(edge));
  }
  for (const { hex, road, river, road_t } of geography?.bridges || []) {
    const curve = curves.get(edgeKey(road));
    const stream = outgoing.get(key(river.from));
    if (!curve || !stream || key(stream.to) !== key(river.to) || !tiles.has(key(hex))) continue;
    bridgeMarks.push(crossingMark(curve, hex, road_t / 1000));
    bridges.add(key(hex));
  }
  const bends = visibleBends(corners, curves.values());
  const paths = Array.from(curves.values(), curve => segmentPath(curve, bends));
  return { roads, bridges, bridgeMarks, roadPath: paths.concat([...bends.values()]).join("") };
}

export function siteMarkers(sites, crossings = []) {
  const cells = new Map();
  for (const mark of crossings) {
    const id = key(mark.hex);
    if (!cells.has(id)) cells.set(id, []);
    cells.get(id).push(mark);
  }
  return sites.map(site => {
    const center = hexCenter(site.x, site.y), bridges = cells.get(key(site));
    if (!bridges) return { ...center, scale: 1, site };
    const clearance = (x, y) => Math.min(...bridges.map(bridge => {
      const angle = bridge.angle * Math.PI / 180, dx = Math.cos(angle), dy = Math.sin(angle);
      const along = Math.max(-3.4, Math.min(3.4, (x - bridge.x) * dx + (y - bridge.y) * dy));
      return Math.hypot(x - bridge.x - along * dx, y - bridge.y - along * dy);
    }));
    if (clearance(center.x, center.y) > 7.5) return { ...center, scale: 1, site };
    let best = -1, point;
    for (let i = 0; i < 6; i++) {
      const angle = -Math.PI / 2 + i * Math.PI / 3;
      const x = center.x + 4.5 * Math.cos(angle), y = center.y + 4.5 * Math.sin(angle);
      const distance = clearance(x, y);
      if (distance > best) { best = distance; point = { x, y }; }
    }
    return { ...point, scale: .73, site };
  });
}

function riverStrokes(outgoing, inbound, corners) {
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
  const bends = visibleBends(corners, outgoing.values());
  for (const [id, edge] of outgoing) {
    const paths = main.has(id) ? channels : streams;
    paths.push(segmentPath(riverCurve(edge), bends));
  }
  for (const [id, path] of bends) (main.has(id) ? channels : streams).push(path);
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
  const network = roadNetwork(geography, tiles, outgoing, atlas?.path_bends?.roads);
  const hasFeatures = lakes.size + islands.size + rivers.size + network.roads.size > 0;
  for (const { hex, road, river, bridge } of atlas?.surveyed_paths || []) {
    const id = key(hex);
    if (!tiles.has(id)) continue;
    if (river) rivers.add(id);
    if (road) network.roads.add(id);
    if (bridge) network.bridges.add(id);
  }
  return {
    tiles, lakes, islands, rivers, inbound, mouths, width: atlas?.width, height: atlas?.height,
    ports: Array.isArray(atlas?.port_ids) ? new Set(atlas.port_ids) : null,
    ...network, hasFeatures,
    lakePath: lakePaths.join(""), lakeRipples: lakeRipples.join(""), lakeCoast: lakeCoast.join(""),
    islandCoast: islandCoast.join(""), riverStrokes: riverStrokes(outgoing, inbound, atlas?.path_bends?.rivers),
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
  if (geography.roads.has(id)) features.push("road");
  if (geography.bridges.has(id)) features.push("bridge");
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
