import assert from "node:assert/strict";
import test from "node:test";

import { createTimeline } from "../src/timelineStore.js";
import { applyArchitectDelta } from "../src/architectSegments.js";
import { computeVisibility, isMessageVisible } from "../src/devSettings.js";

globalThis.requestAnimationFrame = (callback) => {
  callback();
  return 1;
};

test("a model retry retracts only the interrupted narration and thinking", () => {
  const store = createTimeline();
  store.beginTurn();
  store.dispatch({ kind: "player", data: "Look" });
  store.dispatch({ kind: "gm_narration", sid: "1", data: "At the gate" });
  store.dispatch({ kind: "gm_tool_call", data: { name: "roll_dice" } });
  const prefix = store.getSnapshot();
  store.dispatch({ kind: "delta", sid: "2", data: { channel: "gm_thinking", text: "draft" } });
  store.dispatch({ kind: "delta", sid: "2", data: { channel: "gm_narration", text: "lost" } });
  store.dispatch({ kind: "npc_start", sid: "3", agent: "Ada", data: { npc_id: "ada" } });
  store.dispatch({ kind: "delta", sid: "2", data: { reset: true } });
  store.dispatch({ kind: "delta", sid: "3", data: { channel: "npc_speech", text: "discard" } });
  assert.equal(store.getSnapshot().at(-1).speech, "discard");
  store.dispatch({ kind: "delta", sid: "3", data: { reset: true } });
  assert.equal(store.getSnapshot().at(-1).revealed, false);
  store.dispatch({ kind: "delta", sid: "3", data: { channel: "npc_speech", text: "Welcome" } });
  store.dispatch({ kind: "delta", sid: "2", data: { channel: "gm_narration", text: "New" } });
  const items = store.getSnapshot();
  assert.deepEqual(items.slice(0, -2), prefix);
  assert.equal(items.at(-2).response, "Welcome");
  assert.equal(items.at(-2).npc_id, "ada");
  assert.equal(items.at(-1).text, "New");
  store.rollbackTurn();
  assert.deepEqual(store.getSnapshot(), []);
});

test("architect retries keep prior turns and tool cards when replacing a draft", () => {
  const previous = [{ sid: "arch-1", role: "assistant", content: "Kept" }, { sid: "arch-1", role: "tool" }];
  const sid = "arch-2";
  const segments = [
    { sid, channel: "thinking", text: "draft" },
    { sid, channel: "content", text: "lost" },
    { sid, reset: true },
    { sid, channel: "content", text: "re" },
    { sid, channel: "content", text: "covered" },
  ].reduce(applyArchitectDelta, previous);
  assert.deepEqual(segments, [...previous, { sid, role: "assistant", content: "recovered" }]);
});

test("skill gains are visible in normal play, roll back with retries and survive transcript restore", () => {
  const event = { kind: "skill_gain", data: { skill: "air magic", turn: 12, previous_rank: 1, rank: 2 } };
  const store = createTimeline();
  store.beginTurn();
  store.dispatch(event);
  const live = store.getSnapshot();
  assert.equal(live.length, 1);
  assert.equal(live[0].type, "skill_gain");
  assert.equal(isMessageVisible(live[0], computeVisibility({})), true);
  store.rollbackTurn();
  assert.equal(store.getSnapshot().length, 0);
  store.dispatchMany([event]);
  assert.deepEqual(store.getSnapshot(), live);
});

test("rollbackTurn restores the exact pre-turn timeline and id sequence", () => {
  const store = createTimeline();
  store.dispatchMany([{ kind: "player", data: "Старый ход" }]);
  const before = store.getSnapshot();

  store.beginTurn();
  store.dispatch({ kind: "player", data: "Незавершённый ход" });
  store.dispatch({ kind: "error", agent: "ГМ", data: "Временная ошибка" });

  assert.equal(store.rollbackTurn(), true);
  assert.deepEqual(store.getSnapshot(), before);

  store.pushLocal({ type: "command", text: "После отката" });
  assert.equal(store.getSnapshot().at(-1).id, 2);
});

