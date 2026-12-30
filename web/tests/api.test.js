import assert from "node:assert/strict";
import test from "node:test";

import { api, createTurnRequestId, streamCharacterArchitect, streamTurn, transcribeAudio } from "../src/api.js";

const boundCharacter = { kind: "architect_character", character_id: "hero", request_id: "turn" };
const savedCharacter = { ok: true, character_id: "hero", request_id: "turn", character: { id: "hero" }, messages: [] };

test("21+ debug pages, on-demand details and clearing stay in the selected chat", async (t) => {
  const calls = [];
  const { signal } = new AbortController();
  t.mock.method(globalThis, "fetch", async (url, init) => {
    calls.push([url, init.method || "GET"]);
    if (!init.method) {
      assert.equal(init.signal, signal);
      assert.equal(init.cache, "no-store");
    }
    return Response.json({ ok: true });
  });
  const chatId = "scene A&B";
  await api.romanceDebug({ chatId, signal });
  await api.romanceDebug({ chatId, before: 42, revision: 5, signal });
  await api.romanceDebugEntry(chatId, 31, signal);
  await api.romanceDebugClear(chatId);
  assert.deepEqual(calls, [
    ["/debug/romance?chat_id=scene+A%26B", "GET"],
    ["/debug/romance?chat_id=scene+A%26B&before=42&revision=5", "GET"],
    ["/debug/romance/31?chat_id=scene+A%26B", "GET"],
    ["/debug/romance/clear?chat_id=scene+A%26B", "POST"],
  ]);
});

test("chat sync and pending visuals always read the specified game without activating it", async (t) => {
  const calls = [];
  const { signal } = new AbortController();
  t.mock.method(globalThis, "fetch", async (url, init) => {
    calls.push(url);
    assert.equal(init.signal, signal);
    assert.equal(init.method || "GET", "GET");
    if (url.includes("/sync")) assert.equal(init.cache, "no-store");
    return Response.json({ ok: true });
  });
  await api.syncChat("chat one", { signal });
  await api.syncChat("chat one", { since: "1:turn&two", signal });
  await api.state({ chatId: "chat one", signal });
  assert.deepEqual(calls, [
    "/chats/chat%20one/sync",
    "/chats/chat%20one/sync?since=1%3Aturn%26two",
    "/state?chat_id=chat+one",
  ]);
});

test("in-place commands use the displayed chat, while /new creates an independent game", async (t) => {
  const requests = [];
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/cmd");
    assert.equal(init.method, "POST");
    const body = JSON.parse(init.body);
    requests.push(body);
    return Response.json({ ok: true, state: { visuals: { chat_id: body.cmd === "new" ? "B" : "A" } } });
  });
  for (const [cmd, arg] of [["reset", ""], ["constraint", "No magic"], ["event", "Rain"], ["new", "At sea"]]) {
    assert.equal((await api.command(cmd, arg, "A")).ok, true);
  }
  assert.deepEqual(requests, [
    { cmd: "reset", arg: "", chat_id: "A" },
    { cmd: "constraint", arg: "No magic", chat_id: "A" },
    { cmd: "event", arg: "Rain", chat_id: "A" },
    { cmd: "new", arg: "At sea" },
  ]);
});

test("a reset never falls back to the server's active game or accepts another game's state", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async () =>
    Response.json({ ok: true, state: { visuals: { chat_id: "B" } } }));
  for (const id of [undefined, "", "   "]) {
    await assert.rejects(api.command("reset", "", id), { code: "history_changed" });
  }
  assert.equal(fetch.mock.callCount(), 0);
  await assert.rejects(api.command("reset", "", "A"), { code: "history_changed" });
  assert.equal(fetch.mock.callCount(), 1);
});

