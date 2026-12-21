import test from "node:test";
import assert from "node:assert/strict";
import { architectEffortOptions, modelEffortOptions, normalizeModels } from "../src/connectorCatalog.js";
import { roleChoices, roleModel } from "../src/settingsDraft.js";

const astra = { connector_id: "codex", model_id: "gpt-6.3-astra" };
const luna = { connector_id: "codex", model_id: "gpt-6-luna" };
const levels = ["low", "medium", "high", "xhigh", "max"];
const models = normalizeModels([], [
  { id: astra.model_id, supported_reasoning_efforts: [...levels, "ultra", "persistent"] },
  { id: luna.model_id, supported_reasoning_efforts: levels },
], "codex");
const options = { reasoning_efforts: ["minimal", "high"], reasoning_summaries: ["none", "auto"] };

test("Codex roles, architects and image prompts use the same advertised choices", () => {
  for (const binding of [astra, luna]) {
    const expected = ["default", ...levels, ...(binding === astra ? ["ultra", "persistent"] : [])];
    assert.deepEqual(architectEffortOptions(binding, models), expected);
    for (const role of ["gm", "npc", "compact"]) {
      const row = roleModel(role, binding, models, options);
      const choices = roleChoices(row, options, "persistent", "auto");
      assert.deepEqual(choices.efforts, expected);
      assert.equal(choices.effort, binding === astra ? "persistent" : "default");
    }
  }
});

test("Codex compact override, empty catalogs and summaries are independent", () => {
  const override = { ...options, codex_compact_model: luna.model_id };
  assert.equal(roleModel("compact", astra, models, override).id, luna.model_id);
  assert.equal(roleModel("gm", astra, models, override).id, astra.model_id);
  assert.deepEqual(architectEffortOptions(astra, []), ["default"]);
  const model = { connector_id:"codex", supports_reasoning_summaries:false,
    supported_reasoning_levels:[{effort:"High"}, {id:"high"}, {value:"max"}, "default"] };
  assert.deepEqual(modelEffortOptions(model), ["default","high","max"]);
  assert.deepEqual(roleChoices(model, options, "high", "auto").summaries, ["none"]);
});

test("matching model ids on different providers and compact overrides stay isolated", () => {
  const sources = normalizeModels([], {
    xai: [{ id: "shared", supported_reasoning_efforts: ["low", "max"] },
      { id: "small", supported_reasoning_efforts: ["low"] }],
    "openai-compatible": [{ id: "shared", supported_reasoning_efforts: ["none", "high"] },
      { id: "small", supported_reasoning_efforts: [] }],
    mock: [{ id: "shared", supported_reasoning_efforts: [] }],
  });
  const overrides = { ...options, compact_models: { xai: "small", "openai-compatible": "small" } };
  for (const [connector_id, active, compact] of [
    ["xai", ["low", "max"], ["low"]],
    ["openai-compatible", ["none", "high"], []],
    ["mock", [], []],
  ]) {
    const binding = { connector_id, model_id: "shared" };
    assert.deepEqual(architectEffortOptions(binding, sources), ["default", ...active]);
    for (const role of ["gm", "npc", "compact"]) {
      const row = roleModel(role, binding, sources, overrides);
      const choices = roleChoices(row, overrides, "persistent", "auto");
      assert.deepEqual(choices.efforts, ["default", ...(role === "compact" ? compact : active)]);
      assert.equal(choices.effort, "default");
    }
  }
});

test("missing and offline catalogs never borrow global levels", () => {
  const binding = { connector_id: "openai-compatible", model_id: "test" };
  for (const extra of [{}, { configured_fallback: true, reasoning_efforts: ["high"] },
    { selectable: false, reasoning_efforts: ["max"] }]) {
    const rows = [{ ...binding, ...extra }];
    assert.deepEqual(architectEffortOptions(binding, rows), ["default"]);
    assert.deepEqual(roleChoices(roleModel("gm", binding, rows, options), options, "high", "auto").efforts,
      ["default"]);
  }
});
