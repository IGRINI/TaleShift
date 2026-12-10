import assert from "node:assert/strict";
import test from "node:test";
import { headerModelGroups } from "../src/headerModels.js";

const signedIn = (id) => ({ id, auth_methods: ["oauth"], auth: { state: "signed_in" } });
const local = { id: "openai-compatible", endpoint: { base_url: "http://localhost:9000/api" } };
const catalog = (connector_id, ...ids) => ids.map((id) => ({ connector_id, id }));

test("the header merges authenticated catalogs and curates only the cloud choices", () => {
  const rows = [
    ...catalog("codex", "gpt-6.2-astra", "gpt-6.1-sol", "gpt-6.2-sol", "gpt-6.1-terra"),
    ...catalog("xai", "grok-4.7", "grok-4.20", "grok-4.5", "grok-4.6"),
    ...catalog(local.id, "my/model", "gpt-6.2-sol", "default"),
    ...catalog("mock", "mock"),
  ];
  assert.deepEqual(headerModelGroups([signedIn("xai"), signedIn("codex"), local, {id:"mock"}], rows)
    .map(({id, choices}) => [id, choices.map((m) => m.id)]), [
    ["xai", ["grok-4.5", "grok-4.6", "grok-4.7"]],
    ["codex", ["gpt-6.1-terra", "gpt-6.2-sol", "gpt-6.2-astra"]],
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
