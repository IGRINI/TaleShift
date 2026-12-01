import assert from "node:assert/strict";
import test from "node:test";
import { bestiaryProgress, runBestiaryAction, subscribeBestiary } from "../src/bestiaryActivity.js";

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
