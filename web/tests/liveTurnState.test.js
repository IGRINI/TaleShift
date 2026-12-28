import assert from "node:assert/strict";
import test from "node:test";

import {
  acceptStateSyncEvent,
  applyStateSyncEvent,
  stateSyncSequence,
} from "../src/liveTurnState.js";

function sync(seq, state) {
  return { kind: "state_sync", data: { seq, call_id: `call-${seq}`, state } };
}

test("state_sync applies every supplied public state slice immediately", () => {
  const current = {
    time: { time_of_day: "Утро" },
    playerCharacter: { name: "Ингвар", portrait_url: "/hero.png", portrait_reference_url: "/base-hero.png", hp: { current: 10, max: 10 } },
    scene: { scene_id: "market", location_id: "market", title: "Рынок", image_url: "/market.png" },
    npcs: [{ id: "liza", name: "Лиза", portrait_url: "/liza.png", portrait_reference_url: "/base-liza.png" }],
    entities: { byKey: {} },
    locationGraph: {
      current: "market",
      nodes: [{ id: "market", image_url: "/market.png", scene: { image_url: "/market.png" } }],
      edges: [],
    },
  };
  const event = sync(1, {
    time: { time_of_day: "Полдень" },
    player_character: { name: "Ингвар", hp: { current: 7, max: 10 } },
    scene: { scene_id: "market", location_id: "market", title: "Рынок после драки" },
    npcs: [{ id: "liza", name: "Лиза", condition: "испугана" }],
    entities: { entities: [{ kind: "npc", id: "liza", label: "Лиза" }] },
    location_graph: {
      current: "market",
      nodes: [{ id: "market", scene: { title: "Рынок после драки" } }],
      edges: [{ id: "door", from: "market", to: "tavern" }],
    },
  });

  const next = applyStateSyncEvent(current, event);

  assert.equal(next.time.time_of_day, "Полдень");
  assert.equal(next.playerCharacter.hp.current, 7);
  assert.equal(next.playerCharacter.portrait_url, "/hero.png");
  assert.equal(next.playerCharacter.portrait_reference_url, "/base-hero.png");
  assert.equal(next.scene.title, "Рынок после драки");
  assert.equal(next.scene.image_url, "/market.png");
  assert.equal(next.npcs[0].portrait_url, "/liza.png");
  assert.equal(next.npcs[0].portrait_reference_url, "/base-liza.png");
  assert.equal(next.entities.byKey["npc:liza"].condition, "испугана");
  assert.equal(next.locationGraph.edges[0].id, "door");
  assert.equal(next.locationGraph.nodes[0].image_url, "/market.png");
  assert.equal(next.locationGraph.nodes[0].scene.image_url, "/market.png");
});

test("a new location never inherits the previous location image", () => {
  const current = {
    scene: { scene_id: "market", location_id: "market", image_url: "/market.png" },
  };
  const next = applyStateSyncEvent(
    current,
    sync(2, { scene: { scene_id: "castle", location_id: "castle", title: "Замок" } })
  );
  assert.equal(next.scene.image_url, undefined);
});

test("narrative journal and nearby creatures follow state sync through a change of scene", () => {
  const scene = { location_id: "forest", creatures: [{ id: "hart", name: "Wandering hart" }] };
  const history = [{ id: "exchange_1", outcome: "partial", intent: "Cross the marsh" }];
  const next = applyStateSyncEvent({}, sync(1, { scene, narrative: { history } }));
  assert.deepEqual(next.narrative.history, history);
  assert.equal(next.scene.creatures[0].id, "hart");
  const moved = applyStateSyncEvent(next, sync(2, { scene: { location_id: "town", creatures: [] } }));
  assert.deepEqual(moved.scene.creatures, []);
  assert.equal(moved.narrative, next.narrative);
});

test("missing state_sync fields are not treated as clears", () => {
  const current = { time: { time_of_day: "Утро" }, scene: { title: "Рынок" } };
  const next = applyStateSyncEvent(current, sync(3, { time: { time_of_day: "Вечер" } }));
  assert.equal(next.scene, current.scene);
  assert.equal(next.time.time_of_day, "Вечер");
});

test("quest offers, progress and an empty journal replace the previous projection", () => {
  const offer = { id: "courier", status: "offered" };
  const offered = applyStateSyncEvent({}, sync(1, { quests: [offer] }));
  const travel = applyStateSyncEvent(offered, sync(2, { scene: { location_id: "mill" } }));
  assert.deepEqual(travel.quests, [offer]);

  const active = { ...offer, status: "active", arrived: true };
  const progressed = applyStateSyncEvent(travel, sync(3, { quests: [active] }));
  assert.deepEqual(progressed.quests, [active]);
  assert.deepEqual(applyStateSyncEvent(progressed, sync(4, { quests: [] })).quests, []);
});

test("reputation follows authoritative state updates and survives unrelated tool calls", () => {
  const reputation = { current_state_id: "valley", states: [{ id: "valley", standing: 6, fame: 12 }] };
  const known = applyStateSyncEvent({}, sync(1, { reputation }));
  const waiting = applyStateSyncEvent(known, sync(2, { time: { time_of_day: "Dusk" } }));
  assert.equal(waiting.reputation, reputation);
  assert.equal(applyStateSyncEvent(waiting, sync(3, { reputation: null })).reputation, null);
});

test("political disclosures update independently of reputation and can be cleared", () => {
  const politics = { current_state_id: "isles", governments: [{ name: "Islands" }] };
  const known = applyStateSyncEvent({}, sync(1, { politics }));
  const next = applyStateSyncEvent(known, sync(2, { reputation: { states: [] } }));
  assert.equal(next.politics, politics);
  assert.equal(applyStateSyncEvent(next, sync(3, { politics: null })).politics, null);
});

test("non-sync events and empty syncs are no-ops", () => {
  const current = { scene: { title: "Рынок" } };
  assert.equal(applyStateSyncEvent(current, { kind: "scene_update", data: {} }), current);
  assert.equal(applyStateSyncEvent(current, { kind: "state_sync", data: {} }), current);
});

test("state sync sequence accepts only positive safe integers", () => {
  assert.equal(stateSyncSequence(sync(4, {})), 4);
  assert.equal(stateSyncSequence(sync(0, {})), null);
  assert.equal(stateSyncSequence(sync("bad", {})), null);
  assert.equal(stateSyncSequence({ kind: "scene_update", data: { seq: 1 } }), null);
});

test("state sync sequence deduplicates a replay and can be reset for a retry", () => {
  const seen = new Set();
  const event = sync(5, { scene: { title: "Рынок" } });
  assert.equal(acceptStateSyncEvent(seen, event), true);
  assert.equal(acceptStateSyncEvent(seen, event), false);
  seen.clear();
  assert.equal(acceptStateSyncEvent(seen, event), true);
});

test("an older state sync cannot roll the UI back after a newer sequence", () => {
  const seen = new Set();
  assert.equal(acceptStateSyncEvent(seen, sync(2, {})), true);
  assert.equal(acceptStateSyncEvent(seen, sync(1, {})), false);
  assert.equal(acceptStateSyncEvent(seen, sync(3, {})), true);
});
