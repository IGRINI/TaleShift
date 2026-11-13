import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import { IMAGE_STYLE_MAX_LENGTH, IMAGE_STYLE_PRESETS, presetForStyle } from "../src/imageStyles.js";

function readJson(path) {
  return JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
}

test("every example style has a label in both languages and fits the field", () => {
  const ids = new Set();
  for (const preset of IMAGE_STYLE_PRESETS) {
    assert.ok(!ids.has(preset.id), `duplicate preset ${preset.id}`);
    ids.add(preset.id);
    assert.ok(preset.text.length > 0 && preset.text.length <= IMAGE_STYLE_MAX_LENGTH, preset.id);
    for (const lang of ["en", "ru"]) {
      const labels = readJson(`../src/locales/${lang}/settings.json`).general.imageStylePresets;
      assert.ok(typeof labels[preset.id] === "string" && labels[preset.id], `${lang}: ${preset.id}`);
    }
  }
});

test("the first example is the style the backend starts with", () => {
  const fixture = readJson("../../tests/reference/server/settings.json");
  assert.equal(IMAGE_STYLE_PRESETS[0].text, fixture.settings.image_style);
});

test("a typed style is matched to its example regardless of case and spacing", () => {
  const anime = IMAGE_STYLE_PRESETS.find((preset) => preset.id === "anime");
  assert.equal(presetForStyle(`  ${anime.text.toUpperCase()}  `)?.id, "anime");
  assert.equal(presetForStyle("my own style"), null);
  assert.equal(presetForStyle(""), null);
  assert.equal(presetForStyle(undefined), null);
});
