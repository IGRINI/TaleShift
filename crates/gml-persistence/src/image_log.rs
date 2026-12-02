use std::collections::BTreeMap;

use gml_llm::ImageReference;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{DialogStore, StoreError};

pub(super) fn initialize(connection: &Connection) -> Result<(), StoreError> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS image_debug_blobs (
            digest TEXT PRIMARY KEY, media_type TEXT NOT NULL, data BLOB NOT NULL
        );
        CREATE TABLE IF NOT EXISTS image_debug_inputs (
            request_id INTEGER NOT NULL, attempt INTEGER NOT NULL, ordinal INTEGER NOT NULL,
            provider TEXT NOT NULL, source TEXT NOT NULL, prepared TEXT,
            PRIMARY KEY (request_id, attempt, ordinal)
        );",
    )?;
    Ok(())
}

fn store_blob(db: &Connection, bytes: &[u8], media_type: &str) -> Result<String, StoreError> {
    let digest = format!("{:x}", Sha256::digest(bytes));
    db.execute(
        "INSERT OR IGNORE INTO image_debug_blobs (digest, media_type, data) VALUES (?1, ?2, ?3)",
        params![digest, media_type, bytes],
    )?;
    Ok(digest)
}

#[derive(Serialize)]
struct Inputs {
    attempt: u32,
    provider: String,
    urls: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    prepared_urls: Vec<String>,
}

fn attach_inputs(db: &Connection, entries: &mut [Value]) -> Result<(), StoreError> {
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else {
        return Ok(());
    };
    let mut statement = db.prepare(
        "SELECT request_id, attempt, provider, source, prepared FROM image_debug_inputs
         WHERE request_id BETWEEN ?1 AND ?2 ORDER BY request_id, attempt, ordinal",
    )?;
    let mut rows = statement.query(params![last["id"].as_i64(), first["id"].as_i64()])?;
    let mut all = BTreeMap::<i64, BTreeMap<u32, Inputs>>::new();
    let url = |digest: String| format!("/images/debug/references/{digest}");
    while let Some(row) = rows.next()? {
        let attempt = row.get(1)?;
        let provider = row.get(2)?;
        let inputs = all
            .entry(row.get(0)?)
            .or_default()
            .entry(attempt)
            .or_insert_with(|| Inputs {
                attempt,
                provider,
                urls: Vec::new(),
                prepared_urls: Vec::new(),
            });
        inputs.urls.push(url(row.get(3)?));
        if let Some(digest) = row.get(4)? {
            inputs.prepared_urls.push(url(digest));
        }
    }
    for entry in entries {
        if let Some(inputs) = entry["id"].as_i64().and_then(|id| all.remove(&id)) {
            entry["reference_attempts"] =
                serde_json::json!(inputs.into_values().collect::<Vec<_>>());
        }
    }
    Ok(())
}

impl DialogStore {
    pub fn append_image_log_entry(&self, entry: &Value) -> Result<i64, StoreError> {
        let connection = self.connect()?;
        connection.execute(
            "INSERT INTO image_request_log (entry) VALUES (?1)",
            [entry.to_string()],
        )?;
        Ok(connection.last_insert_rowid())
    }

    pub fn finish_image_log_entry(&self, id: i64, outcome: &Value) -> Result<(), StoreError> {
        self.connect()?.execute(
            "UPDATE image_request_log SET entry = json_patch(entry, ?2) WHERE id = ?1",
            params![id, outcome.to_string()],
        )?;
        Ok(())
    }

    pub fn image_log_entries(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Value>, StoreError> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT id, entry FROM image_request_log WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let mut rows = statement.query(params![before.unwrap_or(i64::MAX), limit])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let raw: String = row.get(1)?;
            let mut entry: Map<String, Value> = serde_json::from_str(&raw)
                .map_err(|error| StoreError::Payload(error.to_string()))?;
            entry.insert("id".into(), Value::from(row.get::<_, i64>(0)?));
            entries.push(Value::Object(entry));
        }
        attach_inputs(&connection, &mut entries)?;
        Ok(entries)
    }

    pub fn clear_image_log(&self) -> Result<(), StoreError> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("DELETE FROM image_debug_inputs; DELETE FROM image_debug_blobs; DELETE FROM image_request_log;")?;
        tx.commit()?;
        Ok(())
    }

    pub fn record_image_log_inputs(
        &self,
        id: i64,
        attempt: u32,
        provider: &str,
        images: &[ImageReference],
    ) -> Result<bool, StoreError> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM image_request_log WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !present {
            return Ok(false);
        }
        for (ordinal, image) in images.iter().enumerate() {
            let digest = store_blob(&tx, &image.bytes, &image.media_type)?;
            tx.execute(
                "INSERT INTO image_debug_inputs (request_id, attempt, ordinal, provider, source)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, attempt, ordinal, provider, digest],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn record_prepared_image_inputs(
        &self,
        id: i64,
        attempt: u32,
        images: &[Option<Vec<u8>>],
    ) -> Result<(), StoreError> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (ordinal, bytes) in images.iter().enumerate() {
            let source: Option<String> = tx.query_row(
                "SELECT source FROM image_debug_inputs WHERE request_id=?1 AND attempt=?2 AND ordinal=?3",
                params![id, attempt, ordinal], |r| r.get(0),
            ).optional()?;
            let Some(source) = source else { return Ok(()) };
            let digest = match bytes {
                Some(bytes) => store_blob(&tx, bytes, "image/png")?,
                None => source,
            };
            tx.execute(
                "UPDATE image_debug_inputs SET prepared=?4 WHERE request_id=?1 AND attempt=?2 AND ordinal=?3",
                params![id, attempt, ordinal, digest],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn image_log_reference(
        &self,
        digest: &str,
    ) -> Result<Option<(String, Vec<u8>)>, StoreError> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT media_type, data FROM image_debug_blobs WHERE digest=?1",
                [digest],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }
}
