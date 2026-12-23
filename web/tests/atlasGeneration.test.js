import test from "node:test";
import assert from "node:assert/strict";
import { atlasBiomes, atlasGeneration, generationIssue, generationPayload, siteCounts, worldSpan } from "../src/atlasGeneration.js";
import { computeVisibility } from "../src/devSettings.js";
import { atlasLayers } from "../src/worldMapGeometry.js";
import { mapPatch, paintCells, reviseMap, startMapDraft } from "../src/worldMapEdits.js";

test("the manual map editor requires developer mode and its visibility flag", () => {
  assert.equal(computeVisibility({ developerMode: false, flags: { mapEditor: true } }).mapEditor, false);
  assert.equal(computeVisibility({ developerMode: true, flags: {} }).mapEditor, true);
  assert.equal(computeVisibility({ developerMode: true, flags: { mapEditor: false } }).mapEditor, false);
});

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

test("editing the generation form carries the architect’s continent plan through to the next map", () => {
  const region = { id: "groves", name: "Deepwood", center: { x: 25, y: 30 }, size: 110,
    biome_weights: { forest: 90, wetlands: 10 }, faction_id: "elves", visual_style: "Dense emerald canopy" };
  const form = atlasGeneration({ regions: [region], settings: { continents: 1 }, factions: [{ id: "elves", name: "Elves" }] });
  form.settings.km_per_hex = 60;
  assert.equal(generationIssue(form), "");
  assert.deepEqual(generationPayload(form).regions, [region]);
  assert.equal(generationIssue({ ...form, settings: { ...form.settings, continents: 2 } }), "regionCount");
  assert.equal(generationIssue({ ...form, factions: [] }), "regionReferences");
  assert.equal(generationIssue({ ...form, biomes: form.biomes.filter(row => row.id !== "forest") }), "regionReferences");
  assert.deepEqual(generationPayload({ ...form, regions: [] }).regions, []);
  assert.equal(Object.hasOwn(generationPayload(atlasGeneration()), "regions"), false);
});

test("generation preserves an explicit faction catalogue and leaves automatic lore selection available", () => {
  assert.equal(Object.hasOwn(generationPayload(atlasGeneration()), "factions"), false);
  assert.deepEqual(generationPayload(atlasGeneration({ factions: [] })).factions, []);
  const raw = { id: "canopy_court", name: "  Двор крон ", culture: "Эльфы", architecture: "Мосты в кронах " };
  const plan = atlasGeneration({ factions: [raw] });
  assert.equal(generationIssue(plan), "");
  assert.deepEqual(generationPayload(plan).factions, [{ ...raw, name: "Двор крон", architecture: "Мосты в кронах" }]);
  assert.equal(generationIssue({ ...plan, factions: [raw, raw] }), "invalidFaction");
  const automatic = atlasGeneration({ factions: [raw], custom_factions: false });
  assert.equal(automatic.factions[0].name, raw.name);
  automatic.settings.width = 120;
  assert.equal(Object.hasOwn(generationPayload(automatic), "factions"), false);
  assert.equal(generationPayload({ ...automatic, factions: [{ ...raw, name: "Ольховый двор" }] }).factions[0].name, "Ольховый двор");
  assert.equal(Object.hasOwn(generationPayload({ ...automatic, factions: [{ ...raw, name: raw.name.trim() }] }), "factions"), false);
});

test("settlements and dungeon sites have independent land densities and a live count", () => {
  const form = atlasGeneration({ settings: { width: 120, height: 80, settlement_density: 3, dungeon_density: 10 } });
  assert.deepEqual(siteCounts(form), { settlements: 13, dungeons: 22, ruins: 22 });
  form.settings.dungeon_density = "0";
  assert.deepEqual(siteCounts(form), { settlements: 13, dungeons: 0, ruins: 0 });
  assert.equal(generationIssue(form), "");
  const settings = generationPayload(form).settings;
  assert.equal(settings.dungeon_density, 0);
  assert.equal(settings.settlement_density, 3);
  assert.equal(Object.hasOwn(settings, "site_density"), false);
  form.settings.dungeon_density = 101;
  assert.equal(generationIssue(form), "invalidSettings");
  form.settings.dungeon_density = 1;
  form.settings.settlement_density = 0;
  assert.equal(generationIssue(form), "invalidSettings");
});
