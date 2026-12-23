import test from "node:test";
import assert from "node:assert/strict";
import { trackComposerViewport } from "../src/composerViewport.js";

test("composer tracks the visible rectangle once, including browser panning", (t) => {
  const viewport = Object.assign(new EventTarget(), { height: 820, offsetTop: 0, scale: 1 });
  const input = new EventTarget();
  const styles = new Map();
  const classes = new Set();
  input.closest = () => ({
    classList: { add: name => classes.add(name), remove: name => classes.delete(name) },
    style: { setProperty: (key, value) => styles.set(key, value), removeProperty: key => styles.delete(key) },
  });
  const doc = { activeElement: input, documentElement: { clientHeight: 820 } };
  let frame;
  const globals = {
    window: Object.assign(new EventTarget(), { visualViewport: viewport }),
    document: doc,
    requestAnimationFrame: callback => { frame = callback; return 1; },
    cancelAnimationFrame: () => { frame = null; },
  };
  Object.assign(globalThis, globals);
  t.after(() => { for (const key of Object.keys(globals)) delete globalThis[key]; });
  const dispose = trackComposerViewport(input);
  const update = (target, type) => {
    target.dispatchEvent(new Event(type));
    frame();
  };
  assert.equal(classes.size, 0);
  viewport.height = 420;
  update(viewport, "resize");
  assert.equal(styles.get("--visible-height"), "420px");
  viewport.offsetTop = 400;
  update(viewport, "scroll");
  assert.equal(styles.get("--visible-top"), "400px");
  assert.equal(styles.get("--visible-height"), "420px");
  doc.documentElement.clientHeight = 420;
  update(window, "resize");
  assert.equal(styles.size, 0);
  doc.documentElement.clientHeight = 820;
  viewport.scale = 2;
  update(viewport, "resize");
  assert.equal(styles.size, 0);
  viewport.scale = 1;
  update(viewport, "resize");
  assert(classes.has("composer-viewport"));
  doc.activeElement = null;
  update(input, "blur");
  assert.equal(classes.size, 0);
  dispose();
  viewport.dispatchEvent(new Event("resize"));
  assert.equal(frame, null);
});
