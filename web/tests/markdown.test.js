import assert from "node:assert/strict";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createElement, Fragment } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const vite = await createServer({
  root: fileURLToPath(new URL("../", import.meta.url)),
  configFile: false,
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
});
const [{ default: MarkdownText, MarkdownInline }, { default: Message }, { ArchitectSegment },
  { EntityRegistryContext, normalizeEntities }, { setUiLanguage }, { SpeechContext }, { VisualActionsContext }] = await Promise.all([
  "/src/components/MarkdownText.jsx", "/src/components/Message.jsx", "/src/components/architectShared.jsx",
  "/src/entityContext.js", "/src/i18n/index.js", "/src/ttsStore.js", "/src/visualActionsContext.js",
].map(path => vite.ssrLoadModule(path))).finally(() => vite.close());

await setUiLanguage("ru");
const registry = normalizeEntities([{ kind: "npc", id: "ada", name: "Ада", color: "#abc" }]);
const render = (component, props, entities = registry) => renderToStaticMarkup(
  createElement(SpeechContext.Provider, { value: null },
    createElement(EntityRegistryContext.Provider, { value: entities }, createElement(component, props)))
);
const md = children => render(MarkdownText, { children });

function playerMessage(text, npcs, scene) {
  const refs = npcs.map(({ id, name, color }) => ({ kind: "npc", id, label: name, title: name, color }));
  return render(Message, { m: { type: "player", text } }, { ...normalizeEntities(refs, npcs), scene });
}

test("a map message shows its caption while drawing and offers zoom and redraw when ready", () => {
  const picture = { type: "illustration", illustrationId: "pic-1-1", handoutKind: "map", name: "План местности" };
  const card = (status, imageUrl = "") => render(VisualActionsContext.Provider, {
    value: { regenerate: () => {} },
    children: createElement(Message, { m: { ...picture, status, imageUrl } }),
  });
  assert.match(card("pending"), /role="status">Создаётся иллюстрация….*План местности/);
  assert.match(card("failed"), /Не удалось создать иллюстрацию.*<button.*Нарисовать эту картинку заново/);
  const ready = card("ready", "/image-files/run/map.png");
  assert.match(ready, /data-handout="map".*zoomable-image illustration-art.*alt="План местности"/);
  assert.match(ready, /src="\/image-files\/run\/map.png".*regen-btn.*<figcaption[^>]*>План местности/);
});

