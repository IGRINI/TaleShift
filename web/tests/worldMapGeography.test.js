import test from "node:test";
import assert from "node:assert/strict";
import { atlasGeography, featuresAt, mapSiteKind, siteMarkers } from "../src/worldMapGeography.js";
import { hitHex } from "../src/worldMapGeometry.js";
import { atlasGeneration, generationIssue, generationPayload } from "../src/atlasGeneration.js";

const cell = (x, y) => ({ x, y });
const tile = (x, y, biome) => ({ x, y, biome });

test("river segments join the same hex centers, end at visible water, and use the world's water palette", () => {
  const atlas = {
    width: 4, height: 3,
    tiles: [tile(0, 0, "hills"), tile(1, 0, "plains"), tile(1, 1, "forest"), tile(2, 0, "ocean"), tile(3, 0, "hills")],
    biomes: [{ terrain: "coast", color: "#96135c" }],
    geography: {
      lakes: [cell(2, 0)], islands: [cell(3, 0)], rivers: [
        { from: cell(0, 0), to: cell(1, 0) }, { from: cell(1, 1), to: cell(1, 0) },
        { from: cell(1, 0), to: cell(2, 0) }, { from: cell(2, 1), to: cell(2, 0) },
      ],
    },
  };
  const g = atlasGeography(atlas);
  assert.deepEqual(featuresAt(g, cell(1, 0)), ["mouth", "confluence"]);
  assert.deepEqual(featuresAt(g, cell(2, 0)), ["lake"]);
  assert.deepEqual(featuresAt(g, cell(3, 0)), ["island"]);
  assert.deepEqual(featuresAt(g, cell(2, 1)), []);
  const [streams, channel] = g.riverStrokes;
  assert.equal(streams.d.match(/Q/g).length, 2);
  assert.ok(streams.d.includes("M8.66,10Q17.32,6.28 25.98,10"));
  assert.equal(channel.d.match(/Q/g).length, 1);
  assert.ok(streams.width < channel.width);
  assert.ok(g.islandCoast && g.lakeCoast && g.lakePath);
  assert.equal(g.waterColor, "#96135c");
  assert.equal(atlasGeography({ ...atlas, biomes: [], river_color: "#96135c" }).waterColor, g.waterColor);
});

test("a main channel stays wide downstream only while its confluence is visible", () => {
  const tributary = tile(1, 1, "hills");
  const atlas = {
    tiles: [tile(0, 0, "hills"), tile(1, 0, "forest"), tile(2, 0, "plains"), tile(3, 0, "coast"), tributary],
    geography: { rivers: [
      { from: cell(2, 0), to: cell(3, 0) }, { from: cell(1, 0), to: cell(2, 0) },
      { from: tributary, to: cell(1, 0) }, { from: cell(0, 0), to: cell(1, 0) },
    ] },
  };
  const [streams, channel] = atlasGeography(atlas).riverStrokes;
  assert.equal(channel.d.match(/Q/g).length, 2);
  const clipped = atlasGeography({ ...atlas, tiles: atlas.tiles.filter(t => t !== tributary) });
  assert.deepEqual(clipped.riverStrokes.map(s => s.width), [streams.width]);
  assert.equal(clipped.riverStrokes[0].d.match(/Q/g).length, 3);
});

test("port presentation follows the projected ports, including explicit empty views", () => {
  const site = { ...cell(0, 0), kind: "city", place_id: "city", buildings: ["shipyard", "harbor"] };
  const atlas = { width: 2, height: 1, tiles: [tile(0, 0, "plains"), tile(1, 0, "coast")] };
  assert.equal(mapSiteKind(site, atlasGeography({ ...atlas, port_ids: ["city"] })), "port");
  assert.equal(mapSiteKind(site, atlasGeography({ ...atlas, port_ids: [] })), "city");
  assert.equal(mapSiteKind(site, atlasGeography({ ...atlas, tiles: [atlas.tiles[0]] })), "city");
  assert.equal(mapSiteKind(site, atlasGeography({ ...atlas, geography: { lakes: [cell(1, 0)] } })), "city");
  assert.equal(atlasGeography(atlas).hasFeatures, false);
});

