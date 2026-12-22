import test from "node:test";
import assert from "node:assert/strict";
import { api } from "../src/api.js";
import { chapterBudget, contextThresholds } from "../src/chapterBudget.js";

test("the model window caps the selected budget and both chapter thresholds", () => {
  assert.deepEqual(contextThresholds(512000, 500000), { limit: 500000, check: 375000, compact: 450000 });
  assert.deepEqual(contextThresholds(128000, 500000), { limit: 128000, check: 96000, compact: 115200 });
  assert.deepEqual(contextThresholds(1000000, null), { limit: 1000000, check: 750000, compact: 900000 });
  assert.deepEqual(contextThresholds(256000, 0), { limit: 256000, check: 192000, compact: 230400 });
});

test("chapter checks use the smaller budget, total request and deferred scene boundary", () => {
  const gm = { limit: 100000, history: 42000, active: 48000, request: 55000 };
  assert.deepEqual(chapterBudget({ gm }, 80000), { active: 55000, limit: 80000, untilCheck: 5000 });
  assert.equal(chapterBudget({ gm }, 200000).untilCheck, 20000);
  assert.equal(chapterBudget({ gm }, 64000).untilCheck, 0);
  assert.equal(chapterBudget({ gm: { ...gm, chapter_pending: true } }).untilCheck, 0);
  assert.equal(chapterBudget({ gm: { active: 500, limit: 1000 } }).untilCheck, 250);
});

test("ending a chapter targets the selected chat and returns the complete new session", async t => {
  const next = { ok: true, chat: { id: "next" }, state: { chapters: [{ number: 1 }] }, transcript: { events: [] } };
  t.mock.method(globalThis, "fetch", (url, init) => {
    assert.equal(url, "/chats/chat%2Fone/chapter");
    assert.equal(init.method, "POST");
    assert.deepEqual(JSON.parse(init.body), {});
    return Response.json(next);
  });
  assert.deepEqual(await api.finishChapter("chat/one"), next);
});
