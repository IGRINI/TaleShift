use std::collections::BTreeSet;

use axum::response::Response;
use gml_agents::architect_map::{new_references, MapScope};
use gml_world::atlas::{AtlasEdits, WorldAtlas};
use serde_json::{Map, Value};

use super::sites::{edited_site, plan, SiteResult};
use super::WorldMapTools;
use crate::{
    atlas::{revision_conflict, stored},
    package_rules,
};

pub(super) struct StagedSites {
    map: WorldAtlas,
    revision: String,
    edited_ids: BTreeSet<String>,
}

impl StagedSites {
    pub(super) fn validate(&self, ids: &[&str]) -> Result<(), String> {
        for id in ids {
            if self.map.site(id).is_none() {
                return Err(format!("Unknown atlas place_id {id}. Search or create the required site before using its ID."));
            }
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        args: &Map<String, Value>,
        scope: MapScope,
        world_id: &str,
    ) -> Result<Value, String> {
        match plan(args, &self.map, scope, Some(world_id))? {
            SiteResult::Read(result) => Ok(result),
            SiteResult::Edit { edits, place_id } => {
                self.map = self.map.edited(edits)?;
                self.edited_ids.insert(place_id.clone());
                edited_site(&self.map, scope, &place_id)
            }
        }
    }
}

impl WorldMapTools {
    pub(super) async fn staged_map(&mut self) -> Result<&mut StagedSites, String> {
        if self.staged_sites.is_none() {
            let saved = self.read().await.map_err(|why| why.to_string())?;
            self.staged_sites = Some(StagedSites {
                revision: saved.revision(),
                map: saved.map,
                edited_ids: BTreeSet::new(),
            });
        }
        Ok(self.staged_sites.as_mut().expect("initialized above"))
    }

    pub(crate) fn has_site_edits(&self) -> bool {
        self.staged_sites
            .as_ref()
            .is_some_and(|s| !s.edited_ids.is_empty())
    }

    pub(crate) async fn commit_sites(
        &mut self,
        initial: &Value,
        final_draft: Option<&Value>,
    ) -> Result<Option<(u64, u64)>, Response> {
        let ids = final_draft
            .map(|draft| new_references(initial, draft))
            .transpose()
            .map_err(package_rules::bad)?
            .unwrap_or_default();
        if !ids.is_empty() {
            self.staged_map()
                .await
                .map_err(package_rules::bad)?
                .validate(&ids)
                .map_err(package_rules::bad)?;
        }
        let Some(staged) = self.staged_sites.take() else {
            return Ok(None);
        };
        if staged.edited_ids.is_empty() {
            if !ids.is_empty() {
                let id = self.world_id.clone();
                let live = stored(&self.app, move |store| store.world_atlas(&id)).await?;
                if live.revision() != staged.revision {
                    return Err(revision_conflict());
                }
            }
            return Ok(None);
        }
        let edits = AtlasEdits {
            sites: staged
                .map
                .sites
                .into_iter()
                .filter(|s| staged.edited_ids.contains(&s.place_id))
                .collect(),
            ..Default::default()
        };
        let id = self.world_id.clone();
        let (_, before, after) = stored(&self.app, move |store| {
            store.edit_atlas_with_versions(&id, &staged.revision, edits)
        })
        .await?
        .ok_or_else(revision_conflict)?;
        self.changed = before != after;
        Ok(self.changed.then_some((before, after)))
    }
}