test("a stale command reports a conflict without retrying against the new active chat", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async () =>
    Response.json({ ok: false, code: "history_changed", chat_id: "B" }, { status: 409 }));
  const result = await api.command("reset", "", "A");
  assert.equal(result.ok, false);
  assert.equal(result.code, "history_changed");
  assert.equal(result.httpStatus, 409);
  assert.equal(fetch.mock.callCount(), 1);
});

test("character notes use the explicit chat and keep free text intact", async (t) => {
  const text = "  First line\n\nЗаметка 🗝  ";
  const { signal } = new AbortController();
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/chats/chat%20one/notes");
    if (init.method === "POST") {
      assert.deepEqual(JSON.parse(init.body), { text, revision: 2 });
      return Response.json({ ok: true, revision: 3 });
    }
    assert.equal(init.signal, signal);
    return Response.json({ ok: true, text, revision: 2 });
  });
  const notes = await api.characterNotes("chat one", signal);
  assert.equal(notes.text, text);
  assert.equal((await api.saveCharacterNotes("chat one", text, notes.revision)).revision, 3);
});

function interruptedArchitectStream(frames) {
  const chunk = frames.map(frame => "data: " + JSON.stringify(frame) + "\n\n").join("");
  return new Response(new ReadableStream({
    start(controller) { controller.enqueue(new TextEncoder().encode(chunk)); },
    pull(controller) { controller.error(new TypeError("Connection lost")); },
  }));
}

test("a mobile disconnect after an architect terminal event preserves the outcome", async (t) => {
  for (const kind of ["architect_done", "architect_error", "architect_cancelled"]) {
    const fetch = t.mock.method(globalThis, "fetch", () => interruptedArchitectStream([boundCharacter, { kind }]));
    const events = [];
    await streamCharacterArchitect({}, event => events.push(event));
    assert.equal(events.at(-1).kind, kind);
    assert.equal(fetch.mock.callCount(), 1);
    fetch.mock.restore();
  }
});

test("a dropped character stream recovers the saved turn even if the first lookup was offline", async (t) => {
  const requests = [];
  t.mock.method(globalThis, "fetch", (url, init) => {
    requests.push([init.method || "GET", url]);
    if (init.method === "POST") return interruptedArchitectStream([boundCharacter]);
    if (requests.length === 2) throw new TypeError("Offline");
    return Response.json(savedCharacter);
  });
  const events = [];
  const handler = event => events.push(event);
  const error = await streamCharacterArchitect({}, handler).catch(error => error);
  assert.equal(error.code, "architect_stream_interrupted");
  await streamCharacterArchitect({ character_id: "hero" }, handler, error.characterReceipt);
  assert.deepEqual(requests, [
    ["POST", "/character-architect/chat"],
    ["GET", "/characters/hero/architect/turns/turn"],
    ["GET", "/characters/hero/architect/turns/turn"],
  ]);
  assert.deepEqual(events, [boundCharacter, { kind: "architect_done", data: savedCharacter }]);
});

test("previewing ComfyUI models reads the draft family and port and forwards cancellation", async (t) => {
  const { signal } = new AbortController();
  const catalog = { diffusion_models: ["diffusion"], text_encoders: ["encoder"] };
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/images/catalog/qwen21?port=8189");
    assert.equal(init.method ?? "GET", "GET");
    assert.equal(init.signal, signal);
    return Response.json({ ok: true, catalog });
  });
  assert.deepEqual((await api.imageCatalog("qwen21", 8189, signal)).catalog, catalog);
});

test("replacing a base portrait sends the original file to the selected character and chat", async (t) => {
  const file = new Blob(["portrait"], { type: "image/png" });
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/chats/chat%20one/visuals/portraits/npc%2Ftwo/base");
    assert.equal(init.method, "PUT");
    assert.equal(init.body, file);
    return Response.json({ ok: true });
  });
  assert.deepEqual(await api.replaceBasePortrait("chat one", "npc/two", file), { ok: true });
});

