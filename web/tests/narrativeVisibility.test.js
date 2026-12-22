import assert from "node:assert/strict";
import test from "node:test";
import { narrativePlayerSheet, playerCanReadFact } from "../src/narrativeVisibility.js";

test("the player-facing sheet preserves usable traits and omits GM notes, hidden facts and other readers", () => {
  const raw = {
    name: "Wren", background: "Ferryman", origin_site_id: "atlas_ferry", gm_notes: "The keeper is an impostor",
    abilities: { wis: 18 }, skills: { boating: 5 }, specialties: { boating: "Pilot" },
    facts: [
      { key: "wings", text: "Has wings" },
      { key: "river", text: "Can read currents", readers: ["player", "npc_with_a_secret"], gm_notes: "secret" },
      { key: "oath", text: "Carries an oath", readers: ["public", "witness"] },
      { key: "hidden", text: "Private cause", readers: [] },
      { key: "hidden2", text: "Private discovery", readers: ["gm"] },
      { key: "hidden3", text: "A witness's secret", readers: ["witness"] },
    ],
    techniques: [{ name: "Pole vault", school: "Ferry", effect: "Clear an obstacle", private_detail: "secret" }],
  };
  const expected = {
    name: "Wren", background: "Ferryman", origin_site_id: "atlas_ferry", abilities: { wis: 18 }, skills: { boating: 5 }, specialties: { boating: "Pilot" },
    facts: [
      { key: "wings", text: "Has wings" },
      { key: "river", text: "Can read currents", readers: ["player"] },
      { key: "oath", text: "Carries an oath", readers: ["public"] },
    ],
    techniques: [{ name: "Pole vault", school: "Ferry", effect: "Clear an obstacle" }],
  };
  assert.deepEqual(narrativePlayerSheet(raw), expected);
  assert.deepEqual(narrativePlayerSheet(expected), expected);
  assert.equal(raw.facts.length, 6);
  assert.deepEqual(raw.facts[1].readers, ["player", "npc_with_a_secret"]);
});

test("only personal facts default to the owner, and malformed audience values stay private", () => {
  const fact = { key: "nature", text: "Born at sea" };
  assert.equal(playerCanReadFact(fact), false);
  assert.equal(playerCanReadFact(fact, true), true);
  for (const readers of [null, [], "player", ["gm"]]) {
    assert.equal(playerCanReadFact({ ...fact, readers }, true), false);
  }
});

test("editing a typed skill preserves resource effects and fixed technique costs", () => {
  const hero = {
    name: "Reed", skills: { ward: 23 }, skill_types: { ward: "hybrid" },
    facts: [{ key: "gift", text: "Gift", xp_multiplier: 2, mana: { growth_multiplier: 100 }, stamina: { recovery_multiplier: 2 } }],
    techniques: [{ name: "Guard", school: "ward", effect: "Shield", unique: true, spell_power: "minor", exertion: "simple" }],
  };
  assert.deepEqual(narrativePlayerSheet(hero), hero);
});
