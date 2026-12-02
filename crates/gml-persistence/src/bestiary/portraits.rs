use super::{creature_by_id, BestiaryError};
use crate::DialogStore;
use gml_llm::ModelBinding;
use gml_world::bestiary::{CreatureSize, CreatureTemplate, DEFAULT_COLLECTION_ID};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, BestiaryError>;

pub(super) fn initialize(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS bestiary_prepared_prompts (
            source_key TEXT PRIMARY KEY, prompt TEXT NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS bestiary_portrait_jobs (
            species TEXT PRIMARY KEY, book TEXT, binding TEXT NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending', attempts INTEGER NOT NULL DEFAULT 0,
            available_at INTEGER NOT NULL DEFAULT 0, token TEXT, waiting INTEGER NOT NULL DEFAULT 0,
            first_image TEXT
        );
        CREATE INDEX IF NOT EXISTS bestiary_portrait_schedule ON bestiary_portrait_jobs(state,available_at);
        CREATE TRIGGER IF NOT EXISTS bestiary_portrait_canonical AFTER UPDATE OF image ON bestiary_creatures BEGIN
            UPDATE bestiary_portrait_jobs SET state='done',first_image=NEW.image,token=NULL
              WHERE species=NEW.id AND waiting=1 AND state<>'done';
            DELETE FROM bestiary_portrait_jobs WHERE species=NEW.id AND state<>'done';
        END;
        CREATE TRIGGER IF NOT EXISTS bestiary_portrait_member AFTER UPDATE OF image ON bestiary_members
          WHEN NEW.image IS NOT NULL BEGIN
            DELETE FROM bestiary_portrait_jobs WHERE species=NEW.creature_id AND book=NEW.collection_id AND state<>'done';
        END;
        CREATE TRIGGER IF NOT EXISTS bestiary_portrait_member_removed AFTER DELETE ON bestiary_members BEGIN
            DELETE FROM bestiary_portrait_jobs WHERE species=OLD.creature_id AND book=OLD.collection_id AND state<>'done';
        END;
    ")
}

pub(super) fn enqueue(
    db: &Connection,
    card: &CreatureTemplate,
    book: Option<&str>,
    binding: Option<&ModelBinding>,
) -> Result<()> {
    if let Some(binding) = binding.filter(|_| card.image.is_empty()) {
        db.execute(
            "INSERT INTO bestiary_portrait_jobs(species,book,binding,available_at) VALUES(?1,?2,?3,unixepoch())",
            params![card.id, book, serde_json::to_string(binding)?],
        )?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub struct PortraitBrief {
    pub description: String,
    pub style: String,
    pub size: CreatureSize,
}

fn brief(db: &Connection, species: &str) -> Result<Option<PortraitBrief>> {
    let row = db.query_row(
        "SELECT coalesce(nullif(m.image_prompt,''),json_extract(c.payload,'$.name')||'. '||json_extract(c.payload,'$.description')),
                coalesce(b.style_override,''),json_extract(c.payload,'$.size')
         FROM bestiary_portrait_jobs j JOIN bestiary_creatures c ON c.id=j.species
         LEFT JOIN bestiary_members m ON m.creature_id=c.id AND m.collection_id=j.book
         LEFT JOIN bestiary_collections b ON b.id=m.collection_id
         WHERE j.species=?1 AND j.state='pending' AND c.image='' AND
               (j.book IS NULL OR (b.id IS NOT NULL AND m.image IS NULL))",
        [species], |r| Ok((r.get(0)?,r.get(1)?,r.get::<_,String>(2)?)),
    ).optional()?;
    row.map(|(description, style, size)| {
        Ok(PortraitBrief {
            description,
            style,
            size: serde_json::from_value(serde_json::Value::String(size))?,
        })
    })
    .transpose()
}

pub struct PortraitJob {
    pub species: String,
    pub book: Option<String>,
    pub binding: ModelBinding,
    pub brief: PortraitBrief,
    token: String,
}

pub enum NextPortrait {
    Draw(PortraitJob),
    Wait(u64),
    Idle,
}

pub enum PortraitOutcome<'a> {
    Drawn(&'a str),
    Failed { retryable: bool },
}

impl DialogStore {
    pub fn bestiary_prepared_prompt(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .connect()?
            .query_row(
                "SELECT prompt FROM bestiary_prepared_prompts WHERE source_key=?1",
                [key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn save_bestiary_prepared_prompt(&self, key: &str, prompt: String) -> Result<String> {
        let db = self.connect()?;
        if db.execute(
            "INSERT INTO bestiary_prepared_prompts(source_key,prompt) VALUES(?1,?2)
             ON CONFLICT(source_key) DO NOTHING",
            params![key, prompt],
        )? != 0
        {
            return Ok(prompt);
        }
        Ok(db.query_row(
            "SELECT prompt FROM bestiary_prepared_prompts WHERE source_key=?1",
            [key],
            |row| row.get(0),
        )?)
    }

    pub fn next_bestiary_portrait(&self) -> Result<NextPortrait> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        loop {
            let claimed = tx.query_row(
                "UPDATE bestiary_portrait_jobs SET token=lower(hex(randomblob(16))),available_at=unixepoch()+60
                 WHERE rowid=(SELECT rowid FROM bestiary_portrait_jobs WHERE state='pending' AND available_at<=unixepoch()
                            ORDER BY available_at,rowid LIMIT 1)
                 RETURNING species,book,binding,token", [],
                |r| Ok((r.get::<_,String>(0)?,r.get(1)?,r.get::<_,String>(2)?,r.get(3)?)),
            ).optional()?;
            if let Some((species, book, binding, token)) = claimed {
                if let Some(brief) = brief(&tx, &species)? {
                    let binding = serde_json::from_str(&binding)?;
                    tx.commit()?;
                    return Ok(NextPortrait::Draw(PortraitJob {
                        species,
                        book,
                        binding,
                        brief,
                        token,
                    }));
                }
                tx.execute(
                    "DELETE FROM bestiary_portrait_jobs WHERE species=?1",
                    [species],
                )?;
                continue;
            }
            let delay: Option<i64> = tx.query_row(
                "SELECT min(available_at)-unixepoch() FROM bestiary_portrait_jobs WHERE state='pending'", [], |r|r.get(0),
            )?;
            tx.commit()?;
            return Ok(delay.map_or(NextPortrait::Idle, |s| {
                NextPortrait::Wait(s.clamp(1, 10) as u64)
            }));
        }
    }

    pub fn renew_bestiary_portrait(&self, job: &PortraitJob) -> Result<bool> {
        Ok(self.connect()?.execute(
            "UPDATE bestiary_portrait_jobs SET available_at=unixepoch()+60
            WHERE species=?1 AND token=?2",
            params![job.species, job.token],
        )? != 0)
    }

    pub fn finish_bestiary_portrait(
        &self,
        job: &PortraitJob,
        outcome: PortraitOutcome<'_>,
        style_changed: bool,
    ) -> Result<()> {
        if let PortraitOutcome::Drawn(image) = outcome {
            gml_world::bestiary::image_bytes(image).map_err(BestiaryError::Invalid)?;
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owned=tx.execute(
            "UPDATE bestiary_portrait_jobs SET token=NULL,available_at=unixepoch() WHERE species=?1 AND token=?2",
            params![job.species,job.token],
        )?;
        if owned == 0 {
            return Ok(());
        }
        if style_changed || brief(&tx, &job.species)?.as_ref() != Some(&job.brief) {
            tx.execute(
                "UPDATE bestiary_portrait_jobs SET attempts=0 WHERE species=?1",
                [&job.species],
            )?;
            tx.commit()?;
            return Ok(());
        }
        match outcome {
            PortraitOutcome::Drawn(image) => {
                tx.execute(
                    "UPDATE bestiary_creatures SET image=?2 WHERE id=?1 AND image=''",
                    params![job.species, image],
                )?;
                if let Some(book) = job.book.as_deref().filter(|b| *b != DEFAULT_COLLECTION_ID) {
                    tx.execute("UPDATE bestiary_members SET image=?3 WHERE collection_id=?1 AND creature_id=?2 AND image IS NULL",
                        params![book,job.species,image])?;
                }
            }
            PortraitOutcome::Failed { retryable } => {
                tx.execute(
                    "UPDATE bestiary_portrait_jobs SET
                    state=CASE WHEN ?2 AND attempts<2 THEN 'pending' ELSE 'failed' END,
                    attempts=attempts+1,available_at=unixepoch()+15*(attempts+1) WHERE species=?1",
                    params![job.species, retryable],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn bestiary_for_encounter(
        &self,
        world: &str,
        species: &str,
    ) -> Result<Option<(CreatureTemplate, bool)>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(card) = creature_by_id(&tx, Some(world), species)? else {
            return Ok(None);
        };
        let waiting = card.image.is_empty()
            && tx.execute(
                "UPDATE bestiary_portrait_jobs SET waiting=1
            WHERE species=?1 AND state='pending' AND NOT EXISTS
            (SELECT 1 FROM bestiary_scope_art WHERE scope=?2 AND creature_id=?1)
            AND (SELECT b.image FROM bestiary_linked_members b WHERE b.world=?2 AND b.creature_id=?1 ORDER BY b.position LIMIT 1) IS NULL",
                params![species, world],
            )? > 0;
        tx.commit()?;
        Ok(Some((card, waiting)))
    }
}

pub(super) fn statuses(
    db: &Connection,
    ids: &[&str],
    book: Option<&str>,
    world: Option<&str>,
) -> Result<BTreeMap<String, String>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut stmt = db.prepare(
        "SELECT j.species,j.state FROM bestiary_portrait_jobs j WHERE j.state IN ('pending','failed')
        AND j.species IN (SELECT value FROM json_each(?1))
        AND NOT EXISTS(SELECT 1 FROM bestiary_members m WHERE m.creature_id=j.species AND m.collection_id=?2 AND m.image IS NOT NULL)
        AND (?2 IS NOT NULL OR (NOT EXISTS(SELECT 1 FROM bestiary_scope_art a WHERE a.creature_id=j.species AND a.scope=?3)
            AND (SELECT b.image FROM bestiary_linked_members b WHERE b.world=?3 AND b.creature_id=j.species ORDER BY b.position LIMIT 1) IS NULL))",
    )?;
    let rows = stmt.query_map(params![serde_json::to_string(ids)?, book, world], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn first_image(db: &Connection, species: &str) -> rusqlite::Result<Option<String>> {
    let job: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT state,first_image FROM bestiary_portrait_jobs WHERE species=?1",
            [species],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match job {
        Some((state, _)) if state == "pending" => None,
        Some((_, image)) => Some(image.unwrap_or_default()),
        None => Some(String::new()),
    })
}
