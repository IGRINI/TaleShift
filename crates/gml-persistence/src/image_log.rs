use rusqlite::params;
use serde_json::{Map, Value};

use crate::{DialogStore, StoreError};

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
        Ok(entries)
    }

    pub fn clear_image_log(&self) -> Result<(), StoreError> {
        self.connect()?
            .execute("DELETE FROM image_request_log", [])?;
        Ok(())
    }
}
