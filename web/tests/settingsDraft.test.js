import test from "node:test";
import assert from "node:assert/strict";
import { changedSettings, effortPatch, roleChoices } from "../src/settingsDraft.js";

const options = {
  reasoning_efforts: ["none", "low", "medium", "high"],
  reasoning_summaries: ["none", "auto", "concise", "detailed"],
};

test("a draft across tabs only submits edited server values", () => {
  const saved = { response_language: "en", tts_enabled: true, image_enabled: true };
  const draft = { response_language: "ru", tts_enabled: false, image_enabled: true, max_tool_hops: 0 };
  assert.deepEqual(changedSettings(saved, draft), {
    response_language: "ru", tts_enabled: false, max_tool_hops: 0,
  });
  assert.deepEqual(changedSettings(saved, saved), {});
});

test("role choices include saved levels omitted by a connector and remove duplicates", () => {
  const model = { supported_reasoning_levels: [{ effort: "medium" }, { id: "high" }, "medium"] };
  const choices = roleChoices(model, options, "low", "auto");
  assert.deepEqual(choices.efforts, ["none", "medium", "high", "low"]);
  assert.equal(choices.effort, "low");
  assert.equal(choices.summary, "auto");
  assert.deepEqual(roleChoices(null, options, "low", "auto").efforts, options.reasoning_efforts);
});

test("models with reasoning disabled cannot offer a stale summary", () => {
  const model = { supports_reasoning_summaries: false };
  assert.deepEqual(roleChoices(model, options, "high", "detailed"), {
    efforts: ["none"], summaries: ["none"], effort: "none", summary: "none",
  });
});

test("turning reasoning off clears just that role's summary", () => {
  assert.deepEqual(effortPatch("npc", "none"), { npc_reasoning_effort: "none", npc_reasoning_summary: "none" });
  assert.deepEqual(effortPatch("compact", "low"), { compact_reasoning_effort: "low" });
  assert.deepEqual(roleChoices(null, options, "none", "auto").summaries, ["none"]);
});
