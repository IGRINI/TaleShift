import assert from "node:assert/strict";
import test from "node:test";
import { initialSort, registryRows, registryTypes } from "../src/bestiaryRegistry.js";

const rows = [
  { name: "Волк", creature_type: "beast", strength: 4, aggression: 3 },
  { name: "Скат 10", creature_type: "reef_fish", strength: 2, aggression: 0 },
  { name: "Дракон", creature_type: "dragon", strength: 10, aggression: 3 },
  { name: "Скат 2", creature_type: "reef_fish", strength: 2, aggression: 1 },
  { name: "Дух", strength: 1 },
];

function names(type, sort) {
  return registryRows(rows, type, sort, "ru", (row, key) => row[key]).map(row => row.name);
}

test("the registry sorts by descending strength with natural name ties, leaving feed order intact", () => {
  const before = rows.slice();
  assert.deepEqual(names("", initialSort), ["Дракон", "Волк", "Скат 2", "Скат 10", "Дух"]);
  assert.deepEqual(rows, before);
});

test("type counts include custom species types and all species includes unclassified rows", () => {
  assert.deepEqual(registryTypes(rows), [["reef_fish", 2], ["beast", 1], ["dragon", 1]]);
  assert.deepEqual(names("reef_fish", { key: "name", descending: true }), ["Скат 10", "Скат 2"]);
  assert.deepEqual(names("ooze", initialSort), []);
});

test("zero aggression is a value and missing values stay last in both directions", () => {
  assert.deepEqual(names("", { key: "aggression", descending: false }), ["Скат 10", "Скат 2", "Волк", "Дракон", "Дух"]);
  assert.deepEqual(names("", { key: "aggression", descending: true }), ["Волк", "Дракон", "Скат 2", "Скат 10", "Дух"]);
});