test("uploading atlas art sends the original bytes for the selected world and revision", async (t) => {
  const file = new Blob(["atlas"], { type: "image/webp" });
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/worlds/world%2Fone/atlas/art?base_revision=r+1");
    assert.equal(init.method, "PUT");
    assert.equal(init.headers.get("Content-Type"), "image/webp");
    assert.equal(init.body, file);
    return Response.json({ ok: true, art_url: "/world-assets/world/painted.webp" });
  });
  assert.equal((await api.uploadAtlasArt("world/one", "r 1", file)).art_url, "/world-assets/world/painted.webp");
});

test("atlas export downloads the named ZIP and reports stale revisions without starting a download", async (t) => {
  const clicks = [];
  const originalDocument = globalThis.document;
  t.after(() => {
    if (originalDocument === undefined) delete globalThis.document;
    else globalThis.document = originalDocument;
  });
  globalThis.document = {
    body: { appendChild() {} },
    createElement() { return { click() { clicks.push(this.download); }, remove() {} }; },
  };
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/worlds/world%2Fone/atlas/art/export");
    assert.equal(init.method, "POST");
    assert.equal(init.headers.get("Content-Type"), "application/json");
    const body = JSON.parse(init.body);
    if (body.base_revision === "old") {
      assert.deepEqual(body, { base_revision: "old" });
      return Response.json({ code: "atlas_revision_conflict" }, { status: 409 });
    }
    assert.deepEqual(body, { base_revision: "fresh", art_direction: "Engraved coastlines", connector_id: "portable", model_id: "artist" });
    return new Response(new Blob(["zip"], { type: "application/zip" }), {
      headers: { "Content-Disposition": 'attachment; filename="world-art.zip"' },
    });
  });
  await api.exportAtlasArt("world/one", {
    base_revision: "fresh", art_direction: "Engraved coastlines", connector_id: "portable", model_id: "artist",
  });
  await assert.rejects(api.exportAtlasArt("world/one", { base_revision: "old" }), error => error.httpStatus === 409);
  assert.deepEqual(clicks, ["world-art.zip"]);
});

test("turn cancellation is addressed by chat and request id", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  let request = null;
  globalThis.fetch = async (url, init) => {
    request = { url, init };
    return new Response('{"ok":true,"status":"cancelled","committed":false}', {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };

  await api.cancelTurn("chat/one", "turn/id");

  assert.equal(request.url, "/turn/turn%2Fid/cancel");
  assert.equal(request.init.method, "POST");
  assert.equal(request.init.headers.get("Accept-Language"), "en");
  assert.deepEqual(JSON.parse(request.init.body), { chat_id: "chat/one" });
});

test("requests use the active interface language when the document provides one", async (t) => {
  const originalFetch = globalThis.fetch;
  const originalDocument = globalThis.document;
  t.after(() => {
    globalThis.fetch = originalFetch;
    if (originalDocument === undefined) delete globalThis.document;
    else globalThis.document = originalDocument;
  });

  globalThis.document = { documentElement: { lang: "ru" } };
  let acceptLanguage = "";
  globalThis.fetch = async (_url, init) => {
    acceptLanguage = init.headers.get("Accept-Language");
    return new Response('{"ok":true}', {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };

  await api.state();

  assert.equal(acceptLanguage, "ru");
});

test("streamTurn sends request_id, forwards events, and returns terminal done", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const requestId = "47f31a77-fb20-44ba-9728-07cde80695bb";
  let request = null;
  globalThis.fetch = async (url, init) => {
    request = { url, init };
    return new Response(
      [
        'data: {"kind":"player","agent":"Игрок","data":"Осматриваюсь"}',
        "",
        `data: {"kind":"done","ok":true,"retryable":false,"replayed":false,"request_id":"${requestId}"}`,
        "",
      ].join("\n"),
      { status: 200, headers: { "Content-Type": "text/event-stream" } }
    );
  };

  const events = [];
  const done = await streamTurn("Осматриваюсь", requestId, (event) => events.push(event));

  assert.equal(request.url, "/turn");
  assert.equal(request.init.method, "POST");
  assert.deepEqual(JSON.parse(request.init.body), {
    text: "Осматриваюсь",
    request_id: requestId,
  });
  assert.equal(events.length, 1);
  assert.equal(events[0].kind, "player");
  assert.equal(done.ok, true);
  assert.equal(done.request_id, requestId);
});

test("only an explicit return action marks a turn as a scene exit", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => { globalThis.fetch = originalFetch; });
  const requests = [];
  globalThis.fetch = async (_url, init) => {
    const body = JSON.parse(init.body);
    requests.push(body);
    return new Response(`data: {"kind":"done","ok":true,"retryable":false,"replayed":false,"request_id":"${body.request_id}"}\n\n`, {
      headers: { "Content-Type": "text/event-stream" },
    });
  };
  await streamTurn("/return", "typed", () => {});
  await streamTurn("/return", "clicked", () => {}, { chatId: "chat", returnToGm: true });
  assert.equal(requests[0].return_to_gm, undefined);
  assert.deepEqual(requests[1], { text: "/return", request_id: "clicked", chat_id: "chat", return_to_gm: true });
});

