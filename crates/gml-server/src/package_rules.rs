use super::{json_response, share, AppState, Response, StatusCode, PROCEDURAL_STORY_ID};
use gml_types::Ruleset;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub(crate) const FATE_START: &str = "fate-ash-harbor";

pub(crate) fn bad(message: impl std::fmt::Display) -> Response {
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"ok": false, "error": message.to_string()}),
    )
}

pub(crate) fn read(value: Option<&Value>) -> Result<Ruleset, String> {
    match value {
        None => Ok(Ruleset::DndLegacy),
        Some(Value::String(id)) => Ruleset::parse(id),
        Some(_) => Err("ruleset_id must be a string".to_string()),
    }
}

pub(crate) fn query(query: &HashMap<String, String>) -> Result<Ruleset, Response> {
    query
        .get("ruleset_id")
        .map_or(Ok(Ruleset::DndLegacy), |id| Ruleset::parse(id).map_err(bad))
}

pub(crate) fn row(row: &Value) -> Result<Ruleset, String> {
    read(row.get("ruleset_id"))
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
    if row(world)? != Ruleset::DndLegacy {
        gml_world::canon::authoring::normalize_world_draft(world)?;
        gml_world::canon::authoring::validate_world_handoff(world)?;
    }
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

pub(crate) fn check_refs(
    state: &AppState,
    mode: Ruleset,
    data: &Map<String, Value>,
) -> Result<(), String> {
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
    Ok(())
}

pub(crate) fn request(state: &AppState, data: &Map<String, Value>) -> Result<Ruleset, Response> {
    let mode = read(data.get("ruleset_id")).map_err(bad)?;
    check_refs(state, mode, data).map_err(bad)?;
    Ok(mode)
}

pub(crate) fn stamp(value: &mut Value, mode: Ruleset) {
    if mode != Ruleset::DndLegacy {
        value["ruleset_id"] = json!(mode.id());
    }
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

pub(crate) fn validate_fate_sheet(sheet: &Value) -> Result<(), String> {
    gml_world::fate::authoring::validate_sheet_fields(sheet)
}

pub(crate) fn validate_content(content: &Value, mode: Ruleset) -> Result<(), String> {
    if content.get("ruleset_id").is_some() && read(content.get("ruleset_id"))? != mode {
        return Err("conflicting package ruleset markers".into());
    }
    if let Some(pc) = content
        .get("player_character")
        .or_else(|| content.get("player"))
    {
        if !pc.is_null() || mode == Ruleset::DndLegacy {
            validate_sheet(pc, mode)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_sheet(pc: &Value, mode: Ruleset) -> Result<(), String> {
    if pc.get("ruleset_id").is_some() && read(pc.get("ruleset_id"))? != mode {
        return Err("character and package belong to different rulesets".into());
    }
    if mode == Ruleset::Narrative {
        return gml_world::narrative_setup::validate_draft(pc);
    }
    if mode == Ruleset::FateCondensed {
        return validate_fate_sheet(pc);
    }
    if pc.get("aspects").is_some() && (pc.get("stunts").is_some() || pc.get("refresh").is_some()) {
        return Err("a Fate character requires a Fate package".into());
    }
    Ok(())
}

pub(crate) fn activate(
    world: &mut super::World,
    seed: &Value,
    selected: Option<&Value>,
) -> Result<(), String> {
    validate_content(seed, Ruleset::FateCondensed)?;
    if let Some(pc) = selected {
        validate_fate_sheet(pc)?;
    }
    let mut plot = if seed.is_null() {
        json!({})
    } else {
        seed.clone()
    };
    gml_world::fate::authoring::normalize_story_draft(&mut plot)?;
    let mut launch = gml_world::fate::authoring::story_fate_seed(&plot, selected)?;
    let sheets = launch["npcs"]
        .as_object_mut()
        .ok_or("invalid Fate NPC roster")?;
    for (id, npc) in &world.npcs {
        sheets.entry(id.clone()).or_insert_with(|| {
            json!({
                "name": npc.name, "minor":true, "skills":{"Notice":1}, "aspects":[]
            })
        });
    }
    world.activate_fate(&launch)
}

pub(crate) fn start_campaign(
    app: &AppState,
    mode: Ruleset,
    world: &mut super::World,
    seed: &Value,
    selected: Option<&Value>,
) -> Result<(), String> {
    match mode {
        Ruleset::DndLegacy => {}
        Ruleset::FateCondensed => activate(world, seed, selected)?,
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

pub(crate) async fn build_seed(
    client: &dyn super::Backend,
    brief: &str,
    mode: Ruleset,
) -> Result<Value, gml_llm::BackendError> {
    if mode == Ruleset::DndLegacy {
        return gml_agents::build_world_seed(client, brief).await;
    }
    if mode == Ruleset::Narrative {
        return gml_agents::narrative_architect::build_seed(client, brief).await;
    }
    let messages = client.narrative_messages(json!([
        {"role":"system","content":"Create a standalone roleplaying scene in the language of the brief. Return a JSON object with title, story_brief, public_intro, hidden_truth, npcs (array with id, name, role, persona, aspects, skills), and scene (id, location_id, title, description, present_npcs). Use Fate Condensed aspects and skills. Keep secret information out of public fields. Magic and fatigue are contextual fiction. Use no D&D fields, spell slots, mana or fixed casting limits."},
        {"role":"user","content":brief}
    ]));
    let mut seed = Value::Object(
        client
            .chat_json(&messages, Some(false), gml_types::Role::Gm.as_str())
            .await?,
    );
    gml_world::fate::authoring::normalize_story_draft(&mut seed).map_err(gml_llm::BackendError)?;
    Ok(seed)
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
    let nested = owner.and_then(|v| v.get("ruleset_id"));
    let mode = read(manifest.get("ruleset_id").or(nested))?;
    if let Some(content) = owner {
        validate_content(content, mode)?;
        if mode != Ruleset::DndLegacy {
            let mut draft = content.clone();
            match kind {
                share::PackageKind::Story => {
                    if mode == Ruleset::Narrative {
                        gml_world::narrative_setup::validate_story(&draft)?;
                    } else {
                        gml_world::fate::authoring::normalize_story_draft(&mut draft)?;
                    }
                }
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
