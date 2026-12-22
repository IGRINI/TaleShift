import assert from "node:assert/strict";
import test from "node:test";
import { headerStatus } from "../src/headerStatus.js";

const idleVoice = { enabled: true, up: false, provider: "voicestudio", voicestudio_state: "idle" };
const ready = { enabled: true, ready: true, components: {
  embedder: { enabled: true, up: true }, reranker: { enabled: false }, tts: idleVoice,
  stt: { enabled: true, up: true }, image: { enabled: true, up: true },
} };

test("disabled services and on-demand speech do not flag a healthy connection", () => {
  const { level, rows } = headerStatus("ok", ready);
  assert.equal(level, "ok");
  assert.deepEqual(rows.map(row => row.state), ["ready", "off", "ready", "idle", "ready"]);
  assert.equal(headerStatus("off", ready).level, "off");
  assert.equal(headerStatus("ok", { enabled: false, ready: false }).level, "ok");
});

test("connector and component errors take priority over drawing and startup", () => {
  const drawing = { ...ready, image_generating: 1 };
  assert.equal(headerStatus("ok", drawing).level, "warn");
  assert.equal(headerStatus("error", drawing).level, "error");
  const failed = { ...drawing, components: { ...drawing.components, tts: { ...idleVoice, voicestudio_state: "startup_failed" } } };
  const status = headerStatus("ok", failed);
  assert.equal(status.level, "error");
  assert.equal(status.rows.find(row => row.key === "image").state, "drawing");
  assert.equal(status.rows.find(row => row.key === "tts").level, "error");
});

test("startup and unavailable services stay visible even without component details", () => {
  assert.equal(headerStatus("ok", { enabled: true, state: "unavailable" }).level, "warn");
  assert.equal(headerStatus("ok", { enabled: true, state: "failed" }).level, "error");
  assert.equal(headerStatus("ok", { enabled: true, ready: false }).level, "warn");
  assert.equal(headerStatus(null, null).level, "off");
});