test("streamTurn rejects a stream that closes without terminal done", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });
  globalThis.fetch = async () =>
    new Response('data: {"kind":"player","data":"Иду"}\n\n', {
      status: 200,
      headers: { "Content-Type": "text/event-stream" },
    });

  await assert.rejects(
    streamTurn("Иду", "9e4b507d-8f55-4570-91f6-1c77ae4dc0a8", () => {}),
    /before the turn was confirmed/
  );
});

test("streamTurn forwards AbortSignal and stops the active request", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  let receivedSignal = null;
  globalThis.fetch = async (_url, init) => {
    receivedSignal = init.signal;
    return new Promise((_resolve, reject) => {
      const rejectAbort = () => {
        const error = new Error("aborted");
        error.name = "AbortError";
        reject(error);
      };
      if (init.signal.aborted) rejectAbort();
      else init.signal.addEventListener("abort", rejectAbort, { once: true });
    });
  };

  const controller = new AbortController();
  const pending = streamTurn(
    "Стой",
    "9e4b507d-8f55-4570-91f6-1c77ae4dc0a8",
    () => {},
    { signal: controller.signal }
  );
  controller.abort();

  await assert.rejects(pending, (error) => error.name === "AbortError");
  assert.equal(receivedSignal, controller.signal);
});

test("streamTurn marks only an explicit legacy resume in the request body", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const requestId = "47f31a77-fb20-44ba-9728-07cde80695bb";
  let body = null;
  globalThis.fetch = async (_url, init) => {
    body = JSON.parse(init.body);
    return new Response(
      `data: {"kind":"done","ok":true,"retryable":false,"replayed":false,"request_id":"${requestId}"}\n\n`,
      { status: 200, headers: { "Content-Type": "text/event-stream" } }
    );
  };

  await streamTurn("Осматриваюсь", requestId, () => {}, {
    legacyResume: true,
    chatId: "chat-main",
  });

  assert.deepEqual(body, {
    text: "Осматриваюсь",
    request_id: requestId,
    legacy_resume: true,
    chat_id: "chat-main",
  });
});

test("streamTurn sends a staged history mutation", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });

  const requestId = "47f31a77-fb20-44ba-9728-07cde80695bb";
  let body = null;
  globalThis.fetch = async (_url, init) => {
    body = JSON.parse(init.body);
    return new Response(
      `data: {"kind":"done","ok":true,"retryable":false,"replayed":false,"request_id":"${requestId}"}\n\n`,
      { status: 200, headers: { "Content-Type": "text/event-stream" } }
    );
  };

  await streamTurn("Иду другим путём", requestId, () => {}, {
    chatId: "source-chat",
    movementMode: "run",
    history: { kind: "branch", turn: 3, title: "Другой путь", expected_head: "last-seen" },
  });

  assert.deepEqual(body, {
    text: "Иду другим путём",
    request_id: requestId,
    chat_id: "source-chat",
    movement_mode: "run",
    history: { kind: "branch", turn: 3, title: "Другой путь", expected_head: "last-seen" },
  });
});

