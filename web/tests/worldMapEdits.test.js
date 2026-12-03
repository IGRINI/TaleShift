import assert from "node:assert/strict";
import test from "node:test";
import { api } from "../src/api.js";
import { changesMapArt, mapPatch, newSite, paintCells, putSite, reviseMap, siteIssue, startMapDraft, undoMapEdit, withKind } from "../src/worldMapEdits.js";

function openEditor() {
  const city = { place_id: "atlas_city", name: "Port", kind: "city", x: 0, y: 0, buildings: ["forge"], floors: null };
  const tiles = Array.from({ length: 4 }, (_, x) => ({ x, y: 0, biome: "plains" }));
  return startMapDraft({ revision: "base-v1", atlas: { width: 4, height: 1, tiles, sites: [city] } });
}

test("a brush stroke is one undo step; overlapping strokes submit only the final biome of each changed hex", () => {
  let draft = openEditor();
  const cells = [{ x: 1, y: 0 }, { x: 2, y: 0 }, { x: 2, y: 0 }];
  draft = reviseMap(draft, paintCells(draft.atlas, cells, "forest"));
  const before = draft.atlas;
  draft = reviseMap(draft, paintCells(draft.atlas, cells.slice(1), "desert"));
  assert.deepEqual(mapPatch(draft), {
    base_revision: "base-v1", tiles: [{ x: 1, y: 0, biome: "forest" }, { x: 2, y: 0, biome: "desert" }],
    sites: [], removed_sites: [],
  });
  draft = undoMapEdit(draft);
  assert.equal(draft.atlas, before);
  draft = undoMapEdit(draft);
  assert.deepEqual(mapPatch(draft).tiles, []);
  assert.equal(draft.atlas, draft.base);
});

test("moving and renaming a city retains its ID; additions removed before saving yield no edits", () => {
  let draft = openEditor();
  const city = draft.atlas.sites[0];
  const moved = { ...city, name: " West Port  ", x: 2, buildings: ["forge", "", "  Pier"] };
  const dungeon = withKind(newSite({ x: 1, y: 0 }, "Deep Hall"), "dungeon");
  assert.match(dungeon.place_id, /^atlas_[a-f0-9]{32}$/);
  assert.deepEqual(dungeon.buildings, []);
  assert.equal(dungeon.floors, 1);
  draft = reviseMap(draft, putSite(draft.atlas, dungeon));
  draft = reviseMap(draft, putSite(draft.atlas, moved));
  draft = reviseMap(draft, { ...draft.atlas, sites: draft.atlas.sites.filter(site => site.place_id !== dungeon.place_id) });
  assert.deepEqual(mapPatch(draft).sites, [{ ...city, name: "West Port", x: 2, buildings: ["forge", "Pier"] }]);
  assert.deepEqual(mapPatch(draft).removed_sites, []);
  assert.equal(draft.base.sites[0].x, 0);
  draft = reviseMap(draft, { ...draft.atlas, sites: [] });
  assert.deepEqual(mapPatch(draft).removed_sites, [city.place_id]);
  assert.deepEqual(mapPatch(draft).sites, []);
});

test("site metadata is validated according to its kind before save", () => {
  const site = openEditor().atlas.sites[0];
  assert.equal(siteIssue({ ...site, buildings: [] }), "buildingError");
  assert.equal(siteIssue({ ...site, name: "ы".repeat(101) }), "nameError");
  const dungeon = withKind(site, "dungeon");
  assert.equal(siteIssue({ ...dungeon, floors: 0 }), "floorError");
  assert.equal(siteIssue({ ...dungeon, floors: 255 }), "");
  const settlement = withKind(dungeon, "village");
  assert.equal(siteIssue(settlement), "");
  assert.equal(settlement.floors, null);
});

test("ownership-only edits are saved and non-settlements lose their previous owner", () => {
  const draft = openEditor(), city = draft.atlas.sites[0];
  const owned = { ...city, faction_id: "elves" };
  const editor = reviseMap(draft, putSite(draft.atlas, owned));
  assert.deepEqual(mapPatch(editor).sites, [owned]);
  assert.equal(withKind(owned, "village").faction_id, "elves");
  assert.equal(withKind(owned, "temple").faction_id, undefined);
  assert.deepEqual(mapPatch(reviseMap(editor, putSite(editor.atlas, { ...owned, faction_id: null }))).sites, []);
});

test("editing only a description or private notes produces a site patch and supports clearing both", () => {
  const draft = openEditor(), city = draft.atlas.sites[0];
  const written = { ...city, description: "A ferry crosses below the walls.", notes: ["The ferryman keeps a ledger.\nOnly the reeve has a key."] };
  const changed = reviseMap(draft, putSite(draft.atlas, { ...written, notes: [...written.notes, " "] }));
  assert.deepEqual(mapPatch(changed).sites, [written]);
  assert.equal(changesMapArt(draft.base, mapPatch(changed)), false);
  assert.equal(changesMapArt(draft.base, { ...mapPatch(changed), sites: [{ ...written, name: "New Port" }] }), true);
  const reopened = startMapDraft({ revision: "after-write", atlas: putSite(draft.atlas, written) });
  const emptied = { ...written, description: "", notes: [] };
  assert.deepEqual(mapPatch(reviseMap(reopened, putSite(reopened.atlas, emptied))).sites, [emptied]);
  assert.deepEqual(mapPatch(reviseMap(draft, putSite(draft.atlas, emptied))).sites, []);
  assert.equal(siteIssue({ ...written, notes: ["🌊".repeat(1000)] }), "");
  assert.equal(siteIssue({ ...written, notes: ["🌊".repeat(1001)] }), "notesError");
});

test("world edits use an explicit base revision and preserve conflicts for editor recovery", async t => {
  let posted;
  t.mock.method(globalThis, "fetch", async (url, init) => {
    posted = { url, method: init.method, patch: JSON.parse(init.body) };
    return Response.json({ ok: false, error: "map revision changed" }, { status: 409 });
  });
  const patch = mapPatch(openEditor());
  const response = await api.editAtlas("world/id", patch);
  assert.deepEqual(posted, { url: "/worlds/world%2Fid/atlas/edit", method: "POST", patch });
  assert.equal(response.httpStatus, 409);
});
