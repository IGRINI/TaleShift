import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createInstance } from "i18next";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider } from "react-i18next";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const en = {};
for (const name of ["game", "studio", "narrative"]) {
  en[name] = JSON.parse(await readFile(new URL(`../src/locales/en/${name}.json`, import.meta.url), "utf8"));
}
const i18n = createInstance();
await i18n.init({ lng: "en", resources: { en }, interpolation: { escapeValue: false } });
const vite = await createServer({
  root,
  configFile: false,
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
const load = async name => (await vite.ssrLoadModule(`/src/components/${name}.jsx`)).default;
const [Panel, Sheet, Detail] = await Promise.all([
  load("ScenePanel"), load("CharacterSheet"), load("WorldDetailModal"),
]).finally(() => vite.close());

function render(component, props) {
  return renderToStaticMarkup(createElement(I18nextProvider, { i18n }, createElement(component, props)));
}

test("the hero comes first and only the location detail displays scene art", () => {
  const scene = { title: "Lighthouse", image_url: "/moment.png", base_image_url: "/shore.png" };
  const html = render(Panel, {
    scene,
    playerCharacter: { name: "Courier", portrait_url: "/hero.png" },
    onIllustrateMoment: () => {},
  });
  assert.match(html, /src="\/hero.png".*scene-location.*Lighthouse.*Illustrate this moment/);
  assert.doesNotMatch(html, /moment\.png|shore\.png/);
  const detail = render(Detail, { kind: "scene", scene });
  assert.match(detail, /Moment<.*Location<.*src="\/moment.png"/);
});

test("the character and nearby cast remain readable before any pictures arrive", () => {
  const html = render(Panel, {
    scene: { title: "Pier", present_npcs: ["sailor"], creatures: [{ id: "wolf", name: "Grey wolf" }] },
    playerCharacter: { name: "Courier", condition: "Wounded" },
    npcs: [{ id: "sailor", name: "Boatman" }, { id: "other", name: "Offscreen" }],
  });
  assert.match(html, /Courier.*Wounded.*Character sheet.*Boatman.*Grey wolf/);
  assert.doesNotMatch(html, /Offscreen|<img|Illustrate this moment/);
});

test("the wallet is the first row inside the inventory below the quest journal", () => {
  const html = render(Panel, {
    playerCharacter: { name: "Courier", inventory: ["3 gp", "Letter — sealed", "5 gp"] },
    children: createElement("section", null, "Find the bell"),
  });
  assert.match(html, /Character sheet.*Find the bell.*scene-inventory.*Inventory.*<\/summary><span class="scene-wallet.*8 gp.*<ul>.*Letter.*sealed/);
  assert.doesNotMatch(html, /3 gp|5 gp|scene-wallet.*Character sheet/);
});

test("the narrative sheet shows specialties and techniques but hides facts for other readers", () => {
  const html = render(Sheet, {
    pc: { name: "Courier", inventory: ["Letter"], equipment: ["Coat"] },
    narrativeSheet: {
      skills: { sail: 4 }, specialties: { sail: "Navigation" },
      techniques: [{ name: "Tide reading", effect: "Spot safe passages" }],
      facts: [{ text: "Knows the coast" }, { text: "Hidden reef", readers: ["gm"] }],
    },
  });
  assert.match(html, /Coat.*Navigation.*Tide reading.*Spot safe passages.*Knows the coast.*Letter/);
  assert.doesNotMatch(html, /Hidden reef/);
});

test("the DnD sheet preserves zero HP, signed bonuses and spell details", () => {
  const html = render(Sheet, {
    pc: {
      name: "Ranger", hp: { current: 0, max: 22 }, abilities: { DEX: 16, STR: 8 },
      skills: { stealth: 5 }, saving_throws: { STR: -1 },
      spells: [{ name: "Fog Cloud", level: 1, effect: "Obscure the pier" }], concentration: "Fog Cloud",
    },
  });
  assert.match(html, /0 \/ 22/);
  assert.match(html, /Strength.*Dexterity/);
  assert.match(html, /Stealth.*\+5/);
  assert.match(html, /-1.*Fog Cloud.*Obscure the pier/);
});
