import test from "node:test";
import assert from "node:assert/strict";
import { miniMode } from "../src/mini.js";

test("the Pulse layout is opt-in even at mobile widths", () => {
  for (const search of ["", "?mini", "?mini=0", "?type=mini", "?mini=10"]) {
    assert.equal(miniMode(search), false);
  }
  assert.equal(miniMode("?mini=1"), true);
  assert.equal(miniMode("?language=ru&mini=1"), true);
});

test("only the mini client forwards window controls", async (t) => {
  const calls = [];
  const original = globalThis.window;
  t.after(() => {
    if (original === undefined) delete globalThis.window;
    else globalThis.window = original;
  });
  globalThis.window = {
    location: { search: "" },
    __TAURI__: { core: { invoke: (...args) => calls.push(args) } },
  };
  const desktop = await import("../src/mini.js?desktop");
  desktop.windowAction("hide");
  assert.equal(calls.length, 0);
  window.location.search = "?mini=1";
  const mini = await import("../src/mini.js?widget");
  for (const action of ["hide", "resize", "drag"]) {
    mini.windowAction(action);
    assert.deepEqual(calls.pop(), ["mini_window", { action }]);
  }
  delete window.__TAURI__;
  assert.equal(mini.windowAction("hide"), undefined);
});
