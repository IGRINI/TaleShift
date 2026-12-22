import assert from "node:assert/strict";
import test from "node:test";
import { gameSpeedOptions, headerModelGroups } from "../src/headerModels.js";

const signedIn = (id) => ({ id, auth_methods: ["oauth"], auth: { state: "signed_in" } });
const local = { id: "openai-compatible", endpoint: { base_url: "http://localhost:9000/api" } };
const catalog = (connector_id, ...ids) => ids.map((id) => ({ connector_id, id }));

test("the header preserves the Codex catalog order and the curated Grok choices", () => {
  const rows = [
    ...catalog("codex", "gpt-6.2-astra", "gpt-6.1-sol", "gpt-6.2-sol", "gpt-6.1-terra"),
    ...catalog("xai", "grok-4.7", "grok-4.20", "grok-4.5", "grok-4.6"),
    ...catalog(local.id, "my/model", "gpt-6.2-sol", "default"),
    ...catalog("mock", "mock"),
  ];
  assert.deepEqual(headerModelGroups([signedIn("xai"), signedIn("codex"), local, {id:"mock"}], rows)
    .map(({id, choices}) => [id, choices.map((m) => m.id)]), [
    ["xai", ["grok-4.5", "grok-4.6", "grok-4.7"]],
    ["codex", ["gpt-6.2-astra", "gpt-6.1-sol", "gpt-6.2-sol", "gpt-6.1-terra"]],
    [local.id, ["my/model", "gpt-6.2-sol", "default"]],
  ]);
});

test("expired providers, unselectable models and offline fallback rows do not become choices", () => {
  const providers = [{...signedIn("xai"), auth: {state:"expired"}}, signedIn("codex"), local];
  const rows = [
    ...catalog("xai", "grok-4.7"), ...catalog("codex", "prefix/gpt-6.2-sol"),
    {connector_id:"codex",id:"gpt-6.2-astra",selectable:false},
    {connector_id:local.id,id:"default",configured_fallback:true},
  ];
  const [group, ...rest] = headerModelGroups(providers, rows);
  assert.deepEqual(group.choices, [{id:"prefix/gpt-6.2-sol",label:"GPT-6.2 Sol"}]);
  assert.deepEqual(rest, []);
});

test("Codex refresh discovers Astra and future models without changing the model IDs", () => {
  const providers = [signedIn("codex")];
  const luna = catalog("codex", "gpt-5.6-luna");
  assert.deepEqual(headerModelGroups(providers, luna)[0].choices, [
    { id: "gpt-5.6-luna", label: "GPT-5.6 Luna" },
  ]);
  const refreshed = [
    { connector_id: "codex", id: "gpt-6.3-astra", display_name: "GPT-6.3-Astra" },
    { connector_id: "codex", id: "new-model", display_name: "New model" },
    { connector_id: "codex", id: "offline", configured_fallback: true },
    ...luna,
  ];
  assert.deepEqual(headerModelGroups(providers, refreshed)[0].choices, [
    { id: "gpt-6.3-astra", label: "GPT-6.3 Astra" },
    { id: "new-model", label: "New model" },
    { id: "gpt-5.6-luna", label: "GPT-5.6 Luna" },
  ]);
});

test("game speed respects the selected provider, refreshes and unavailable tiers", () => {
  const binding = { connector_id: "codex", model_id: "sol" };
  const full = { connector_id: "codex", id: "sol", supported_speeds: ["ultrafast", "fast", "fast", "flex"] };
  const fast = { ...full, supported_speeds: ["fast"] };
  const other = { ...full, connector_id: "xai" };
  assert.deepEqual(gameSpeedOptions(binding, [other, full], "ultrafast"),
    { options: ["standard", "fast", "ultrafast"], value: "ultrafast" });
  assert.deepEqual(gameSpeedOptions(binding, [other, fast], "ultrafast"),
    { options: ["standard", "fast"], value: "standard" });
  for (const rows of [[other], [{ ...full, configured_fallback: true }], []]) {
    assert.deepEqual(gameSpeedOptions(binding, rows, "fast"), { options: ["standard"], value: "standard" });
  }
});
