import assert from "node:assert/strict";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const vite = await createServer({
  root: fileURLToPath(new URL("../", import.meta.url)),
  configFile: false,
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
const [{ PersonalityTags }, { setUiLanguage }] = await Promise.all([
  vite.ssrLoadModule("/src/components/DebugPanel.jsx"),
  vite.ssrLoadModule("/src/i18n/index.js"),
]).finally(() => vite.close());

test("NPC traits show localized adjectives with accessible speech hints", async () => {
  const npc = { personality_tags: [{
    id: "curious", ru: "любознательная", en: "curious",
    ru_speech: "Подхватывает интересную деталь.", en_speech: "Picks up an intriguing detail.",
  }] };
  await setUiLanguage("ru");
  const ru = renderToStaticMarkup(createElement(PersonalityTags, { npc, editing: true }));
  assert.match(ru, /Черты характера/);
  assert.match(ru, /role="button".+>любознательная</);
  assert.match(ru, /влияет на речь/);
  await setUiLanguage("en");
  const en = renderToStaticMarkup(createElement(PersonalityTags, { npc }));
  assert.match(en, /Personality traits/);
  assert.match(en, />curious</);
  assert.doesNotMatch(en, /любознательная|<small>/);
  assert.equal(renderToStaticMarkup(createElement(PersonalityTags, { npc: {} })), "");
});
