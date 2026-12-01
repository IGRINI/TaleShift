use crate::{DialogRuntime, DialogStore, StoreError};
use gml_world::{bestiary::image_bytes, World};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

pub(super) fn initialize(connection: &Connection) -> Result<(), StoreError> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS encounter_art (
        guest_id TEXT NOT NULL, digest TEXT NOT NULL, mime TEXT NOT NULL, bytes BLOB NOT NULL,
        PRIMARY KEY(guest_id,digest))",
    )?;
    Ok(())
}

pub(super) fn remember(db: &Connection, guest: &str, world: &World) -> Result<(), StoreError> {
    for (digest, uri) in world.observed_creature_images() {
        let known: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM encounter_art WHERE guest_id=?1 AND digest=?2)",
            params![guest, digest],
            |row| row.get(0),
        )?;
        if !known {
            let (mime, bytes) = image_bytes(uri).map_err(StoreError::Payload)?;
            db.execute("INSERT OR IGNORE INTO encounter_art(guest_id,digest,mime,bytes) VALUES(?1,?2,?3,?4)",
                params![guest,digest,mime,bytes])?;
        }
    }
    Ok(())
}

pub(super) fn migrate_transcript(value: &mut Value, world: &mut World) {
    match value {
        Value::Array(values) => {
            for v in values {
                migrate_transcript(v, world)
            }
        }
        Value::Object(map) => {
            if let Some(rows) = map.get_mut("creatures").and_then(Value::as_array_mut) {
                for row in rows {
                    if let (Some(id), Some(species), Some(image)) = (
                        row["id"].as_str(),
                        row["template_id"].as_str(),
                        row["image"].as_str(),
                    ) {
                        if row["image_pending"] == true {
                            if let Some(url) = world.observed_creature_portrait(id, species) {
                                row.as_object_mut().unwrap().remove("image_pending");
                                row["image"] = Value::String(url);
                            }
                        } else if image.starts_with("data:image/") {
                            row["image"] = Value::String(
                                world
                                    .legacy_creature_image(id, species, image)
                                    .unwrap_or_default(),
                            );
                        }
                    }
                }
            }
            for v in map.values_mut() {
                migrate_transcript(v, world);
            }
        }
        _ => {}
    }
}

impl DialogStore {
    pub(super) fn resolve_first_portraits(&self, rt: &mut DialogRuntime) -> Result<(), StoreError> {
        let pending: std::collections::BTreeSet<String> = rt
            .session
            .world
            .pending_creature_portraits()
            .map(str::to_owned)
            .collect();
        if pending.is_empty() {
            return Ok(());
        }
        let db = self.connect()?;
        let mut changed = false;
        for id in pending {
            if let Some(image) = crate::bestiary::portraits::first_image(&db, &id)? {
                rt.session
                    .world
                    .finish_creature_portrait(&id, image)
                    .map_err(StoreError::Payload)?;
                changed = true;
            }
        }
        if changed {
            for row in &mut rt.transcript {
                migrate_transcript(row, &mut rt.session.world);
            }
            remember(&db, &rt.guest_id, &rt.session.world)?;
        }
        Ok(())
    }

    pub fn remember_encounter_images(&self, guest: &str, world: &World) -> Result<(), StoreError> {
        if world.creatures.is_empty() {
            return Ok(());
        }
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        remember(&tx, guest, world)?;
        tx.commit()?;
        Ok(())
    }

    pub fn observed_encounter_image(
        &self,
        guest: &str,
        digest: &str,
    ) -> Result<Option<(String, Vec<u8>)>, StoreError> {
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Ok(None);
        }
        Ok(self
            .connect()?
            .query_row(
                "SELECT mime,bytes FROM encounter_art WHERE guest_id=?1 AND digest=?2",
                params![guest, digest],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }
}
