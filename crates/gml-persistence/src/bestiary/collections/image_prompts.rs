use super::{
    create_collection, import_cards, require_collection, BestiaryError, DialogStore, Result,
};
use gml_world::bestiary::{validate_bestiary_image_prompt, CollectionPack, CreatureSize};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;

pub(super) fn write(db: &Connection, collection: &str, species: &str, prompt: &str) -> Result<()> {
    let rows = db.execute(
        "UPDATE bestiary_members SET image_prompt=?3 WHERE collection_id=?1 AND creature_id=?2",
        params![collection, species, prompt.trim()],
    )?;
    if rows == 0 {
        return Err(BestiaryError::Missing(format!("{collection}/{species}")));
    }
    Ok(())
}

fn import(db: &Connection, collection: &str, pack: &CollectionPack) -> Result<()> {
    import_cards(db, collection, None, &pack.creatures, true)?;
    for (species, value) in &pack.image_prompts {
        write(db, collection, species, value)?;
    }
    Ok(())
}

impl DialogStore {
    pub fn bestiary_member_image_settings(
        &self,
        collection: &str,
        species: &str,
    ) -> Result<(String, String)> {
        let (style, prompt, _) = self.bestiary_image_context(Some(collection), None, species)?;
        Ok((style, prompt))
    }

    pub fn bestiary_image_context(
        &self,
        book: Option<&str>,
        world: Option<&str>,
        species: &str,
    ) -> Result<(String, String, CreatureSize)> {
        if book.is_some() && world.is_some() {
            return Err(BestiaryError::Invalid("select one portrait scope".into()));
        }
        self.connect()?.query_row(
            &format!("SELECT coalesce(b.style_override,''),coalesce(m.image_prompt,''),json_extract(c.payload,'$.size')
             FROM bestiary_creatures c LEFT JOIN bestiary_members m ON m.creature_id=c.id AND m.collection_id=coalesce(?1,
                    (SELECT l.book FROM bestiary_linked_members l WHERE l.world=?2 AND l.creature_id=c.id ORDER BY l.position LIMIT 1))
             LEFT JOIN bestiary_collections b ON b.id=m.collection_id
             WHERE c.id=?3 AND (?1 IS NULL OR b.id IS NOT NULL)
             AND {}", super::super::world_books::visible("?2")),
            params![book,world,species], |r| Ok((r.get(0)?,r.get(1)?,super::super::read_size(r,2)?))
        ).optional()?.ok_or_else(||BestiaryError::Missing(species.into()))
    }

    pub fn bestiary_member_prompts(
        &self,
        collection: &str,
        ids: &[String],
    ) -> Result<BTreeMap<String, String>> {
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT creature_id,image_prompt FROM bestiary_members WHERE collection_id=?1
            AND creature_id IN (SELECT value FROM json_each(?2)) AND image_prompt<>''",
        )?;
        let prompts = query.query_map(params![collection, serde_json::to_string(ids)?], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(prompts.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_bestiary_member_prompt(
        &self,
        collection: &str,
        species: &str,
        prompt: &str,
    ) -> Result<()> {
        validate_bestiary_image_prompt(prompt).map_err(BestiaryError::Invalid)?;
        write(&self.connect()?, collection, species, prompt)
    }

    pub fn import_bestiary_collection_pack(
        &self,
        collection: &str,
        pack: &CollectionPack,
    ) -> Result<()> {
        pack.validate().map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            require_collection(db, collection)?;
            import(db, collection, pack)
        })
    }

    pub fn restore_bestiary_collection_pack(&self, pack: &CollectionPack) -> Result<()> {
        pack.validate().map_err(BestiaryError::Invalid)?;
        self.collection_write(|db| {
            create_collection(db, &pack.collection)?;
            import(db, &pack.collection.id, pack)
        })
    }
}
