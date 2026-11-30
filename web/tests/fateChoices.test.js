import test from "node:test";
import assert from "node:assert/strict";
import { harmSlots, harmChoice, zonePreview, outcomeOptions } from "../src/fateChoices.js";

const pc = { skills: { Physique:5, Will:4 }, consequences:{mild:{label:"Bruised"}}, physical:{used:2,max:4} };
test("Fate distinguishes occupied and track-specific consequence slots",()=>{
  assert.equal(harmSlots(pc,"physical").find((slot)=>slot.id==="mild").occupied,"Bruised");
  assert.ok(harmSlots(pc,"physical").some((slot)=>slot.id==="physical_mild"));
  assert.ok(!harmSlots(pc,"mental").some((slot)=>slot.id==="mental_mild"));
  const check={track:"physical",hit:3};
  assert.ok(harmChoice(check,pc,1,{physical_mild:"Burned palm"}).valid);
  assert.ok(!harmChoice(check,pc,1,{mild:"Other bruise"}).valid);
  assert.ok(!harmChoice(check,pc,0,{physical_mild:"Burned palm"}).valid);
  assert.ok(!harmChoice(check,pc,1,{physical_mild:"Burned palm",severe:"Extra"}).valid);
});
test("Fate previews all targets, including the player, before a zone roll",()=>{
  const conflict={zones:{player:"pier"},sides:{player:"east",ally:"east",enemy:"west"}};
  assert.deepEqual(zonePreview({targets:["player","enemy","ally"]},conflict),{zone:"pier",targets:["player","enemy","ally"],allies:["player","ally"]});
});
test("server outcome list preserves the defender's reveal choice",()=>{
  assert.deepEqual(outcomeOptions({action:"create_advantage",shifts:-1,conclude_choices:["default","reveal"]}),["default","reveal"]);
});