test("a merchant's description never makes her the tanner, but her visible name works anywhere", () => {
  const name = "Веса Марен, торговка дорожным снаряжением у кожевника";
  const merchant = { id: "vesa", name, known_name: "", public_label: name, color: "#abc" };
  const market = { location_id: "market", present_npcs: ["vesa"] };
  const port = { location_id: "port", npc_whereabouts: { vesa: { location_id: "market", status: "known" } } };
  for (const scene of [market, port]) {
    assert.doesNotMatch(playerMessage("Подхожу к кожевнику", [merchant], scene), /entity-ref-npc/);
  }
  const html = playerMessage("Веса Марен и торговка. Пишу Весе.", [merchant], port);
  assert.equal(html.match(/entity-ref-npc/g)?.length, 2);
  assert.match(html, />Веса Марен<\/span>/);
  assert.match(html, />Весе<\/span>/);
  assert.match(playerMessage("[[npc:vesa|торговка]]", [merchant], port), /entity-ref-npc.*#abc/);
});

test("a learned name stays global while the public occupation stays local", () => {
  const npc = { id: "borin", name: "Борин", known_name: "Борин", public_label: "Кожевник" };
  const text = "Передаю Борину письмо кожевнику";
  const local = playerMessage(text, [npc], { present_npcs: ["borin"] });
  assert.equal(local.match(/entity-ref-npc/g)?.length, 2);
  const distant = playerMessage(text, [npc], { location_id: "port" });
  assert.equal(distant.match(/entity-ref-npc/g)?.length, 1);
  assert.match(distant, />Борину<\/span>/);
});

test("occupations follow confirmed locations and never select an arbitrary NPC", () => {
  const tanner = { id: "old", name: "Кожевник", public_label: "Кожевник", known_name: "", color: "#aaa" };
  const other = { ...tanner, id: "new", color: "#bbb" };
  const text = "Подхожу к кожевнику";
  const npcs = [tanner, other];
  const scene = {
    location_id: "port",
    npc_whereabouts: {
      old: { location_id: "market", location_name: "Рынок", status: "known" },
      new: { location_id: "port", location_name: "Рынок", status: "known" },
    },
  };
  assert.match(playerMessage(text, npcs, scene), /entity-ref-npc.*#bbb/);
  assert.match(playerMessage(text, npcs, { present_npcs: ["old"] }), /entity-ref-npc.*#aaa/);
  assert.doesNotMatch(playerMessage(text, npcs, { present_npcs: ["old", "new"] }), /entity-ref-npc/);
  assert.doesNotMatch(playerMessage(text, npcs, { ...scene, location_id: "inn" }), /entity-ref-npc/);
  assert.doesNotMatch(playerMessage(text, npcs, undefined), /entity-ref-npc/);
});

const table = [
  "| Кто | Действие | Цена |",
  "| :--- | :---: | ---: |",
  "| [[npc:ada|**Ада**]] | меч \\| щит<br>лук | **3** |",
].join("\n");

test("GFM cells preserve alignment, entity labels, escapes, breaks and formatting", () => {
  const html = md(table);
  assert.match(html, /class="md-table"><table><thead>/);
  assert.equal(html.match(/<td\b/g).length, 3);
  assert.match(html, /text-align:left.*text-align:center.*text-align:right/s);
  assert.match(html, /entity-ref-npc.*--entity-color:#abc.*<strong>Ада<\/strong>/s);
  assert.match(html, /меч \| щит<br\/>лук/);
  assert.match(html, /<td style="text-align:right"><strong>3<\/strong>/);
  const escaped = md(table.replace("ada|", "ada\\|"));
  assert.match(escaped, /entity-ref-npc.*--entity-color:#abc/s);
  assert.equal(escaped.match(/<td\b/g).length, 3);
});

test("studio streaming, saved messages, narration and NPC speech all use block Markdown", () => {
  const studio = (content, live) => render(ArchitectSegment, { live, message: { role: "assistant", content } });
  for (const partial of ["| Кто |", "| Кто |\n| :-", table.slice(0, -20), "- ", "1. "]) {
    assert.match(studio(partial, true), /world-architect-caret/);
  }
  for (const html of [
    studio(table, false), studio(table, true),
    render(Message, { m: { type: "narration", text: table } }),
    render(Message, { m: { type: "npc", name: "Ада", revealed: true, response: table } }),
  ]) assert.match(html, /<table>.*<strong>3<\/strong>.*<\/table>/s);
});

test("nested blocks, tasks, reference links and autolinks render together", () => {
  const html = md([
    "Title", "=====", "", "> 3. Start", ">    - [x] ~~Done~~", ">    - [ ] **Try *again***",
    "", "---", "", "[Guide][ref]", "https://example.org", "", "[ref]: /rules",
  ].join("\n"));
  assert.match(html, /<h1>Title<\/h1>.*<blockquote>.*<ol start="3">.*<ul/s);
  assert.match(html, /type="checkbox"[^>]*checked.*<del>Done<\/del>/s);
  assert.match(html, /<strong>Try <em>again<\/em><\/strong>.*<hr\/>/s);
  assert.match(html, /href="\/rules".*<br\/>.*href="https:\/\/example.org"/s);
});

test("code, ordinary links and escaped pipes do not create extra entity tooltips", () => {
  const html = md([
    "Ада и [Ада](/person) `[[npc:ada|Ада]]`", "",
    "~~~text", table, "~~~", "", "Item | Value", "--- | ---", "A | `x\\|y`",
  ].join("\n"));
  assert.equal(html.match(/entity-ref-npc/g).length, 1);
  assert.match(html, /<code>\[\[npc:ada\|Ада\]\]<\/code>/);
  assert.match(html, /<pre><code class="language-text">.*\[\[npc:ada\|\*\*Ада\*\*\]\]/s);
  assert.match(html, /<td><code>x\|y<\/code><\/td>/);
  assert.equal(html.match(/<table>/g).length, 1);
});

test("unsafe links and raw HTML stay inert, ordinary images retain their preview", () => {
  const html = md([
    "[no](javascript:alert(1)) ![no](data:image/svg+xml,bad) [no](//example.org)",
    '<img src="x" onerror="bad()">', "", "![Map](/map.png)",
  ].join("\n"));
  assert.doesNotMatch(html, /<a |<img src="x"|javascript:|data:image/);
  assert.match(html, /class="image-thumb.*src="\/map.png"/s);
  const linked = md("[![Map](/map.png)](/world)");
  assert.match(linked, /<a href="\/world".*<img src="\/map.png"/);
  assert.doesNotMatch(linked, /<button/);
});

test("footnotes stay local when several replies use the same number", () => {
  const html = renderToStaticMarkup(createElement(Fragment, null, ...[1, 2].map(key =>
    createElement(MarkdownText, { key }, "Текст[^1]\n\n[^1]: Примечание")
  )));
  const ids = [...html.matchAll(/ id="([^"]+)"/g)].map(match => match[1]);
  assert.equal(ids.length, 6);
  assert.equal(new Set(ids).size, ids.length);
  assert.match(html, /Сноски/);
  for (const [, target] of html.matchAll(/href="#([^"]+)"/g)) assert.ok(ids.includes(target));
  assert.doesNotMatch(html, /target="_blank"/);
});

test("inline fields preserve list markers and do not insert block elements", () => {
  const html = render(MarkdownInline, { children: "1. **Ада**\n- вещь" });
  assert.doesNotMatch(html, /<(ol|ul|p)>/);
  assert.match(html, /^1\. <strong>.*entity-ref-npc.*<\/strong><br\/>.*- вещь/s);
});