test("commitTurn keeps streamed events and closes the checkpoint", () => {
  const store = createTimeline();
  store.beginTurn();
  store.dispatch({ kind: "player", data: "Успешный ход" });

  assert.equal(store.commitTurn(), true);
  assert.equal(store.rollbackTurn(), false);
  assert.equal(store.getSnapshot().at(-1).text, "Успешный ход");
});

test("beginTurn refuses to replace an active checkpoint", () => {
  const store = createTimeline();
  store.beginTurn();

  assert.throws(() => store.beginTurn(), /already active/);
  assert.equal(store.rollbackTurn(), true);
});

test("clear removes an active turn and resets message ids", () => {
  const store = createTimeline();
  store.pushLocal({ type: "command", text: "До очистки" });
  store.beginTurn();
  store.dispatch({ kind: "player", data: "Черновик" });

  store.clear();

  assert.deepEqual(store.getSnapshot(), []);
  assert.equal(store.rollbackTurn(), false);
  store.pushLocal({ type: "command", text: "После очистки" });
  assert.equal(store.getSnapshot()[0].id, 1);
});

test("canonical restore operations discard an active checkpoint", () => {
  const cleared = createTimeline();
  cleared.beginTurn();
  cleared.dispatch({ kind: "player", data: "Черновик" });
  cleared.clear();
  assert.equal(cleared.rollbackTurn(), false);

  const restored = createTimeline();
  restored.beginTurn();
  restored.dispatch({ kind: "player", data: "Черновик" });
  restored.dispatchMany([{ kind: "player", data: "Канон" }]);
  assert.equal(restored.rollbackTurn(), false);
});

test("restored player rows preserve turn rollback metadata", () => {
  const store = createTimeline();
  store.dispatchMany([
    { kind: "player", data: "Старый ход", turn: 4, rewindable: false },
    { kind: "player", data: "Доступный ход", turn: 5, rewindable: true, request_id: "last-seen" },
  ]);

  assert.equal(store.getSnapshot()[1].requestId, "last-seen");
  assert.deepEqual(
    store.getSnapshot().map(({ text, turn, rewindable }) => ({ text, turn, rewindable })),
    [
      { text: "Старый ход", turn: 4, rewindable: false },
      { text: "Доступный ход", turn: 5, rewindable: true },
    ]
  );
});

test("a portrait redraw updates its NPC reply without changing earlier replies", () => {
  const store = createTimeline();
  const npc = { npc_id: "borin", portrait_url: "/old.png" };
  store.dispatchMany([
    { kind: "npc_start", agent: "Borin", sid: "s1", data: npc },
    { kind: "npc_speech", agent: "Borin", sid: "s1", data: { ...npc, response: "Earlier." } },
    { kind: "npc_start", agent: "Borin", sid: "s2", data: npc },
    { kind: "npc_speech", agent: "Borin", sid: "s2", data: { ...npc, response: "This turn." } },
  ]);
  const before = store.getSnapshot();

  store.updateNpcPortraits({ s2: "/new.png" });

  const after = store.getSnapshot();
  assert.equal(after[0], before[0]);
  assert.deepEqual(after[1], { ...before[1], portrait_url: "/new.png" });
  store.updateNpcPortraits({ s2: "/new.png" });
  assert.equal(store.getSnapshot(), after);
});

test("a terminal receipt can enable the latest streamed player row", () => {
  const store = createTimeline();
  store.beginTurn();
  store.dispatch({ kind: "player", data: "Новый ход" });

  assert.equal(store.markLatestPlayerRewindable(7), true);
  assert.deepEqual(
    (({ text, turn, rewindable }) => ({ text, turn, rewindable }))(store.getSnapshot()[0]),
    { text: "Новый ход", turn: 7, rewindable: true }
  );
});

test("staged history mutation shows only the prefix before the selected turn", () => {
  const store = createTimeline();
  store.dispatchMany([
    { kind: "player", data: "Первый ход", turn: 1, rewindable: true },
    { kind: "gm_narration", data: "Первый ответ", sid: "gm-1" },
    { kind: "player", data: "Второй ход", turn: 2, rewindable: true },
    { kind: "gm_narration", data: "Второй ответ", sid: "gm-2" },
  ]);

  assert.equal(store.truncateFromPlayerTurn(2), true);
  assert.deepEqual(
    store.getSnapshot().map((message) => message.text),
    ["Первый ход", "Первый ответ"]
  );
  assert.equal(store.truncateFromPlayerTurn(99), false);
});

