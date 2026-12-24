use crate::share::{Archive, PackageKind, ShareError};
use crate::{bestiary, package_rules, resolve_import_id, rewrite_staged_story_world_ref};
use crate::{validate_imported_character_manifest, AppState, Config, Ruleset, IMPORT_COLLISION};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Package {
    id: String,
    destination: PathBuf,
    staging: TempDir,
    replaced: bool,
    published: bool,
}

fn io_error(error: std::io::Error) -> ShareError {
    ShareError::Io(error.to_string())
}

impl Package {
    fn stage(
        archive: &Archive,
        kind: PackageKind,
        parent: &Path,
        overwrite: bool,
    ) -> Result<Self, ShareError> {
        let id = resolve_import_id(archive, kind, parent, overwrite)?;
        fs::create_dir_all(parent).map_err(io_error)?;
        let staging = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(parent)
            .map_err(io_error)?;
        let next = staging.path().join("next");
        if kind == PackageKind::Story {
            archive.extract_excluding(&next, "world/")?;
        } else {
            archive.extract_all(&next)?;
        }
        Ok(Self {
            destination: parent.join(&id),
            id,
            staging,
            replaced: false,
            published: false,
        })
    }

    fn publish(&mut self, overwrite: bool) -> Result<(), ShareError> {
        if self.destination.try_exists().map_err(io_error)? {
            if !overwrite {
                return Err(ShareError::Io(IMPORT_COLLISION.into()));
            }
            fs::rename(&self.destination, self.staging.path().join("previous"))
                .map_err(io_error)?;
            self.replaced = true;
        }
        fs::rename(self.staging.path().join("next"), &self.destination).map_err(io_error)?;
        self.published = true;
        Ok(())
    }

    fn restore(&mut self) -> std::io::Result<()> {
        if self.published {
            fs::rename(&self.destination, self.staging.path().join("next"))?;
        }
        if self.replaced {
            fs::rename(self.staging.path().join("previous"), &self.destination)?;
        }
        Ok(())
    }

    fn commit(&mut self) {
        self.published = false;
        self.replaced = false;
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            self.staging.disable_cleanup(true);
            tracing::error!(
                destination = %self.destination.display(),
                recovery = %self.staging.path().display(),
                %error,
                "Package rollback failed, preserving files for recovery"
            );
        }
    }
}

pub(super) struct PendingImport {
    main: Package,
    embedded: Option<Package>,
    kind: PackageKind,
}

impl PendingImport {
    pub(super) fn publish(
        archive: &Archive,
        kind: PackageKind,
        parent: &Path,
        worlds: &Path,
        overwrite: bool,
    ) -> Result<Self, ShareError> {
        if kind == PackageKind::Character {
            let manifest = archive
                .character_manifest()
                .ok_or_else(|| ShareError::Unrecognized("archive has no character.json".into()))?;
            validate_imported_character_manifest(&manifest)?;
        }
        let mut main = Package::stage(archive, kind, parent, overwrite)?;
        let embedded = if kind == PackageKind::Story && archive.has_baked_world() {
            let mut world = Package::stage(
                &archive.subtree("world/"),
                PackageKind::World,
                worlds,
                overwrite,
            )?;
            rewrite_staged_story_world_ref(&main.staging.path().join("next"), &world.id)?;
            world.publish(overwrite)?;
            Some(world)
        } else {
            None
        };
        main.publish(overwrite)?;
        Ok(Self {
            main,
            embedded,
            kind,
        })
    }

    pub(super) fn commit(mut self, config: &Config) -> String {
        let world = if self.kind == PackageKind::World {
            Some(&self.main)
        } else {
            self.embedded.as_ref()
        };
        let invalidate = world.filter(|p| p.replaced).map(|p| p.id.clone());
        self.main.commit();
        if let Some(world) = &mut self.embedded {
            world.commit();
        }
        if let Some(id) = invalidate {
            gml_rag::delete_world_cache(config, &id);
        }
        std::mem::take(&mut self.main.id)
    }
}

pub(super) fn install(
    state: &AppState,
    bytes: &[u8],
    selected: Option<Ruleset>,
    overwrite: bool,
) -> Result<(PackageKind, String), ShareError> {
    let mut archive = Archive::from_zip_bytes(bytes)?;
    let kind = archive.detect_kind()?;
    let assignment = bestiary::take_world_assignment(&mut archive, kind)?;
    let _main = archive.manifest_id(kind).map(|id| {
        state
            .architect_lock(kind.as_str(), &id)
            .blocking_lock_owned()
    });
    let _embedded = assignment
        .as_ref()
        .filter(|_| kind == PackageKind::Story)
        .map(|a| {
            state
                .architect_lock("world", &a.world_id)
                .blocking_lock_owned()
        });
    package_rules::import_check(state, &archive, kind, selected)
        .map_err(ShareError::Unrecognized)?;

    let worlds = state.world_store.world_dir("");
    let mut stories = (kind == PackageKind::Story)
        .then(|| state.story_store.lock().expect("story store lock poisoned"));
    let mut characters = (kind == PackageKind::Character).then(|| {
        state
            .character_store
            .lock()
            .expect("character store lock poisoned")
    });
    let parent = match (&stories, &characters) {
        (Some(store), _) => store.story_dir(""),
        (_, Some(store)) => store.character_dir(""),
        _ => worlds.clone(),
    };
    let mut reload = || {
        if let Some(store) = &mut stories {
            store
                .reload()
                .map_err(|e| ShareError::Io(format!("rescan stories: {e}")))?;
        }
        if let Some(store) = &mut characters {
            store
                .reload()
                .map_err(|e| ShareError::Io(format!("rescan characters: {e}")))?;
        }
        Ok::<(), ShareError>(())
    };
    let mut rescanned = false;
    let mut publish = || {
        let world_guard = (kind == PackageKind::World
            || kind == PackageKind::Story && archive.has_baked_world())
        .then(|| state.world_store.lock_for_import());
        let pending = PendingImport::publish(&archive, kind, &parent, &worlds, overwrite)?;
        reload()?;
        rescanned = true;
        Ok::<_, ShareError>((pending, world_guard))
    };
    let result = if let Some(a) = assignment {
        state
            .store
            .restore_world_bestiaries(&a.world_id, &a.cards, &a.book_ids, &a.books, publish)
    } else {
        publish()
    };
    match result {
        Ok((pending, _world_guard)) => Ok((kind, pending.commit(&state.config))),
        Err(error) => {
            if rescanned {
                reload()?;
            }
            Err(error)
        }
    }
}
