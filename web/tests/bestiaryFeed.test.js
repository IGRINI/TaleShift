import assert from "node:assert/strict";
import test from "node:test";
import { createBestiaryFeed, toggleLoadedSelection } from "../src/bestiaryFeed.js";

function page(ids, more) {
  return { creatures: ids.map(id => ({ id })), has_more: more };
}

test("selecting loaded rows across searches retains earlier choices and never duplicates IDs", () => {
  const old = [{ id: "owl" }, { id: "bear" }], visible = [{ id: "bear" }, { id: "troll" }];
  const key = card => card.id;
  const selected = toggleLoadedSelection(old, visible, key);
  assert.deepEqual(selected.map(key), ["owl", "bear", "troll"]);
  assert.deepEqual(toggleLoadedSelection(selected, visible, key), [old[0]]);
  assert.deepEqual(toggleLoadedSelection(["owl"], ["bear"]), ["owl", "bear"]);
});

test("scroll appends a page once and stops at the last page", async () => {
  const offsets = [], states = [];
  let release;
  const feed = createBestiaryFeed(async offset => {
    offsets.push(offset);
    if (!offset) return page(["ant", "bear"], true);
    await new Promise(resolve => { release = resolve; });
    return page(["bear", "dragon"], false);
  }, state => states.push(state), 2);
  await feed.next();
  const append = feed.next();
  await feed.next();
  assert.deepEqual(states.at(-1).rows.map(card => card.id), ["ant", "bear"]);
  release();
  await append;
  await feed.next();
  assert.deepEqual(offsets, [0, 2]);
  assert.deepEqual(states.at(-1).rows.map(card => card.id), ["ant", "bear", "dragon"]);
  assert.equal(states.at(-1).more, false);
  feed.stop();
});

test("failed append preserves previous cards and retries the same offset", async () => {
  let attempts = 0, latest;
  const feed = createBestiaryFeed(async offset => {
    if (!offset) return page(["ant"], true);
    if (!attempts++) throw Error("offline");
    return page(["bear"], false);
  }, state => { latest = state; }, 1);
  await feed.next();
  await feed.next();
  assert.equal(latest.error, "offline");
  assert.deepEqual(latest.rows, [{ id: "ant" }]);
  await feed.next();
  assert.equal(attempts, 1);
  await feed.retry();
  assert.deepEqual(latest.rows.map(c => c.id), ["ant", "bear"]);
  feed.stop();
});

test("metadata changes refresh loaded pages and preserve the scroll window", async () => {
  let revised = false, latest;
  const feed = createBestiaryFeed(async offset => ({
    creatures: [{ id: offset ? "bear" : "ant", loot_type: revised ? "natural_trophy" : undefined }],
    has_more: offset === 0,
  }), state => { latest = state; }, 1);
  await feed.next();
  await feed.next();
  revised = true;
  await feed.reload();
  assert.deepEqual(latest.rows, [{ id: "ant", loot_type: "natural_trophy" }, { id: "bear", loot_type: "natural_trophy" }]);
  feed.stop();
});

test("discarded filter requests cannot publish stale results", async () => {
  let release, latest;
  const feed = createBestiaryFeed(() => new Promise(resolve => { release = resolve; }), value => { latest = value; }, 1);
  const request = feed.next();
  feed.stop();
  release(page(["ant"], false));
  await request;
  assert.deepEqual(latest.rows, []);
});
