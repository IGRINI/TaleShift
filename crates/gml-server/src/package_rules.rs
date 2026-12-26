use super::{json_response, share, AppState, Response, StatusCode, PROCEDURAL_STORY_ID};
use axum::extract::{Path, Request, State};
use axum::middleware::Next;
use gml_agents::architect_map::story_start_site;
use gml_types::Ruleset;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub(crate) async fn require_playable(
    State(app): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(id) = params.get("id") else {
        return next.run(request).await;
    };
    let kind = request.uri().path().split('/').nth(1).unwrap_or_default();
    if !matches!(kind, "chats" | "stories" | "characters" | "worlds") {
        return next.run(request).await;
    }
    let id = urlencoding::decode(id).unwrap_or_else(|_| id.into()).into_owned();
    let kind = kind.to_owned();
    let check = tokio::task::spawn_blocking(move || {
        let package = match kind.as_str() {
            "chats" => return app.store.chat_exists(&super::chat_scope_id(), &id),
            "stories" => story(&app, &id),
            "characters" => character(&app, &id),
            "worlds" if super::validate_world_id_segment(&id) => world(&app, &id),
            _ => None,
        };
        Ok(package.as_ref().is_none_or(|value| row(value).is_ok()))
    }).await;
    match check {
        Ok(Ok(true)) => next.run(request).await,
        Ok(Ok(false)) => super::not_found(),
        _ => json_response(StatusCode::INTERNAL_SERVER_ERROR, &json!({"error":"Could not read the campaign rules."})),
    }
}

pub(crate) fn bad(message: impl std::fmt::Display) -> Response {
    let message = message.to_string();
    if message == Ruleset::LEGACY_DISABLED {
        return json_response(
            StatusCode::BAD_REQUEST,
            &json!({"ok": false, "code": "ruleset_disabled", "error": message}),
        );
    }
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"ok": false, "error": message}),
    )
}

pub(crate) fn read(value: Option<&Value>) -> Result<Ruleset, String> {
    match value {
        None => Ok(Ruleset::default()),
        Some(Value::String(id)) => Ruleset::parse(id),
        Some(_) => Err("ruleset_id must be a string".to_string()),
    }
}

pub(crate) fn query(query: &HashMap<String, String>) -> Result<Ruleset, Response> {
    query
        .get("ruleset_id")
        .map_or(Ok(Ruleset::default()), |id| Ruleset::parse(id).map_err(bad))
}

pub(crate) fn row(row: &Value) -> Result<Ruleset, String> {
    stored_ruleset(row.get("ruleset_id"))
}

pub(crate) fn stored_ruleset(id: Option<&Value>) -> Result<Ruleset, String> {
    match id {
        Some(id) => read(Some(id)),
        None => Err(Ruleset::LEGACY_DISABLED.into()),
    }
}

pub(crate) fn list(rows: &mut Vec<Value>, mode: Ruleset) {
    rows.retain(|item| row(item) == Ok(mode));
    for item in rows {
        item["ruleset_id"] = json!(mode.id());
    }
}

pub(crate) fn world(state: &AppState, id: &str) -> Option<Value> {
    state.world_store.get_world(id).ok()
}

pub(crate) fn prepare_world_for_story(world: &mut Value) -> Result<(), String> {
    row(world)?;
    gml_world::canon::authoring::normalize_world_draft(world)?;
    gml_world::canon::authoring::validate_world_handoff(world)?;
    Ok(())
}

pub(crate) fn story(state: &AppState, id: &str) -> Option<Value> {
    state
        .story_store
        .lock()
        .expect("story store lock poisoned")
        .story_metadata(id)
        .ok()
        .map(Value::Object)
}

pub(crate) fn character(state: &AppState, id: &str) -> Option<Value> {
    state
        .character_store
        .lock()
        .expect("character store lock poisoned")
        .get_character(id)
        .ok()
}

fn validate_match(mode: Ruleset, record: &Value) -> Result<(), String> {
    if row(record)? != mode {
        return Err(format!(
            "package {} belongs to another ruleset",
            record.get("id").and_then(Value::as_str).unwrap_or("")
        ));
    }
    Ok(())
}

