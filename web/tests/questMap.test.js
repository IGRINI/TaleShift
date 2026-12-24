import test from "node:test";
import assert from "node:assert/strict";
import { questHex, questMarkers } from "../src/questMap.js";
import { atlasGeography } from "../src/worldMapGeography.js";

const here = { x: 0, y: 0 };
const there = { x: 1, y: 0 };
const { tiles } = atlasGeography({ tiles: [here, there] });

test("the journal and map resolve public destinations even without a route", () => {
  const active = { status: "active", arrived: true, map_hex: here };
  const offered = { status: "offered", destination_hex: { ...here } };
  const remote = { status: "active", travel_hex: there };
  assert.deepEqual(questHex(active), here);
  assert.deepEqual(questHex(offered), here);
  assert.deepEqual(questHex(remote), there);
  assert.deepEqual(questMarkers([active, offered, remote], tiles), [
    { hex: here, quests: [active, offered] },
    { hex: there, quests: [remote] },
  ]);
});

test("closing the last quest removes its marker and hidden destinations stay unmarked", () => {
  const closed = ["completed", "failed", "abandoned"].map(status => ({ status, map_hex: here }));
  const unknown = { status: "active", destination: "Outpost" };
  const hidden = { status: "offered", map_hex: { x: 5, y: 7 } };
  assert.equal(questHex(unknown), undefined);
  assert.deepEqual(questMarkers([...closed, unknown, hidden], tiles), []);
});
