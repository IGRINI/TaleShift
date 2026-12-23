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
  assert.deepEqual(chapterBudget({ gm }, 80000), {
    active: 55000, limit: 80000, check: 60000, compact: 72000, untilCheck: 5000,
  });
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

test("manual progress goes to the dialog and an interrupted stream preserves an already delivered result", async t => {
  const start = { scope: "chapter", completed: 0, total: 3, eta_seconds: null };
  const second = { ...start, completed: 1, eta_seconds: 10 };
  const bundle = { ok: true, chat: { id: "new" }, state: {}, transcript: { events: [] } };
  t.mock.method(globalThis, "fetch", (url, init) => {
    assert.equal(url, "/chats/old/chapter");
    assert.equal(init.headers.get("Accept"), "text/event-stream");
    const frames = [start, second, null].map(data => ({ kind: "compact_progress", data }));
    frames.push({ kind: "result", data: bundle });
    const bytes = new TextEncoder().encode(frames.map(f => "data: " + JSON.stringify(f) + "\n\n").join(""));
    return new Response(new ReadableStream({
      start(controller) { controller.enqueue(bytes); },
      pull(controller) { controller.error(new TypeError("disconnected")); },
    }), { headers: { "content-type": "text/event-stream; charset=utf-8" } });
  });
  const updates = [];
  assert.deepEqual(await api.finishChapter("old", data => updates.push(data)), bundle);
  assert.deepEqual(updates, [start, second, null]);
});