fn referenced_ruleset(
    state: &AppState,
    mut selected: Option<Ruleset>,
    data: &Map<String, Value>,
) -> Result<Ruleset, String> {
    if selected == Some(Ruleset::DndLegacy) {
        return Err(Ruleset::LEGACY_DISABLED.into());
    }
    for (field, lookup) in [
        ("world_id", world as fn(&AppState, &str) -> Option<Value>),
        ("story_id", story),
        ("character_id", character),
    ] {
        let Some(id) = data
            .get(field)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if field == "story_id" && id == PROCEDURAL_STORY_ID {
            continue;
        }
        if field == "world_id" && !super::validate_world_id_segment(id) {
            return Err("invalid world_id".into());
        }
        if let Some(record) = lookup(state, id) {
            let mode = *selected.get_or_insert(row(&record)?);
            validate_match(mode, &record)?;
            for (key, dep) in [
                ("world_ref", world as fn(&AppState, &str) -> Option<Value>),
                ("story_ref", story),
            ] {
                if let Some(parent) = record
                    .get(key)
                    .and_then(|r| r.get("id"))
                    .and_then(Value::as_str)
                {
                    if !super::validate_world_id_segment(parent) {
                        return Err(format!("invalid {key}"));
                    }
                    if let Some(referenced) = dep(state, parent) {
                        validate_match(mode, &referenced)?;
                    }
                }
            }
        }
    }
    Ok(selected.unwrap_or_default())
}

pub(crate) fn check_refs(
    state: &AppState,
    mode: Ruleset,
    data: &Map<String, Value>,
) -> Result<(), String> {
    referenced_ruleset(state, Some(mode), data).map(|_| ())
}

pub(crate) fn request(state: &AppState, data: &Map<String, Value>) -> Result<Ruleset, Response> {
    let selected = data
        .get("ruleset_id")
        .map(|id| read(Some(id)))
        .transpose()
        .map_err(bad)?;
    referenced_ruleset(state, selected, data).map_err(bad)
}

pub(crate) fn stamp(value: &mut Value, mode: Ruleset) {
    value["ruleset_id"] = json!(mode.id());
}

pub(crate) fn immutable(
    existing: Option<Value>,
    data: &Map<String, Value>,
) -> Result<Ruleset, Response> {
    let Some(existing) = existing else {
        return read(data.get("ruleset_id")).map_err(bad);
    };
    let mode = row(&existing).map_err(bad)?;
    if data.contains_key("ruleset_id") && read(data.get("ruleset_id")).map_err(bad)? != mode {
        return Err(bad("package ruleset is immutable"));
    }
    Ok(mode)
}

