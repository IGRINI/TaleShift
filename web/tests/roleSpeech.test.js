import test from "node:test";
import assert from "node:assert/strict";
import { setImmediate as tick } from "node:timers/promises";
import { createSpokenTurn, prepareCast } from "../src/roleSpeech.js";
import { clearSpeechCache, gmSegments, npcSegments, ttsAutoReset } from "../src/ttsStore.js";

const roster = [
  { id: "a", name: "Ира", physical_type: "высокая", current_appearance: "седая", secret: "hidden" },
  { id: "b", name: "Ян", distinctive_features: "шрам" },
];
const npc = {
  kind: "npc_speech", sid: "1", agent: "Ира",
  data: { npc_id: "a", response: "«Тише». Кивает.", beats: [
    { kind: "speech", text: "Тише" }, { kind: "action", text: "кивает" },
  ] },
};
const gm = { kind: "gm_narration", sid: "2", data: "Дверь закрыта." };

test("prepare voices only for present characters, once per id, using public descriptions", async t => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    calls.push({ url, ...JSON.parse(init.body) });
    return Response.json({ ok: true });
  });
  const prepared = new Set();
  for (const present_npcs of [["a"], [], ["a", "b"]]) {
    prepareCast("chat", { present_npcs }, roster, prepared);
  }
  assert.deepEqual(calls.map(c => c.npc_id), ["a", "b"]);
  assert.equal(calls[0].current_appearance, "седая");
  assert.equal(calls[0].physical_type, "высокая");
  assert.equal(calls[1].distinctive_features, "шрам");
  assert.equal(calls[0].secret, undefined);
});

test("VoiceStudio prepares and plays all roles locally, including actions and replays", async t => {
  const calls = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    calls.push({ url, ...JSON.parse(init.body) });
    return Response.json({ ok: true });
  });
  const provider = "voicestudio";
  const chatId = "chat";
  const prepared = new Set();
  for (const id of ["a", "a", "b"]) {
    prepareCast(chatId, { present_npcs: [id] }, roster, prepared, undefined, provider);
  }
  assert.deepEqual(calls.map(c => c.npc_id || c.role), ["gm", "a", "b"]);
  assert.ok(calls.every(c => c.url === "/tts/voicestudio/voice"));
  const turn = createSpokenTurn({
    chatId, provider, dispatch() {}, onError: assert.fail,
    play: async (key, part, start) => {
      await part.request;
      start();
      return "ended";
    },
  });
  turn.accept(npc, roster);
  turn.accept(gm, roster);
  await turn.finish();
  assert.ok(calls.every(c => c.provider === provider));
  assert.deepEqual(calls.slice(3).map(c => [c.role, c.text]), [
    ["npc", "Тише"], ["gm", "кивает"], ["gm", gm.data],
  ]);
  const replay = npcSegments({ ...npc.data, chatId, provider, npc: roster[0] });
  assert.deepEqual(replay[1], gmSegments("кивает", chatId, provider)[0]);
  assert.equal(replay[0].body.provider, provider);
});

test("text and options stream immediately by default while speech plays in order", async () => {
  const visible = [], playing = [];
  const turn = createSpokenTurn({
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: async () => {},
    play: (_, part, start) => new Promise(end => playing.push({ part, start, end })),
  });
  const events = [
    { kind: "delta", data: { channel: "npc_speech", text: "Ти" } },
    npc,
    { kind: "delta", data: { channel: "gm_narration", text: "Дверь" } },
    gm,
    { kind: "player_options", data: ["Постучать"] },
  ];
  for (const event of events) turn.accept(event, roster);
  assert.equal(turn.syncText, false);
  assert.deepEqual(visible, events);
  for (const [i, text] of ["Тише", "кивает", gm.data].entries()) {
    assert.equal(playing.length, i + 1);
    assert.equal(playing[i].part.text, text);
    playing[i].start();
    playing[i].end("ended");
    await tick();
  }
  await turn.finish();
  assert.deepEqual(visible, events);
});

