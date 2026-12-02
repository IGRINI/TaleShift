use super::{metadata_with_legacy_size, search_text, template_metadata, write_tags, BestiaryError};
use crate::DialogStore;
use gml_world::bestiary::{valid_id, CreatureSize, CreatureTemplate, MAX_COLLECTION_SIZE};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, BestiaryError>;

fn scoped_card(
    db: &Connection,
    world: Option<&str>,
    collection: Option<&str>,
    id: &str,
) -> Result<CreatureTemplate> {
    let payload: String = db.query_row(
        "SELECT c.payload FROM bestiary_creatures c WHERE c.id=?1
         AND (?2 IS NULL OR EXISTS (SELECT 1 FROM bestiary_scopes s WHERE s.creature_id=c.id AND s.scope IN ('',?2)))
         AND (?3 IS NULL OR EXISTS (SELECT 1 FROM bestiary_members m WHERE m.creature_id=c.id AND m.collection_id=?3))",
        params![id, world, collection], |row| row.get(0),
    ).optional()?.ok_or_else(|| BestiaryError::Missing(id.into()))?;
    Ok(serde_json::from_str(&payload)?)
}

pub(super) fn write_metadata(
    db: &Connection,
    card: &CreatureTemplate,
    previous_size: CreatureSize,
) -> Result<()> {
    db.execute(
        "UPDATE bestiary_creatures SET payload=?2,search_text=?3,strength=?4,aggression=?5 WHERE id=?1",
        params![card.id, metadata_with_legacy_size(card, previous_size)?, search_text(card), card.strength, card.aggression],
    )?;
    db.execute("DELETE FROM bestiary_tags WHERE creature_id=?1", [&card.id])?;
    write_tags(db, card)?;
    Ok(())
}

impl DialogStore {
    pub fn bestiary_revision_selection(
        &self,
        world: Option<&str>,
        collection: Option<&str>,
        ids: &[String],
    ) -> Result<Vec<CreatureTemplate>> {
        if ids.is_empty()
            || ids.len() > MAX_COLLECTION_SIZE
            || ids.iter().any(|id| !valid_id(id))
            || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        {
            return Err(BestiaryError::Invalid(format!(
                "select 1 to {MAX_COLLECTION_SIZE} distinct creature ids"
            )));
        }
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        ids.iter()
            .map(|id| scoped_card(&tx, world, collection, id))
            .collect()
    }

    pub fn revise_bestiary_selection(
        &self,
        world: Option<&str>,
        collection: Option<&str>,
        changes: &[(CreatureTemplate, CreatureTemplate)],
    ) -> Result<usize> {
        self.revise_bestiary_selection_if(world, collection, changes, || true)
            .map(|count| count.expect("an unconditional revision commits"))
    }

    pub fn revise_bestiary_selection_if(
        &self,
        world: Option<&str>,
        collection: Option<&str>,
        changes: &[(CreatureTemplate, CreatureTemplate)],
        commit: impl FnOnce() -> bool,
    ) -> Result<Option<usize>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed_count = 0;
        for (before, after) in changes {
            if before.id != after.id || !after.image.is_empty() {
                return Err(BestiaryError::Invalid(
                    "a revision must keep the original id and omit art".into(),
                ));
            }
            after.validate().map_err(BestiaryError::Invalid)?;
            let current = scoped_card(&tx, world, collection, &before.id)?;
            if template_metadata(&current)? != template_metadata(before)? {
                return Err(BestiaryError::Conflict(before.id.clone()));
            }
            if before != after {
                write_metadata(&tx, after, current.size)?;
                changed_count += 1;
            }
        }
        if commit() {
            tx.commit()?;
            Ok(Some(changed_count))
        } else {
            Ok(None)
        }
    }
}
