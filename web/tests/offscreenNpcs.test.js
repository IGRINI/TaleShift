import test from "node:test";
import assert from "node:assert/strict";
import { offscreenGroups } from "../src/components/offscreenNpcs.js";

const roster = ["present", "far", "local"].map(id => ({ id }));

test("keeps hex order even with identical town names and excludes present or missing NPCs", () => {
  const scene = {
    present_npcs: ["present"],
    npc_hex_groups: [
      { current: true, hex: { x: 2, y: 1 }, settlement: "Town", rows: { local: { status: "likely" }, present: {} } },
      { hex: { x: 3, y: 1 }, settlement: "Town", rows: { far: { status: "known" } } },
      { hex: null, rows: { missing: {} } },
    ],
  };
  const groups = offscreenGroups(scene, roster);
  assert.deepEqual(groups.map(g => g.members.map(m => m.npc.id)), [["local"], ["far"]]);
  assert.equal(groups[0].members[0].row.status, "likely");
  assert.equal(groups[0].current, true);
});

test("legacy scenes without a map retain the plain list of meaningful reports", () => {
  const scene = {
    present_npcs: ["present"],
    npc_whereabouts: { present: { status: "known" }, local: { status: "unknown" }, far: { location_name: "Inn" } },
  };
  const [group] = offscreenGroups(scene, roster);
  assert.equal(group.grouped, false);
  assert.deepEqual(group.members.map(m => m.npc.id), ["far"]);
  assert.deepEqual(offscreenGroups(null, roster), []);
});