test("generic character update attaches to its tool call", () => {
  const store = createTimeline();
  const payload = {
    target: "npc",
    npc_id: "liza",
    label: "Лиза",
    updated: ["current_appearance"],
  };

  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: {
        name: "update_character",
        arguments: { target: "npc", npc_id: "liza", fields: { current_appearance: "Фартук в муке" } },
      },
    },
    { kind: "character_update", data: payload },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages.length, 1);
  assert.equal(messages[0].name, "update_character");
  assert.deepEqual(messages[0].result, payload);
});

test("legacy player character update remains compatible", () => {
  const store = createTimeline();
  const payload = { updated: ["condition"] };

  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: {
        name: "update_player_character",
        arguments: { fields: { condition: "Усталость" } },
      },
    },
    { kind: "player_character_update", data: payload },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages.length, 1);
  assert.equal(messages[0].name, "update_player_character");
  assert.deepEqual(messages[0].result, payload);
});

test("new character event can finish a restored legacy tool call", () => {
  const store = createTimeline();
  const payload = { target: "player", updated: ["current_appearance"] };

  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: {
        name: "update_player_character",
        arguments: { fields: { current_appearance: "Дорожный плащ" } },
      },
    },
    { kind: "character_update", data: payload },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages.length, 1);
  assert.equal(messages[0].name, "update_player_character");
  assert.deepEqual(messages[0].result, payload);
});

test("scene updates preserve the location snapshot and image for the timeline card", () => {
  const store = createTimeline();
  const scene = {
    scene_id: "scene-1",
    location_id: "place-1",
    title: "Сырая келья",
    description: "Тесная влажная келья.",
    image_url: "/image-files/run/location.png",
    present_npcs: ["liza"],
    items: [{ item_id: "chain", name: "Цепь" }],
    exits: [{ exit_id: "deeper", name: "Дальний проём" }],
  };

  store.dispatch({ kind: "scene_update", data: scene });

  const [message] = store.getSnapshot();
  assert.equal(message.type, "scene_update");
  assert.equal(message.location_id, "place-1");
  assert.equal(message.image_url, "/image-files/run/location.png");
  assert.deepEqual(message.scene, scene);
});

test("generic tool results attach by exact call id and parse their JSON payload", () => {
  const store = createTimeline();
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      sid: "call-1",
      data: { call_id: "call-1", name: "take_item", arguments: { name: "Верёвка" } },
    },
    {
      kind: "tool_result",
      sid: "call-1",
      data: {
        call_id: "call-1",
        name: "take_item",
        result: '{"ok":true,"status":"taken","name":"Верёвка"}',
      },
    },
  ]);

  const [message] = store.getSnapshot();
  assert.equal(message.callId, "call-1");
  assert.deepEqual(message.result, { ok: true, status: "taken", name: "Верёвка" });
});

test("same-name calls cannot steal one another's results", () => {
  const store = createTimeline();
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: { call_id: "first", name: "drop_item", arguments: { name: "Факел" } },
    },
    {
      kind: "gm_tool_call",
      data: { call_id: "second", name: "drop_item", arguments: { name: "Верёвка" } },
    },
    {
      kind: "tool_result",
      data: { call_id: "first", name: "drop_item", result: { ok: true, name: "Факел" } },
    },
    {
      kind: "tool_result",
      data: { call_id: "second", name: "drop_item", result: { ok: true, name: "Верёвка" } },
    },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages[0].result.name, "Факел");
  assert.equal(messages[1].result.name, "Верёвка");
});

test("a rich special result wins over the generic fallback without a duplicate row", () => {
  const store = createTimeline();
  const richRoll = { notation: "1d20", faces: [17], total: 17, grade: "success" };
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: { call_id: "roll-1", name: "roll_dice", arguments: { notation: "1d20" } },
    },
    { kind: "dice", sid: "roll-1", data: richRoll },
    {
      kind: "tool_result",
      data: { call_id: "roll-1", name: "roll_dice", result: "rolled: 17" },
    },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages.length, 1);
  assert.deepEqual(messages[0].result, richRoll);
});

