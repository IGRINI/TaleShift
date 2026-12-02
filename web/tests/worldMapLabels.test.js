import assert from "node:assert/strict";
import test from "node:test";
import { draftLabels, knownLabels, layoutLabels } from "../src/worldMapLabels.js";
import { hexCenter, mapBounds } from "../src/worldMapGeometry.js";
import { siteMarkers } from "../src/worldMapGeography.js";

const city = { x: 2, y: 1, kind: "city", name: "Эльмир" };
const forest = { x: 7, y: 5, kind: "forest", name: "Леса эльфийской песни" };
const label = ({ x, y, kind, name }) => ({ hex: { x, y }, kind, text: name });
const region = { hex: { x: 5, y: 3 }, kind: "region", text: "Синяя долина" };
const measure = text => [...text].length * 7;

test("map labels require charted hexes and disclosed places on both the base map and illustrated layer", () => {
  const tiles = new Map([["2,1", {}], ["7,5", {}]]);
  assert.deepEqual(knownLabels([label(city), region, label(forest)], [city], tiles), [label(city)]);
  assert.deepEqual(knownLabels([], [city, forest], tiles), []);
  assert.deepEqual(knownLabels(undefined, [city, forest], tiles), [label(city), label(forest)]);
  tiles.set("5,3", {});
  assert.deepEqual(knownLabels([region], [], tiles), [region]);
});

test("labels fit inside the map, avoid each other, and stay near their hex as zoom reveals more names", () => {
  const sites = Array.from({ length: 60 }, (_, i) => ({ kind: "city", x: i % 10, y: Math.floor(i / 10), name: "Город №" + i }));
  const labels = [...sites.map(label), label(forest)];
  const bounds = mapBounds(12, 8);
  const markers = siteMarkers(sites);
  const overview = layoutLabels(labels, markers, bounds, 1, measure);
  const detail = layoutLabels(labels, markers, bounds, 5, measure);
  assert.ok(overview.length > 0 && overview.length < detail.length);
  for (const [i, placed] of detail.entries()) {
    const box = placed.box;
    assert.ok(box.left >= 0 && box.top >= 0 && box.right <= bounds.w && box.bottom <= bounds.h);
    assert.ok(detail.slice(0, i).every(({ box: b }) => b.right <= box.left || b.left >= box.right || b.bottom <= box.top || b.top >= box.bottom));
    const at = hexCenter(placed.hex.x, placed.hex.y);
    const dx = Math.max(box.left - at.x, at.x - box.right, 0), dy = Math.max(box.top - at.y, at.y - box.bottom, 0);
    assert.ok(Math.hypot(dx, dy) < 7);
  }
});

test("continent names stay attached to visible land across a biome repaint", () => {
  const continent = { hex: { x: 0, y: 0 }, kind: "continent", text: "Ash Crown" };
  const tile = { x: 0, y: 0, biome: "mountains", region_id: "ash" };
  const base = { width: 1, tiles: [tile], sites: [], labels: [continent] };
  assert.deepEqual(knownLabels(base.labels, [], new Map()), []);
  assert.deepEqual(knownLabels(base.labels, [], new Map([["0,0", tile]])), [continent]);
  assert.deepEqual(draftLabels({ ...base, tiles: [{ ...tile, biome: "desert" }] }, base), [continent]);
  assert.deepEqual(draftLabels({ ...base, tiles: [{ ...tile, biome: "ocean" }] }, base), []);
});

test("renaming, moving and removing a draft site replace its original label and keep intact region names", () => {
  const tiles = Array.from({ length: 100 }, (_, i) => ({ x: i % 10, y: Math.floor(i / 10), biome: "forest" }));
  const base = { width: 10, tiles, sites: [city, forest], labels: [label(city), region, label(forest)] };
  const moved = { ...forest, x: 8, name: "Песенный бор" };
  assert.equal(draftLabels(base, base), base.labels);
  const draft = { ...base, sites: [moved] };
  assert.deepEqual(draftLabels(draft, base), [region, label(moved)]);
  const flood = { ...draft, tiles: tiles.slice() };
  flood.tiles[35] = { x: 5, y: 3, biome: "ocean" };
  assert.deepEqual(draftLabels(flood, base), [label(moved)]);
});
