use gml_config::Config;
use gml_mock::MockClient;
use gml_persistence::bestiary::portraits::{NextPortrait, PortraitOutcome};
use gml_persistence::{bestiary::BestiaryError, DialogStore};
use gml_world::bestiary::{
    starter_pack, BestiaryCollection, BestiaryPack, BestiaryQuery, CreatureSize, CreatureTemplate,
    DEFAULT_COLLECTION_ID,
};
use rusqlite::Connection;
use std::{path::Path, sync::Arc};

const PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==";

fn store(dir: &Path) -> DialogStore {
    DialogStore::new(
        dir.join("db.sqlite").to_string_lossy(),
        Arc::new(|| Arc::new(MockClient::new())),
        Arc::new(Config::from_env()),
    )
    .unwrap()
}

fn book(id: &str, style: &str) -> BestiaryCollection {
    BestiaryCollection {
        id: id.into(),
        name: format!("Book {id}"),
        description: "Field sightings".into(),
        style_override: style.into(),
    }
}

#[test]
fn imported_creature_types_join_the_standard_catalog_and_can_be_reused() {
    let tmp = tempfile::tempdir().unwrap();
    let db = store(tmp.path());
    let mut creature = new_card("glass_moth");
    creature.creature_type = Some("living_crystal".into());
    let pack = BestiaryPack::new(vec![creature.clone()]);
    db.import_bestiary(Some("caves"), &pack).unwrap();
    let types = db.bestiary_creature_types().unwrap();
    assert_eq!(types.len(), 15);
    assert!(types.iter().any(|key| key == "undead"));
    assert!(types.iter().any(|key| key == "living_crystal"));
    let query = BestiaryQuery {
        creature_type: creature.creature_type.clone(),
        world_id: Some("caves".into()),
        ..Default::default()
    };
    assert_eq!(db.export_bestiary(&query, None).unwrap(), pack);
    let elsewhere = BestiaryQuery {
        world_id: Some("desert".into()),
        ..query
    };
    assert!(db.bestiary_page(&elsewhere).unwrap().0.is_empty());
}

#[test]
fn automatic_portraits_recover_after_restart_without_replacing_manual_work() {
    let tmp = tempfile::tempdir().unwrap();
    let first = store(tmp.path());
    first
        .create_bestiary_collection(&book("ink", "ink"))
        .unwrap();
    let mut moth = new_card("ink_moth");
    moth.name = "Ink moth".into();
    first
        .store_new_bestiary_members(
            "ink",
            None,
            1,
            std::slice::from_ref(&moth),
            Some(&[]),
            Some(first.default_binding()),
        )
        .unwrap();
    let NextPortrait::Draw(original) = first.next_bestiary_portrait().unwrap() else {
        panic!("missing job")
    };
    assert_eq!(&original.binding, first.default_binding());
    drop(first);
    let next = store(tmp.path());
    assert!(matches!(
        next.next_bestiary_portrait().unwrap(),
        NextPortrait::Wait(_)
    ));
    Connection::open(next.db_path())
        .unwrap()
        .execute("UPDATE bestiary_portrait_jobs SET available_at=0", [])
        .unwrap();
    let NextPortrait::Draw(recovered) = next.next_bestiary_portrait().unwrap() else {
        panic!("job was lost")
    };
    assert!(!next.renew_bestiary_portrait(&original).unwrap());
    next.finish_bestiary_portrait(&original, PortraitOutcome::Drawn(PIXEL), false)
        .unwrap();
    next.set_bestiary_member_prompt("ink", "ink_moth", "A moth in the rain.")
        .unwrap();
    next.finish_bestiary_portrait(&recovered, PortraitOutcome::Drawn(PIXEL), false)
        .unwrap();
    assert!(next
        .bestiary_member("ink", "ink_moth")
        .unwrap()
        .image
        .is_empty());
    let NextPortrait::Draw(revised) = next.next_bestiary_portrait().unwrap() else {
        panic!("stale prompt should be redrawn")
    };
    assert_eq!(revised.brief.description, "A moth in the rain.");
    let manual = "data:image/png;base64,iVBORw0KGgoC";
    next.set_bestiary_member_image("ink", "ink_moth", manual)
        .unwrap();
    next.finish_bestiary_portrait(&revised, PortraitOutcome::Drawn(PIXEL), false)
        .unwrap();
    assert_eq!(
        next.bestiary_member("ink", "ink_moth").unwrap().image,
        manual
    );
    assert!(next
        .bestiary_creature(None, "ink_moth")
        .unwrap()
        .unwrap()
        .image
        .is_empty());
    assert!(matches!(
        next.next_bestiary_portrait().unwrap(),
        NextPortrait::Idle
    ));
}

