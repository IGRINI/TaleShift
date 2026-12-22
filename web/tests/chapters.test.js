import test from "node:test";
import assert from "node:assert/strict";
import { api } from "../src/api.js";
import { chapterBudget } from "../src/chapterBudget.js";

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
