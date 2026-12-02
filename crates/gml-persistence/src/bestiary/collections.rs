use super::{
    attach_scope, insert_or_match_creature, template_metadata,
    BestiaryError,
};
use crate::DialogStore;
use gml_world::bestiary::{
    image_bytes, valid_id, validate_collection_cards, BestiaryCollection, CollectionPack,
    CreatureTemplate, COLLECTION_FORMAT, DEFAULT_COLLECTION_ID, MAX_COLLECTION_BYTES,
    MAX_COLLECTION_SIZE,
};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use std::collections::{BTreeMap, BTreeSet};

mod generation;
mod image_prompts;

type Result<T> = std::result::Result<T, BestiaryError>;

pub(super) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS bestiary_collections (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL, style_override TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS bestiary_members (
            collection_id TEXT NOT NULL, creature_id TEXT NOT NULL, image TEXT,
            image_prompt TEXT NOT NULL DEFAULT '',
            PRIMARY KEY(collection_id,creature_id)
        );
        CREATE TABLE IF NOT EXISTS bestiary_scope_art (
            scope TEXT NOT NULL, creature_id TEXT NOT NULL, image TEXT NOT NULL,
            PRIMARY KEY(scope,creature_id)
        );")?;
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bestiary_members') WHERE name='image_prompt')",
        [], |row| row.get::<_,bool>(0),
    )?
    {
        db.execute("ALTER TABLE bestiary_members ADD COLUMN image_prompt TEXT NOT NULL DEFAULT ''", [])?;
    }
    if db.execute(
        "INSERT OR IGNORE INTO bestiary_migrations(name) VALUES ('collections_v1')",
        [],
    )? != 0
    {
        db.execute("INSERT OR IGNORE INTO bestiary_collections(id,name,description,style_override) VALUES (?1,'TaleShift','','')", [DEFAULT_COLLECTION_ID])?;
        db.execute("INSERT OR IGNORE INTO bestiary_members(collection_id,creature_id) SELECT ?1,id FROM bestiary_creatures", [DEFAULT_COLLECTION_ID])?;
    }
    Ok(())
}

pub(super) fn attach_default(db: &Connection, creature: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO bestiary_members(collection_id,creature_id) VALUES (?1,?2)",
        params![DEFAULT_COLLECTION_ID, creature],
    )?;
    Ok(())
}

fn collection_row(row: &Row<'_>) -> rusqlite::Result<BestiaryCollection> {
    Ok(BestiaryCollection {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        style_override: row.get(3)?,
    })
}

pub(super) fn require_collection(db: &Connection, id: &str) -> Result<BestiaryCollection> {
    db.query_row(
        "SELECT id,name,description,style_override FROM bestiary_collections WHERE id=?1",
        [id],
        collection_row,
    )
    .optional()?
    .ok_or_else(|| BestiaryError::Missing(id.into()))
}

fn create_collection(db: &Connection, collection: &BestiaryCollection) -> Result<()> {
    collection.validate().map_err(BestiaryError::Invalid)?;
    let rows = db.execute("INSERT OR IGNORE INTO bestiary_collections(id,name,description,style_override) VALUES (?1,?2,?3,?4)",
        params![collection.id,collection.name.trim(),collection.description.trim(),collection.style_override.trim()])?;
    if rows == 0 {
        return Err(BestiaryError::Conflict(collection.id.clone()));
    }
    Ok(())
}

fn ids_valid(ids: &[String]) -> Result<()> {
    if ids.is_empty()
        || ids.len() > MAX_COLLECTION_SIZE
        || ids.iter().any(|id| !valid_id(id))
        || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(BestiaryError::Invalid(
            "expected a non-empty selection of distinct creature IDs".into(),
        ));
    }
    Ok(())
}

fn member_image(db: &Connection, collection: &str, creature: &str, data: &str) -> Result<()> {
    let update = if collection == DEFAULT_COLLECTION_ID {
        "UPDATE bestiary_creatures SET image=?3 WHERE id=?2 AND EXISTS
            (SELECT 1 FROM bestiary_members WHERE collection_id=?1 AND creature_id=?2)"
    } else {
        "UPDATE bestiary_members SET image=?3 WHERE collection_id=?1 AND creature_id=?2"
    };
    if db.execute(update, params![collection, creature, data])? == 0 {
        return Err(BestiaryError::Missing(format!("{collection}/{creature}")));
    }
    Ok(())
}

