import assert from "node:assert/strict";
import test from "node:test";
import { playerInputEdit, playerInputSpans } from "../src/playerInput.js";

test("mixed and unfinished player input keeps every character and brackets take precedence", () => {
  const text = 'Киваю. «Тише[мастер, "тут" [пауза]]!»\n“Да” и „нет“ [ещё';
  const spans = playerInputSpans(text);
  assert.deepEqual(spans.map(({ kind, text }) => [kind, text]), [
    ["action", "Киваю. "], ["speech", "«Тише"], ["aside", '[мастер, "тут" [пауза]]'],
    ["speech", "!»"], ["action", "\n"], ["speech", "“Да”"], ["action", " и "],
    ["speech", "„нет“"], ["action", " "], ["aside", "[ещё"],
  ]);
  for (const span of spans) assert.equal(text.slice(span.start, span.start + span.text.length), span.text);
  assert.deepEqual(playerInputSpans('look ] "hello').map(s => s.kind), ["action", "speech"]);
});

test("openers enclose a selection and typing the closer moves past the pair", () => {
  for (const [open, close] of [['"', '"'], ["«", "»"], ["“", "”"], ["„", "“"], ["[", "]"]]) {
    assert.deepEqual(playerInputEdit("🙂 там", 3, 6, "insertText", open),
      { from: 3, to: 6, insert: open + "там" + close, anchor: 4, focus: 7 });
    assert.deepEqual(playerInputEdit("", 0, 0, "insertText", open),
      { from: 0, to: 0, insert: open + close, anchor: 1, focus: 1 });
    assert.deepEqual(playerInputEdit(open + "там" + close, 4, 4, "insertText", close),
      { from: 4, to: 4, insert: "", anchor: 5, focus: 5 });
    assert.deepEqual(playerInputEdit(open + close, 1, 1, "deleteContentBackward"),
      { from: 0, to: 2, insert: "", anchor: 0, focus: 0 });
  }
});

test("ordinary input, paste, composition, undo and closing an unfinished quotation stay native", () => {
  for (const [type, data] of [["insertText", "a"], ["insertText", "'"], ["insertFromPaste", '"'],
    ["insertCompositionText", "["], ["insertReplacementText", "«"], ["historyUndo", null]]) {
    assert.equal(playerInputEdit("test", 4, 4, type, data), null);
  }
  assert.equal(playerInputEdit('"привет', 7, 7, "insertText", '"'), null);
  assert.equal(playerInputEdit('"a""b"', 3, 3, "deleteContentBackward"), null);
  assert.equal(playerInputEdit("abc", 1, 3, "deleteContentBackward"), null);
  assert.deepEqual(playerInputEdit("[]", 1, 1, "insertText", '"'),
    { from: 1, to: 1, insert: '""', anchor: 2, focus: 2 });
});