#[test]
fn only_successful_new_ai_publications_queue_each_species_once() {
    let tmp = tempfile::tempdir().unwrap();
    let db = store(tmp.path());
    let manual = BestiaryPack::new(vec![new_card("manual")]);
    db.import_bestiary(None, &manual).unwrap();
    db.publish_bestiary(None, &manual, Some(db.default_binding()))
        .unwrap();
    let disabled = BestiaryPack::new(vec![new_card("disabled")]);
    db.publish_bestiary(None, &disabled, None).unwrap();
    let mut conflict = new_card("manual");
    conflict.name = "Different template".into();
    let bad = BestiaryPack::new(vec![new_card("partial"), conflict]);
    assert!(db
        .publish_bestiary(None, &bad, Some(db.default_binding()))
        .is_err());
    assert!(db.bestiary_creature(None, "partial").unwrap().is_none());
    assert!(matches!(
        db.next_bestiary_portrait().unwrap(),
        NextPortrait::Idle
    ));
    let pack = BestiaryPack::new(vec![new_card("night_fly"), new_card("day_fly")]);
    for _ in 0..2 {
        db.publish_bestiary(Some("garden"), &pack, Some(db.default_binding()))
            .unwrap();
    }
    let NextPortrait::Draw(failing) = db.next_bestiary_portrait().unwrap() else {
        panic!("missing first job")
    };
    db.finish_bestiary_portrait(
        &failing,
        PortraitOutcome::Failed { retryable: false },
        false,
    )
    .unwrap();
    let NextPortrait::Draw(working) = db.next_bestiary_portrait().unwrap() else {
        panic!("missing other job")
    };
    assert_ne!(failing.species, working.species);
    db.finish_bestiary_portrait(&working, PortraitOutcome::Drawn(PIXEL), false)
        .unwrap();
    assert!(matches!(
        db.next_bestiary_portrait().unwrap(),
        NextPortrait::Idle
    ));
    let (_, _, statuses) = db
        .bestiary_display_page(&BestiaryQuery {
            world_id: Some("garden".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        statuses.get(&failing.species).map(String::as_str),
        Some("failed")
    );
    assert_eq!(
        db.bestiary_creature(Some("garden"), &working.species)
            .unwrap()
            .unwrap()
            .image,
        PIXEL
    );
}

fn cards(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn new_card(id: &str) -> CreatureTemplate {
    let mut entry = starter_pack().creatures.remove(0);
    entry.id = id.into();
    entry.image.clear();
    entry
}

#[test]
fn legacy_sizes_migrate_once_and_omissions_preserve_the_authors_current_size() {
    let tmp = tempfile::tempdir().unwrap();
    let db = store(tmp.path());
    let card = new_card("glass_moth");
    db.import_bestiary(Some("garden"), &BestiaryPack::new(vec![card.clone()]))
        .unwrap();
    let raw = Connection::open(db.db_path()).unwrap();
    raw.execute(
        "DELETE FROM bestiary_migrations WHERE name='creature_sizes_v1'",
        [],
    )
    .unwrap();
    raw.execute("UPDATE bestiary_creatures SET payload=json_remove(payload,'$.size') WHERE id IN ('glass_moth','dragon','signal_raven')", []).unwrap();
    drop(raw);
    let db = store(tmp.path());
    assert_eq!(
        db.bestiary_image_context(None, None, "dragon").unwrap().2,
        CreatureSize::Huge
    );
    assert_eq!(
        db.bestiary_image_context(None, Some("garden"), "signal_raven")
            .unwrap()
            .2,
        CreatureSize::Tiny
    );
    assert_eq!(
        db.bestiary_image_context(None, Some("garden"), "glass_moth")
            .unwrap()
            .2,
        CreatureSize::Medium
    );
    assert!(db
        .bestiary_image_context(None, Some("other"), "glass_moth")
        .is_err());
    assert!(db
        .bestiary_image_context(Some("other"), None, "dragon")
        .is_err());
    let mut legacy_json = serde_json::to_value(&card).unwrap();
    legacy_json.as_object_mut().unwrap().shift_remove("size");
    let mut legacy: CreatureTemplate = serde_json::from_value(legacy_json).unwrap();
    let mut tiny = card.clone();
    tiny.size = CreatureSize::Tiny;
    db.update_bestiary_member("default", &tiny).unwrap();
    db.import_bestiary(Some("greenhouse"), &BestiaryPack::new(vec![legacy.clone()]))
        .unwrap();
    let expected = legacy.clone();
    legacy.name = "Moon glass moth".into();
    db.update_bestiary_member_if_current("default", &legacy, Some(&expected))
        .unwrap();
    let db = store(tmp.path());
    assert_eq!(
        db.bestiary_image_context(Some("default"), None, "glass_moth")
            .unwrap()
            .2,
        CreatureSize::Tiny
    );
    assert_eq!(
        db.bestiary_member("default", "glass_moth").unwrap().name,
        legacy.name
    );
    let filter = BestiaryQuery {
        world_id: Some("greenhouse".into()),
        size: Some(CreatureSize::Tiny),
        ..Default::default()
    };
    let exported = db.export_bestiary(&filter, None).unwrap();
    assert!(exported.creatures.iter().any(|c| c.id == "glass_moth"));
    assert!(exported
        .creatures
        .iter()
        .all(|c| c.size == CreatureSize::Tiny));
    let mut conflicting = db.bestiary_member("default", "glass_moth").unwrap();
    conflicting.size = CreatureSize::Large;
    assert!(matches!(
        db.import_bestiary(None, &BestiaryPack::new(vec![conflicting])),
        Err(BestiaryError::Conflict(_))
    ));
}

#[test]
fn illustrated_books_upgrade_with_empty_prompts_then_roundtrip_their_own_direction() {
    let temp = tempfile::tempdir().unwrap();
    let original = store(temp.path());
    original
        .create_bestiary_collection(&book("mire", "red ink"))
        .unwrap();
    original
        .add_bestiary_members("mire", &cards(&["deer"]))
        .unwrap();
    original
        .set_bestiary_member_image("mire", "deer", PIXEL)
        .unwrap();
    let raw = Connection::open(original.db_path()).unwrap();
    raw.execute("ALTER TABLE bestiary_members DROP COLUMN image_prompt", [])
        .unwrap();
    drop(raw);
    let db = store(temp.path());
    assert_eq!(
        db.bestiary_member_image_settings("mire", "deer").unwrap(),
        ("red ink".into(), "".into())
    );
    assert_eq!(db.bestiary_member("mire", "deer").unwrap().image, PIXEL);
    db.set_bestiary_member_prompt("mire", "deer", "  White antlers above the reeds.  ")
        .unwrap();
    let card = db.bestiary_member("mire", "deer").unwrap();
    let mut stale = card.clone();
    stale.name = "Former name".into();
    assert!(matches!(
        db.update_bestiary_member_if_current_with_prompt(
            "mire",
            &card,
            Some(&stale),
            Some("Discarded edit")
        ),
        Err(BestiaryError::Conflict(_))
    ));
    assert!(db
        .set_bestiary_member_prompt("mire", "deer", &"x".repeat(4001))
        .is_err());
    assert!(db
        .bestiary_member_image_settings("default", "deer")
        .unwrap()
        .1
        .is_empty());
    db.create_bestiary_collection(&book("copy", "")).unwrap();
    db.copy_bestiary_members("mire", "copy", &cards(&["deer"]))
        .unwrap();
    let mut pack = db.export_bestiary_collection("mire").unwrap();
    let prompt = "White antlers above the reeds.";
    assert_eq!(pack.image_prompts["deer"], prompt);
    assert_eq!(
        db.bestiary_member_image_settings("copy", "deer").unwrap().1,
        prompt
    );
    pack.collection.id = "restored".into();
    db.restore_bestiary_collection_pack(&pack).unwrap();
    db.set_bestiary_member_prompt("copy", "deer", "local")
        .unwrap();
    db.import_bestiary_collection_pack("copy", &pack).unwrap();
    assert_eq!(
        db.bestiary_member_prompts("copy", &cards(&["deer", "dragon"]))
            .unwrap()["deer"],
        prompt
    );
    let mut old_json = serde_json::to_value(&pack).unwrap();
    old_json.as_object_mut().unwrap().remove("image_prompts");
    let legacy = serde_json::from_value(old_json).unwrap();
    db.import_bestiary_collection_pack("copy", &legacy).unwrap();
    assert_eq!(
        db.bestiary_member_image_settings("copy", "deer").unwrap().1,
        prompt
    );
    pack.image_prompts
        .insert("bad_ref".into(), "outside".into());
    assert!(db.import_bestiary_collection_pack("copy", &pack).is_err());
    let reopened = store(temp.path());
    assert_eq!(
        reopened
            .bestiary_member_image_settings("restored", "deer")
            .unwrap(),
        ("red ink".into(), prompt.into())
    );
    assert_eq!(
        reopened.bestiary_member("restored", "deer").unwrap().image,
        PIXEL
    );
}

#[test]
fn generated_members_require_exact_new_species_and_rollback_on_identity_or_concept_collision() {
    let temp = tempfile::tempdir().unwrap();
    let a = store(temp.path());
    let b = store(temp.path());
    a.create_bestiary_collection(&book("mire", "")).unwrap();
    a.create_bestiary_collection(&book("trees", "")).unwrap();
    let new = |id: &str, name: &str, description: &str| {
        let mut card = new_card(id);
        card.name = name.into();
        card.description = description.into();
        card
    };
    let first = new(
        "copper_stag",
        "Copper Stag",
        "Broad golden antlers diffuse lightning into glowing mushrooms.",
    );
    let bat = new(
        "cave_bat",
        "Linen Bat",
        "Flocked white wings, paper-thin skin, sleeps inside pitchers.",
    );
    let rejected = new(
        "grassbird",
        "Glass Finch",
        "Hollow glass bones resonate in a windstorm.",
    );
    assert!(a.bestiary_generation_roster("mire").unwrap().is_empty());
    assert!(a
        .insert_generated_bestiary_members("mire", None, 2, std::slice::from_ref(&first))
        .is_err());
    a.insert_generated_bestiary_members("mire", None, 1, std::slice::from_ref(&first))
        .unwrap();
    let roster = a.bestiary_generation_roster("mire").unwrap();
    assert_eq!(roster.len(), 1);
    assert_eq!(roster[0].name, "Copper Stag");
    assert!(!roster[0].behavior.is_empty());
    assert!(matches!(
        b.insert_reviewed_bestiary_members("mire", None, 1, std::slice::from_ref(&bat), &[]),
        Err(BestiaryError::Conflict(_))
    ));
    assert!(b
        .insert_generated_bestiary_members("mire", None, 2, &[rejected.clone(), first.clone()])
        .is_err());
    let same_name = new(
        "other_id",
        "  COPPER-STAG  ",
        "Seamless black fur and fangs.",
    );
    assert!(b
        .insert_generated_bestiary_members("trees", None, 1, &[same_name])
        .is_err());
    let duplicate = new("mire_hart", "Mire Hart", &first.description);
    assert!(b
        .insert_generated_bestiary_members("mire", None, 2, &[rejected.clone(), duplicate.clone()])
        .is_err());
    assert!(b.bestiary_creature(None, "grassbird").unwrap().is_none());
    let internal = new("kit", "Linen Mat", &bat.description);
    assert!(b
        .insert_generated_bestiary_members("mire", None, 2, &[bat.clone(), internal])
        .is_err());
    b.insert_reviewed_bestiary_members("mire", Some("wetland"), 2, &[bat, rejected], &roster)
        .unwrap();
    assert_eq!(b.bestiary_generation_roster("mire").unwrap().len(), 3);
    assert!(b
        .bestiary_creature(Some("other"), "grassbird")
        .unwrap()
        .is_none());
    b.import_bestiary_members("mire", &[duplicate]).unwrap();
    assert_eq!(a.bestiary_generation_roster("mire").unwrap().len(), 4);
}

#[test]
fn upgrades_existing_private_and_global_species_once_without_altering_world_availability() {
    let temp = tempfile::tempdir().unwrap();
    let first = store(temp.path());
    let card = new_card("private_stag");
    first
        .import_bestiary(Some("east"), &BestiaryPack::new(vec![card.clone()]))
        .unwrap();
    let raw = Connection::open(first.db_path()).unwrap();
    raw.execute_batch("DROP TABLE bestiary_members; DROP TABLE bestiary_collections; DROP TABLE bestiary_scope_art;
        DELETE FROM bestiary_migrations WHERE name='collections_v1';").unwrap();
    drop(raw);
    let migrated = store(temp.path());
    assert_eq!(migrated.bestiary_member("default", &card.id).unwrap(), card);
    assert!(migrated.bestiary_member("default", "dragon").is_ok());
    assert!(migrated
        .bestiary_creature(Some("west"), &card.id)
        .unwrap()
        .is_none());
    migrated
        .remove_bestiary_members("default", &cards(&["private_stag", "deer"]))
        .unwrap();
    let reopened = store(temp.path());
    assert!(reopened.bestiary_member("default", "deer").is_err());
    reopened
        .import_bestiary(Some("east"), &BestiaryPack::new(vec![card]))
        .unwrap();
    assert!(reopened.bestiary_member("default", "private_stag").is_err());
    reopened
        .import_bestiary(Some("west"), &BestiaryPack::new(vec![new_card("grey_bat")]))
        .unwrap();
    assert!(reopened.bestiary_member("default", "grey_bat").is_ok());
    assert!(reopened
        .bestiary_creature(Some("east"), "private_stag")
        .unwrap()
        .is_some());
}

#[test]
fn books_share_species_but_own_their_style_and_art_and_world_receives_the_chosen_copy() {
    let temp = tempfile::tempdir().unwrap();
    let db = store(temp.path());
    let a = book("isles", "ink");
    let b = book("peaks", "pastel");
    db.create_bestiary_collection(&a).unwrap();
    db.create_bestiary_collection(&b).unwrap();
    let selection = cards(&["deer"]);
    db.add_bestiary_members(&a.id, &selection).unwrap();
    db.add_bestiary_members(&b.id, &selection).unwrap();
    let canonical = db.bestiary_member("default", "deer").unwrap();
    assert!(!canonical.image.is_empty());
    db.set_bestiary_member_image(&a.id, "deer", PIXEL).unwrap();
    assert_eq!(db.bestiary_member_style(&a.id, "deer").unwrap(), "ink");
    assert!(db.bestiary_member_style(&a.id, "dragon").is_err());
    db.copy_bestiary_members(&a.id, &b.id, &selection).unwrap();
    assert_eq!(
        db.bestiary_member(&b.id, "deer").unwrap().image,
        canonical.image
    );
    db.remove_bestiary_members(&b.id, &selection).unwrap();
    db.copy_bestiary_members(&a.id, &b.id, &selection).unwrap();
    assert_eq!(db.bestiary_member(&b.id, "deer").unwrap().image, PIXEL);
    db.set_bestiary_member_image(&b.id, "deer", "").unwrap();
    let scoped = BestiaryQuery {
        collection_id: Some(b.id.clone()),
        ..Default::default()
    };
    assert!(!db.bestiary_page(&scoped).unwrap().0[0].1);
    assert_eq!(
        db.bestiary_member("default", "deer").unwrap().image,
        canonical.image
    );
    let mut edit = canonical.clone();
    edit.name = "Silver elk".into();
    edit.biomes = vec!["tundra".into()];
    db.update_bestiary_member(&a.id, &edit).unwrap();
    let query = BestiaryQuery {
        collection_id: Some(a.id.clone()),
        biome: Some("TUNDRA".into()),
        q: Some("Silver".into()),
        ..Default::default()
    };
    assert_eq!(db.bestiary_page(&query).unwrap().0[0].0.name, "Silver elk");
    assert_eq!(
        db.bestiary_member(&b.id, "deer").unwrap().name,
        "Silver elk"
    );
    db.assign_bestiary_members(&a.id, "west", &selection)
        .unwrap();
    assert_eq!(
        db.bestiary_creature(Some("west"), "deer")
            .unwrap()
            .unwrap()
            .image,
        PIXEL
    );
    assert_eq!(
        db.bestiary_creature(Some("east"), "deer")
            .unwrap()
            .unwrap()
            .image,
        canonical.image
    );
    let port = db.assigned_bestiary("west", 1024 * 1024).unwrap();
    db.replace_world_bestiary_with("restored", &port, || Ok::<(), BestiaryError>(()))
        .unwrap();
    assert_eq!(
        db.bestiary_creature(Some("restored"), "deer")
            .unwrap()
            .unwrap()
            .image,
        PIXEL
    );
    let pack = db.export_bestiary_collection(&a.id).unwrap();
    pack.validate().unwrap();
    assert_eq!(pack.collection, a);
    assert_eq!(pack.creatures[0].image, PIXEL);
    let mut imported = pack.collection.clone();
    imported.id = "backup".into();
    db.restore_bestiary_collection(&imported, &pack.creatures)
        .unwrap();
    db.delete_bestiary_collection(&a.id).unwrap();
    assert!(db.bestiary_member(&a.id, "deer").is_err());
    assert_eq!(
        db.bestiary_member(&imported.id, "deer").unwrap(),
        pack.creatures[0]
    );
    assert_eq!(
        db.bestiary_creature(Some("west"), "deer")
            .unwrap()
            .unwrap()
            .image,
        PIXEL
    );
    assert!(db
        .delete_bestiary_collection(DEFAULT_COLLECTION_ID)
        .is_err());
    db.set_world_bestiary_image("east", "deer", "").unwrap();
    assert!(db.assigned_bestiary("east", 1024 * 1024).unwrap()[0]
        .image
        .is_empty());
    assert_eq!(
        db.bestiary_member("default", "deer").unwrap().image,
        canonical.image
    );
}

#[test]
fn two_editors_share_one_metadata_revision_while_each_portrait_can_change() {
    let temp = tempfile::tempdir().unwrap();
    let one = store(temp.path());
    let two = store(temp.path());
    let second_book = book("woodland", "ink");
    one.create_bestiary_collection(&second_book).unwrap();
    one.add_bestiary_members(&second_book.id, &cards(&["deer"]))
        .unwrap();
    let first_read = one.bestiary_member("default", "deer").unwrap();
    let second_read = two.bestiary_member(&second_book.id, "deer").unwrap();
    two.set_bestiary_member_image(&second_book.id, "deer", PIXEL)
        .unwrap();
    one.set_bestiary_member_image("default", "deer", "")
        .unwrap();

    let mut notes = first_read.clone();
    notes.description.push_str(" A distinct winter coat.");
    one.update_bestiary_member_if_current("default", &notes, Some(&first_read))
        .unwrap();
    let mut stale = second_read.clone();
    stale.aggression = 4;
    assert!(matches!(
        two.update_bestiary_member_if_current(&second_book.id, &stale, Some(&second_read)),
        Err(BestiaryError::Conflict(id)) if id == "deer"
    ));
    let refreshed = two.bestiary_member(&second_book.id, "deer").unwrap();
    assert_eq!(refreshed.description, notes.description);
    assert_eq!(refreshed.aggression, first_read.aggression);
    assert_eq!(refreshed.image, PIXEL);
    let mut merged = refreshed.clone();
    merged.aggression = 4;
    two.update_bestiary_member_if_current(&second_book.id, &merged, Some(&refreshed))
        .unwrap();
    let current = one.bestiary_member("default", "deer").unwrap();
    assert_eq!(current.aggression, 4);
    assert_eq!(current.description, notes.description);
    assert!(current.image.is_empty());
}

#[test]
fn removing_builtin_capabilities_survives_startup_and_an_encounter_reload() {
    use gml_world::{encounters::CreatureInstance, World};
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let db = store(temp.path());
    let mut dragon = db.bestiary_member("default", "dragon").unwrap();
    dragon.capabilities.clear();
    db.update_bestiary_member("default", &dragon).unwrap();
    assert!(store(temp.path())
        .bestiary_member("default", "dragon")
        .unwrap()
        .capabilities
        .is_empty());
    let mut world = World::from_seed_with_dice_seed(&json!({}), 5);
    let npc =
        CreatureInstance::from_template("elder", "Old dragon", "ridge", Arc::new(dragon), true)
            .unwrap();
    world.creatures.insert(npc.id.clone(), npc);
    let mut saved = world.saved_creatures();
    world.restore_creatures(&saved).unwrap();
    assert!(world.creatures["elder"].template.capabilities.is_empty());
    saved.as_object_mut().unwrap().remove("template_version");
    world.restore_creatures(&saved).unwrap();
    assert!(!world.creatures["elder"].template.capabilities.is_empty());
}

#[test]
fn failed_batches_leave_no_members_species_or_new_books_and_large_collections_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let db = store(temp.path());
    let atlas = book("atlas", "");
    db.create_bestiary_collection(&atlas).unwrap();
    let anonymous = new_card("new_one");
    let mut conflicting = db.bestiary_member("default", "deer").unwrap();
    conflicting.name = "different deer".into();
    let batch = [anonymous.clone(), conflicting];
    assert!(db.import_bestiary_members("atlas", &batch).is_err());
    assert!(db.bestiary_creature(None, "new_one").unwrap().is_none());
    assert!(db
        .restore_bestiary_collection(&book("rollback", ""), &batch)
        .is_err());
    assert!(db.bestiary_collection("rollback").is_err());
    assert!(db
        .add_bestiary_members("atlas", &cards(&["deer", "absent"]))
        .is_err());
    assert!(db
        .export_bestiary_collection("atlas")
        .unwrap()
        .creatures
        .is_empty());
    db.create_bestiary_member("atlas", &anonymous).unwrap();
    assert!(db.create_bestiary_member("atlas", &anonymous).is_err());
    let batch = (0..257)
        .map(|i| {
            let mut card = anonymous.clone();
            card.id = format!("animal_{i}");
            card
        })
        .collect::<Vec<_>>();
    db.import_generated_bestiary_members("atlas", Some("forest"), &batch)
        .unwrap();
    assert!(db
        .bestiary_creature(Some("other"), "animal_11")
        .unwrap()
        .is_none());
    assert!(db.bestiary_member("default", "animal_11").is_err());
    let pack = db.export_bestiary_collection("atlas").unwrap();
    assert_eq!(pack.creatures.len(), 258);
    db.restore_bestiary_collection(&book("copy", ""), &pack.creatures)
        .unwrap();
    assert!(db
        .bestiary_creature(Some("other"), "animal_11")
        .unwrap()
        .is_none());
    assert_eq!(
        db.export_bestiary_collection("copy").unwrap().creatures,
        pack.creatures
    );
    let mut updated = atlas.clone();
    updated.style_override = "  watercolor  ".into();
    db.update_bestiary_collection(&updated).unwrap();
    assert_eq!(
        db.bestiary_member_style("atlas", "new_one").unwrap(),
        "watercolor"
    );
    assert!(db
        .update_bestiary_collection(&book("atlas", &"x".repeat(241)))
        .is_err());
}
