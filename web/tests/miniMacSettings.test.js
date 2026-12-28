import assert from "node:assert/strict";
import test from "node:test";

test("native macOS Mini defaults and resets to 100% but honors an explicit zero", async t => {
  const key = "gmlab.interfaceSettings";
  const storage = new Map();
  globalThis.window = {
    location: { search: "?mini=1" },
    navigator: { platform: "MacIntel" },
    __TAURI__: {},
    localStorage: {
      getItem: name => storage.get(name),
      setItem: (name, value) => storage.set(name, value),
    },
  };
  t.after(() => { delete globalThis.window; });
  const settings = await import("../src/interfaceSettings.js?mac");
  assert.equal(settings.DEFAULT_MINI_TRANSPARENCY, 100);
  settings.setSpeechMuted(true);
  assert.equal(JSON.parse(storage.get(key)).miniTransparency, 100);
  settings.setMiniTransparency(0);

  const restored = await import("../src/interfaceSettings.js?mac-restored");
  restored.setSceneTransparency(42);
  assert.equal(JSON.parse(storage.get(key)).miniTransparency, 0);
  restored.setMiniTransparency(restored.DEFAULT_MINI_TRANSPARENCY);
  assert.deepEqual(JSON.parse(storage.get(key)), {
    sceneTransparency: 42, miniTransparency: 100, speechMuted: true,
  });
});
