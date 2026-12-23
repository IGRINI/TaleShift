import test from "node:test";
import assert from "node:assert/strict";
import { createSpokenTurn } from "../src/roleSpeech.js";
import { clearSpeechCache } from "../src/ttsStore.js";

const npc = {
  kind: "npc_speech", sid: "1", agent: "Ira",
  data: { npc_id: "a", response: "Nods. Yes.", beats: [
    { kind: "action", text: "Nods." }, { kind: "speech", text: "Yes." },
  ] },
};
const gm = { kind: "gm_narration", sid: "2", data: "The door opens." };

const played = [];
class AudioContext {
  state = "running";
  currentTime = 0;
  async decodeAudioData(bytes) {
    const text = new TextDecoder().decode(bytes);
    if (text === "broken") throw new DOMException("Invalid audio", "EncodingError");
    return { text, duration: 1 };
  }
  createBufferSource() {
    return {
      connect() {},
      start() {
        played.push(this.buffer.text);
        queueMicrotask(() => this.onended());
      },
    };
  }
}

async function playTurn(t, respond, provider = "voicestudio") {
  globalThis.window = { AudioContext };
  played.length = 0;
  t.after(() => { clearSpeechCache(); delete globalThis.window; });
  const calls = [];
  const errors = [];
  const visible = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/tts");
    const { text } = JSON.parse(init.body);
    calls.push(text);
    return respond(text, calls) || new Response(text);
  });
  const turn = createSpokenTurn({
    chatId: "chat", provider, dispatch: ev => visible.push(ev), onError: stage => errors.push(stage),
  });
  turn.accept(npc, []);
  await turn.finish();
  turn.accept(gm, []);
  await turn.finish();
  assert.deepEqual(visible.slice(-2), [npc, gm]);
  return { calls, errors };
}

test("a dropped VoiceStudio request retries only the missing beat before playback", async t => {
  const { calls, errors } = await playTurn(t, (text, calls) => {
    if (calls.length === 2) throw new TypeError("fetch failed");
  });
  assert.deepEqual(calls, ["Nods.", "Yes.", "Yes.", gm.data]);
  assert.deepEqual(played, ["Nods.", "Yes.", gm.data]);
  assert.deepEqual(errors, []);
});

for (const [stage, failure, attempts] of [
  ["network", () => { throw new TypeError("offline"); }, 2],
  ["service", () => Response.json({ code: "tts_unavailable" }, { status: 503 }), 1],
  ["decode", () => new Response("broken"), 1],
]) {
  test(`a ${stage} failure keeps the next NPC beat and later narration audible`, async t => {
    const { calls, errors } = await playTurn(t, text => text === "Nods." ? failure() : null);
    assert.equal(calls.filter(text => text === "Nods.").length, attempts);
    assert.deepEqual(played, ["Yes.", gm.data]);
    assert.deepEqual(errors, [stage]);
  });
}

test("a failed OpenAI request is never resubmitted automatically", async t => {
  const { calls, errors } = await playTurn(t, text => {
    if (text === "Yes.") throw new TypeError("offline");
  }, "openai");
  assert.deepEqual(calls, ["Nods.", "Yes.", gm.data]);
  assert.deepEqual(played, ["Nods.", gm.data]);
  assert.deepEqual(errors, ["network"]);
});
