import test from "node:test";
import assert from "node:assert/strict";
import { movementLabel, movementOptions, selectedMovement, atlasCommand } from "../src/movement.js";

test("movement defaults to walk and run, falls back when a grant is lost", () => {
  const defaults = movementOptions(null);
  assert.deepEqual(defaults.map(m => m.id), ["walk", "run"]);
  const modes = movementOptions({ movement_modes: [...defaults, { id: "magic" }] });
  assert.equal(selectedMovement(modes, "magic").id, "magic");
  assert.equal(selectedMovement(defaults, "magic").id, "walk");
  assert.equal(movementLabel(() => "", { id: "movement.skis.12", transport: "Лыжи" }), "Лыжи");
});

test("atlas sends one direct trip in the previewed mode including an optional exact landing", () => {
  const t = (key, vars) => vars ? vars.method : key;
  const destination = { x: 2, y: 7 };
  for (const mode of ["walk", "run", "magic"]) {
    const landing = mode === "magic" ? { place_id: "roof" } : null;
    const command = atlasCommand(t, { origin: "yard", destination, mode }, landing);
    assert.ok(command.startsWith("/atlas "));
    const action = JSON.parse(command.slice(7));
    assert.deepEqual(action.destination, destination);
    assert.equal(action.mode, mode);
    assert.equal(action.label, "travel." + mode);
    assert.equal(action.landing_place_id, landing?.place_id);
    assert.equal(action.plan, undefined);
  }
});
