import assert from "node:assert/strict";
import test from "node:test";
import { api } from "../src/api.js";
import { clampCamera, extendBrushStroke, hexCenter, hitHex, initialCamera, mapBounds, selectionAnchor, zoomCamera } from "../src/worldMapGeometry.js";

test("the campaign opens at 500% on the player, including the outermost hexes", () => {
  for (const player of [{ x: 27, y: 15 }, { x: 0, y: 0 }, { x: 63, y: 47 }]) {
    const bounds = mapBounds(64, 48, player);
    const camera = initialCamera(bounds);
    assert.deepEqual(camera, { ...hexCenter(player.x, player.y), zoom: 5 });
    const settled = clampCamera(camera, bounds);
    assert.ok(Math.hypot(settled.x - camera.x, settled.y - camera.y) < 1e-9);
    assert.deepEqual(zoomCamera(camera, bounds, 0.1, camera), initialCamera(mapBounds(64, 48)));
  }
});

test("a quest link takes priority over the player and maps without a player open in full", () => {
  const bounds = mapBounds(64, 48);
  assert.deepEqual(initialCamera(bounds), { x: bounds.w / 2, y: bounds.h / 2, zoom: 1 });
  const quest = { x: 26, y: 31 };
  assert.deepEqual(initialCamera(mapBounds(64, 48, { x: 10, y: 10 }), quest), { ...hexCenter(26, 31), zoom: 2 });
});

test("pinching follows the moving midpoint, caps at 1000% and recenters at 100%", () => {
  const bounds = { w: 400, h: 240 };
  const camera = { x: 200, y: 120, zoom: 5 };
  const anchor = { x: 216, y: 108 };
  const moved = { x: 224, y: 112 };
  assert.deepEqual(zoomCamera(camera, bounds, 1, anchor, moved), { x: 192, y: 116, zoom: 5 });
  assert.deepEqual(zoomCamera(camera, bounds, 0.5, anchor, moved), { x: 168, y: 124, zoom: 2.5 });
  assert.deepEqual(zoomCamera(camera, bounds, 3, anchor, moved), { x: 204, y: 112, zoom: 10 });
  assert.deepEqual(zoomCamera(camera, bounds, 0.1, anchor, moved), { x: 200, y: 120, zoom: 1 });
  assert.deepEqual(zoomCamera(camera, bounds, 2, anchor), { x: 208, y: 114, zoom: 10 });
});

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
