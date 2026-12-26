import assert from "node:assert/strict";
import test from "node:test";
import { loadInitialGame } from "../src/initialGame.js";

const id = "campaign";
const idle = { ok: true, chat_id: id, request_id: null };
const running = { ...idle, request_id: "turn-42", text: "Look around", history: { kind: "edit", turn: 4 } };
const state = { visuals: { chat_id: id } };
const events = [{ kind: "gm_narration", data: "The lantern flickers." }];
const session = { ok: true, chat_id: id, chat: { id, revision: "2:turn-41" }, state, transcript: { events } };

test("reload during a turn uses the saved session without queuing behind the turn lock", async () => {
  const calls = [];
  const api = {
    syncChat: async chat => { calls.push(chat); return { ...session, turn: running }; },
  };
  const result = await loadInitialGame(api, id);
  assert.deepEqual(result.turn, running);
  assert.deepEqual(result.session.transcript.events, events);
  assert.deepEqual(calls, [id]);
});

test("idle reload accepts either transcript format without switching the active game", async () => {
  for (const transcript of [events, { events }]) {
    const api = {
      activeTurn: async () => idle,
      syncChat: async chat => { assert.equal(chat, id); return { ...session, transcript }; },
    };
    const result = await loadInitialGame(api, "");
    assert.equal(result.session.chat.id, id);
    assert.deepEqual(result.session.transcript.events, events);
    assert.equal(result.session.state, state);
    assert.equal(result.turn, undefined);
  }
});

test("a failed scoped read never activates the game or falls back to another window's selection", async () => {
  const calls = [];
  const api = {
    syncChat: async chat => { calls.push(chat); throw new Error("offline"); },
    activateChat: async () => { calls.push("activate"); return session; },
    activeTurn: async () => { calls.push("discover"); return idle; },
  };
  await assert.rejects(loadInitialGame(api, id), /offline/);
  assert.deepEqual(calls, [id]);
});

test("a different or incomplete session never replaces a failed restore with an empty chat", async () => {
  for (const response of [
    { ...session, chat: { ...session.chat, id: "other" } },
    { ...session, state: { visuals: { chat_id: "other" } } },
    { ...session, turn: { ...running, chat_id: "other" } },
    { ...session, transcript: {} },
    { ok: true, chat_id: id },
    { ok: false },
  ]) {
    const api = { syncChat: async () => response };
    await assert.rejects(loadInitialGame(api, id));
  }
});
