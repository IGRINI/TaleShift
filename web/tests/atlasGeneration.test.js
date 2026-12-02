import test from "node:test";
import assert from "node:assert/strict";
import { atlasBiomes, atlasGeneration, generationIssue, generationPayload, worldSpan } from "../src/atlasGeneration.js";
import { atlasLayers } from "../src/worldMapGeometry.js";
import { mapPatch, paintCells, reviseMap, startMapDraft } from "../src/worldMapEdits.js";

test("world creation serializes dimensions, physical scale, optional seed and the world's own palette", () => {
  const form = atlasGeneration();
  form.settings = { ...form.settings, width: "160", height: "120", km_per_hex: "250" };
  form.biomes = [{ id: "sea", name: " Sea ", description: "", color: "#203342", terrain: "ocean" },
    { id: "grove", name: "Grove", description: "  Blue trees  ", color: "#306677", terrain: "forest" }];
  assert.equal(generationIssue(form), "");
  const payload = generationPayload(form);
  assert.equal(payload.settings.width, 160);
  assert.equal(payload.settings.km_per_hex, 250);
  assert.equal(payload.biomes[0].name, "Sea");
  assert.equal(payload.biomes[1].description, "Blue trees");
  assert.equal(payload.illustrate, true);
  assert.equal(Object.hasOwn(payload, "seed"), false);
  assert.equal(generationPayload({ ...form, seed: "0" }).seed, 0);
  assert.equal(worldSpan(form.settings).width, 40125);
  assert.equal(generationIssue({ ...form, biomes: form.biomes.slice(1) }), "needLandWater");
  const imported = atlasGeneration({ biomes: [{ id: "ocean", terrain: "ocean", color: "#112233" },
    { id: "forest", terrain: "forest", color: "#334455" }] });
  assert.equal(generationIssue(imported), "");
  assert.equal(generationPayload(imported).biomes[0].description, "");
  assert.equal(generationIssue(atlasGeneration({ biomes: "unreadable" })), "");
});

test("variants of the same terrain have separate SVG layers and are distinguishable in a brush patch", () => {
  const atlas = { width: 2, height: 1, biomes: [], sites: [],
    tiles: [{ x: 0, y: 0, biome: "forest", biome_id: "grove" }, { x: 1, y: 0, biome: "forest" }] };
  assert.deepEqual(atlasBiomes(atlas), []);
  assert.deepEqual(atlasLayers(atlas.tiles).map(layer => layer.biome), ["grove", "forest"]);
  const draft = startMapDraft({ atlas, revision: "r1" });
  const edited = reviseMap(draft, paintCells(atlas, [{ x: 1, y: 0 }], "forest", "grove"));
  assert.deepEqual(mapPatch(edited).tiles, [{ x: 1, y: 0, biome: "forest", biome_id: "grove" }]);
  const reverted = reviseMap(edited, paintCells(edited.atlas, [{ x: 1, y: 0 }], "forest"));
  assert.deepEqual(mapPatch(reverted).tiles, []);
});
