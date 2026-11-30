import assert from "node:assert/strict";
import test from "node:test";
import { factText, fateConcept, fateHeroReady, fateSkillRows, fateStorySeed, fateWorldReady, updateFateSkill } from "../src/fateStudio.js";

test("a Fate world needs a title and authored lore, with optional survey fields", () => {
  const world = { title: "Harbor", publicPremise: "The tide has stopped." };
  assert.equal(fateWorldReady(world, false), true);
  assert.equal(fateWorldReady({ title: "Harbor" }, false), false);
  assert.equal(fateWorldReady({ worldLore: { name: "Harbor" } }, true), true);
  assert.equal(fateWorldReady({ publicPremise: "The tide has stopped." }, false), false);
});

test("editing imported Fate skills uses the existing key and repairs conflicting casing", () => {
  const ratings = { athletics: 1, Sailing: 1 };
  const rows = fateSkillRows(ratings);
  assert.deepEqual(rows.filter((r) => r.name === "Athletics"), [{ name: "Athletics", key: "athletics" }]);
  assert.ok(rows.some((r) => r.key === "Sailing"));
  const sheet = { name: "Mara", aspects: [{ name: "Courier" }], skills: ratings };
  assert.equal(fateHeroReady(sheet), true);
  assert.equal(fateHeroReady({ ...sheet, skills: { athletics: 3 } }), false);
  assert.equal(fateHeroReady({ ...sheet, aspects: [{ name: " " }] }), false);
  assert.deepEqual(updateFateSkill({ athletics: 1, Athletics: 2, Sailing: 1 }, "Athletics", 2),
    { Athletics: 2, Sailing: 1 });
  assert.equal(fateConcept(["Courier"]), "Courier");
  assert.equal(fateConcept(["Dock hand", { kind: "concept", name: "Pilot" }]), "Pilot");
});

test("story save preserves audience, clears removed public facts and keeps sibling Fate seeds", () => {
  const fate = {
    facts: [{ subject: "well", key: "biome", text: "Blue mist", readers: ["gm"] }],
    npcs: { keeper: { aspects: ["Witness"] } },
    techniques: [{ name: "Tidal ward" }],
  };
  const draft = { description: "", story_brief: " Signal ", public_intro: " Noon ", hidden_truth: "", public_facts: [], fate };
  const seed = fateStorySeed({ title: "Harbor" }, draft);
  assert.deepEqual(seed, { title: "Harbor", ...draft, story_brief: "Signal", public_intro: "Noon" });
  assert.equal("player_character" in seed, false);
  assert.equal(factText("An empty pier"), "An empty pier");
  assert.equal(factText({ id: "p", text: "A silent bell" }), "A silent bell");
});
