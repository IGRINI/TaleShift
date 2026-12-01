import assert from "node:assert/strict";
import test from "node:test";
import { api } from "../src/api.js";
import { creatureMetadata, defaultCreaturePrompt, drawCreature } from "../src/bestiaryImages.js";

test("world and collection lists filter by size independently of strength", async t => {
  const queries = [];
  t.mock.method(globalThis, "fetch", async path => {
    queries.push(new URL(path, "http://localhost"));
    return Response.json({ ok: true, creatures: [] });
  });
  await api.bestiary({ world_id: "valley", size: "huge", min_strength: 1 });
  await api.bestiaryMembers("forest", { size: "tiny" });
  await api.bestiaryMembers("forest", { size: "" });
  assert.equal(queries[0].searchParams.get("size"), "huge");
  assert.equal(queries[0].searchParams.get("min_strength"), "1");
  assert.equal(queries[1].pathname, "/bestiaries/forest/creatures");
  assert.equal(queries[1].searchParams.get("size"), "tiny");
  assert.ok(!queries[2].searchParams.has("size"));
});

test("catalog copies, authoring and membership removal address the selected book", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (url, opts) => {
    calls.push([String(url), opts.method || "GET", opts.body && JSON.parse(opts.body)]);
    return Response.json({ ok: true });
  });
  const card = { id: "blue_deer", name: "Blue deer", size: "huge" };
  await api.addBestiaryMembers("river", [card.id], "forest");
  const expected = { ...card, name: "Deer", size: "small" };
  await api.updateBestiaryCreature("river", card.id, card, expected);
  await api.removeBestiaryCreature("river", card.id);
  await api.assignBestiaryMembers("forest", [card.id], "valley");
  assert.deepEqual(calls, [
    ["/bestiaries/river/members", "POST", { ids: ["blue_deer"], source_bestiary_id: "forest" }],
    ["/bestiaries/river/creatures/blue_deer", "PUT", { creature: card, expected }],
    ["/bestiaries/river/creatures/blue_deer", "DELETE", undefined],
    ["/bestiaries/forest/assign", "POST", { ids: ["blue_deer"], world_id: "valley" }],
  ]);
});

test("the Architect updates selected IDs in the active scope and reuses the known type catalog", async t => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (url, opts) => {
    calls.push([String(url), opts.method || "GET", opts.body && JSON.parse(opts.body)]);
    return Response.json({ ok: true });
  });
  await api.creatureTypes();
  const request = { ids: ["owl", "guard"], prompt: "Fill in missing loot", connector_id: "xai" };
  await api.reviseCreatures({ ...request, collection_id: "river" });
  await api.reviseCreatures({ ...request, world_id: "valley" });
  assert.deepEqual(calls, [
    ["/bestiary/taxonomy/types", "GET", undefined],
    ["/bestiary/actions/revise", "POST", { ...request, collection_id: "river" }],
    ["/bestiary/actions/revise", "POST", { ...request, world_id: "valley" }],
  ]);
});

test("bestiary redraw uses its saved style scope and writes the image to the same book or world", async t => {
  t.mock.method(globalThis, "fetch", async (url, opts) => {
    if (url === "/images/generate") {
      jobs.push(JSON.parse(opts.body));
      return Response.json({ ok: true, images: [{ url: "/images/job/image.png" }] });
    }
    if (url instanceof URL) return new Response(new Blob(["test"], { type: "image/png" }));
    written.push([String(url), JSON.parse(opts.body)]);
    return Response.json({ ok: true });
  });
  const oldWindow = globalThis.window, oldReader = globalThis.FileReader;
  t.after(() => {
    if (oldWindow === undefined) delete globalThis.window; else globalThis.window = oldWindow;
    if (oldReader === undefined) delete globalThis.FileReader; else globalThis.FileReader = oldReader;
  });
  globalThis.window = { location: { origin: "http://127.0.0.1" } };
  globalThis.FileReader = class {
    readAsDataURL() { this.result = "data:image/png;base64,dGVzdA=="; this.onload(); }
  };
  const jobs = [], written = [];
  const card = { id: "deer", name: "Deer", description: "Brown antlers", image_prompt: "previous prompt from a cached row" };
  const binding = { connector_id: "xai", model_id: "grok-4.5" };
  await drawCreature(card, binding, key => key, "forest");
  await drawCreature(card, binding, key => key, undefined, "valley");
  await drawCreature(card, binding, key => key);
  assert.equal(jobs[0].bestiary_id, "forest");
  assert.equal(jobs[0].bestiary_creature_id, "deer");
  assert.equal(jobs[0].bestiary_world_id, undefined);
  assert.equal(jobs[0].model_id, "grok-4.5");
  assert.equal(jobs[0].prompt, defaultCreaturePrompt(card));
  assert.equal(jobs[0].apply_style, undefined);
  assert.equal(jobs[1].bestiary_id, undefined);
  assert.equal(jobs[1].bestiary_creature_id, "deer");
  assert.equal(jobs[1].bestiary_world_id, "valley");
  assert.equal(jobs[2].bestiary_creature_id, "deer");
  assert.equal(jobs[2].bestiary_world_id, undefined);
  assert.equal(jobs[2].bestiary_id, undefined);
  assert.deepEqual(written.map(([path]) => path), ["/bestiary/deer/image?bestiary_id=forest", "/bestiary/deer/image?world_id=valley", "/bestiary/deer/image"]);
});

test("species edits omit collection art and a saved image prompt can be reset independently", async t => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, opts) => {
    calls.push([path, opts.method, JSON.parse(opts.body)]);
    return Response.json({ ok: true });
  });
  const card = { id: "deer", name: "Deer", size: "large", description: "Brown antlers", image: "/art", image_prompt: "Old prompt", image_status: "pending" };
  assert.deepEqual(creatureMetadata(card), { id: "deer", name: "Deer", size: "large", description: "Brown antlers" });
  assert.equal(defaultCreaturePrompt(card), "Deer. Brown antlers");
  await api.setBestiaryImagePrompt("forest", card.id, "At a salt lick");
  await api.setBestiaryImagePrompt("forest", card.id, "");
  assert.deepEqual(calls, [
    ["/bestiaries/forest/creatures/deer/image-prompt", "PUT", { prompt: "At a salt lick" }],
    ["/bestiaries/forest/creatures/deer/image-prompt", "PUT", { prompt: "" }],
  ]);
});