pub(crate) fn validate_content(content: &Value, mode: Ruleset) -> Result<(), String> {
    if content.get("ruleset_id").is_some() && read(content.get("ruleset_id"))? != mode {
        return Err("conflicting package ruleset markers".into());
    }
    if let Some(pc) = content
        .get("player_character")
        .or_else(|| content.get("player"))
    {
        if !pc.is_null() {
            validate_sheet(pc, mode)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_sheet(pc: &Value, mode: Ruleset) -> Result<(), String> {
    if pc.get("ruleset_id").is_some() && read(pc.get("ruleset_id"))? != mode {
        return Err("character and package belong to different rulesets".into());
    }
    if mode != Ruleset::Narrative {
        return Err(Ruleset::LEGACY_DISABLED.into());
    }
    gml_world::narrative_setup::validate_draft(pc)
}

pub(crate) fn start_campaign(
    app: &AppState,
    mode: Ruleset,
    world: &mut super::World,
    seed: &Value,
    selected: Option<&Value>,
) -> Result<(), String> {
    match mode {
        Ruleset::DndLegacy => return Err(Ruleset::LEGACY_DISABLED.into()),
        Ruleset::Narrative => {
            let mut opening = if seed.is_null() {
                json!({})
            } else {
                seed.clone()
            };
            validate_content(&opening, mode)?;
            if let Some(hero) = selected {
                opening["player_character"] = hero.clone();
            }
            gml_world::narrative_setup::validate_story(&opening)?;
            world.activate_narrative(&opening)?;
        }
    }
    world.seed_creatures(seed, app.store.as_ref())?;
    Ok(())
}

pub(crate) fn install_story_atlas(
    world: &mut super::World,
    atlas: gml_world::atlas::WorldAtlas,
    seed: &Value,
) -> Result<(), String> {
    if let Some(id) = &world.player_character.origin_site_id {
        if atlas.site(id).is_none() {
            return Err(format!("The hero's place of origin {id} is missing from this world map. Choose a mapped origin in the character or story architect."));
        }
    }
    for npc in world.npcs.values() {
        if let Some(id) = &npc.origin_site_id {
            if atlas.site(id).is_none() {
                return Err(format!("The place of origin {id} for {} is missing from the world map. Update the cast in the story architect.", npc.name));
            }
        }
    }
    world.install_story_atlas(atlas, story_start_site(seed)?)
}

pub(crate) fn scope_hero_origin(world: &mut super::World, hero_world_id: Option<&str>) {
    if hero_world_id.is_some() && hero_world_id != world.world_ref.as_ref().map(|r| r.id.as_str()) {
        world.player_character.origin_site_id = None;
    }
}

pub(crate) fn import_check(
    state: &AppState,
    archive: &share::Archive,
    kind: share::PackageKind,
    selected: Option<Ruleset>,
) -> Result<(), String> {
    use share::PackageKind::{Character, Story, World};
    let manifest = archive.manifest(kind).ok_or("missing package manifest")?;
    let mode = manifest_rules(&manifest, kind)?;
    if kind == World && !manifest["atlas"].is_null() {
        gml_persistence::world_store::atlas::SavedAtlas::from_record(manifest["atlas"].clone())
            .map_err(|error| error.to_string())?;
    }
    if selected.is_some_and(|selected| selected != mode) {
        return Err("archive belongs to another ruleset".into());
    }
    let existing = match kind {
        World => world,
        Story => story,
        Character => character,
    };
    if let Some(id) = manifest
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| super::validate_world_id_segment(id))
    {
        if let Some(record) = existing(state, id) {
            validate_match(mode, &record)?;
        }
    }
    let mut refs = Map::new();
    for (key, field) in [("world_ref", "world_id"), ("story_ref", "story_id")] {
        if let Some(id) = manifest.get(key).and_then(|r| r.get("id")) {
            refs.insert(field.into(), id.clone());
        }
    }
    if archive.has_baked_world() {
        let baked = archive.subtree("world/");
        if manifest_rules(
            &baked.manifest(World).ok_or("invalid embedded world")?,
            World,
        )? != mode
        {
            return Err("embedded world belongs to another ruleset".into());
        }
        import_check(state, &baked, World, Some(mode))?;
    }
    check_refs(state, mode, &refs)?;
    Ok(())
}

fn manifest_rules(manifest: &Value, kind: share::PackageKind) -> Result<Ruleset, String> {
    let owner = match kind {
        share::PackageKind::Story => manifest.get("seed"),
        share::PackageKind::World | share::PackageKind::Character => manifest.get("payload"),
    };
    let mut id = manifest.get("ruleset_id");
    for marker in [
        owner.and_then(|v| v.get("ruleset_id")),
        owner.and_then(|v| v.pointer("/player_character/ruleset_id")),
    ]
    .into_iter()
    .flatten()
    {
        if id.is_some_and(|existing| existing != marker) {
            return Err("conflicting package ruleset markers".into());
        }
        id = Some(marker);
    }
    let retired = id.is_some_and(|marker| marker == "fate_condensed_v1");
    let mode = if retired {
        Ruleset::Narrative
    } else {
        stored_ruleset(id)?
    };
    if let Some(content) = owner {
        let mut draft = content.clone();
        if retired {
            if !draft.is_object() {
                return Err("package content must be an object".into());
            }
            match kind {
                share::PackageKind::Story => gml_world::legacy_fate::convert_story(&mut draft)?,
                share::PackageKind::Character => {
                    gml_world::legacy_fate::convert_sheet(
                        &mut draft["player_character"],
                        "player",
                    )?;
                }
                share::PackageKind::World => {}
            }
            stamp(&mut draft, mode);
        }
        validate_content(&draft, mode)?;
        if mode == Ruleset::Narrative {
            match kind {
                share::PackageKind::Story => gml_world::narrative_setup::validate_story(&draft)?,
                share::PackageKind::World => {
                    gml_world::canon::authoring::normalize_world_draft(&mut draft)?;
                    if draft["status"] == "ready" {
                        gml_world::canon::authoring::validate_world_handoff(&draft)?;
                    }
                }
                share::PackageKind::Character => {}
            }
        }
    }
    Ok(mode)
}