test("voice requests precede display, roles alternate in order and reconnect avoids double playback", async () => {
  const visible = [];
  const requests = [];
  const playing = [];
  const turn = createSpokenTurn({
    syncText: true,
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: async part => requests.push(part),
    play: (key, part, start) => new Promise(end => playing.push({ key, part, start, end })),
  });
  const other = { kind: "npc_speech", sid: "3", agent: "Ян", data: { npc_id: "b", response: "Кто?" } };
  turn.accept({ kind: "delta", data: { channel: "npc_speech", text: "Ти" } }, roster);
  turn.accept(npc, roster);
  turn.accept({ kind: "delta", data: { channel: "gm_narration", text: "Дверь" } }, roster);
  turn.accept(gm, roster);
  turn.accept(other, roster);
  assert.equal(requests.length, 2);
  assert.equal(visible.length, 0);
  for (const [index, role] of ["a", "gm", "gm", "b"].entries()) {
    assert.equal(playing.length, index + 1);
    const current = playing[index];
    const body = current.part.body;
    assert.equal(body.npc_id || body.role, role);
    current.start();
    if (index === 0) assert.equal(visible[0].data.response, "Тише");
    if (index === 1) assert.equal(current.part.text, "кивает");
    current.end("ended");
    await tick();
  }
  await turn.finish();
  assert.deepEqual(visible.slice(-3), [npc, gm, other]);
  turn.reconnect();
  turn.accept(gm, roster);
  await turn.finish();
  assert.equal(requests.length, 4);
  assert.equal(visible.at(-1), gm);
});

