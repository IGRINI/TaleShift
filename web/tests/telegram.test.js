import test from "node:test";
import assert from "node:assert/strict";
import {
  isTelegram, openTelegramSession, prepareTelegram, registerBack, telegramFetch,
} from "../src/telegram.js";

test("the Telegram shell is opt-in and requires signed launch data before any game request", async t => {
  assert.equal(isTelegram, false);
  const fetch = t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 204 }));
  assert.deepEqual(await openTelegramSession(), { status: "unavailable" });
  assert.deepEqual(await openTelegramSession({ initDataUnsafe: { user: { id: 8 } } }), { status: "outside" });
  assert.equal(fetch.mock.callCount(), 0);
  const app = { initData: "user=a%2Bb&signature=signature", initDataUnsafe: { user: { id: 1 } } };
  assert.deepEqual(await openTelegramSession(app), { status: "ready" });
  const [url, options] = fetch.mock.calls[0].arguments;
  assert.equal(url, "/telegram/session");
  assert.equal(options.method, "POST");
  assert.equal(options.redirect, "error");
  assert.equal(JSON.parse(options.body), app.initData);
  for (const [status, reason] of [[401, "invalid"], [500, "unavailable"], [503, "setup"], [200, "unavailable"]]) {
    fetch.mock.mockImplementationOnce(async () => new Response(null, { status }));
    assert.equal((await openTelegramSession(app)).status, reason);
  }
  fetch.mock.mockImplementationOnce(async () => Response.json({ user_id: 9876 }, { status: 403 }));
  assert.deepEqual(await openTelegramSession(app), { status: "denied", userId: 9876 });
});

test("only the gateway can expire the session and streamed requests stay on the same origin", async t => {
  const saved = globalThis.window;
  t.after(() => {
    if (saved === undefined) delete globalThis.window;
    else globalThis.window = saved;
  });
  const target = globalThis.window = new EventTarget();
  let expired = 0;
  target.addEventListener("taleshift:session-expired", () => expired++);
  const fetch = t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 401 }));
  const options = { method: "POST", headers: new Headers({ Accept: "text/event-stream" }) };
  await telegramFetch("/turn", options);
  assert.equal(expired, 0);
  const [, request] = fetch.mock.calls[0].arguments;
  assert.equal(request.mode, "same-origin");
  assert.equal(request.headers.get("Accept"), "text/event-stream");
  assert.equal(request.headers.get("X-TaleShift"), "telegram");
  fetch.mock.mockImplementationOnce(async () => new Response(null, {
    status: 401, headers: { "x-taleshift-session": "expired" },
  }));
  await telegramFetch("/turn", options);
  assert.equal(expired, 1);
});

test("expand and ready work on older clients without calling unsupported APIs", () => {
  const events = [];
  prepareTelegram({
    initData: "launch",
    isVersionAtLeast: () => false,
    ready: () => events.push("ready"),
    expand: () => events.push("expand"),
    requestFullscreen: () => events.push("fullscreen"),
  });
  assert.deepEqual(events, ["expand", "ready"]);
});

test("Telegram requests fullscreen on launch and keeps the expanded view if refused", () => {
  const events = [];
  const app = {
    initData: "launch",
    isVersionAtLeast: () => true,
    setHeaderColor() {}, setBackgroundColor() {}, setBottomBarColor() {}, disableVerticalSwipes() {},
    expand: () => events.push("expand"),
    ready: () => events.push("ready"),
    requestFullscreen: () => events.push("fullscreen"),
  };
  prepareTelegram(app);
  assert.deepEqual(events.splice(0), ["expand", "ready", "fullscreen"]);
  prepareTelegram({ ...app, isFullscreen: true });
  assert.deepEqual(events.splice(0), ["ready"]);
  prepareTelegram({ ...app, initData: "" });
  assert.deepEqual(events.splice(0), ["expand", "ready"]);
  prepareTelegram({ ...app, requestFullscreen() { throw new Error("UNSUPPORTED"); } });
  assert.deepEqual(events, ["expand", "ready"]);
});

test("Telegram back closes a modal before the game drawer and restores the native close button", () => {
  const events = [];
  let click;
  const app = { isVersionAtLeast: () => true, BackButton: {
    show: () => events.push("show"),
    hide: () => events.push("hide"),
    onClick: fn => { click = fn; },
    offClick: fn => { assert.equal(click, fn); click = null; },
  } };
  const disposeModal = registerBack(app, () => events.push("modal"), 10);
  const disposeDrawer = registerBack(app, () => events.push("drawer"), 2);
  click();
  disposeModal();
  click();
  disposeDrawer();
  assert.equal(click, null);
  assert.deepEqual(events, ["show", "modal", "drawer", "hide"]);
});
