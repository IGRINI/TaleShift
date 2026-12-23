use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::{DialogStore, StoreError};

pub(super) fn copy_chat_notes(
    db: &Connection,
    guest: &str,
    source: &str,
    destination: &str,
) -> Result<(), StoreError> {
    db.execute(
        "INSERT INTO character_notes (guest_id, owner, text, revision)
         SELECT guest_id, 'chat:' || ?3, text, revision FROM character_notes
         WHERE guest_id = ?1 AND owner = 'chat:' || ?2",
        [guest, source, destination],
    )?;
    Ok(())
}

fn owner(db: &Connection, guest: &str, chat: &str) -> Result<String, StoreError> {
    db.query_row(
        "SELECT coalesce(
            'character:' || nullif(json_extract(payload, '$.session.world.char_ref.id'), ''),
            'chat:' || chat_id
         ) FROM dialog_chats WHERE guest_id = ?1 AND chat_id = ?2",
        [guest, chat],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| StoreError::ChatNotFound(chat.into()))
}

fn read(db: &Connection, guest: &str, owner: &str) -> Result<(String, i64), StoreError> {
    Ok(db
        .query_row(
            "SELECT text, revision FROM character_notes WHERE guest_id = ?1 AND owner = ?2",
            [guest, owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

impl DialogStore {
    pub fn character_notes(&self, guest: &str, chat: &str) -> Result<(String, i64), StoreError> {
        let db = self.connect()?;
        read(&db, guest, &owner(&db, guest, chat)?)
    }

    pub fn save_character_notes(
        &self,
        guest: &str,
        chat: &str,
        text: &str,
        revision: i64,
    ) -> Result<Option<i64>, StoreError> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owner = owner(&tx, guest, chat)?;
        let (previous, current) = read(&tx, guest, &owner)?;
        if previous == text {
            return Ok(Some(current));
        }
        if current != revision {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO character_notes (guest_id, owner, text, revision) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (guest_id, owner) DO UPDATE SET text = excluded.text, revision = excluded.revision",
            rusqlite::params![guest, owner, text, current + 1],
        )?;
        tx.commit()?;
        Ok(Some(current + 1))
    }
}
