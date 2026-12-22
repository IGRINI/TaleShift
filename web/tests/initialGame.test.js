import assert from "node:assert/strict";
import test from "node:test";
import { loadInitialGame } from "../src/initialGame.js";

const id = "campaign";
const idle = { ok: true, chat_id: id, request_id: null };
const running = { ...idle, request_id: "turn-42", text: "Look around", history: { kind: "edit", turn: 4 } };
const state = { visuals: { chat_id: id } };
const events = [{ kind: "gm_narration", data: "The lantern flickers." }];
const session = { ok: true, chat: { id }, state, transcript: { events } };

test("reload during a turn uses the saved session without queuing behind the turn lock", async () => {
  const calls = [];
  const api = {
    activeTurn: async chat => { calls.push(["discover", chat]); return running; },
    activateChat: async chat => { calls.push(["open", chat]); return session; },
    state: async () => { calls.push("locked state"); },
    transcript: async () => { calls.push("locked transcript"); },
  };
  assert.deepEqual(await loadInitialGame(api, id), { session, turn: running });
  assert.deepEqual(calls, [["discover", id], ["open", id]]);
});

test("idle reload accepts either transcript format without switching the active game", async () => {
  for (const transcript of [events, { events }]) {
    const api = {
      activeTurn: async () => idle,
      state: async () => state,
      transcript: async () => transcript,
    };
    const result = await loadInitialGame(api, "");
    assert.equal(result.session.chat.id, id);
    assert.deepEqual(result.session.transcript.events, events);
    assert.equal(result.session.state, state);
    assert.equal(result.turn, undefined);
  }
});

test("a failed read rechecks for a turn started during startup and reopens the same game", async () => {
  const turns = [idle, running];
  const api = {
    activeTurn: async () => turns.shift(),
    state: async () => state,
    transcript: async () => ({ ok: false }),
    activateChat: async chat => { assert.equal(chat, id); return session; },
  };
  assert.deepEqual(await loadInitialGame(api, id), { session, turn: running });
});

test("a different or incomplete session never replaces a failed restore with an empty chat", async () => {
  for (const response of [{ ...session, chat: { id: "other" } }, { ...session, transcript: {} }, { ok: false }]) {
    const api = {
      activeTurn: async () => idle,
      state: async () => { throw new Error("offline"); },
      transcript: async () => ({ events: [] }),
      activateChat: async () => response,
    };
    await assert.rejects(loadInitialGame(api, id));
  }
});
