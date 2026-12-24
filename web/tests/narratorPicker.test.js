import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createInstance } from "i18next";
import { createElement as h } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider } from "react-i18next";
import { createServer } from "vite";

const vite = await createServer({
  root: fileURLToPath(new URL("../", import.meta.url)), configFile: false,
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
const { default: Picker, voiceChoices } = await vite.ssrLoadModule("/src/components/NarratorPicker.jsx")
  .finally(() => vite.close());

const voices = Object.fromEntries(["current", "previous", "latest", "older"].map(id => [id, { id, prompt: "Baritone" }]));

test("saved voices do not appear twice when they are also the newest generations", () => {
  const overlap = { ...voices, latest: voices.current, older: voices.previous };
  assert.deepEqual(voiceChoices(overlap).map(v => v.slot), ["current", "previous"]);
  assert.deepEqual(voiceChoices({ current: voices.current }).map(v => v.slot), ["current"]);
});

for (const lng of ["ru", "en"]) {
  test("the GM picker keeps the selected draft and labels all four choices in " + lng, async () => {
    const settings = JSON.parse(await readFile(new URL("../src/locales/" + lng + "/settings.json", import.meta.url)));
    const i18n = createInstance();
    await i18n.init({ lng, resources: { [lng]: { settings } } });
    const model = "voxcpm2";
    const draft = { voicestudio_narrators: { [model]: voices }, voicestudio_voice: { model, id: "older" } };
    const html = renderToStaticMarkup(h(I18nextProvider, { i18n }, h(Picker, { draft, model, ready: true })));
    assert.match(html, /value="older" selected/);
    for (const label of Object.values(settings.speech.variants)) assert.ok(html.includes(label));
    assert.ok(html.includes(settings.speech.regenerate));
    assert.ok(html.includes(settings.speech.listen));
    assert.ok(!html.includes(settings.speech.clone));
    const native = renderToStaticMarkup(h(I18nextProvider, { i18n }, h(Picker, {
      draft: { voicestudio_narrators: { omnivoice: voices } }, model: "omnivoice", ready: true, localStt: true,
    })));
    assert.ok(native.includes(settings.speech.clone));
    assert.ok(native.includes(settings.speech.autoTranscript));
    assert.ok(native.includes(settings.speech.lexicon));
    assert.ok(native.includes(settings.speech.whisper));
    for (const id of Object.keys(settings.speech.reactions)) assert.ok(native.includes('value="' + id + '"'));
  });
}
