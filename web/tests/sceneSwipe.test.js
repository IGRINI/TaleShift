import test from "node:test";
import assert from "node:assert/strict";
import { trackSceneSwipe } from "../src/sceneSwipe.js";

function gesture({ open = false, target = ".chat" } = {}) {
  const area = new EventTarget();
  area.getBoundingClientRect = () => ({ left: 0, width: 800 });
  area.closest = selectors => selectors.split(", ").includes(target) ? area : null;
  let changes = 0;
  const dispose = trackSceneSwipe(area, open, () => changes++);
  function touch(type, x, y = 200, time = 0, count = 1) {
    const points = Array.from({ length: count }, (_, identifier) => ({ identifier, clientX: x, clientY: y }));
    const event = new Event("touch" + type, { cancelable: true });
    Object.defineProperty(event, "timeStamp", { value: time });
    event.touches = type === "end" ? [] : points;
    event.changedTouches = points;
    area.dispatchEvent(event);
    assert.equal(event.defaultPrevented, false);
    return changes;
  }
  return { touch, dispose };
}

test("the scene opens to the right or with a left swipe from the left half", () => {
  const { touch, dispose } = gesture();
  touch("start", 570);
  assert.equal(touch("end", 710), 1);
  touch("start", 650);
  assert.equal(touch("end", 170), 1);
  touch("start", 210);
  assert.equal(touch("end", 70), 2);
  dispose();
  touch("start", 100);
  assert.equal(touch("end", 220), 2);
});

test("an open scene closes only on a left swipe over the panel or left side", () => {
  const { touch } = gesture({ open: true, target: ".scene-panel" });
  touch("start", 150);
  assert.equal(touch("end", 260), 0);
  touch("start", 530);
  assert.equal(touch("end", 355), 1);
  const rail = gesture({ open: true, target: ".mini-rail" });
  rail.touch("start", 53);
  assert.equal(rail.touch("end", 4), 1);
});

test("taps, scrolling, diagonal drags, long presses and cancelled or multi-touch gestures do nothing", () => {
  const { touch } = gesture();
  touch("start", 60);
  assert.equal(touch("end", 83), 0);
  touch("start", 60);
  touch("move", 68, 242);
  assert.equal(touch("end", 188), 0);
  touch("start", 60);
  assert.equal(touch("end", 170, 272), 0);
  touch("start", 60);
  assert.equal(touch("end", 170, 200, 980), 0);
  touch("start", 60);
  touch("cancel", 100);
  assert.equal(touch("end", 170), 0);
  touch("start", 60);
  touch("move", 112, 200, 30, 2);
  assert.equal(touch("end", 170), 0);
});

test("a delayed move from a previous gesture cannot cancel a new horizontal swipe", () => {
  const { touch } = gesture();
  touch("start", 180, 200, 100);
  touch("move", 180, 355, 80);
  assert.equal(touch("end", 58, 205, 310), 1);
});
