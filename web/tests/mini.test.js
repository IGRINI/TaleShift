import test from "node:test";
import assert from "node:assert/strict";
import { isIPad, miniMode } from "../src/mini.js";
import { gameLayout } from "../src/useGameSidebar.js";

test("only the explicit mini flag selects the standalone client", () => {
  for (const search of ["", "?mini", "?mini=0", "?type=mini", "?mini=10"]) {
    assert.equal(miniMode(search), false);
  }
  assert.equal(miniMode("?mini=1"), true);
  assert.equal(miniMode("?language=ru&mini=1"), true);
});

function viewport(width, height, navigator = {}) {
  return {
    navigator,
    matchMedia(query) {
      const min = query.match(/min-width: (\d+)px/)?.[1] ?? 0;
      const max = query.match(/max-width: (\d+)px/)?.[1] ?? Infinity;
      const portrait = !query.includes("orientation: portrait") || height >= width;
      return { matches: portrait && width >= min && width <= max };
    },
  };
}

test("portrait phones use Pulse without a query string and reveal the scene at 620 px", () => {
  assert.deepEqual(gameLayout(viewport(390, 844)), { pulse: true, wide: false, mobile: true, tablet: false });
  assert.equal(gameLayout(viewport(619, 920)).wide, false);
  assert.equal(gameLayout(viewport(620, 920)).wide, true);
  assert.equal(gameLayout(viewport(820, 1180)).tablet, true);
});

test("iPad keeps the wide layout on rotation and adapts to a narrow split view", () => {
  for (const navigator of [
    { userAgent: "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X)" },
    { platform: "MacIntel", maxTouchPoints: 5 },
    { userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15)", maxTouchPoints: 5 },
  ]) {
    assert.equal(isIPad(navigator), true);
    for (const [width, height] of [[820, 1180], [1180, 820], [1366, 1024]]) {
      assert.deepEqual(gameLayout(viewport(width, height, navigator)), {
        pulse: true, wide: true, mobile: true, tablet: true,
      });
    }
    assert.equal(gameLayout(viewport(540, 860, navigator)).wide, false);
  }
});

test("landscape phones and desktop browsers keep their existing layouts", () => {
  for (const navigator of [
    { userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)", maxTouchPoints: 5 },
    { userAgent: "Mozilla/5.0 (Linux; Android 15)", maxTouchPoints: 5 },
    { platform: "MacIntel", maxTouchPoints: 0 },
    { platform: "Win32", maxTouchPoints: 10 },
  ]) {
    assert.equal(gameLayout(viewport(844, 390, navigator)).pulse, false);
    assert.equal(gameLayout(viewport(667, 375, navigator)).pulse, false);
    assert.equal(gameLayout(viewport(1440, 900, navigator)).mobile, false);
  }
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
    navigator: { platform: "MacIntel" },
    __TAURI__: { core: { invoke: (...args) => calls.push(args) } },
  };
  const desktop = await import("../src/mini.js?desktop");
  assert.equal(desktop.isNativeMini, false);
  assert.equal(desktop.isMacMini, false);
  desktop.windowAction("hide");
  assert.equal(calls.length, 0);
  window.location.search = "?mini=1";
  const mini = await import("../src/mini.js?widget");
  assert.equal(mini.isNativeMini, true);
  assert.equal(mini.isMacMini, true);
  for (const action of ["hide", "resize", "drag", "server"]) {
    mini.windowAction(action);
    assert.deepEqual(calls.pop(), ["mini_window", { action }]);
  }
  window.navigator = { platform: "Win32" };
  assert.equal((await import("../src/mini.js?windows")).isMacMini, false);
  window.navigator = { platform: "MacIntel", maxTouchPoints: 5 };
  assert.equal((await import("../src/mini.js?tablet")).isMacMini, false);
  window.navigator = { platform: "MacIntel" };
  delete window.__TAURI__;
  assert.equal(mini.windowAction("hide"), undefined);
  const browser = await import("../src/mini.js?browser");
  assert.equal(browser.isNativeMini, false);
  assert.equal(browser.isMacMini, false);
});