test("streamTurn shows the server's reported cause of a retryable failure", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });
  globalThis.fetch = async () =>
    new Response(JSON.stringify({ error: "Сервис временно недоступен" }), {
      status: 503,
      headers: { "Content-Type": "application/json" },
    });

  await assert.rejects(
    streamTurn("Иду", "9e4b507d-8f55-4570-91f6-1c77ae4dc0a8", () => {}),
    (error) =>
      error.retryable === true &&
      /Сервис временно недоступен/.test(error.message)
  );
});

test("streamTurn marks ordinary client errors as non-retryable", async (t) => {
  const originalFetch = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = originalFetch;
  });
  globalThis.fetch = async () =>
    new Response(JSON.stringify({ error: "Некорректный ход" }), {
      status: 400,
      headers: { "Content-Type": "application/json" },
    });

  await assert.rejects(
    streamTurn("Иду", "9e4b507d-8f55-4570-91f6-1c77ae4dc0a8", () => {}),
    (error) =>
      error.retryable === false &&
      /Некорректный ход/.test(error.message)
  );
});

test("createTurnRequestId returns a UUID", () => {
  assert.match(
    createTurnRequestId(),
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
  );
});

test("OpenAI image and RAG keys only travel in their own dedicated write requests", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", (url, init) => {
    calls.push([url, init.method || "GET", init.body && JSON.parse(init.body)]);
    return Response.json({ ok: true, source: "file" });
  });
  await api.imageKeyStatus();
  await api.updateImageKey("fixture-only");
  await api.updateImageKey(null);
  await api.ragKeyStatus();
  await api.updateRagKey("rag-only");
  await api.updateRagKey(null);
  assert.deepEqual(calls, [
    ["/images/openai/key", "GET", undefined],
    ["/images/openai/key", "PUT", { action: "save", api_key: "fixture-only" }],
    ["/images/openai/key", "PUT", { action: "remove" }],
    ["/rag/openai/key", "GET", undefined],
    ["/rag/openai/key", "PUT", { action: "save", api_key: "rag-only" }],
    ["/rag/openai/key", "PUT", { action: "remove" }],
  ]);
});

test("OAuth cancellation is independent of signing out", async (t) => {
  const calls = [];
  t.mock.method(globalThis, "fetch", (url, init) => {
    calls.push([url, init.method, JSON.parse(init.body)]);
    return Response.json({ ok: true });
  });
  await api.connectorAuthStart("codex", "chatgpt");
  await api.connectorAuthCancel("codex");
  await api.connectorAuthLogout("codex");
  assert.deepEqual(calls, [
    ["/connectors/codex/auth/start", "POST", { method_id: "chatgpt" }],
    ["/connectors/codex/auth/cancel", "POST", {}],
    ["/connectors/codex/auth/logout", "POST", {}],
  ]);
});

test("dictation sends the original recording and propagates cancellation", async t => {
  const blob = new Blob(["recording"], { type: "audio/webm;codecs=opus" });
  const { signal } = new AbortController();
  t.mock.method(globalThis, "fetch", async (url, init) => {
    assert.equal(url, "/transcribe");
    assert.equal(init.method, "POST");
    assert.equal(init.headers.get("content-type"), blob.type);
    assert.equal(init.body, blob);
    assert.equal(init.signal, signal);
    return Response.json({ ok: true, provider: "local", text: "Иду к двери." });
  });
  assert.equal(await transcribeAudio(blob, signal), "Иду к двери.");
});
