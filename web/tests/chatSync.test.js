import assert from "node:assert/strict";
import test from "node:test";
import { watchChat } from "../src/chatSync.js";

const id = "ferry";
const idle = { ok: true, chat_id: id };
const turn = { chat_id: id, request_id: "r2", text: "Cross the river" };
const session = {
  ...idle,
  chat: { id, revision: "2:r2" },
  state: { visuals: { chat_id: id, turn: 2 } },
  transcript: { events: [{ kind: "player", request_id: "r2", data: turn.text }] },
};

function observe(t) {
  globalThis.window = new EventTarget();
  globalThis.document = new EventTarget();
  const calls = [];
  const updates = [];
  const api = {
    syncChat(chat, { since, signal }) {
      return new Promise((resolve, reject) => calls.push({ chat, since, signal, resolve, reject }));
    },
  };
  const stop = watchChat(api, id, "1:r1", update => updates.push(update));
  t.after(() => {
    stop();
    delete globalThis.window;
    delete globalThis.document;
  });
  return { calls, updates, stop };
}

test("an idle heartbeat keeps the same revision and a live request is handed off once", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { calls, updates } = observe(t);
  calls[0].resolve(idle);
  await Promise.resolve();
  t.mock.timers.tick(1);
  assert.deepEqual(updates, []);
  assert.deepEqual(calls.map(c => [c.chat, c.since]), [[id, "1:r1"], [id, "1:r1"]]);
  calls[1].resolve({ ...idle, turn });
  await Promise.resolve();
  t.mock.timers.tick(60000);
  assert.deepEqual(updates, [{ turn }]);
  assert.equal(calls.length, 2);
});

test("returning from the background catches up before following a newer live turn", async t => {
  const { calls, updates } = observe(t);
  document.hidden = true;
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(calls[0].signal.aborted, true);
  assert.equal(calls.length, 1);
  document.hidden = false;
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(calls[1].since, "1:r1");
  const next = { ...turn, request_id: "r3" };
  calls[1].resolve({ ...session, turn: next });
  calls[0].resolve({ ...idle, turn });
  await Promise.resolve();
  assert.equal(updates.length, 1);
  assert.deepEqual(updates[0].session.transcript, session.transcript);
  assert.deepEqual(updates[0].turn, next);
});

test("network loss, hung reads and unrelated game data never advance the displayed history", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { calls, updates } = observe(t);
  calls[0].reject(new TypeError("offline"));
  await Promise.resolve();
  t.mock.timers.tick(1000);
  assert.equal(calls.length, 2);
  t.mock.timers.tick(30000);
  assert.equal(calls[1].signal.aborted, true);
  calls[2].resolve({ ...session, chat_id: "another-game" });
  await Promise.resolve();
  assert.deepEqual(updates, []);
  window.dispatchEvent(new Event("online"));
  calls[3].resolve(session);
  await Promise.resolve();
  assert.deepEqual(updates, [{ session, turn: undefined }]);
  assert.ok(calls.every(call => call.chat === id && call.since === "1:r1"));
});

test("switching games or starting a local action discards late results and removes wake listeners", async t => {
  const { calls, updates, stop } = observe(t);
  stop();
  calls[0].resolve(session);
  window.dispatchEvent(new Event("focus"));
  window.dispatchEvent(new Event("pageshow"));
  document.dispatchEvent(new Event("visibilitychange"));
  await Promise.resolve();
  assert.equal(calls[0].signal.aborted, true);
  assert.equal(calls.length, 1);
  assert.deepEqual(updates, []);
});