test("muting aborts current and prefetched generation and releases all pending text", async () => {
  const signals = [];
  const visible = [];
  const turn = createSpokenTurn({
    syncText: true,
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: (part, { signal }) => {
      signals.push(signal);
      return new Promise((resolve, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
    },
    play: (key, part) => part.request.catch(() => "stopped"),
  });
  turn.accept(npc, roster);
  turn.accept(gm, roster);
  assert.deepEqual(visible, []);
  turn.skip();
  await turn.finish();
  assert.equal(signals.length, 2);
  assert.ok(signals.every(signal => signal.aborted));
  assert.deepEqual(visible, [npc, gm]);
  turn.accept({ ...gm, sid: "4" }, roster);
  assert.equal(visible.length, 3);
  assert.equal(signals.length, 2);
});

test("a failed synthesis leaves the turn readable and warns only once", async () => {
  const visible = [];
  let errors = 0;
  const turn = createSpokenTurn({
    syncText: true,
    chatId: "chat", dispatch: ev => visible.push(ev), onError: () => errors++,
    request: async () => { throw new Error("offline"); },
    play: (key, part) => part.request.catch(() => "error"),
  });
  turn.accept(gm, roster);
  turn.accept(npc, roster);
  await turn.finish();
  assert.equal(errors, 1);
  assert.deepEqual(visible, [gm, { ...npc, data: {
    npc_id: "a", response: "Тише", beats: npc.data.beats.slice(0, 1),
  } }, npc]);
});

test("reconnect resumes unplayed beats and requeues prefetched lines without repeating speech", async () => {
  const starts = [];
  const visible = [];
  let release;
  const turn = createSpokenTurn({
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: async () => {},
    play: async (key, part, start) => {
      starts.push(part.text);
      start();
      if (starts.length === 1) await new Promise(resolve => { release = resolve; });
      return "ended";
    },
  });
  turn.accept(npc, roster);
  turn.accept(gm, roster);
  turn.reconnect();
  release();
  turn.accept(npc, roster);
  turn.accept(gm, roster);
  await turn.finish();
  assert.deepEqual(starts, ["Тише", "кивает", gm.data]);
  assert.deepEqual(visible.slice(-2), [npc, gm]);
});

test("stopping a line still silences the remaining auto-play queue", async () => {
  const visible = [];
  const played = [];
  const turn = createSpokenTurn({
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: async () => {},
    play: async (_, part) => { played.push(part.text); return "stopped"; },
  });
  turn.accept(npc, roster);
  turn.accept(gm, roster);
  await turn.finish();
  assert.deepEqual(played, ["Тише"]);
  assert.deepEqual(visible, [npc, gm]);
});

function streamingTurn(t, syncText) {
  const visible = [];
  const starts = [];
  const streams = [];
  let context;
  globalThis.window = { AudioContext: class {
    constructor() { context = this; }
    state = "running";
    currentTime = 0;
    createBuffer() { return { duration: 0.05, copyToChannel() {} }; }
    createBufferSource() {
      return { connect() {}, start() { starts.push(this); }, stop() { this.stopped = true; } };
    }
  } };
  t.after(() => {
    clearSpeechCache();
    if (context) context.state = "closed";
    delete globalThis.window;
  });
  const turn = createSpokenTurn({
    syncText,
    chatId: "chat", dispatch: ev => visible.push(ev), onError: assert.fail,
    request: async () => new Response(new ReadableStream({ start(controller) { streams.push(controller); } }),
      { headers: { "content-type": "audio/pcm" } }),
  });
  return { turn, visible, starts, streams };
}

test("a new turn stops background audio without publishing old text again", async t => {
  const { turn, visible, starts, streams } = streamingTurn(t);
  turn.accept(gm, roster);
  turn.accept(npc, roster);
  assert.deepEqual(visible, [gm, npc]);
  streams[0].enqueue(new Uint8Array([0, 3]));
  await tick();
  ttsAutoReset();
  const next = { kind: "player", data: "Continue" };
  visible.push(next);
  await turn.finish();
  assert.equal(starts[0].stopped, true);
  streams.forEach(stream => stream.close());
  assert.deepEqual(visible, [gm, npc, next]);
});

test("sending during the final read stops audio and publishes the remaining turn before new input", async t => {
  const { turn, visible, starts, streams } = streamingTurn(t, true);
  const line = { ...gm, data: gm.data.repeat(10) };
  turn.accept(line, roster);
  turn.accept(npc, roster);
  const finished = turn.finish();
  streams[0].enqueue(new Uint8Array([0, 3]));
  await tick();
  assert.equal(starts.length, 1);
  assert.ok(visible[0].data.length < line.data.length);

  turn.skip();
  assert.equal(starts[0].stopped, true);
  await finished;
  assert.deepEqual(visible.slice(1), [line, npc]);
  const next = { kind: "player", data: "Continue" };
  visible.push(next);
  starts[0].onended();
  streams.forEach(stream => stream.close());
  await tick();
  assert.equal(starts.length, 1);
  assert.equal(visible.at(-1), next);
});

test("stream completion after the last audio buffer ends still advances playback", async t => {
  const { turn, visible, starts, streams } = streamingTurn(t, true);
  turn.accept(gm, roster);
  turn.accept({ ...gm, sid: "3" }, roster);
  await tick();
  assert.equal(visible.length, 0);
  streams[0].enqueue(new Uint8Array([0, 3]));
  await tick();
  assert.equal(visible.length, 1);
  starts[0].onended();
  streams[0].close();
  streams[1].enqueue(new Uint8Array([0, 2]));
  streams[1].close();
  await tick();
  assert.equal(visible.length, 2);
  starts[1].onended();
  await turn.finish();
});

test("actions use the GM voice with just the authored text for live and legacy messages", () => {
  for (const chatId of ["chat", ""]) {
    const speaker = { chatId, npc: roster[0], name: "Ира", voice: "female" };
    for (const text of ["Ира кивает.", "Кивает."]) {
      const beats = [{ kind: "action", text }, { kind: "speech", text: "Тише." }];
      const [action, dialogue] = npcSegments({ ...speaker, beats });
      assert.deepEqual(action, gmSegments(text, chatId)[0]);
      assert.equal(dialogue.text, "Тише.");
      assert.deepEqual(npcSegments({ ...speaker, action: text }), gmSegments(text, chatId));
    }
  }
});

test("legacy local speech requests still use the sidecar voices", () => {
  assert.deepEqual(gmSegments("hello")[0].body, { role: "gm" });
  assert.deepEqual(npcSegments({ ...npc.data, voice: "female" }).map(s => s.body),
    [{ voice: "female" }, { role: "gm" }]);
});
