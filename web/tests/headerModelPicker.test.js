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
const [{ default: Picker }, { setUiLanguage }] = await Promise.all([
  vite.ssrLoadModule("/src/components/HeaderModelPicker.jsx"),
  vite.ssrLoadModule("/src/i18n/index.js"),
]).finally(() => vite.close());
await setUiLanguage("ru");

function render(speeds, props = {}) {
  return renderToStaticMarkup(createElement(Picker, {
    binding: { connector_id: "codex", model_id: "gpt-6.2-sol" },
    connectors: [{ id: "codex", name: "Codex" }],
    models: [{ id: "gpt-6.2-sol", connector_id: "codex", supported_speeds: speeds }],
    loadingIds: [],
    speed: "ultrafast",
    ...props,
  }));
}

test("the speed control sits inside the model picker and marks the active tier", () => {
  const html = render(["fast", "ultrafast"]);
  assert.match(html, /class="header-model-picker"><button[^>]*class="model-speed ultrafast"/);
  assert.match(html, /aria-label="Скорость игровой модели · Ultrafast"[^>]*><svg/);
  assert.equal(html.match(/aria-haspopup="menu"/g).length, 2);
  assert.match(html, /class="model-select".*GPT-6.2 Sol/);
  assert.equal(html.match(/role="menuitemradio"/g).length, 4);
  assert.match(html, /aria-checked="true"[^>]*><span>Ultrafast/);
  assert.match(html, /aria-checked="true"[^>]*><span>GPT-6.2 Sol/);
  assert.doesNotMatch(html, /Обновить модели/);
});

test("the model menu can be opened to refresh an empty catalog", () => {
  const html = render([], { models: [] });
  assert.match(html, /class="model-select"[^>]*><span>gpt-6.2-sol/);
  assert.doesNotMatch(html, /class="model-select"[^>]*disabled/);
});

test("the Mini rail opens a single picker with the current model and available speed choices", () => {
  const html = render(["fast", "ultrafast"], { rail: true });
  assert.equal(html.match(/aria-haspopup="menu"/g).length, 1);
  assert.match(html, /class="rail-model" aria-label="Модель · GPT-6.2 Sol · Ultrafast"/);
  assert.match(html, /<b>6.2<\/b><span>Sol<\/span>/);
  assert.match(html, /class="rail-speeds".*Standard.*Fast.*aria-checked="true"[^>]*><span>Ultrafast/);
  assert.match(html, /aria-checked="true"[^>]*><span>GPT-6.2 Sol/);
  assert.match(render(["fast"], { rail: true, busy: true }), /class="rail-model"[^>]*disabled/);
});

test("a model without speed tiers still has a visible model button in Mini", () => {
  const html = render([], { rail: true });
  assert.match(html, /class="rail-model" aria-label="Модель · GPT-6.2 Sol · Standard"/);
  assert.doesNotMatch(html, /rail-speeds|Ultrafast/);
  assert.equal(html.match(/role="menuitemradio"/g).length, 1);
});

test("models only offer supported speeds and fall back to Standard after a refresh", () => {
  assert.doesNotMatch(render([]), /model-speed/);
  const html = render(["fast"]);
  assert.match(html, /aria-checked="true"[^>]*><span>Standard/);
  assert.equal(html.match(/role="menuitemradio"/g).length, 3);
  for (const props of [{ busy: true }, { loadingIds: ["codex"] }]) {
    assert.match(render(["fast"], props), /class="model-speed standard"[^>]*disabled/);
  }
});
