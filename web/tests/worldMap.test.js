import assert from "node:assert/strict";
import test from "node:test";
import { api } from "../src/api.js";
import { clampCamera, extendBrushStroke, hexCenter, hitHex, mapBounds, selectionAnchor } from "../src/worldMapGeometry.js";

test("the travel action tracks the selected hex through zoom and pan and hides off screen", () => {
  const cell = { x: 4, y: 3 };
  const center = hexCenter(cell.x, cell.y);
  const viewport = { w: 360, h: 300 };
  assert.deepEqual(selectionAnchor(cell, center, viewport, 2), { left: 180, top: 122, above: true });
  const camera = { x: center.x + 10, y: center.y + 35 };
  assert.deepEqual(selectionAnchor(cell, camera, viewport, 4), { left: 140, top: 58, above: false });
  assert.equal(selectionAnchor(cell, camera, viewport, 5), null);
  assert.equal(selectionAnchor(null, camera, viewport, 1), null);
});

test("the hex under the cursor follows the pointy-top odd-row layout even near the coast of the map", () => {
  for (let y = 0; y < 5; y++) {
    for (let x = 0; x < 5; x++) {
      const center = hexCenter(x, y);
      for (const [dx, dy] of [[0, 0], [0, -9.9], [0, 9.9], [8.6, 0], [-8.6, 0]]) {
        assert.deepEqual(hitHex(center.x + dx, center.y + dy, 5, 5), { x, y });
      }
    }
  }
  assert.equal(hitHex(0, 0, 5, 5), null);
  assert.equal(hitHex(0, 25, 5, 5), null);
  const bounds = mapBounds(5, 5);
  assert.equal(hitHex(bounds.w, bounds.h, 5, 5), null);
});

test("zooming out recenters the whole map and panning keeps it in view at the maximum zoom", () => {
  const bounds = { w: 200, h: 100 };
  assert.deepEqual(clampCamera({ x: 222, y: -3, zoom: 0.1 }, bounds), { x: 100, y: 50, zoom: 1 });
  assert.deepEqual(clampCamera({ x: 222, y: -3, zoom: 12 }, bounds), { x: 190, y: 5, zoom: 10 });
});

test("one brush gesture covers skipped pointer samples and visits a hex only once", () => {
  const cells = new Map(), start = hexCenter(1, 3), end = hexCenter(9, 3);
  assert.equal(extendBrushStroke(cells, null, start, 12, 8), true);
  assert.equal(extendBrushStroke(cells, start, end, 12, 8), true);
  assert.equal(extendBrushStroke(cells, end, start, 12, 8), false);
  assert.deepEqual([...cells.values()], Array.from({ length: 9 }, (_, i) => ({ x: i + 1, y: 3 })));
});

test("terrain and dungeon fog are transmitted independently, including explicit false", async (t) => {
  const urls = [];
  t.mock.method(globalThis, "fetch", async url => {
    urls.push(url);
    return Response.json({ ok: true, atlas: { width: 16, height: 12, tiles: [], sites: [] }, art_url: url + "&art=1" });
  });
  const campaign = await api.worldAtlas("chat", "one/two", { fog: false, dungeonFog: true });
  const preview = await api.worldAtlas("world", "library", { fog: true, dungeonFog: false, preview: { x: 0, y: 0, place_id: "a b" } });
  assert.deepEqual(urls, [
    "/chats/one%2Ftwo/atlas?fog=false&dungeon_fog=true",
    "/worlds/library/atlas?fog=true&dungeon_fog=false&preview_x=0&preview_y=0&preview_site=a+b",
  ]);
  assert.equal(campaign.art_url, urls[0] + "&art=1");
  assert.equal(preview.art_url, urls[1] + "&art=1");
});
