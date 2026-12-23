import test from "node:test";
import assert from "node:assert/strict";
import { buildLibraryCatalog, characterPortraitUrl, worldCoverUrl } from "../src/libraryCatalog.js";
import { portraitPreview } from "../src/portraitPreview.js";

const island = { id: "north" };
const colony = { id: "orbit" };
const bell = { id: "bell", world_ref: island, kind: "authored" };
const embedded = { id: "crossing", kind: "authored" };
const courier = { id: "lea", world_ref: island, story_ref: bell };

test("portrait previews retain package revisions and only target local image routes", () => {
  const packageUrl = "/character-assets/lea/portrait.jpg?v=2";
  assert.equal(portraitPreview(packageUrl), packageUrl + "&portrait=1");
  assert.equal(portraitPreview("/image-files/abc/1.png"), "/image-files/abc/1.png?portrait=1");
  for (const other of ["", "/world-assets/north/map.png", "https://example.org/a.jpg", "blob:test"]) {
    assert.equal(portraitPreview(other), other);
  }
});

test("world groups preserve order and count each hero once, including story-only references", () => {
  const keeper = { id: "ivar", story_ref: bell };
  const pilot = { id: "pilot", world_ref: island };
  const generated = { id: "voyage", kind: "procedural", world_ref: island };
  const heroes = [keeper, pilot, courier];
  const index = buildLibraryCatalog([colony, island], [generated, bell, { id: "procedural" }], heroes);
  assert.deepEqual(index.worlds.map(group => group.world), [colony, island]);
  assert.deepEqual(index.worlds[0], { world: colony, stories: [], characters: [] });
  assert.deepEqual(index.byWorld.get("north").stories, [generated, bell]);
  assert.deepEqual(index.byWorld.get("north").characters, heroes);
  assert.deepEqual(index.byStory.get("bell"), [keeper, courier]);
  assert.deepEqual(index.classics.stories, []);
});

test("embedded adventures keep their heroes separate from unbound characters", () => {
  const guide = { id: "guide", story_ref: embedded };
  const traveler = { id: "traveler" };
  const index = buildLibraryCatalog([], [embedded], [traveler, guide]);
  assert.deepEqual(index.classics, { stories: [embedded], characters: [guide] });
  assert.deepEqual(index.byStory.get("crossing"), [guide]);
  assert.deepEqual(index.loose.characters, [traveler]);
  assert.deepEqual(index.lost.characters, []);
});

test("a missing story falls back to the hero's world, a missing world keeps packages discoverable", () => {
  const missingStory = buildLibraryCatalog([island], [], [courier]);
  assert.deepEqual(missingStory.byWorld.get("north").characters, [courier]);
  assert.deepEqual(missingStory.lost.characters, []);
  const missingWorld = buildLibraryCatalog([], [bell], [courier]);
  assert.deepEqual(missingWorld.lost, { stories: [bell], characters: [courier] });
  assert.deepEqual(missingWorld.loose.characters, []);
  assert.deepEqual(missingWorld.classics.stories, []);
  assert.deepEqual(buildLibraryCatalog([], [], [courier]).lost.characters, [courier]);
});

test("the selected story determines the world as it does in the game wizard", () => {
  const imported = { ...courier, world_ref: colony };
  const index = buildLibraryCatalog([island, colony], [bell], [imported]);
  assert.deepEqual(index.byWorld.get("north").characters, [imported]);
  assert.deepEqual(index.byWorld.get("orbit").characters, []);
});

test("cover links resolve both world list formats and refresh when the package changes", () => {
  const cover = "/world-assets/north/world_image.webp";
  const world = { ...island, world_lore: { world_image_url: cover } };
  assert.equal(worldCoverUrl(world), cover);
  assert.equal(worldCoverUrl({ ...world, updated_at: "12:45" }), cover + "?v=12%3A45");
  assert.equal(worldCoverUrl({ ...island, world_lore: { world_image_url: "assets/world_image.webp" } }), cover);
});

test("a missing or non-package cover falls back without requesting an external asset", () => {
  assert.equal(worldCoverUrl(island), "");
  for (const url of ["https://example.org/a.jpg", "//example.org/i.png", "/world-assets/orbit/a.jpg",
    "assets/../f.png", "assets/file.svg", "assets/%2f.png", "/world-assets/north/a.png?x=1", null]) {
    assert.equal(worldCoverUrl({ ...island, world_lore: { world_image_url: url } }), "");
  }
});

test("a hero can only display a portrait from their own package", () => {
  const portrait = portrait_url => characterPortraitUrl({ ...courier, payload: { player_character: { portrait_url } } });
  assert.equal(portrait("assets/portrait.jpg"), "/character-assets/lea/portrait.jpg");
  assert.equal(portrait("/character-assets/lea/portrait.jpg"), "/character-assets/lea/portrait.jpg");
  assert.equal(portrait("/character-assets/ivar/portrait.jpg"), "");
  assert.equal(portrait("/world-assets/lea/portrait.jpg"), "");
  assert.equal(characterPortraitUrl(courier), "");
});
