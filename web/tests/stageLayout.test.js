import assert from "node:assert/strict";
import test from "node:test";

import { actorStyle, normalizeStage, sceneVisualKey, shadowStyle } from "../src/stageLayout.js";

const actor = (overrides = {}) => ({
  id: "mira",
  name: "Mira",
  url: "/image-files/run/mira.png",
  sprite_id: "base",
  sprite_label: "",
  x: 0.4,
  y: 0.9,
  scale: 0.6,
  flip: false,
  aspect: 0.4,
  ...overrides,
});

test("a stage needs a background and at least one drawable character", () => {
  assert.equal(normalizeStage(null), null);
  assert.equal(normalizeStage({ actors: [actor()] }), null);
  assert.equal(normalizeStage({ background_url: "/bg.png", actors: [] }), null);
  assert.equal(normalizeStage({ background_url: "/bg.png", actors: [{ id: "x" }, null, "y"] }), null);
  assert.equal(normalizeStage({ background_url: "/bg.png", actors: "none" }), null);

  const model = normalizeStage({ background_url: " /bg.png ", location_key: "mill", actors: [actor()] });
  assert.equal(model.background, "/bg.png");
  assert.equal(model.locationKey, "mill");
  assert.equal(model.actors[0].name, "Mira");
});

test("figures are painted back to front and bad numbers are tamed", () => {
  const model = normalizeStage({
    background_url: "/bg.png",
    actors: [
      actor({ id: "near", y: 0.95 }),
      actor({ id: "far", y: 0.7 }),
      actor({ id: "wild", x: "5", y: "oops", scale: -3, aspect: "nan" }),
    ],
  });
  assert.deepEqual(model.actors.map((item) => item.id), ["far", "wild", "near"]);
  const wild = model.actors.find((item) => item.id === "wild");
  assert.equal(wild.x, 1);
  assert.equal(wild.y, 0.9);
  assert.equal(wild.scale, 0.1);
  assert.equal(wild.aspect, 0);
});

test("a sprite stands on its foot line and mirrors when it faces left", () => {
  const model = normalizeStage({ background_url: "/bg.png", actors: [actor(), actor({ id: "b", flip: true })] });
  const [first, second] = model.actors;
  const style = actorStyle(first);
  assert.equal(style.left, "40%");
  assert.equal(style.top, "90%");
  assert.equal(style.height, "60%");
  assert.equal(style.aspectRatio, "0.4");
  assert.equal(style.transform, "translate(-50%, -100%)");
  assert.equal(actorStyle(second).transform, "translate(-50%, -100%) scaleX(-1)");
  assert.equal(style.zIndex, 90);
  assert.equal(actorStyle({ ...first, aspect: 0 }).aspectRatio, undefined);
});

test("the contact shadow sits under the feet, just behind the sprite", () => {
  const [item] = normalizeStage({ background_url: "/bg.png", actors: [actor()] }).actors;
  const shadow = shadowStyle(item);
  assert.equal(shadow.left, "40%");
  assert.equal(shadow.top, "90%");
  assert.ok(shadow.zIndex < actorStyle(item).zIndex);
  assert.ok(parseFloat(shadow.width) > 0 && parseFloat(shadow.width) < 50);
});

test("scene keys match the ones the server files pictures under", () => {
  assert.equal(sceneVisualKey({ location_id: " mill ", scene_id: "s", title: "Old Mill" }), "mill");
  assert.equal(sceneVisualKey({ scene_id: "s1", title: "Old Mill" }), "s1");
  assert.equal(sceneVisualKey({ title: "Old Mill" }), "Old Mill");
  assert.equal(sceneVisualKey(null), "");
  assert.equal(sceneVisualKey("text"), "");
});
