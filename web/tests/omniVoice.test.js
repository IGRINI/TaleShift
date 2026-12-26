import test from "node:test";
import assert from "node:assert/strict";
import { setImmediate as tick } from "node:timers/promises";
import { createSpokenTurn } from "../src/roleSpeech.js";
import { clearSpeechCache, gmSegments, npcSegments, speechParts, stripMarkup, ttsToggle } from "../src/ttsStore.js";

const provider = "voicestudio";
const chatId = "fixture";
const npc = { id: "guide", name: "Ира" };
const say = text => ({ kind: "speech", text });
const act = text => ({ kind: "action", text });
const narration = text => ({ kind: "gm_narration", sid: "1", data: text });
const performance = beats => speechParts(npcSegments({ provider, chatId, npc, beats }), "omnivoice");

test("native OmniVoice composes emotions with a sustained whisper and one reaction", () => {
  const beats = [act("Она испуганно шепчет и вздыхает."), say("Не ходи. Стой!"), say("Рядом.")];
  const parts = speechParts(npcSegments({ provider: "omnivoice", chatId, npc, beats }));
  assert.deepEqual(parts.map(p => p.body.delivery), [undefined, "whisper", "whisper", undefined]);
  assert.deepEqual(parts.map(p => p.body.style), [
    undefined, { emotion: "afraid", reaction: "sigh" }, { emotion: "afraid" }, undefined,
  ]);
  assert.deepEqual(parts.map(p => p.text), [beats[0].text, "Не ходи.", "Стой!", "Рядом."]);
  const english = performance([act("She speaks angrily."), say("Go. Now!")]);
  assert.deepEqual(english.slice(1).map(p => p.body.style.emotion), ["angry", "angry"]);
  assert.equal(performance([act("She never speaks angrily."), say("Go.")])[1].body.style, undefined);
});

test("sentence boundaries keep initials, numbers, links and entity names whole", () => {
  const sentences = [
    "А. С. Пушкин живёт на ул. Ленина, д. 5.",
    "Dr. Hill paid 3.14.",
    "«Заходи!»",
    "Принеси [[item:id|Карту. Синюю]].",
    "**Погоди!**",
    "Вот [дом. Тот самый](https://example.test/house)…",
    "Уходим?",
  ];
  const text = sentences.join(" ");
  const parts = speechParts(gmSegments(text, chatId, provider), "omnivoice");
  assert.deepEqual(parts.map(p => p.text), sentences);
  assert.equal(stripMarkup(parts[3].text), "Принеси Карту. Синюю.");
  assert.equal(stripMarkup(parts[5].text), "Вот дом. Тот самый…");
  assert.ok(parts.every(p => p.body.role === "gm" && !p.body.delivery));
  for (const [source, model] of [[provider, "voxcpm2"], ["openai", "omnivoice"], ["local", "omnivoice"]]) {
    const segments = gmSegments(text, chatId, source);
    assert.deepEqual(speechParts(segments, model), segments);
  }
});

test("only explicit NPC actions direct the next speech, never the GM or later beats", () => {
  for (const [action, delivery] of [
    ["Ира вздыхает.", "sigh"], ["He chuckles.", "laughter"], ["Она смеётся.", "laughter"],
    ["Ахнула.", "surprise"], ["Недовольно хмыкает.", "grumble"],
    ["Она не смеётся.", undefined], ["He never laughs.", undefined], ["Смотрит на свет.", undefined],
  ]) {
    const parts = performance([act(action), say("Уже поздно. Пойдём?"), say("Хорошо.")]);
    assert.deepEqual(parts.map(p => p.body.delivery), [undefined, delivery, undefined, undefined]);
    assert.deepEqual(parts.map(p => p.text), [action, "Уже поздно.", "Пойдём?", "Хорошо."]);
  }
  for (const [action, delivery] of [["Шепчет.", "whisper"], ["She blurts.", "hurried"], ["Говорит медленно.", "slow"]]) {
    const parts = performance([act(action), say("Первая. Вторая!"), act("Встаёт."), say("Всё.")]);
    assert.deepEqual(parts.map(p => p.body.delivery), [undefined, delivery, delivery, undefined, undefined]);
  }
});

function controlledTurn() {
  const visible = [], requests = [], playing = [];
  const turn = createSpokenTurn({
    syncText: true,
    provider, chatId, model: "omnivoice", dispatch: event => visible.push(event), onError: assert.fail,
    request: async (part, { signal }) => requests.push({ text: part.text, signal }),
    play: (key, part, start) => new Promise(end => playing.push({ key, part, start, end })),
  });
  return { turn, visible, requests, playing };
}

