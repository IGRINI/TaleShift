use gml_llm::ModelBinding;
use rusqlite::{params, OptionalExtension, TransactionBehavior};

use crate::{
    active_chat_id, checkpoint_turns, clean_metadata_text, insert_inherited_checkpoint,
    load_inherited_branch_checkpoints, new_chat_id, set_active_chat, DialogStore, StoreError,
};

impl DialogStore {
    pub fn fork_chat_with_model(
        &self,
        guest: &str,
        source: &str,
        binding: &ModelBinding,
    ) -> Result<String, StoreError> {
        if self.connector_registry.is_none() {
            return Err(StoreError::Other(
                "a connector registry is required to copy a chat to another provider".into(),
            ));
        }
        let _active = self
            .active_state_lock
            .lock()
            .expect("active-state mutex poisoned");
        let mut con = self.connect()?;
        let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (payload, title): (String, String) = tx
            .query_row(
                "SELECT payload, title FROM dialog_chats WHERE guest_id = ?1 AND chat_id = ?2",
                params![guest, source],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StoreError::ChatNotFound(source.into()))?;
        if active_chat_id(&tx, guest)?.as_deref() != Some(source) {
            return Err(StoreError::HistoryChanged {
                chat_id: source.into(),
            });
        }
        let id = new_chat_id(&tx, guest)?;
        let model = clean_metadata_text(binding.model_id(), 44);
        let title = format!(
            "{} — {model}",
            clean_metadata_text(&title, 77 - model.chars().count())
        );
        let restore = |snapshot: &str| {
            self.restore_runtime(
                guest,
                &id,
                snapshot,
                title.clone(),
                String::new(),
                String::new(),
                String::new(),
                Some(binding),
            )
        };
        let mut copy = restore(&payload)?;
        self.save_in_transaction(&tx, &mut copy)?;
        crate::character_notes::copy_chat_notes(&tx, guest, source, &id)?;
        for checkpoint in load_inherited_branch_checkpoints(
            &tx,
            guest,
            source,
            copy.turn_count.saturating_add(1),
        )? {
            let snapshot = restore(&checkpoint.snapshot)?.payload_json();
            insert_inherited_checkpoint(&tx, guest, &id, checkpoint, snapshot)?;
        }
        copy.rewindable_turns = checkpoint_turns(&tx, guest, &id)?;
        set_active_chat(&tx, guest, &id)?;
        tx.commit()?;
        self.cache_put(copy);
        Ok(id)
    }
}