fn member_art_override(
    db: &Connection,
    collection: &str,
    creature: &str,
) -> Result<Option<String>> {
    db.query_row(
        "SELECT image FROM bestiary_members WHERE collection_id=?1 AND creature_id=?2",
        params![collection, creature],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| BestiaryError::Missing(format!("{collection}/{creature}")))
}

fn assign_world_art(db: &Connection, world: &str, id: &str, image: Option<&str>) -> Result<()> {
    attach_scope(db, id, world)?;
    if let Some(image) = image {
        db.execute(
            "INSERT INTO bestiary_scope_art(scope,creature_id,image) VALUES(?1,?2,?3)
            ON CONFLICT(scope,creature_id) DO UPDATE SET image=excluded.image",
            params![world, id, image],
        )?;
    } else {
        db.execute(
            "DELETE FROM bestiary_scope_art WHERE scope=?1 AND creature_id=?2",
            params![world, id],
        )?;
    }
    Ok(())
}

pub(super) fn member(
    db: &Connection,
    collection: &str,
    creature: &str,
) -> Result<CreatureTemplate> {
    let (payload, image): (String, String) = db
        .query_row(
            "SELECT c.payload,coalesce(m.image,c.image)
        FROM bestiary_members m JOIN bestiary_creatures c ON m.creature_id=c.id
        WHERE m.collection_id=?1 AND m.creature_id=?2",
            params![collection, creature],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| BestiaryError::Missing(format!("{collection}/{creature}")))?;
    let mut card: CreatureTemplate = serde_json::from_str(&payload)?;
    card.image = image;
    Ok(card)
}

fn import_cards(
    db: &Connection,
    collection: &str,
    world: Option<&str>,
    cards: &[CreatureTemplate],
    restore_art: bool,
) -> Result<()> {
    for card in cards {
        let inserted = insert_or_match_creature(db, card, false)?;
        if let Some(world) = world {
            attach_scope(db, &card.id, world)?;
        } else if inserted {
            attach_scope(db, &card.id, "")?;
        }
        db.execute(
            "INSERT OR IGNORE INTO bestiary_members(collection_id,creature_id) VALUES (?1,?2)",
            params![collection, card.id],
        )?;
        if restore_art || !card.image.is_empty() {
            member_image(db, collection, &card.id, &card.image)?;
        }
    }
    Ok(())
}