test("multiple special results for one call merge into a composite action result", () => {
  const store = createTimeline();
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: { call_id: "rest-1", name: "long_rest", arguments: {} },
    },
    {
      kind: "player_character_update",
      sid: "rest-1",
      data: {
        changes: [{ field: "hp", before: { current: 3, max: 10 }, after: { current: 10, max: 10 } }],
      },
    },
    {
      kind: "time",
      sid: "rest-1",
      data: { elapsed_minutes: 480, current: { time_of_day: "Утро" } },
    },
  ]);

  const [message] = store.getSnapshot();
  assert.equal(message.name, "long_rest");
  assert.equal(message.result.elapsed_minutes, 480);
  assert.equal(message.result.changes[0].field, "hp");
});

test("an event with an unknown call id never falls back to a same-name pending call", () => {
  const store = createTimeline();
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      data: { call_id: "actual", name: "drop_item", arguments: { name: "Факел" } },
    },
    {
      kind: "tool_result",
      data: { call_id: "other", name: "drop_item", result: { ok: true } },
    },
  ]);

  const messages = store.getSnapshot();
  assert.equal(messages.length, 2);
  assert.equal(messages[0].result, undefined);
  assert.equal(messages[1].callId, "other");
});

test("legacy events without call ids still use the nearest pending name", () => {
  const store = createTimeline();
  store.dispatchMany([
    { kind: "gm_tool_call", data: { name: "advance_time", arguments: { minutes: 5 } } },
    { kind: "tool_result", agent: "advance_time", data: '{"ok":true,"elapsed_minutes":5}' },
  ]);
  const [message] = store.getSnapshot();
  assert.equal(message.result.elapsed_minutes, 5);
});

test("state_sync never creates a timeline row", () => {
  const store = createTimeline();
  store.dispatch({
    kind: "state_sync",
    data: { seq: 1, call_id: "call-1", state: { time: { time_of_day: "Утро" } } },
  });
  assert.deepEqual(store.getSnapshot(), []);
});

test("a loaded player tool is shown as its real action and keeps exact result identity", () => {
  const store = createTimeline();
  store.dispatchMany([
    {
      kind: "gm_tool_call",
      sid: "loaded-1",
      data: {
        call_id: "loaded-1",
        name: "invoke_loaded_tool",
        arguments: {
          name: "take_item",
          arguments: { item: "Верёвка" },
        },
      },
    },
    {
      kind: "tool_result",
      sid: "loaded-1",
      data: {
        call_id: "loaded-1",
        name: "invoke_loaded_tool",
        result: { ok: true, name: "Верёвка" },
      },
    },
  ]);

  const [message] = store.getSnapshot();
  assert.equal(message.name, "take_item");
  assert.deepEqual(message.args, { item: "Верёвка" });
  assert.equal(message.invokedVia, "invoke_loaded_tool");
  assert.equal(message.result.name, "Верёвка");
});

test("a picture of a character becomes a timeline row and can be swapped after a redraw", () => {
  const store = createTimeline();
  store.dispatchMany([
    { kind: "gm_narration", sid: "n1", data: "Вы разглядываете Мару с ног до головы." },
    {
      kind: "illustration",
      agent: "GM",
      data: {
        id: "pic-3-1",
        character_id: "mara",
        name: "Мара",
        view: "в полный рост",
        prompt: "ignored by the timeline",
        image_url: "/image-files/run/mara.png",
      },
    },
    { kind: "illustration", agent: "GM", data: { id: "pic-3-2", name: "Без файла" } },
  ]);

  const rows = store.getSnapshot();
  assert.deepEqual(
    rows.map((row) => row.type),
    ["narration", "illustration"],
    "an event without a picture adds nothing"
  );
  assert.equal(rows[1].illustrationId, "pic-3-1");
  assert.equal(rows[1].characterId, "mara");
  assert.equal(rows[1].name, "Мара");
  assert.equal(rows[1].view, "в полный рост");
  assert.equal(rows[1].imageUrl, "/image-files/run/mara.png");

  assert.equal(store.updateIllustration("pic-3-1", "/image-files/run/mara-2.png"), true);
  assert.equal(store.getSnapshot()[1].imageUrl, "/image-files/run/mara-2.png");
  assert.equal(store.getSnapshot()[1].id, rows[1].id, "the row keeps its identity");
  assert.equal(store.updateIllustration("pic-9-9", "/x.png"), false);
  assert.equal(store.updateIllustration("pic-3-1", ""), false);
});

