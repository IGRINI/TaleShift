use crate::{DialogStore, StoreError};
use gml_world::bestiary::{
    starter_pack, valid_id, BestiaryCatalog, BestiaryPack, BestiaryQuery, CreatureSize,
    CreatureTemplate, MAX_PACK_BYTES, MAX_PACK_SIZE, STANDARD_CREATURE_TYPES,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::BTreeSet;

mod collections;
pub mod portraits;
mod revisions;
mod world_books;

const FILTERS: &str = "
    FROM bestiary_creatures c
    LEFT JOIN bestiary_members m ON m.creature_id=c.id AND m.collection_id=?11
    LEFT JOIN bestiary_scope_art a ON a.creature_id=c.id AND a.scope=?1
    WHERE {visible}
    AND (?2 IS NULL OR instr(c.search_text, ?2)>0)
    AND (?3 IS NULL OR EXISTS (SELECT 1 FROM bestiary_tags t WHERE t.creature_id=c.id AND t.kind='biome' AND t.value=?3))
    AND (?4 IS NULL OR EXISTS (SELECT 1 FROM bestiary_tags t WHERE t.creature_id=c.id AND t.kind='faction' AND t.value=?4))
    AND (?5 IS NULL OR EXISTS (SELECT 1 FROM bestiary_tags t WHERE t.creature_id=c.id AND t.kind='group' AND t.value=?5))
    AND (?6 IS NULL OR c.strength>=?6) AND (?7 IS NULL OR c.strength<=?7)
    AND (?8 IS NULL OR c.aggression=?8)
    AND (?11 IS NULL OR m.creature_id IS NOT NULL)
    AND (?12 IS NULL OR json_extract(c.payload,'$.size')=?12)
    AND (?13 IS NULL OR json_extract(c.payload,'$.creature_type')=?13)
    ORDER BY c.id LIMIT ?9 OFFSET ?10";

#[derive(Debug, thiserror::Error)]
pub enum BestiaryError {
    #[error("{0}")]
    Invalid(String),
    #[error("bestiary id already exists with different content: {0}")]
    Conflict(String),
    #[error("bestiary entry not found: {0}")]
    Missing(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub(super) fn initialize(connection: &Connection) -> Result<(), StoreError> {
    connection.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS bestiary_creatures (
            id TEXT PRIMARY KEY, payload TEXT NOT NULL, image TEXT NOT NULL,
            search_text TEXT NOT NULL, strength INTEGER NOT NULL, aggression INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS bestiary_scopes (
            creature_id TEXT NOT NULL, scope TEXT NOT NULL, PRIMARY KEY(creature_id,scope)
        );
        CREATE TABLE IF NOT EXISTS bestiary_tags (
            creature_id TEXT NOT NULL, kind TEXT NOT NULL, value TEXT NOT NULL,
            PRIMARY KEY(creature_id,kind,value)
        );
        CREATE INDEX IF NOT EXISTS bestiary_tags_value ON bestiary_tags(kind,value,creature_id);
        CREATE TABLE IF NOT EXISTS bestiary_migrations (name TEXT PRIMARY KEY);
        CREATE INDEX IF NOT EXISTS bestiary_scopes_id ON bestiary_scopes(scope,creature_id);
    ",
    )?;
    let tx = rusqlite::Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    collections::initialize(&tx)?;
    world_books::initialize(&tx)?;
    portraits::initialize(&tx)?;
    if tx.execute(
        "INSERT OR IGNORE INTO bestiary_migrations(name) VALUES ('creature_sizes_v1')",
        [],
    )? != 0
    {
        let mut old = tx.prepare("SELECT id,payload FROM bestiary_creatures WHERE json_type(payload,'$.size') IS NULL ORDER BY id")?;
        let mut rows = old.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let payload: String = row.get(1)?;
            let card: CreatureTemplate =
                serde_json::from_str(&payload).map_err(|e| StoreError::Payload(e.to_string()))?;
            let upgraded =
                template_metadata(&card).map_err(|e| StoreError::Payload(e.to_string()))?;
            tx.execute(
                "UPDATE bestiary_creatures SET payload=?2 WHERE id=?1",
                params![id, upgraded],
            )?;
        }
    }
    let install_art = tx.execute(
        "INSERT OR IGNORE INTO bestiary_migrations(name) VALUES ('starter_art_v1')",
        [],
    )? > 0;
    let install_capabilities = tx.execute(
        "INSERT OR IGNORE INTO bestiary_migrations(name) VALUES ('starter_capabilities_v1')",
        [],
    )? > 0;
    let install_loot = tx.execute(
        "INSERT OR IGNORE INTO bestiary_migrations(name) VALUES ('starter_loot_v1')",
        [],
    )? > 0;
    for starter in starter_pack().creatures {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bestiary_creatures WHERE id=?1)",
            [&starter.id],
            |row| row.get(0),
        )?;
        if !exists {
            save_creature(&tx, &starter, "").map_err(|e| StoreError::Other(e.to_string()))?;
        } else if install_capabilities || install_loot {
            let payload: String = tx.query_row(
                "SELECT payload FROM bestiary_creatures WHERE id=?1",
                [&starter.id],
                |r| r.get(0),
            )?;
            let stored: CreatureTemplate =
                serde_json::from_str(&payload).map_err(|e| StoreError::Payload(e.to_string()))?;
            let mut expected = starter.clone();
            expected.image.clear();
            if install_loot {
                expected.match_missing_loot_fields(&stored);
            }
            if install_capabilities && stored.capabilities.is_empty() {
                expected.capabilities.clear();
            }
            if expected == stored {
                tx.execute(
                    "UPDATE bestiary_creatures SET payload=?2, search_text=?3 WHERE id=?1",
                    params![
                        starter.id,
                        template_metadata(&starter)
                            .map_err(|e| StoreError::Payload(e.to_string()))?,
                        search_text(&starter)
                    ],
                )?;
            }
        }
        if exists && install_art && !starter.image.is_empty() {
            tx.execute(
                "UPDATE bestiary_creatures SET image=?2 WHERE id=?1 AND image='' AND payload=?3",
                params![
                    starter.id,
                    &starter.image,
                    template_metadata(&starter).map_err(|e| StoreError::Other(e.to_string()))?
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn template_metadata(creature: &CreatureTemplate) -> Result<String, serde_json::Error> {
    metadata_with_legacy_size(creature, creature.size)
}

fn metadata_with_legacy_size(
    creature: &CreatureTemplate,
    fallback: CreatureSize,
) -> Result<String, serde_json::Error> {
    let mut metadata = serde_json::to_value(creature)?;
    metadata.as_object_mut().unwrap().shift_remove("image");
    if creature.size_was_omitted() {
        metadata["size"] = serde_json::Value::from(fallback.as_str());
    }
    serde_json::to_string(&metadata)
}

fn save_creature(
    db: &Connection,
    creature: &CreatureTemplate,
    scope: &str,
) -> Result<bool, BestiaryError> {
    let added = insert_or_match_creature(db, creature, true)?;
    if added {
        collections::attach_default(db, &creature.id)?;
    }
    attach_scope(db, &creature.id, scope)?;
    Ok(added)
}

fn attach_scope(db: &Connection, creature_id: &str, scope: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO bestiary_scopes(creature_id,scope) VALUES(?1,?2)",
        params![creature_id, scope],
    )?;
    Ok(())
}

fn search_text(creature: &CreatureTemplate) -> String {
    let mut searchable = vec![
        creature.id.as_str(),
        &creature.name,
        &creature.description,
        &creature.intelligence,
        &creature.behavior,
    ];
    searchable.extend(creature.creature_type.as_deref());
    searchable.extend(creature.loot_notes.as_deref());
    searchable.extend(
        creature
            .biomes
            .iter()
            .chain(&creature.factions)
            .chain(&creature.groups)
            .chain(&creature.facts)
            .chain(&creature.capabilities)
            .chain(creature.skills.keys())
            .map(String::as_str),
    );
    searchable.join("\n").to_lowercase()
}

fn insert_or_match_creature(
    db: &Connection,
    creature: &CreatureTemplate,
    fill_missing_art: bool,
) -> Result<bool, BestiaryError> {
    let payload = template_metadata(creature)?;
    let added = db.execute(
        "INSERT INTO bestiary_creatures(id,payload,image,search_text,strength,aggression)
        VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO NOTHING",
        params![
            creature.id,
            payload,
            creature.image,
            search_text(creature),
            creature.strength,
            creature.aggression
        ],
    )?;
    if added == 0 {
        let stored: String = db.query_row(
            "SELECT payload FROM bestiary_creatures WHERE id=?1",
            params![creature.id],
            |row| row.get(0),
        )?;
        if stored != payload {
            let mut previous: CreatureTemplate = serde_json::from_str(&stored)?;
            previous.match_missing_loot_fields(creature);
            if creature.capabilities.is_empty() {
                previous.capabilities.clear();
            }
            if template_metadata(&previous)? != metadata_with_legacy_size(creature, previous.size)?
            {
                return Err(BestiaryError::Conflict(creature.id.clone()));
            }
        }
        if fill_missing_art && !creature.image.is_empty() {
            db.execute(
                "UPDATE bestiary_creatures SET image=?2 WHERE id=?1 AND image=''",
                params![creature.id, creature.image],
            )?;
        }
    } else {
        write_tags(db, creature)?;
    }
    Ok(added != 0)
}

fn write_tags(db: &Connection, creature: &CreatureTemplate) -> rusqlite::Result<()> {
    for (kind, values) in [
        ("biome", &creature.biomes),
        ("faction", &creature.factions),
        ("group", &creature.groups),
    ] {
        for name in values {
            db.execute(
                "INSERT INTO bestiary_tags(creature_id,kind,value) VALUES(?1,?2,?3)",
                params![creature.id, kind, name.trim().to_lowercase()],
            )?;
        }
    }
    Ok(())
}

fn term(value: &Option<String>) -> Option<String> {
    value
        .as_ref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
}

fn read_size(row: &rusqlite::Row, column: usize) -> rusqlite::Result<CreatureSize> {
    let value: String = row.get(column)?;
    serde_json::from_value(serde_json::Value::String(value)).map_err(|why| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(why),
        )
    })
}

fn rows(
    db: &Connection,
    query: &BestiaryQuery,
    limit: usize,
) -> Result<Vec<(CreatureTemplate, bool)>, BestiaryError> {
    query.validate().map_err(BestiaryError::Invalid)?;
    if let Some(id) = query.collection_id.as_deref() {
        collections::require_collection(db, id)?;
    }
    let filters = FILTERS.replace("{visible}", &world_books::visible("?1"));
    let image = world_books::image("?1");
    let mut stmt = db.prepare(&format!("SELECT c.payload,
        (CASE WHEN ?11 IS NULL THEN {image} ELSE coalesce(m.image,c.image) END)<>'' {filters}"))?;
    let mut matches = stmt.query(params![
        query.world_id,
        term(&query.q),
        term(&query.biome),
        term(&query.faction),
        term(&query.group),
        query.min_strength,
        query.max_strength,
        query.aggression,
        limit as i64,
        query.offset.unwrap_or_default() as i64,
        query.collection_id,
        query.size.map(CreatureSize::as_str),
        query.creature_type
    ])?;
    let mut result = Vec::new();
    while let Some(row) = matches.next()? {
        let payload: String = row.get(0)?;
        result.push((serde_json::from_str(&payload)?, row.get(1)?));
    }
    Ok(result)
}

fn page(
    db: &Connection,
    query: &BestiaryQuery,
) -> Result<(Vec<(CreatureTemplate, bool)>, bool), BestiaryError> {
    let limit = query.limit.unwrap_or(50);
    query.validate().map_err(BestiaryError::Invalid)?;
    let mut result = rows(db, query, limit + 1)?;
    let more = result.len() > limit;
    result.truncate(limit);
    Ok((result, more))
}

fn creature_by_id(
    db: &Connection,
    world_id: Option<&str>,
    id: &str,
) -> Result<Option<CreatureTemplate>, BestiaryError> {
    if !valid_id(id) {
        return Err(BestiaryError::Invalid("invalid creature id".into()));
    }
    let image = world_books::image("?2");
    let visible = world_books::visible("?2");
    let stored=db.query_row(&format!("SELECT c.payload,{image} FROM bestiary_creatures c
        LEFT JOIN bestiary_scope_art a ON a.creature_id=c.id AND a.scope=?2 WHERE c.id=?1 AND
        {visible}"),
        params![id,world_id],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?))).optional()?;
    stored
        .map(|(payload, image)| {
            let mut creature: CreatureTemplate = serde_json::from_str(&payload)?;
            creature.image = image;
            Ok(creature)
        })
        .transpose()
}

impl DialogStore {
    pub fn bestiary_creature_types(&self) -> Result<Vec<String>, BestiaryError> {
        let db = self.connect()?;
        let mut stmt = db.prepare("SELECT DISTINCT json_extract(payload,'$.creature_type') FROM bestiary_creatures WHERE json_type(payload,'$.creature_type')='text'")?;
        let mut types: BTreeSet<String> = STANDARD_CREATURE_TYPES
            .into_iter()
            .map(String::from)
            .collect();
        for key in stmt.query_map([], |row| row.get::<_, String>(0))? {
            types.insert(key?);
        }
        Ok(types.into_iter().collect())
    }

    pub fn assigned_bestiary(
        &self,
        world_id: &str,
        max_bytes: usize,
    ) -> Result<Vec<CreatureTemplate>, BestiaryError> {
        let db = self.connect()?;
        let mut stmt=db.prepare("SELECT c.payload,coalesce(a.image,c.image) FROM bestiary_scopes s
            JOIN bestiary_creatures c ON c.id=s.creature_id LEFT JOIN bestiary_scope_art a ON a.creature_id=c.id AND a.scope=s.scope WHERE s.scope=?1 ORDER BY c.id")?;
        let mut selected = stmt.query([world_id])?;
        let mut bytes = 0;
        let mut templates = Vec::new();
        while let Some(row) = selected.next()? {
            let payload: String = row.get(0)?;
            let image: String = row.get(1)?;
            bytes += payload.len() + image.len();
            if bytes > max_bytes {
                return Err(BestiaryError::Invalid(
                    "assigned creatures exceed the world archive size limit".into(),
                ));
            }
            let mut creature: CreatureTemplate = serde_json::from_str(&payload)?;
            creature.image = image;
            templates.push(creature);
        }
        Ok(templates)
    }

    pub fn replace_world_bestiary_with<T, E>(
        &self,
        world_id: &str,
        creatures: &[CreatureTemplate],
        install: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<BestiaryError>,
    {
        self.restore_world_bestiaries(world_id, creatures, &[], &[], install)
    }

    pub fn restore_world_bestiaries<T, E>(
        &self,
        world_id: &str,
        creatures: &[CreatureTemplate],
        book_ids: &[String],
        books: &[gml_world::bestiary::CollectionPack],
        install: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<BestiaryError>,
    {
        let mut db = self.connect().map_err(BestiaryError::from)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(BestiaryError::from)?;
        for pack in books {
            collections::restore_missing_collection(&tx, pack)?;
        }
        world_books::set(&tx, world_id, book_ids)?;
        tx.execute("DELETE FROM bestiary_scopes WHERE scope=?1", [world_id])
            .map_err(BestiaryError::from)?;
        tx.execute("DELETE FROM bestiary_scope_art WHERE scope=?1", [world_id])
            .map_err(BestiaryError::from)?;
        for creature in creatures {
            creature.validate().map_err(BestiaryError::Invalid)?;
            if insert_or_match_creature(&tx, creature, false)? {
                collections::attach_default(&tx, &creature.id).map_err(BestiaryError::from)?;
            }
            attach_scope(&tx, &creature.id, world_id).map_err(BestiaryError::from)?;
            tx.execute(
                "INSERT INTO bestiary_scope_art(scope,creature_id,image)
                VALUES (?1,?2,?3)",
                params![world_id, creature.id, creature.image],
            )
            .map_err(BestiaryError::from)?;
        }
        let installed = install()?;
        tx.commit().map_err(BestiaryError::from)?;
        Ok(installed)
    }

    pub fn bestiary_page(
        &self,
        query: &BestiaryQuery,
    ) -> Result<(Vec<(CreatureTemplate, bool)>, bool), BestiaryError> {
        page(&self.connect()?, query)
    }

    pub fn bestiary_display_page(
        &self,
        query: &BestiaryQuery,
    ) -> Result<
        (
            Vec<(CreatureTemplate, bool)>,
            bool,
            std::collections::BTreeMap<String, String>,
        ),
        BestiaryError,
    > {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let (cards, more) = page(&tx, query)?;
        let ids = cards
            .iter()
            .filter(|(_, has_art)| !has_art)
            .map(|(card, _)| card.id.as_str())
            .collect::<Vec<_>>();
        let statuses = portraits::statuses(
            &tx,
            &ids,
            query.collection_id.as_deref(),
            query.world_id.as_deref(),
        )?;
        Ok((cards, more, statuses))
    }

    pub fn import_bestiary(
        &self,
        world_id: Option<&str>,
        pack: &BestiaryPack,
    ) -> Result<(), BestiaryError> {
        self.publish_bestiary(world_id, pack, None)
    }

    pub fn publish_bestiary(
        &self,
        world_id: Option<&str>,
        pack: &BestiaryPack,
        portrait_binding: Option<&gml_llm::ModelBinding>,
    ) -> Result<(), BestiaryError> {
        pack.validate().map_err(BestiaryError::Invalid)?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for creature in &pack.creatures {
            if save_creature(&tx, creature, world_id.unwrap_or(""))? {
                portraits::enqueue(&tx, creature, None, portrait_binding)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn bestiary_creature(
        &self,
        world_id: Option<&str>,
        id: &str,
    ) -> Result<Option<CreatureTemplate>, BestiaryError> {
        creature_by_id(&self.connect()?, world_id, id)
    }

    pub fn set_bestiary_image(&self, id: &str, data: &str) -> Result<(), BestiaryError> {
        if !valid_id(id) {
            return Err(BestiaryError::Invalid("invalid creature id".into()));
        }
        if !data.is_empty() {
            gml_world::bestiary::image_bytes(data).map_err(BestiaryError::Invalid)?;
        }
        if self.connect()?.execute(
            "UPDATE bestiary_creatures SET image=?2 WHERE id=?1",
            params![id, data],
        )? == 0
        {
            return Err(BestiaryError::Missing(id.into()));
        }
        Ok(())
    }

    pub fn export_bestiary(
        &self,
        query: &BestiaryQuery,
        ids: Option<&[String]>,
    ) -> Result<BestiaryPack, BestiaryError> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let ids = match ids {
            Some(ids)
                if !ids.is_empty()
                    && ids.len() <= MAX_PACK_SIZE
                    && ids.iter().collect::<BTreeSet<_>>().len() == ids.len() =>
            {
                ids.to_vec()
            }
            Some(_) => {
                return Err(BestiaryError::Invalid(format!(
                    "select 1 to {MAX_PACK_SIZE} distinct ids"
                )))
            }
            None => {
                let selected = rows(&tx, query, MAX_PACK_SIZE + 1)?;
                if selected.len() > MAX_PACK_SIZE {
                    return Err(BestiaryError::Invalid(
                        "select a smaller group for export".into(),
                    ));
                }
                selected
                    .into_iter()
                    .map(|(creature, _)| creature.id)
                    .collect()
            }
        };
        let mut creatures = Vec::new();
        let mut size = 0;
        for id in ids {
            let mut creature = creature_by_id(&tx, query.world_id.as_deref(), &id)?
                .ok_or_else(|| BestiaryError::Missing(id.clone()))?;
            if let Some(collection) = &query.collection_id {
                creature = collections::member(&tx, collection, &id)?;
            }
            size += creature.image.len();
            if size > MAX_PACK_BYTES {
                return Err(BestiaryError::Invalid(
                    "select a smaller group for export".into(),
                ));
            }
            creatures.push(creature);
        }
        let pack = BestiaryPack::new(creatures);
        pack.validate().map_err(BestiaryError::Invalid)?;
        Ok(pack)
    }
}

impl BestiaryCatalog for DialogStore {
    fn creature_types(&self) -> Result<Vec<String>, String> {
        self.bestiary_creature_types().map_err(|e| e.to_string())
    }
    fn search(&self, query: &BestiaryQuery) -> Result<Vec<CreatureTemplate>, String> {
        self.bestiary_page(query)
            .map(|(rows, _)| rows.into_iter().map(|(c, _)| c).collect())
            .map_err(|e| e.to_string())
    }
    fn import(&self, world_id: Option<&str>, pack: &BestiaryPack) -> Result<(), String> {
        self.import_bestiary(world_id, pack)
            .map_err(|e| e.to_string())
    }
    fn get(&self, world_id: Option<&str>, id: &str) -> Result<Option<CreatureTemplate>, String> {
        self.bestiary_creature(world_id, id)
            .map_err(|e| e.to_string())
    }
    fn for_encounter(
        &self,
        world_id: &str,
        id: &str,
    ) -> Result<Option<(CreatureTemplate, bool)>, String> {
        self.bestiary_for_encounter(world_id, id)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_starters_gain_loot_once_and_remain_compatible_with_old_packs() {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        let mut original = creature_by_id(&db, None, "deer").unwrap().unwrap();
        original.creature_type = None;
        original.loot_quality = None;
        original.loot_type = None;
        original.loot_notes = None;
        db.execute(
            "UPDATE bestiary_creatures SET payload=?1 WHERE id='deer'",
            [template_metadata(&original).unwrap()],
        )
        .unwrap();
        db.execute(
            "DELETE FROM bestiary_migrations WHERE name='starter_loot_v1'",
            [],
        )
        .unwrap();
        initialize(&db).unwrap();
        let upgraded = creature_by_id(&db, None, "deer").unwrap().unwrap();
        assert_eq!(upgraded.creature_type.as_deref(), Some("beast"));
        assert!(upgraded.loot_notes.is_some());
        save_creature(&db, &original, "woods").unwrap();
        original.loot_type = Some(gml_world::bestiary::LootType::None);
        assert!(matches!(
            save_creature(&db, &original, "woods"),
            Err(BestiaryError::Conflict(_))
        ));
        db.execute(
            "UPDATE bestiary_creatures SET payload=?1 WHERE id='deer'",
            [template_metadata(&original).unwrap()],
        )
        .unwrap();
        initialize(&db).unwrap();
        assert_eq!(
            creature_by_id(&db, None, "deer")
                .unwrap()
                .unwrap()
                .loot_type,
            original.loot_type
        );
    }

    #[test]
    fn existing_starters_gain_art_once_and_keep_the_authors_changes() {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db.execute("DELETE FROM bestiary_migrations", []).unwrap();
        db.execute("UPDATE bestiary_creatures SET image='' WHERE id='deer'", [])
            .unwrap();
        let custom = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==";
        db.execute(
            "UPDATE bestiary_creatures SET image=?1 WHERE id='dragon'",
            [custom],
        )
        .unwrap();
        initialize(&db).unwrap();
        let read = |id| creature_by_id(&db, None, id).unwrap().unwrap().image;
        assert!(read("deer").starts_with("data:image/webp;base64,"));
        assert_eq!(read("dragon"), custom);
        db.execute("UPDATE bestiary_creatures SET image='' WHERE id='deer'", [])
            .unwrap();
        initialize(&db).unwrap();
        assert!(read("deer").is_empty());
    }

    #[test]
    fn upgrades_legacy_starter_permissions_and_accepts_its_old_pack() {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        let mut dragon = creature_by_id(&db, None, "dragon").unwrap().unwrap();
        assert!(dragon
            .capabilities
            .iter()
            .any(|key| key == "ability.flight.wings"));
        dragon.capabilities.clear();
        db.execute(
            "DELETE FROM bestiary_migrations WHERE name='starter_capabilities_v1'",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE bestiary_creatures SET payload=?1 WHERE id='dragon'",
            [template_metadata(&dragon).unwrap()],
        )
        .unwrap();
        initialize(&db).unwrap();
        save_creature(&db, &dragon, "isles").unwrap();
        let mut unillustrated = dragon.clone();
        unillustrated.image.clear();
        save_creature(&db, &unillustrated, "forest").unwrap();
        let imported = creature_by_id(&db, Some("isles"), "dragon")
            .unwrap()
            .unwrap();
        assert_eq!(imported.image, dragon.image);
        assert!(imported
            .capabilities
            .iter()
            .any(|key| key == "ability.flight.wings"));
        dragon.strength = 1;
        assert!(matches!(
            save_creature(&db, &dragon, "isles"),
            Err(BestiaryError::Conflict(_))
        ));
    }
}
