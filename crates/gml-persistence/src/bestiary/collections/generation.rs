use super::{import_cards, require_collection, BestiaryError, DialogStore, Result};
use gml_world::bestiary::{
    same_species_concept, validate_collection_cards, BestiarySpeciesSummary, CreatureTemplate,
};
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

fn normalized_name(name: &str) -> String {
    name.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn check_identities(db: &Connection, collection: &str, cards: &[CreatureTemplate]) -> Result<()> {
    let mut ids = BTreeSet::new();
    let mut names = BTreeMap::new();
    let mut concepts = Vec::new();
    let mut query = db.prepare(
        "SELECT c.id,json_extract(c.payload,'$.name'),
        CASE WHEN m.creature_id IS NOT NULL THEN json_extract(c.payload,'$.description') END
        FROM bestiary_creatures c LEFT JOIN bestiary_members m ON c.id=m.creature_id AND m.collection_id=?1"
    )?;
    let mut rows = query.query([collection])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let description: Option<String> = row.get(2)?;
        ids.insert(id.clone());
        names.insert(normalized_name(&name), id.clone());
        if let Some(text) = description {
            concepts.push((id, text));
        }
    }
    for candidate in cards {
        let name = normalized_name(&candidate.name);
        if name.is_empty() {
            return Err(BestiaryError::Invalid(
                "generated species must have a recognizable name".into(),
            ));
        }
        if !ids.insert(candidate.id.clone()) {
            return Err(BestiaryError::Conflict(candidate.id.clone()));
        }
        if let Some(original) = names.insert(name, candidate.id.clone()) {
            return Err(BestiaryError::Conflict(format!(
                "{} shares its name with {original}",
                candidate.id
            )));
        }
        if let Some((original, _)) = concepts
            .iter()
            .find(|(_, text)| same_species_concept(&candidate.description, text))
        {
            return Err(BestiaryError::Conflict(format!(
                "{} repeats the species concept of {original}",
                candidate.id
            )));
        }
        concepts.push((candidate.id.clone(), candidate.description.clone()));
    }
    Ok(())
}

fn roster(db: &Connection, collection: &str) -> Result<Vec<BestiarySpeciesSummary>> {
    let mut query = db.prepare(
            "SELECT c.id,json_extract(c.payload,'$.name'),substr(json_extract(c.payload,'$.description'),1,240),
            substr(json_extract(c.payload,'$.behavior'),1,140),json_extract(c.payload,'$.size')
            FROM bestiary_members m JOIN bestiary_creatures c ON c.id=m.creature_id
            WHERE m.collection_id=?1 ORDER BY c.id"
        )?;
    let entries = query.query_map([collection], |row| {
        Ok(BestiarySpeciesSummary {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            behavior: row.get(3)?,
            size: super::super::read_size(row, 4)?,
        })
    })?;
    Ok(entries.collect::<rusqlite::Result<_>>()?)
}

impl DialogStore {
    pub fn bestiary_generation_roster(
        &self,
        collection: &str,
    ) -> Result<Vec<BestiarySpeciesSummary>> {
        let db = self.connect()?;
        require_collection(&db, collection)?;
        roster(&db, collection)
    }

    pub fn insert_generated_bestiary_members(
        &self,
        collection: &str,
        world: Option<&str>,
        expected_count: usize,
        cards: &[CreatureTemplate],
    ) -> Result<()> {
        self.store_new_bestiary_members(collection, world, expected_count, cards, None, None)
    }

    pub fn insert_reviewed_bestiary_members(
        &self,
        collection: &str,
        world: Option<&str>,
        expected_count: usize,
        cards: &[CreatureTemplate],
        expected_roster: &[BestiarySpeciesSummary],
    ) -> Result<()> {
        self.store_new_bestiary_members(
            collection,
            world,
            expected_count,
            cards,
            Some(expected_roster),
            None,
        )
    }

    pub fn store_new_bestiary_members(
        &self,
        collection: &str,
        world: Option<&str>,
        expected_count: usize,
        cards: &[CreatureTemplate],
        expected_roster: Option<&[BestiarySpeciesSummary]>,
        portrait_binding: Option<&gml_llm::ModelBinding>,
    ) -> Result<()> {
        if expected_count == 0 || expected_count != cards.len() {
            return Err(BestiaryError::Invalid(format!(
                "expected {expected_count} new distinct species, received {}",
                cards.len()
            )));
        }
        validate_collection_cards(cards).map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            if let Some(expected) = expected_roster {
                if roster(db, collection)? != expected {
                    return Err(BestiaryError::Conflict(
                        "collection changed during generation; review against its current species"
                            .to_string(),
                    ));
                }
            }
            check_identities(db, collection, cards)?;
            import_cards(db, collection, world, cards, false)?;
            for card in cards {
                super::super::portraits::enqueue(db, card, Some(collection), portrait_binding)?;
            }
            Ok(())
        })
    }
}
