import assert from "node:assert/strict";
import test from "node:test";

async function loadSettings(t, saved) {
  const key = "gmlab.interfaceSettings";
  const storage = new Map([[key, JSON.stringify(saved)]]);
  globalThis.window = {
    localStorage: {
      getItem: name => storage.get(name),
      setItem: (name, value) => storage.set(name, value),
    },
  };
  t.after(() => { delete globalThis.window; });
  const settings = await import(`../src/interfaceSettings.js?test=${encodeURIComponent(t.name)}`);
  return { ...settings, read: () => JSON.parse(storage.get(key)) };
}

test("the old background toggle gives way to a visible scene without changing speech", async t => {
  const { setSceneTransparency, setSpeechMuted, read } = await loadSettings(t, {
    sceneBackground: false, speechMuted: true,
  });
  setSpeechMuted(true);
  assert.deepEqual(read(), { sceneTransparency: 50, speechMuted: true });
  setSceneTransparency(100);
  assert.deepEqual(read(), { sceneTransparency: 100, speechMuted: true });
});

for (const value of [0, 37, 100]) {
  test(`restores ${value}% scene transparency`, async t => {
    const { setSpeechMuted, read } = await loadSettings(t, { sceneTransparency: value });
    setSpeechMuted(false);
    assert.equal(read().sceneTransparency, value);
  });
}
