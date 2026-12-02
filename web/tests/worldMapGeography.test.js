import test from "node:test";
import assert from "node:assert/strict";
import { atlasGeography, featuresAt, mapSiteKind } from "../src/worldMapGeography.js";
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

test("existing worlds receive generation density controls and zero survives serialization", () => {
  const old = atlasGeneration({ settings: { width: 80, height: 60 } });
  assert.deepEqual([old.settings.river_density, old.settings.lake_density, old.settings.island_density], [2, 2, 2]);
  old.settings.island_density = 0;
  assert.equal(generationIssue(old), "");
  assert.equal(generationPayload(old).settings.island_density, 0);
  old.settings.river_density = 4;
  assert.equal(generationIssue(old), "invalidSettings");
});