test("prefetch follows playback by one sentence and never reveals a future beat", async () => {
  const { turn, visible, requests, playing } = controlledTurn();
  const gm = narration("Свет погас. Шаги.");
  const event = {
    kind: "npc_speech", sid: "2", agent: npc.name,
    data: { npc_id: npc.id, response: "Вздыхает. Где он? Тут.", beats: [act("Вздыхает."), say("Где он? Тут.")] },
  };
  const original = structuredClone(event);
  turn.accept(gm, [npc]);
  turn.accept(event, [npc]);
  assert.deepEqual(requests.map(r => r.text), ["Свет погас."]);
  assert.equal(visible.length, 0);
  const lines = ["Свет погас.", gm.data, "Вздыхает.", "Вздыхает. Где он?", event.data.response];
  for (const [i, line] of lines.entries()) {
    playing[i].start();
    assert.equal(requests.length, Math.min(i + 2, lines.length));
    const current = visible.at(-1);
    assert.equal(current.data.response ?? current.data, line);
    if (i === 3) assert.deepEqual(current.data.beats, [act("Вздыхает."), say("Где он?")]);
    playing[i].end("ended");
    await tick();
  }
  await turn.finish();
  assert.deepEqual(playing.map(p => p.part.body.role), ["gm", "gm", "gm", "npc", "npc"]);
  assert.deepEqual(playing.map(p => p.part.body.delivery), [undefined, undefined, undefined, "sigh", undefined]);
  assert.deepEqual(visible.at(-1), original);
  assert.deepEqual(event, original);
});

test("reconnect reissues only unplayed sentences and skip flushes the original text", async () => {
  const { turn, visible, requests, playing } = controlledTurn();
  const gm = narration("Первая. Вторая. Третья.");
  turn.accept(gm, []);
  playing[0].start();
  turn.reconnect();
  assert.ok(requests.every(r => r.signal.aborted));
  playing[0].end("stopped");
  turn.accept(gm, []);
  playing[1].start();
  assert.equal(visible.at(-1).data, "Первая. Вторая.");
  assert.deepEqual(requests.map(r => r.text), ["Первая.", "Вторая.", "Вторая.", "Третья."]);
  turn.skip();
  playing[1].end("stopped");
  await turn.finish();
  assert.ok(requests.every(r => r.signal.aborted));
  assert.deepEqual(visible.at(-1), gm);
});

test("a missing sentence keeps its text while the next one plays", async () => {
  const visible = [], errors = [], spoken = [];
  const gm = narration("Свет погас. Никого. Слышишь?");
  const turn = createSpokenTurn({
    syncText: true,
    provider, chatId, dispatch: ev => visible.push(ev.data), onError: error => errors.push(error),
    request: async () => {},
    play: async (_, part, start) => {
      if (part.text === "Никого.") return "decode";
      spoken.push(part.text);
      start();
      return "ended";
    },
  });
  turn.accept(gm, []);
  await turn.finish();
  assert.deepEqual(visible, ["Свет погас.", "Свет погас. Никого.", gm.data]);
  assert.deepEqual(spoken, ["Свет погас.", "Слышишь?"]);
  assert.deepEqual(errors, ["decode"]);
});

test("a short clip finishes printing a long sentence before the next request is ready", async () => {
  const { turn, visible, playing } = controlledTurn();
  const first = "The gate is still open at the edge of town.";
  const gm = narration(first + " Hurry!");
  turn.accept(gm, []);
  playing[0].start();
  assert.ok(visible.at(-1).data.length < first.length);
  playing[0].end("ended");
  await tick();
  assert.equal(visible.at(-1).data, first);
  playing[1].start();
  playing[1].end("ended");
  await turn.finish();
  assert.deepEqual(visible.at(-1), gm);
});

test("the speaker button sends the same sentences and direction as live speech", async t => {
  const calls = [];
  globalThis.window = { AudioContext: class {
    state = "running";
    currentTime = 0;
    async decodeAudioData() { return { duration: 1 }; }
    createBufferSource() { return { connect() {}, start() { queueMicrotask(() => this.onended()); } }; }
  } };
  t.after(() => { clearSpeechCache(); delete globalThis.window; });
  t.mock.method(globalThis, "fetch", async (_, init) => {
    const { text, delivery, role } = JSON.parse(init.body);
    calls.push([text, delivery, role]);
    return new Response("clip");
  });
  const segments = npcSegments({ provider, chatId, npc, beats: [act("Вздыхает."), say("Уходим. Скорее!")] });
  await ttsToggle("msg", segments, "omnivoice");
  assert.deepEqual(calls, [["Вздыхает.", undefined, "gm"], ["Уходим.", "sigh", "npc"], ["Скорее!", undefined, "npc"]]);
  await ttsToggle("msg", segments, "omnivoice");
  assert.equal(calls.length, 3);
});
