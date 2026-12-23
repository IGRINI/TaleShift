import test from "node:test";
import assert from "node:assert/strict";
import { requestsRewind, rewindChoices } from "../src/rewind.js";

test("explicit GM requests for a replay and the rewind command open the picker", () => {
  for (const text of [
    "[давай откатимся к оценке , чтобы она дала нормальную информацию.]",
    "[Откати на два хода]", "[Можно переиграть?]", "[Давай отмотаем время]",
    "[откат]", "[откат времени]", "[давай откатим]",
    "[rewind]", "[please roll back to the shop]", "[Let's replay that scene]",
    "[Can we undo the last turn?]", " /rewind ",
  ]) assert.equal(requestsRewind(text), true, text);
});

test("in-world actions, dialogue and ordinary GM requests keep their meaning", () => {
  for (const text of [
    "Применяю откат времени", "«Давай откатимся к воротам»", "I rewind the tape",
    "[Не переигрывай сцену]", "[Какой откат способности?]", "[Перейдём к утру]",
    "[Повтори фразу «откати назад»]", "/rewind extra",
  ]) assert.equal(requestsRewind(text), false, text);
});

test("only checkpointed player messages are offered, newest first", () => {
  const player = { type: "player", text: "ok", rewindable: true };
  const messages = [
    { ...player, turn: 373, rewindable: false }, { ...player, turn: 374 },
    { ...player, turn: 375, type: "narration" }, { ...player, turn: 383 }, player,
  ];
  assert.deepEqual(rewindChoices(messages).map(m => m.turn), [383, 374]);
  assert.equal(messages[0].turn, 373);
  assert.deepEqual(rewindChoices([]), []);
});
