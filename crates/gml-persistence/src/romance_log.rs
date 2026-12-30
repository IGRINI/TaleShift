use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;

use crate::{DialogStore, StoreError};

const KEEP: usize = 150;

pub(super) fn initialize(db: &Connection) -> Result<(), StoreError> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS romance_debug_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            guest_id TEXT NOT NULL, chat_id TEXT NOT NULL,
            header TEXT NOT NULL, detail TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS romance_debug_page ON romance_debug_log(guest_id, chat_id, id);
        CREATE TRIGGER IF NOT EXISTS delete_romance_debug AFTER DELETE ON dialog_chats
        BEGIN
            DELETE FROM romance_debug_log WHERE guest_id = OLD.guest_id AND chat_id = OLD.chat_id;
        END;",
    )?;
    Ok(())
}

pub(super) fn clear(db: &Connection, guest: &str, chat: &str) -> Result<(), StoreError> {
    db.execute(
        "DELETE FROM romance_debug_log WHERE guest_id=?1 AND chat_id=?2",
        params![guest, chat],
    )?;
    Ok(())
}

fn decode(id: i64, raw: &str) -> Result<Value, StoreError> {
    let mut value: Value =
        serde_json::from_str(raw).map_err(|err| StoreError::Payload(err.to_string()))?;
    value
        .as_object_mut()
        .ok_or_else(|| StoreError::Payload("Invalid scene log entry".to_owned()))?
        .insert("id".into(), Value::from(id));
    Ok(value)
}

impl DialogStore {
    pub fn write_romance_log(
        &self,
        guest: &str,
        chat: &str,
        id: Option<i64>,
        header: &Value,
        detail: &Value,
    ) -> Result<Option<i64>, StoreError> {
        let mut db = self.connect()?;
        if let Some(id) = id {
            db.execute(
                "UPDATE romance_debug_log SET header=?4, detail=?5 WHERE guest_id=?1 AND chat_id=?2 AND id=?3",
                params![guest, chat, id, header.to_string(), detail.to_string()],
            )?;
            return Ok(Some(id));
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !crate::chat_exists(&tx, guest, chat)? {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO romance_debug_log(guest_id,chat_id,header,detail) VALUES(?1,?2,?3,?4)",
            params![guest, chat, header.to_string(), detail.to_string()],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "DELETE FROM romance_debug_log WHERE guest_id=?1 AND chat_id=?2 AND id <= (
                SELECT id FROM romance_debug_log WHERE guest_id=?1 AND chat_id=?2
                ORDER BY id DESC LIMIT 1 OFFSET ?3
            )",
            params![guest, chat, KEEP],
        )?;
        tx.commit()?;
        Ok(Some(id))
    }

    pub fn romance_log_page(
        &self,
        guest: &str,
        chat: &str,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Value>, StoreError> {
        let db = self.connect()?;
        let mut stmt = db.prepare(
            "SELECT id, header FROM romance_debug_log
             WHERE guest_id=?1 AND chat_id=?2 AND id < ?3 ORDER BY id DESC LIMIT ?4",
        )?;
        let mut rows = stmt.query(params![guest, chat, before.unwrap_or(i64::MAX), limit])?;
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            page.push(decode(row.get(0)?, &row.get::<_, String>(1)?)?);
        }
        Ok(page)
    }

    pub fn romance_log_detail(
        &self,
        guest: &str,
        chat: &str,
        id: i64,
    ) -> Result<Option<Value>, StoreError> {
        self.connect()?
            .query_row(
                "SELECT detail FROM romance_debug_log WHERE guest_id=?1 AND chat_id=?2 AND id=?3",
                params![guest, chat, id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|s| decode(id, &s))
            .transpose()
    }

    pub fn clear_romance_log(&self, guest: &str, chat: &str) -> Result<(), StoreError> {
        clear(&self.connect()?, guest, chat)
    }
}
