import test from "node:test";
import assert from "node:assert/strict";
import { tabletTimeline } from "../src/tabletTimeline.js";

const time = { current: { time_of_day: "17:54" }, elapsed_minutes: 8 };
const first = { type: "scene_update", title: "Hall", id: 2 };
const last = { type: "scene_update", scene_id: "office", id: 3 };
const presence = { type: "scene_update", name: "Renna", present: true, id: 4 };

test("portrait history keeps the latest location and presence events intact", () => {
  for (const event of [{ type: "tool", result: time }, { type: "tool_result", payload: time }]) {
    const clock = { ...event, name: "advance_time", id: 1 };
    const messages = [clock, first, last, presence];
    const rows = tabletTimeline(messages, false);
    assert.deepEqual(rows, [{ ...first, previousScene: true, arrival: time }, last, presence]);
    assert.equal(first.previousScene, undefined);
    assert.equal(messages.length, 4);
    assert.equal(tabletTimeline(messages, true)[0], clock);
  }
});

test("portrait history leaves standalone, failed and pending time events visible", () => {
  const clock = { type: "tool", name: "advance_time", id: 1 };
  for (const result of [undefined, { ...time, error: "failed" }, { elapsed_minutes: 2 }]) {
    const event = { ...clock, result };
    assert.equal(tabletTimeline([event, first, last], false)[0], event);
  }
  const done = { ...clock, result: time };
  assert.deepEqual(tabletTimeline([done, first, presence], false), [done, first, presence]);
  assert.equal(tabletTimeline([done, presence, first, last], false)[0], done);
});