impl DialogStore {
    fn collection_write<T>(&self, op: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = op(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn bestiary_collections(&self) -> Result<Vec<BestiaryCollection>> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id,name,description,style_override FROM bestiary_collections
            ORDER BY id<>?1,name COLLATE NOCASE,id",
        )?;
        let rows = stmt.query_map([DEFAULT_COLLECTION_ID], collection_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn bestiary_collection(&self, id: &str) -> Result<BestiaryCollection> {
        require_collection(&self.connect()?, id)
    }

    pub fn create_bestiary_collection(&self, collection: &BestiaryCollection) -> Result<()> {
        create_collection(&self.connect()?, collection)
    }

    pub fn update_bestiary_collection(&self, collection: &BestiaryCollection) -> Result<()> {
        collection.validate().map_err(BestiaryError::Invalid)?;
        if self.connect()?.execute(
            "UPDATE bestiary_collections SET name=?2,description=?3,style_override=?4 WHERE id=?1",
            params![
                collection.id,
                collection.name.trim(),
                collection.description.trim(),
                collection.style_override.trim()
            ],
        )? == 0
        {
            return Err(BestiaryError::Missing(collection.id.clone()));
        }
        Ok(())
    }

    pub fn delete_bestiary_collection(&self, id: &str) -> Result<()> {
        if id == DEFAULT_COLLECTION_ID {
            return Err(BestiaryError::Invalid("the default bestiary receives new GM and Architect creatures and cannot be deleted".into()));
        }
        self.collection_write(|db| {
            let linked: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM bestiary_world_books WHERE book=?1)", [id], |r| r.get(0))?;
            if linked {
                return Err(BestiaryError::Invalid("remove this bestiary from its linked worlds before deleting it".into()));
            }
            if db.execute("DELETE FROM bestiary_collections WHERE id=?1", [id])? == 0 {
                return Err(BestiaryError::Missing(id.into()));
            }
            db.execute("DELETE FROM bestiary_members WHERE collection_id=?1", [id])?;
            Ok(())
        })
    }

    pub fn add_bestiary_members(&self, collection: &str, ids: &[String]) -> Result<()> {
        ids_valid(ids)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            for id in ids {
                let exists: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bestiary_creatures WHERE id=?1)", [id], |r| r.get(0),
                )?;
                if !exists {
                    return Err(BestiaryError::Missing(id.clone()));
                }
                db.execute(
                    "INSERT OR IGNORE INTO bestiary_members(collection_id,creature_id) VALUES (?1,?2)",
                    params![collection, id],
                )?;
            }
            Ok(())
        })
    }

    pub fn copy_bestiary_members(
        &self,
        source: &str,
        destination: &str,
        ids: &[String],
    ) -> Result<()> {
        ids_valid(ids)?;
        self.collection_write(|db| {
            require_collection(db, source)?;
            require_collection(db, destination)?;
            for id in ids {
                let present = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bestiary_members WHERE collection_id=?1 AND creature_id=?2)",
                    params![source,id], |row| row.get::<_,bool>(0),
                )?;
                if !present {return Err(BestiaryError::Missing(format!("{source}/{id}")));}
                db.execute("INSERT OR IGNORE INTO bestiary_members(collection_id,creature_id,image,image_prompt)
                    SELECT ?2,creature_id,CASE WHEN ?2=?4 THEN NULL ELSE image END,image_prompt
                    FROM bestiary_members WHERE collection_id=?1 AND creature_id=?3",
                    params![source,destination,id,DEFAULT_COLLECTION_ID])?;
            }
            Ok(())
        })
    }

    pub fn remove_bestiary_members(&self, collection: &str, ids: &[String]) -> Result<()> {
        ids_valid(ids)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            for id in ids {
                db.execute(
                    "DELETE FROM bestiary_members WHERE collection_id=?1 AND creature_id=?2",
                    params![collection, id],
                )?;
            }
            Ok(())
        })
    }

    pub fn assign_bestiary_members(
        &self,
        collection: &str,
        world: &str,
        ids: &[String],
    ) -> Result<()> {
        ids_valid(ids)?;
        if world.trim().is_empty() {
            return Err(BestiaryError::Invalid("a world is required".into()));
        }
        self.collection_write(|db| {
            require_collection(db, collection)?;
            for id in ids {
                let art = member_art_override(db, collection, id)?;
                assign_world_art(db, world, id, art.as_deref())?;
            }
            Ok(())
        })
    }

    pub fn bestiary_member(&self, collection: &str, creature: &str) -> Result<CreatureTemplate> {
        member(&self.connect()?, collection, creature)
    }

    pub fn bestiary_member_style(&self, collection: &str, creature: &str) -> Result<String> {
        Ok(self.bestiary_member_image_settings(collection, creature)?.0)
    }

    pub fn set_bestiary_member_image(
        &self,
        collection: &str,
        creature: &str,
        image: &str,
    ) -> Result<()> {
        if !image.is_empty() {
            image_bytes(image).map_err(BestiaryError::Invalid)?;
        }
        member_image(&self.connect()?, collection, creature, image)
    }

    pub fn set_world_bestiary_image(&self, world: &str, creature: &str, image: &str) -> Result<()> {
        if world.trim().is_empty() {
            return Err(BestiaryError::Invalid("a world is required".into()));
        }
        if !image.is_empty() {
            image_bytes(image).map_err(BestiaryError::Invalid)?;
        }
        self.collection_write(|db| {
            let visible: bool = db.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM bestiary_creatures c WHERE c.id=?1 AND {})", super::world_books::visible("?2")),
                params![creature, world],
                |row| row.get(0),
            )?;
            if !visible {
                return Err(BestiaryError::Missing(creature.into()));
            }
            assign_world_art(db, world, creature, Some(image))
        })
    }

    pub fn create_bestiary_member(&self, collection: &str, card: &CreatureTemplate) -> Result<()> {
        self.create_bestiary_member_with_prompt(collection, card, "")
    }

    pub fn create_bestiary_member_with_prompt(
        &self,
        collection: &str,
        card: &CreatureTemplate,
        prompt: &str,
    ) -> Result<()> {
        card.validate().map_err(BestiaryError::Invalid)?;
        gml_world::bestiary::validate_bestiary_image_prompt(prompt)
            .map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            if db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bestiary_creatures WHERE id=?1)",
                [&card.id],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(BestiaryError::Conflict(card.id.clone()));
            }
            import_cards(db, collection, None, std::slice::from_ref(card), false)?;
            image_prompts::write(db, collection, &card.id, prompt)
        })
    }

    pub fn update_bestiary_member(&self, collection: &str, card: &CreatureTemplate) -> Result<()> {
        self.update_bestiary_member_if_current(collection, card, None)
    }

    pub fn update_bestiary_member_if_current(
        &self,
        collection: &str,
        card: &CreatureTemplate,
        expected: Option<&CreatureTemplate>,
    ) -> Result<()> {
        self.update_bestiary_member_if_current_with_prompt(collection, card, expected, None)
    }

    pub fn update_bestiary_member_if_current_with_prompt(
        &self,
        collection: &str,
        card: &CreatureTemplate,
        expected: Option<&CreatureTemplate>,
        image_prompt: Option<&str>,
    ) -> Result<()> {
        card.validate().map_err(BestiaryError::Invalid)?;
        if let Some(prompt) = image_prompt {
            gml_world::bestiary::validate_bestiary_image_prompt(prompt)
                .map_err(BestiaryError::Invalid)?;
        }
        self.collection_write(|db| {
            let payload: String = db
                    .query_row(
                        "SELECT c.payload FROM bestiary_creatures c JOIN bestiary_members m
                        ON c.id=m.creature_id WHERE m.collection_id=?1 AND c.id=?2",
                        params![collection, card.id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| BestiaryError::Missing(format!("{collection}/{}", card.id)))?;
            let current: CreatureTemplate = serde_json::from_str(&payload)?;
            if let Some(expected) = expected {
                if template_metadata(&current)? != super::metadata_with_legacy_size(expected, current.size)? {
                    return Err(BestiaryError::Conflict(card.id.clone()));
                }
            }
            super::revisions::write_metadata(db, card, current.size)?;
            if let Some(prompt) = image_prompt {
                image_prompts::write(db, collection, &card.id, prompt)?;
            }
            Ok(())
        })
    }

    pub fn import_bestiary_members(
        &self,
        collection: &str,
        cards: &[CreatureTemplate],
    ) -> Result<()> {
        self.import_generated_bestiary_members(collection, None, cards)
    }

    pub fn import_archived_bestiary_members(
        &self,
        collection: &str,
        cards: &[CreatureTemplate],
    ) -> Result<()> {
        validate_collection_cards(cards).map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            import_cards(db, collection, None, cards, true)
        })
    }

    pub fn import_generated_bestiary_members(
        &self,
        collection: &str,
        world: Option<&str>,
        cards: &[CreatureTemplate],
    ) -> Result<()> {
        validate_collection_cards(cards).map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            import_cards(db, collection, world, cards, false)
        })
    }

    pub fn restore_bestiary_collection(
        &self,
        collection: &BestiaryCollection,
        cards: &[CreatureTemplate],
    ) -> Result<()> {
        validate_collection_cards(cards).map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            create_collection(db, collection)?;
            import_cards(db, &collection.id, None, cards, true)
        })
    }

    pub fn export_bestiary_collection(&self, id: &str) -> Result<CollectionPack> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        export_collection(&tx, id)
    }
}

