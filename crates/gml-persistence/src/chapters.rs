use gml_orchestrator::chapters::Handoff;
use gml_types::ContentLocale;
use rusqlite::{params, TransactionBehavior};

use crate::{
    active_chat_id, chat_exists, chat_search, clean_metadata_text, set_active_chat,
    upsert_turn_checkpoint, DialogRuntime, DialogStore, StoreError, TurnCheckpoint,
};

pub struct ChapterSource(pub(crate) String);

pub struct ChapterCommit {
    source: String,
    destination: String,
    guest: String,
    expected: ChapterSource,
    old_title: String,
    title: String,
    save: chat_search::ChatSearchDocument,
    turn: i64,
}

impl DialogStore {
    pub fn stage_chapter(
        &self,
        rt: &mut DialogRuntime,
        expected: ChapterSource,
        handoff: Handoff,
    ) -> Result<ChapterCommit, StoreError> {
        let source = rt.chat_id.clone();
        let destination = self.new_chat_id(&rt.guest_id)?;
        let (autosave, chapter) = match rt.session.world.world_canon.content_locale {
            ContentLocale::Russian => ("Автосохранение", "Глава"),
            ContentLocale::English => ("Autosave", "Chapter"),
        };
        let number = rt.session.chapters.len() + 1;
        let old_title = rt.title.clone();
        let title = clean_metadata_text(
            &format!("{autosave} · {chapter} {number} · {}", handoff.story.title),
            80,
        );
        let save = chat_search::ChatSearchDocument::from_payload(
            &rt.guest_id,
            &source,
            &title,
            &rt.preview,
            rt.turn_count,
            &expected.0,
            &rt.created_at,
            &rt.updated_at,
        );
        let campaign = [
            &rt.session.world.story_title,
            &rt.session.world.scene.title,
            &rt.title,
        ]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .map(String::as_str)
        .unwrap_or_default();
        rt.title = clean_metadata_text(&format!("{chapter} {} · {campaign}", number + 1), 80);
        rt.session
            .start_chapter(handoff, source.clone(), rt.turn_count);
        rt.chat_id = destination.clone();
        rt.rewindable_turns.clear();
        rt.transcript.retain(|row| {
            row["turn"].as_i64() == Some(rt.turn_count) && row["event"]["kind"] == "player_options"
        });
        rt.visual_assets
            .pending
            .retain(|_, job| job["task"].get("Picture").is_none());
        Ok(ChapterCommit {
            source,
            destination,
            expected,
            save,
            old_title,
            title,
            guest: rt.guest_id.clone(),
            turn: rt.turn_count,
        })
    }

    pub fn commit_chapter(
        &self,
        mut rt: DialogRuntime,
        commit: ChapterCommit,
        checkpoint: Option<TurnCheckpoint>,
    ) -> Result<(), StoreError> {
        let _active = self
            .active_state_lock
            .lock()
            .expect("active-state mutex poisoned");
        let mut con = self.connect()?;
        let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let guest = &commit.guest;
        let source = &commit.source;
        let expected_turn = commit.turn + i64::from(checkpoint.is_some());
        if rt.guest_id != *guest || rt.chat_id != commit.destination || rt.turn_count != expected_turn
            || checkpoint.as_ref().is_some_and(|cp| cp.turn != expected_turn)
            || active_chat_id(&tx, guest)?.as_deref() != Some(source)
            || chat_exists(&tx, guest, &rt.chat_id)?
            || tx.execute(
                "UPDATE dialog_chats SET title = ?1
                 WHERE guest_id = ?2 AND chat_id = ?3 AND payload = ?4 AND COALESCE(title, '') = ?5",
                params![commit.title, guest, source, commit.expected.0, commit.old_title],
            )? != 1
        {
            return Err(StoreError::HistoryChanged { chat_id: source.clone() });
        }
        chat_search::upsert_document(&tx, &commit.save)?;
        self.save_in_transaction(&tx, &mut rt)?;
        crate::character_notes::copy_chat_notes(&tx, guest, source, &rt.chat_id)?;
        if let Some(cp) = checkpoint {
            upsert_turn_checkpoint(&tx, &rt, &cp)?;
            tx.execute(
                "INSERT INTO dialog_history_turn_receipts
                 (guest_id, source_chat_id, request_id, kind, source_turn, destination_chat_id, player_text, created_at)
                 VALUES (?1, ?2, ?3, 'chapter', ?4, ?5, ?6, datetime('now'))",
                params![guest, source, cp.request_id, cp.turn, rt.chat_id,
                    cp.submitted_text.as_ref().unwrap_or(&cp.player_text)],
            )?;
            rt.rewindable_turns = vec![cp.turn];
        }
        set_active_chat(&tx, guest, &rt.chat_id)?;
        tx.commit()?;
        self.cache_remove(guest, source);
        self.cache_put(rt);
        Ok(())
    }
}
