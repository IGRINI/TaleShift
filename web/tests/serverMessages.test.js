import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  createServerMessageError,
  localizeServerMessage,
  serverMessageDetail,
} from "../src/serverMessages.js";

async function localeTranslator(language) {
  const url = new URL(`../src/locales/${language}/server.json`, import.meta.url);
  const messages = JSON.parse(await readFile(url, "utf8"));
  return (key, params = {}) => {
    const path = key.replace(/^server:/, "").split(".");
    const template = path.reduce((value, part) => value?.[part], messages);
    assert.equal(typeof template, "string", `missing translation: ${key}`);
    return template.replace(/{{\s*([^},\s]+)[^}]*}}/g, (_, name) => String(params[name] ?? ""));
  };
}

test("structured server messages use codes and top-level interpolation params", async () => {
  const t = await localeTranslator("en");
  const message = localizeServerMessage(
    { code: "world_version_drift", authored_version: 2, live_version: 5 },
    t
  );

  assert.match(message, /v2/);
  assert.match(message, /v5/);
});

test("structured server messages support nested payloads and params", async () => {
  const t = await localeTranslator("ru");
  const error = createServerMessageError({
    error: {
      code: "world_version_drift",
      params: { authored_version: 3, live_version: 4 },
      detail: "database internals",
    },
  });

  assert.match(localizeServerMessage(error, t), /v3/);
  assert.match(localizeServerMessage(error, t), /v4/);
  assert.equal(error.message, "Server request failed");
  assert.equal(serverMessageDetail(error), "database internals");
});

test("saved flight corrections explain the movement choice without tool instructions", async () => {
  const raw = "Use travel_to with the selected flight method for this open-air destination.";
  for (const [locale, hint] of [["en", /on foot/], ["ru", /пешком/]]) {
    const message = localizeServerMessage(raw, await localeTranslator(locale));
    assert.match(message, hint);
    assert.doesNotMatch(message, /travel_to/);
  }
});

test("legacy Russian server errors are localized without exposing raw detail", async () => {
  const t = await localeTranslator("en");
  const raw = "Ошибка вызова модели: provider secret detail";
  const message = localizeServerMessage(raw, t);

  assert.equal(message, "The model did not return a response.");
  assert.doesNotMatch(message, /provider secret detail/);
  assert.equal(serverMessageDetail(raw), raw);
});

test("atlas upload limits and background translation failures use localized messages", async () => {
  const t = await localeTranslator("ru");
  const dimensions = localizeServerMessage({
    code: "atlas_image_dimensions", params: { max_side: 8192, max_megapixels: 32 },
  }, t);
  assert.match(dimensions, /8192/);
  assert.match(dimensions, /32 мегапиксел/);
  const translation = localizeServerMessage({
    status: "failed", code: "atlas_translation_failed", error: "English translator detail",
  }, t);
  assert.match(translation, /модель подготовки промптов/);
  assert.doesNotMatch(translation, /translator detail/);
  const unavailable = localizeServerMessage({
    status: "failed", code: "atlas_translation_unavailable", error: "provider detail",
  }, t);
  assert.match(unavailable, /подключение модели/);
  assert.doesNotMatch(unavailable, /provider detail/);
  assert.notEqual(unavailable, translation);
});

test("legacy architect errors map to their user-safe category", async () => {
  const t = await localeTranslator("en");

  assert.equal(
    localizeServerMessage("не удалось сохранить черновик мира", t),
    "The world could not be saved."
  );
  assert.equal(
    localizeServerMessage("не удалось загрузить переписку архитектора: sqlite detail", t),
    "The architect conversation could not be loaded. sqlite detail"
  );
  assert.equal(
    localizeServerMessage("ход выполнен, но переписка не сохранилась: disk detail", t),
    "The architect conversation could not be saved. disk detail"
  );
});

test("legacy media and credential errors map to localized codes", async () => {
  const t = await localeTranslator("en");

  assert.equal(
    localizeServerMessage("Сначала сохрани OpenAI API-ключ.", t),
    "This model requires an API key."
  );
  assert.equal(
    localizeServerMessage("TTS-сервис недоступен: connection refused", t),
    "Text-to-speech is currently unavailable."
  );
});

test("xAI regional denial survives the authorization error wrapper", async () => {
  const t = await localeTranslator("ru");
  const response = createServerMessageError({
    ok: false,
    error: "xAI rejected the request because of the connection region.",
    detail: "connector 'xai' authorization failed (HTTP 403): xAI is not available in your region",
  });
  const status = createServerMessageError({
    state: "expired",
    message: "xAI is not available in your region",
  });
  for (const error of [response, status]) {
    assert.equal(
      localizeServerMessage(error, t, { fallbackText: "Не удалось подключить SuperGrok" }),
      "xAI отклонил запрос из-за региона подключения."
    );
  }
});

test("architect wildcard codes resolve to a stable translated category", async () => {
  const t = await localeTranslator("en");

  assert.equal(
    localizeServerMessage({ code: "architect_world_failed" }, t),
    "The world could not be saved."
  );
  assert.equal(
    localizeServerMessage({ code: "architect_provider_timeout_failed" }, t),
    "The architect could not complete the request."
  );
});

test("unknown server details use a localized fallback", async () => {
  const t = await localeTranslator("ru");
  const raw = "driver failed with private filesystem path";

  assert.equal(localizeServerMessage(raw, t), "Не удалось выполнить действие.");
  assert.equal(
    localizeServerMessage(raw, t, { fallbackCode: "architect_turn_failed" }),
    "Архитектор не смог выполнить запрос. driver failed with private filesystem path"
  );
  assert.equal(serverMessageDetail(raw), raw);
});

test("architect save errors name the rejected field and omit credentials from provider errors", async () => {
  const t = await localeTranslator("ru");
  const event = { kind: "architect_error", code: "architect_character_save_failed", reason: "skills.archery = 12. Expected 0–10." };
  assert.equal(localizeServerMessage(createServerMessageError(event), t),
    "Не удалось сохранить персонажа. skills.archery = 12. Expected 0–10.");
  const denied = localizeServerMessage({ kind: "architect_error", data: "HTTP 401 Bearer abc1234" }, t);
  assert.match(denied, /401/);
  assert.doesNotMatch(denied, /abc1234/);
});
