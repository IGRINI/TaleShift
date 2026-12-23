# Recover one campaign map

Use this procedure for a one-off development repair. The world architect can change terrain while keeping the place catalog. Redrawing the illustration leaves all hexes intact.

## Diagnose the mismatch

1. Check the active chat in `GET /chats` and `guest_dialog_state`. Record the pair of `guest_id` and `chat_id`, title, turn count, world, story and character IDs. Watch for namesakes, autosaves and branches.
2. Compare `atlas.map` in `library/worlds/<world_id>/world.json` with `session.world.world_canon.atlas` in `dialog_chats.payload`. Check the seed, dimensions, language, names, coordinates and `place_id` values. Cross-check the IDs in lore, character origins and story starts. Mixed languages alone do not prove that the generator ran twice.
3. For a wrong label, edit the name on the original ID. For missing references, map old IDs to their replacements. Only reset geography, NPCs and memories for a specifically authorized campaign. This also affects quests involving those places or people.

## Prepare a recoverable snapshot

- On Windows, the database is `%APPDATA%\gm-lab\data\gm_lab_dialogs.sqlite3`. Use a consistent SQLite snapshot that includes WAL changes when reading a running instance. Copying the main database file alone can miss recent turns.
- Check `GET /turn/active?chat_id=<id>` and let pending turns and background jobs finish. Record the LAN mode reported by `.\server.cmd status`, close the desktop app and run `.\server.cmd stop`. The process caches loaded campaigns.
- Back up the entire `dialog_chats` row, its `dialog_turn_checkpoints`, its `dialog_chat_search_docs` row and the corresponding `dialog_chat_search_fts` row including `rowid`. Include identifying metadata and SHA-256 checksums of the original and replacement payload text. Use the SQLite Backup API for a whole database snapshot. Keep player data and backups outside the repository.
- Rehearse on a copy. Restore the copy from the archive and compare every affected row with the original.

## Replace geography and preserve the character

1. Use `AtlasGeneration::build` with the world's content locale. Pass the previous atlas to transfer existing places. For an authorized reset, generate a single new catalog, replace generated cities with their canonical counterparts through `WorldAtlas::edited` and call `WorldAtlas::validate`. Appending the old catalog can duplicate settlements. Check all pairwise settlement distances, port coastlines, factions, roads, bridges and scale against lore.
2. Keep the model binding, character, portrait, wallet, equipment, portable goods, personal facts and rank. Verify skills, XP, techniques, reserves, multipliers, clock, turn counter and RNG state. Remove obsolete directions and contracts from documents. Reconcile `economy.items` with inventory.
3. For a clean start, use `WorldCanon::from_scene` with the original lore and time. Assign a vacant land hex by a road, `atlas_origin`, `player_place_id` and a matching `atlas_gateways` entry. Use `visit_tile` for the starting hex, `learn_tile` for the surrounding area and `learn_site` for familiar settlements. Verify a route to town. Set an outdoor road's kind to `road` and its flag to `open_sky`. For a hero who can fly, test takeoff and walking separately.
4. Clear obsolete transitions, travel plans, place contexts, rumors, encounters, canon memory, NPCs, dialogue, commitments, portraits and stale fact readers. Reset dependent quests and operation history. Narrative requires `revision == receipts.len()`. Reset both together when clearing the ledger. Preserve `actors.player`, `practice` and `reserves`.
5. Refresh the premise, scene, GM summary, transcript and generator histories. For a clean reset, rotate provider session identities within the existing connector. To keep chapter numbering, retain short achievement summaries with empty `source_chat_id` values so GM searches cannot retrieve obsolete excerpts. Leave archived chats, shared packages, player notes and the shared embedding cache untouched.
6. Restore the copy with `Session::from_payload`, serialize it and load it again. Compare character stats, reserves, goods, scene and canon. Test `travel_atlas` on the copy only.

## When the owner wants the same map in the library

**View library map** reads the world package. To see the current campaign in full, keep the campaign selected and turn off both fog layers under **Debug**. Synchronize the library when the owner wants the new geography in the world and future launches too.

1. Locate every linked story and character package. Back up these packages and the world, including original manifests and assets. Record versions and checksums. Rehearse in an isolated library root.
2. Copy the exact `world_canon.atlas` object into `world.json → atlas.map`. Running the generator again with the same seed loses manual edits. Synchronize `payload.atlas_generation`, scale and locale. Clear obsolete artwork for the new map while retaining `campaign_art` and assets needed by older chapters.
3. Check `atlas_start_site_id`, `origin_site_id`, exits and names in prose. If the starting village disappeared, match an existing village by faction, geography and buildings. Repair references, bump modified package versions and update their pins. Preserve package IDs and archived save provenance.
4. Launch the copied story with both its embedded protagonist and the library character. Verify the starting place, names and route. Stop the live server, compare the original checksums, then atomically replace each manifest via a temporary file. Restore the complete set on failure.
5. Restart to reload cached packages. Compare the `atlas` field of `GET /worlds/<id>/atlas` and `GET /chats/<id>/atlas?fog=false&dungeon_fog=false`. Reload the browser and verify both map sources.

## Commit, check and roll back

- Under `BEGIN IMMEDIATE`, recheck the active chat, turn, update timestamp and exact original payload. On drift, issue `ROLLBACK` and take a fresh snapshot. Read back the backup before the first write.
- Update exactly one chat, its preview, search document and FTS entry in one transaction. For a clean reset, remove that chat's pre-migration rewind checkpoints. Check for stale search results, changes to other chats and errors from `PRAGMA quick_check(dialog_chats)`. Roll back on any failure.
- After code changes build with `.\setup.cmd -BuildOnly`. Run `.\server.cmd start` with `-Lan` if previously enabled. Verify `.\server.cmd status`, `/sidecar/status`, `/state`, `/chats/<id>/atlas` and `/chats/<id>/atlas/travel?x=<x>&y=<y>`. Compare visible and full maps. Keep old artwork off the new terrain.
- To roll back, stop the app and back up current data first. If the turn or checksum has changed since migration, preserve new progress in a separate branch. Restore the original chat row, checkpoints, search document and FTS row at the same `rowid` in a transaction. Compare the rows against the archive, restart and verify the original scene.
