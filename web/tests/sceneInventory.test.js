import assert from "node:assert/strict";
import test from "node:test";
import { sceneInventory } from "../src/sceneInventory.js";

test("separate awards in the same currency add up without modifying the saved inventory", () => {
  const inventory = Object.freeze(["17 медных грошей", "Ключ — от сундука — медный", "8 медных грошей"]);
  assert.deepEqual(sceneInventory(inventory), {
    money: ["25 медных грошей"],
    items: [{ name: "Ключ", description: "от сундука — медный" }],
  });
  assert.deepEqual(sceneInventory(inventory.slice(0, 1)).money, ["17 медных грошей"]);
});

test("wallet entries preserve denominations, number agreement and zero", () => {
  const inventory = ["Кошелёк — 3 медных гроша и 1 золотая монета", "18 медных грошей", "2 золотых монеты", "0 кредитов"];
  assert.deepEqual(sceneInventory(inventory).money, ["21 медный грош", "3 золотые монеты", "0 кредитов"]);
  assert.deepEqual(sceneInventory(["Медные гроши — 11", "2 медных гроша"]).money, ["13 медных грошей"]);
  assert.deepEqual(sceneInventory(["1 gp, 2 sp", "4 GP", "8 silver coins", "1 silver coin"]).money,
    ["5 gp", "2 sp", "9 silver coins"]);
});

test("prices, mixed rewards, unquantified purses and unknown units remain visible as items", () => {
  const inventory = ["Компас — стоит 20 монет", "Кошель монет на подкуп", "2 золотых кольца", "8 gp and a sword", "9 жемчужин"];
  const { items, money } = sceneInventory(inventory);
  assert.deepEqual(money, []);
  assert.equal(items.length, inventory.length);
  assert.equal(items[0].description, "стоит 20 монет");
  assert.deepEqual(sceneInventory([null, {}, " "]), { items: [], money: [] });
  assert.deepEqual(sceneInventory(null), { items: [], money: [] });
});