test("a bridge follows the road tangent at its crossing and requires both charted segments", () => {
  const origin = tile(6, 6, "plains"), town = tile(7, 6, "hills"), stream = tile(6, 7, "forest");
  const road = { from: cell(6, 6), to: cell(7, 6) }, river = { from: cell(6, 6), to: cell(6, 7) };
  const bridge = { road, river, hex: origin, road_t: 36 };
  const atlas = { tiles: [origin, town, stream], geography: { rivers: [river], roads: [road], bridges: [bridge] } };
  const full = atlasGeography(atlas);
  assert.deepEqual(featuresAt(full, origin), ["river", "road", "bridge"]);
  assert.deepEqual(featuresAt(full, town), ["road"]);
  assert.equal(full.roadPath, "M112.58,103.2Q121.24,104.50 129.90,103.2");
  const [{ x, y, angle }] = full.bridgeMarks;
  assert.ok(Math.abs(x - 113.207) < .001 && Math.abs(y - 103.290) < .001 && Math.abs(angle - 7.925) < .001);
  const [symbol] = siteMarkers([origin], full.bridgeMarks);
  assert.deepEqual(hitHex(symbol.x, symbol.y, 16, 16), road.from);
  assert.ok(Math.hypot(symbol.x - x, symbol.y - y) > 5.8 * symbol.scale + 1.8);
  const roadOnly = atlasGeography({ ...atlas, tiles: [origin, town] });
  assert.deepEqual(featuresAt(roadOnly, origin), ["road"]);
  assert.deepEqual(roadOnly.bridgeMarks, []);
  assert.equal(atlasGeography({ ...atlas, tiles: [origin, stream] }).roadPath, "");
  const visited = atlasGeography({ ...atlas, tiles: [origin], surveyed_paths: [{ hex: origin, road: true, bridge: true, river: true }] });
  assert.deepEqual(featuresAt(visited, origin), ["river", "road", "bridge"]);
  assert.equal(visited.roadPath, "");
  assert.deepEqual(visited.riverStrokes, []);
  assert.deepEqual(visited.bridgeMarks, []);
});

test("rounded transit cells join trimmed segments and reveal no bends into uncharted terrain", () => {
  const a = cell(0, 0), h = cell(1, 0), b = cell(1, 1);
  const tiles = [a, h, b].map(point => ({ ...point, biome: "plains" }));
  const edges = [{ from: a, to: h }, { from: h, to: b }];
  const bend = { hex: h, from: a, to: b };
  const road = { ...bend, controls: [[-4503, 3700], [-2500, 3500], [750, 5000], [1588, 7483]] };
  const river = { ...bend, controls: [[-4503, -1430], [-2350, -900], [1500, 1000], [3489, 3180]] };
  const { roadPath } = atlasGeography({ tiles, geography: { roads: edges }, path_bends: { roads: [road] } });
  assert.ok(roadPath.includes("21.48,13.7M27.57,17.48Q"));
  assert.ok(roadPath.includes("M21.478,13.700C23.481,13.500 26.731,15.000 27.569,17.483"));
  const riverMap = { tiles, geography: { rivers: edges }, path_bends: { rivers: [river] } };
  const [{ d }] = atlasGeography(riverMap).riverStrokes;
  assert.ok(d.includes("21.48,8.57M29.47,13.18Q"));
  assert.ok(d.includes("M21.478,8.570C"));
  const clipped = atlasGeography({ ...riverMap, tiles: tiles.slice(0, 2) });
  assert.equal(clipped.riverStrokes[0].d, "M8.66,10Q17.32,6.28 25.98,10");
});

test("existing worlds receive generation density controls and zero survives serialization", () => {
  const old = atlasGeneration({ settings: { width: 80, height: 60 } });
  assert.deepEqual([old.settings.river_density, old.settings.lake_density, old.settings.island_density], [2, 2, 2]);
  old.settings.island_density = 0;
  assert.equal(generationIssue(old), "");
  assert.equal(generationPayload(old).settings.island_density, 0);
  old.settings.river_density = 4;
  assert.equal(generationIssue(old), "invalidSettings");
});
