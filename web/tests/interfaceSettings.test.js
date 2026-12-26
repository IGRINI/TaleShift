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
  assert.deepEqual(read(), { sceneTransparency: 50, miniTransparency: 0, speechMuted: true });
  setSceneTransparency(100);
  assert.deepEqual(read(), { sceneTransparency: 100, miniTransparency: 0, speechMuted: true });
});

test("Mini window transparency is independent of scene art and speech", async t => {
  const { setMiniTransparency, setSceneTransparency, setSpeechMuted, read } = await loadSettings(t, {
    sceneTransparency: 21, speechMuted: true,
  });
  setMiniTransparency(35.6);
  assert.deepEqual(read(), { sceneTransparency: 21, miniTransparency: 36, speechMuted: true });
  setSceneTransparency(75);
  setSpeechMuted(false);
  assert.equal(read().miniTransparency, 36);
  setMiniTransparency(155);
  assert.equal(read().miniTransparency, 100);
  setMiniTransparency(-5);
  assert.equal(read().miniTransparency, 0);
  setMiniTransparency(NaN);
  assert.equal(read().miniTransparency, 0);
});

for (const value of [0, 42, 80, 100, null, "invalid"]) {
  test(`restores the Mini window transparency setting from ${value}`, async t => {
    const { setSpeechMuted, read } = await loadSettings(t, { miniTransparency: value });
    setSpeechMuted(true);
    assert.equal(read().miniTransparency, typeof value === "number" ? value : 0);
  });
}

for (const value of [0, 37, 100]) {
  test(`restores ${value}% scene transparency`, async t => {
    const { setSpeechMuted, read } = await loadSettings(t, { sceneTransparency: value });
    setSpeechMuted(false);
    assert.equal(read().sceneTransparency, value);
  });
}
