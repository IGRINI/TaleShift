import assert from "node:assert/strict";
import test from "node:test";
import { bestiaryProgress, cancelBestiaryJob, runBestiaryAction, setBestiaryDebug, subscribeBestiary } from "../src/bestiaryActivity.js";
import { generateSpecies, reviseSpecies } from "../src/bestiaryImages.js";

test("reopening the library observes an in-flight write and refreshes once when it completes", async () => {
  const firstView = [];
  const detach = subscribeBestiary(() => firstView.push(bestiaryProgress()));
  let finish;
  const write = runBestiaryAction(() => new Promise(resolve => { finish = resolve; }));
  const before = bestiaryProgress();
  assert.equal(before.busy, true);
  detach();

  const secondView = [];
  const unsubscribe = subscribeBestiary(() => secondView.push(bestiaryProgress()));
  await runBestiaryAction(() => assert.fail("duplicate write"));
  finish();
  await write;
  unsubscribe();

  assert.equal(firstView.length, 1);
  assert.equal(secondView.length, 1);
  assert.equal(secondView[0].version, before.version + 1);
  assert.equal(secondView[0].saved, true);
  assert.equal(secondView[0].busy, false);
});

test("live progress survives a view change and toggling debug never restarts generation", async t => {
  let stream;
  const encoder = new TextEncoder();
  const fetch = t.mock.method(globalThis, "fetch", async (url, opts) => {
    assert.equal(url, "/bestiary/generate");
    assert.equal(opts.headers.get("Accept"), "text/event-stream");
    return new Response(new ReadableStream({ start(controller) { stream = controller; } }),
      { headers: { "Content-Type": "text/event-stream" } });
  });
  const pending = runBestiaryAction(report => generateSpecies({ brief: "River", count: 1 }, report),
    { activity: { subject: "River" } });
  const event = data => encoder.encode("data: " + JSON.stringify(data) + "\r\n\r\n");
  stream.enqueue(encoder.encode(": ping\r\n\r\n"));
  const part = event({ kind: "progress", data: { stage: "draft", received: 3, attempt: 1, first: 1 } });
  stream.enqueue(part.slice(0, 7));
  stream.enqueue(part.slice(7));
  stream.enqueue(event({ kind: "progress", data: { stage: "draft", received: 39, attempt: 1, first: 1 } }));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(bestiaryProgress().busy, true);
  assert.equal(bestiaryProgress().activity.events.length, 1);
  assert.equal(bestiaryProgress().activity.events[0].received, 39);
  setBestiaryDebug(true);
  assert.equal(bestiaryProgress().debug, true);
  setBestiaryDebug(false);
  stream.enqueue(event({ kind: "progress", data: { stage: "drafted", note: "A wetland grazer." } }));
  stream.enqueue(event({ kind: "result", data: { ok: true, creatures: [{ name: "Олень" }] } }));
  stream.enqueue(event({ kind: "done" }));
  stream.close();
  await pending;
  assert.equal(bestiaryProgress().saved, true);
  assert.deepEqual(bestiaryProgress().activity.events.at(-1).names, ["Олень"]);
  assert.equal(fetch.mock.callCount(), 1);
});

test("failed and interrupted operations retain their last stage without reporting a save", async t => {
  const messages = [
    { kind: "error", data: { ok: false, code: "model_call_failed", status: 502, error: "provider detail" } },
    { kind: "done" },
  ];
  t.mock.method(globalThis, "fetch", async () => new Response(
    [{ kind: "progress", data: { stage: "review" } }, messages.shift()].map(e => "data: " + JSON.stringify(e) + "\n\n").join(""),
    { headers: { "content-type": "text/event-stream" } }));
  const generate = () => runBestiaryAction(report => generateSpecies({ brief: "River" }, report),
    { activity: { subject: "River" } });
  await generate();
  const failure = bestiaryProgress().activity.events.at(-1);
  assert.equal(failure.stage, "failed");
  assert.equal(failure.status, 502);
  assert.equal(failure.reason, "provider detail");
  assert.doesNotMatch(bestiaryProgress().error, /provider detail/);
  await generate();
  assert.deepEqual(bestiaryProgress().activity.events.map(e => e.stage), ["review", "failed"]);
  assert.match(bestiaryProgress().error, /before confirmation/);
  assert.equal(bestiaryProgress().saved, false);
});