test("a requested map keeps its caption and turn position through a failed draw and retry", () => {
  const store = createTimeline();
  store.dispatchMany([
    { kind: "illustration", data: {
      id: "pic-1", handout_kind: "map", name: "План местности", status: "pending", image_url: "",
    } },
    { kind: "gm_narration", sid: "turn2", data: "At the bridge." },
  ]);
  assert.equal(store.updateIllustration("pic-1", "", "failed"), true);
  assert.equal(store.getSnapshot()[0].status, "failed");
  assert.equal(store.updateIllustration("pic-1", "/image-files/run/retry.png"), true);
  assert.equal(store.getSnapshot()[0].status, "ready");
  assert.equal(store.getSnapshot()[0].handoutKind, "map");
  assert.equal(store.getSnapshot()[0].name, "План местности");
  assert.equal(store.getSnapshot()[0].characterId, "");
  assert.equal(store.getSnapshot()[0].imageUrl, "/image-files/run/retry.png");
  assert.equal(store.getSnapshot()[1].text, "At the bridge.");
  assert.equal(store.updateIllustration("pic-1", "/image-files/run/retry.png"), false);
});

test("a discovery stays visible when the school earns more XP that turn", () => {
  const store = createTimeline();
  for (const revision of [1, 2]) {
    store.dispatch({ kind: "skill_xp", data: { turn: 8, revision, skill: "lightning magic",
      xp: revision, xp_per_level: 30, xp_earned: 1, rank: 0, discovered: revision === 1 } });
  }
  const [award] = store.getSnapshot()[0].awards;
  assert.equal(award.discovered, true);
  assert.equal(award.xp_earned, 2);
});

test("one XP card per turn combines repeated awards, retains other skills and rolls back", () => {
  const skill = (revision, name, xp, earned, rank, extra = {}) => ({
    kind: extra.previous_rank != null ? "skill_gain" : "skill_xp",
    data: { turn: 8, revision, skill: name, xp, xp_per_level: 30, xp_earned: earned, rank, ...extra },
  });
  const first = skill(1, "fencing", 29.8, 2.2, 5);
  const level = skill(3, "fencing", 0.1, 0.3, 6, { previous_rank: 5 });
  const events = [
    first, { kind: "gm_narration", data: "Again." },
    skill(2, "fire", 1, 1, 3), level, level, first, skill(4, "fencing", 0.2, 0.1, 6),
    skill(5, "invalid", 0, 0, 6),
  ];
  const store = createTimeline();
  store.beginTurn();
  store.dispatch(first);
  const initial = store.getSnapshot()[0];
  for (const event of events.slice(1)) store.dispatch(event);
  const live = store.getSnapshot();
  assert.equal(initial.awards[0].xp_earned, 2.2);
  assert.equal(live.length, 2);
  assert.equal(live[0].type, "skill_xp");
  assert.ok(isMessageVisible(live[0], computeVisibility({})));
  assert.deepEqual(live[0].awards.map(r => [r.skill, r.xp_earned, r.xp, r.previous_rank, r.rank]),
    [["fencing", 2.6, 0.2, 5, 6], ["fire", 1, 1, 3, 3]]);
  store.rollbackTurn();
  assert.deepEqual(store.getSnapshot(), []);
  store.dispatchMany(events);
  assert.deepEqual(store.getSnapshot(), live);
  store.dispatch({ ...first, data: { ...first.data, turn: 9 } });
  assert.equal(store.getSnapshot()[2].awards.length, 1);
});
