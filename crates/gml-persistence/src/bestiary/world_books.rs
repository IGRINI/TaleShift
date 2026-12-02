use super::{collections, BestiaryError};
use crate::{DialogStore, StoreError};
use gml_world::bestiary::{valid_id, CollectionPack};
use rusqlite::{params, Connection, TransactionBehavior};
use std::collections::BTreeSet;

pub(super) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS bestiary_world_books (
            world TEXT NOT NULL, book TEXT NOT NULL, position INTEGER NOT NULL,
            PRIMARY KEY(world, book)
        );
        CREATE INDEX IF NOT EXISTS bestiary_world_books_by_book ON bestiary_world_books(book);
        CREATE VIEW IF NOT EXISTS bestiary_linked_members AS
            SELECT l.world,l.book,l.position,m.creature_id,m.image
            FROM bestiary_world_books l JOIN bestiary_members m ON m.collection_id=l.book;
    ",
    )
}

pub(super) fn visible(scope: &str) -> String {
    format!("({scope} IS NULL OR EXISTS (SELECT 1 FROM bestiary_scopes s WHERE s.creature_id=c.id AND
        (s.scope={scope} OR (s.scope='' AND NOT EXISTS (SELECT 1 FROM bestiary_world_books l WHERE l.world={scope}))))
        OR EXISTS (SELECT 1 FROM bestiary_linked_members b WHERE b.world={scope} AND b.creature_id=c.id))")
}

pub(super) fn image(scope: &str) -> String {
    format!("coalesce(a.image,(SELECT b.image FROM bestiary_linked_members b WHERE b.world={scope} AND b.creature_id=c.id
        ORDER BY b.position LIMIT 1),c.image)")
}

fn index_links(db: &Connection, world: &str, books: &[String]) -> Result<(), BestiaryError> {
    let mut ids = BTreeSet::new();
    for book in books {
        if !valid_id(book) || !ids.insert(book) {
            return Err(BestiaryError::Invalid(
                "expected distinct bestiary collection IDs".into(),
            ));
        }
    }
    db.execute("DELETE FROM bestiary_world_books WHERE world=?1", [world])?;
    for (position, book) in books.iter().enumerate() {
        db.execute(
            "INSERT INTO bestiary_world_books(world,book,position) VALUES (?1,?2,?3)",
            params![world, book, position],
        )?;
    }
    Ok(())
}

pub(super) fn set(db: &Connection, world: &str, books: &[String]) -> Result<(), BestiaryError> {
    for book in books {
        collections::require_collection(db, book)?;
    }
    index_links(db, world, books)
}

impl DialogStore {
    pub fn index_world_bestiaries(&self, worlds: &crate::WorldStore) -> Result<(), BestiaryError> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM bestiary_world_books", [])?;
        for world in worlds.list_worlds()? {
            if let Some(raw) = world.get("bestiary_collection_ids") {
                let ids: Vec<String> = serde_json::from_value(raw.clone())?;
                let id = world["id"]
                    .as_str()
                    .ok_or_else(|| BestiaryError::Invalid("missing world id".into()))?;
                index_links(&tx, id, &ids)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn with_world_book_links<T>(
        &self,
        world: &str,
        books: &[String],
        save: impl FnOnce() -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        set(&tx, world, books).map_err(|why| match why {
            BestiaryError::Invalid(_) | BestiaryError::Missing(_) => {
                StoreError::Payload(why.to_string())
            }
            other => StoreError::Other(other.to_string()),
        })?;
        let result = save()?;
        tx.commit()?;
        Ok(result)
    }

    pub fn linked_bestiary_packs(
        &self,
        world: &str,
        budget: usize,
    ) -> Result<Vec<CollectionPack>, BestiaryError> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let mut list =
            tx.prepare("SELECT book FROM bestiary_world_books WHERE world=?1 ORDER BY position")?;
        let ids = list.query_map([world], |row| row.get::<_, String>(0))?;
        let mut bytes = 0;
        ids.map(|id| {
            let book = collections::export_collection(&tx, &id?)?;
            bytes += serde_json::to_vec(&book)?.len();
            if bytes > budget {
                return Err(BestiaryError::Invalid(
                    "linked bestiaries exceed the archive limit".into(),
                ));
            }
            Ok(book)
        })
        .collect()
    }
}