pub(super) fn export_collection(tx: &Connection, id: &str) -> Result<CollectionPack> {
    let collection = require_collection(tx, id)?;
    let mut stmt=tx.prepare("SELECT c.payload,coalesce(m.image,c.image),m.image_prompt FROM bestiary_members m JOIN bestiary_creatures c
            ON c.id=m.creature_id WHERE m.collection_id=?1 ORDER BY c.id")?;
    let mut rows = stmt.query([id])?;
    let mut creatures = Vec::new();
    let mut image_prompts = BTreeMap::new();
    let mut bytes = 0;
    while let Some(row) = rows.next()? {
        let payload: String = row.get(0)?;
        let image: String = row.get(1)?;
        let mut card: CreatureTemplate = serde_json::from_str(&payload)?;
        card.image = image;
        let prompt: String = row.get(2)?;
        if !prompt.is_empty() {
            image_prompts.insert(card.id.clone(), prompt);
        }
        bytes += serde_json::to_vec(&card)?.len();
        if bytes > MAX_COLLECTION_BYTES || creatures.len() >= MAX_COLLECTION_SIZE {
            return Err(BestiaryError::Invalid(
                "bestiary collection exceeds archive size limit".into(),
            ));
        }
        creatures.push(card);
    }
    Ok(CollectionPack {
        format: COLLECTION_FORMAT.into(),
        collection,
        creatures,
        image_prompts,
    })
}

pub(super) fn restore_missing_collection(db: &Connection, pack: &CollectionPack) -> Result<()> {
    let id = &pack.collection.id;
    pack.validate().map_err(BestiaryError::Invalid)?;
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bestiary_collections WHERE id=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    create_collection(db, &pack.collection)?;
    import_cards(db, id, None, &pack.creatures, true)?;
    for (species, prompt) in &pack.image_prompts {
        image_prompts::write(db, id, species, prompt)?;
    }
    Ok(())
}