test("a missing revision route and an incomplete receipt never confirm a save", async t => {
  const replies = [
    Response.json({ error: "not found" }, { status: 404 }),
    Response.json({ error: "invalid selection" }, { status: 400 }),
    Response.json({ ok: true, ids: ["unselected"] }),
    Response.json({ ok: true, ids: ["owl"], changed_count: 2 }),
  ];
  t.mock.method(globalThis, "fetch", async () => replies.shift());
  const submit = () => runBestiaryAction(report =>
    reviseSpecies({ ids: ["owl"], prompt: "Fill missing fields" }, report), { activity: { subject: "Forest" } });
  for (const reason of [/does not support/, /HTTP 400/, /did not confirm/, /did not confirm/]) {
    await submit();
    assert.equal(bestiaryProgress().saved, false);
    assert.match(bestiaryProgress().error, reason);
    assert.deepEqual(bestiaryProgress().activity.events.map(e => e.stage), ["revising", "failed"]);
  }
});

test("the revision result distinguishes saved changes, unchanged cards and older receipts", async t => {
  const ids = ["owl", "fox"];
  const replies = [{ changed_count: 1 }, { changed_count: 0 }, {}];
  t.mock.method(globalThis, "fetch", async () => Response.json({ ok: true, ids: ["fox", "owl"], ...replies.shift() }));
  for (const [stage, changed] of [["revisionSaved", 1], ["revisionUnchanged", 0], ["revisionReviewed", undefined]]) {
    const events = [];
    await reviseSpecies({ ids, prompt: "Fill gaps" }, e => events.push(e));
    assert.deepEqual(events, [{ stage: "revising", total: 2 }, { stage, changed, total: 2 }]);
  }
});

test("cancelling a revision waits for the server job and honours the committed outcome", async t => {
  const encoder = new TextEncoder();
  let stream, cancelled;
  const calls = [];
  t.mock.method(globalThis, "fetch", async (path, opts) => {
    calls.push(path);
    if (path === "/bestiary/jobs/revision-17/cancel") return Response.json({ ok: true, active: cancelled });
    assert.equal(opts.headers.get("Accept"), "text/event-stream");
    return new Response(new ReadableStream({ start(c) { stream = c; } }), { headers: { "content-type": "text/event-stream" } });
  });
  const send = (kind, data) => stream.enqueue(encoder.encode("data: " + JSON.stringify({ kind, data }) + "\n\n"));
  for (cancelled of [true, false]) {
    calls.length = 0;
    const version = bestiaryProgress().version;
    const work = runBestiaryAction(report => reviseSpecies({ ids: ["owl"], prompt: "Update loot" }, report),
      { activity: { subject: "Forest" } });
    if (cancelled) await cancelBestiaryJob();
    send("progress", { stage: "revising", job: "revision-17", total: 1 });
    await new Promise(resolve => setImmediate(resolve));
    await Promise.all([cancelBestiaryJob(), cancelBestiaryJob()]);
    assert.deepEqual(calls, ["/bestiary/actions/revise", "/bestiary/jobs/revision-17/cancel"]);
    assert.equal(bestiaryProgress().busy, true);
    assert.equal(bestiaryProgress().activity.cancelling, true);
    send("result", cancelled ? { ok: true, cancelled: true, ids: [], changed_count: 0 }
      : { ok: true, ids: ["owl"], changed_count: 1 });
    stream.close();
    await work;
    assert.equal(bestiaryProgress().activity.events.at(-1).stage, cancelled ? "revisionCancelled" : "revisionSaved");
    assert.equal(bestiaryProgress().saved, !cancelled);
    assert.equal(bestiaryProgress().version, version + (cancelled ? 0 : 1));
  }
});

test("publishing refreshes the book while generation runs and cancel waits for the server count", async t => {
  const encoder = new TextEncoder();
  let stream;
  const send = (kind, data) => stream.enqueue(encoder.encode("data: " + JSON.stringify({ kind, data }) + "\n\n"));
  const fetch = t.mock.method(globalThis, "fetch", async path => {
    if (path === "/bestiary/generate/job-id/cancel") return Response.json({ ok: true, active: true });
    return new Response(new ReadableStream({ start(controller) { stream = controller; } }),
      { headers: { "content-type": "text/event-stream" } });
  });
  const version = bestiaryProgress().version;
  const work = runBestiaryAction(report => generateSpecies({ brief: "River", count: 3 }, report), { activity: { subject: "River" } });
  send("progress", { stage: "context", total: 3, job: "job-id" });
  send("progress", { stage: "published", name: "Heron", current: 1, total: 3 });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(bestiaryProgress().busy, true);
  assert.equal(bestiaryProgress().version, version + 1);
  await Promise.all([cancelBestiaryJob(), cancelBestiaryJob()]);
  assert.equal(fetch.mock.callCount(), 2);
  assert.equal(bestiaryProgress().activity.cancelling, true);
  send("result", { ok: true, cancelled: true, creatures: [{ name: "Heron" }] });
  stream.close();
  await work;
  assert.equal(bestiaryProgress().busy, false);
  assert.equal(bestiaryProgress().activity.events.at(-1).stage, "cancelled");
  assert.equal(bestiaryProgress().activity.published, 1);
});
