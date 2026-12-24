import test from "node:test";
import assert from "node:assert/strict";
import { equipChoices, equippedItems, occupiedSlots, slotEntries } from "../src/equipment.js";
import { narrativePlayerSheet } from "../src/narrativeVisibility.js";
import { normalizeCharacterChanges } from "../src/characterChanges.js";

test("the sheet preserves both rings, item details and unslotted older gear", () => {
  const pc = {
    equipment: ["Sun — silver — warm", "Moon — iron", "Quiver"],
    equipment_slots: { ring_2: "SUN", ring_1: "Moon", head: "Ghost", gm_notes: "Secret" },
  };
  const { slots, other } = equippedItems(pc);
  assert.deepEqual(slots.ring_2, { name: "Sun", description: "silver — warm" });
  assert.equal(slots.ring_1.name, "Moon");
  assert.deepEqual(other, [{ name: "Quiver", description: "" }]);
  assert.equal(slots.head, undefined);
  assert.equal(slots.gm_notes, undefined);
  assert.equal(equipChoices(pc, slots, other).find(c => c.name === "Quiver").assign, true);
  assert.deepEqual(equippedItems({equipment: ["Coat"]}).other, [{ name: "Coat", description: "" }]);
});

test("hand and ring replacements preview only the displaced items", () => {
  const dual = { main_hand: "Sword", off_hand: "Shield", ring_1: "Sun", ring_2: "Moon" };
  assert.deepEqual(occupiedSlots(dual, "both_hands"), ["main_hand", "off_hand"]);
  assert.deepEqual(occupiedSlots(dual, "off_hand"), ["off_hand"]);
  assert.deepEqual(occupiedSlots(dual, "ring_2"), ["ring_2"]);
  assert.deepEqual(occupiedSlots({ both_hands: "Bow" }, "main_hand"), ["both_hands"]);
});

test("catalog rules override name hints, raw goods stay in the bag, versatile weapons allow grip changes", () => {
  const pc = {
    inventory: ["North — a bow", "Ore", "Silver ring", "Token of dusk"],
    equipment: ["Staff"],
    equipment_slots: { main_hand: "Staff" },
    goods: [{name:"North",equip_slots:["both_hands"]}, {name:"Ore",equip_slots:[]}],
    equipment_choices: { North:["main_hand"], "Silver ring":["ring_1","ring_2"], Staff:["main_hand","off_hand","both_hands"] },
  };
  const choices = equipChoices(pc, equippedItems(pc).slots);
  assert.deepEqual(choices[0], { name:"North", slots:["both_hands"] });
  assert.deepEqual(choices[1].slots, ["ring_1","ring_2"]);
  assert.equal(choices[2].unknown, true);
  assert.deepEqual(choices[3], { name:"Staff", slots:["off_hand","both_hands"], grip:true });
  assert.ok(!choices.some(choice => choice.name === "Ore"));
});

test("Narrative editing keeps public slots and the timeline does not repeat the equipment list", () => {
  const slots = {main_hand:"Dawn",off_hand:"Dusk"};
  const pc = narrativePlayerSheet({equipment_slots:{...slots,gm_notes:"secret"},equipment:["Dawn","Dusk"]});
  assert.deepEqual(pc.equipment_slots, slots);
  assert.deepEqual(slotEntries({ head: {private: true}, gloved:"X" }), {});
  const change = {field:"equipment_slots",before:{main_hand:"Dawn"},after:slots};
  assert.equal(normalizeCharacterChanges({changes:[change]}).length, 1);
  const changes = normalizeCharacterChanges({changes:[change, {field:"equipment",before:["Dawn"],after:pc.equipment}]});
  assert.deepEqual(changes.map(c => c.added), [["Dusk"]]);
});
