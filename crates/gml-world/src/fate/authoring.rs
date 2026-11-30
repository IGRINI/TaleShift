use super::FateState;
use crate::{helpers::safe_id, WorldLore};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn normalize_world_draft(draft: &mut Value) -> Result<(), String> {
    let root = draft
        .as_object_mut()
        .ok_or("Fate world draft must be an object")?;
    let alias = root.remove("worldLore");
    let old = root.remove("world_lore").or(alias);
    let mut lore = match old {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map,
        _ => return Err("world_lore must be an object".into()),
    };
    for (field, nested, alias) in [
        ("title", "name", "name"),
        ("genre", "genre", "genre"),
        ("tone", "tone", "tone"),
        ("public_premise", "public_premise", "publicPremise"),
        ("world_size", "scale", "worldSize"),
        ("population", "population", "population"),
    ] {
        let value = text(root, field)
            .or_else(|| text(root, alias))
            .or_else(|| text(&lore, nested))
            .or_else(|| text(&lore, field))
            .map(str::to_owned);
        if let Some(value) = value {
            root.insert(field.into(), json!(value));
            lore.insert(nested.into(), json!(value));
            if field == "world_size" {
                lore.insert("world_size".into(), json!(value));
            }
        }
    }
    if !lore.is_empty() {
        let wrapped = Value::Object(lore);
        serde_json::from_value::<WorldLore>(wrapped.clone())
            .map_err(|e| format!("Invalid Fate world_lore: {e}"))?;
        root.insert("world_lore".into(), wrapped);
    }
    Ok(())
}

pub fn validate_world_handoff(draft: &Value) -> Result<(), String> {
    let Some(root) = draft.as_object() else {
        return Err("Fate world must be an object".into());
    };
    if text(root, "title").is_none() {
        return Err("Give the Fate world a title before using it in a story.".into());
    }
    let raw = root.get("world_lore").cloned().unwrap_or_else(|| json!({}));
    let lore = serde_json::from_value::<WorldLore>(raw)
        .map_err(|e| format!("Invalid Fate world_lore: {e}"))?;
    let typed = serde_json::to_value(lore).map_err(|e| e.to_string())?;
    let has_detail = typed.as_object().is_some_and(|fields| {
        fields.iter().any(|(key, value)| {
            if matches!(key.as_str(), "public_premise" | "hidden_premise") {
                return value.as_str().is_some_and(|s| !s.trim().is_empty());
            }
            value.as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            })
        })
    });
    if !has_detail {
        return Err("Add a premise or at least one concrete detail to the Fate world lore before using it in a story.".into());
    }
    Ok(())
}

fn rename_ref(value: &mut Value, names: &BTreeMap<String, String>) {
    if let Some(raw) = value.as_str() {
        let raw = raw.trim();
        let bare = raw.strip_prefix("npc:").unwrap_or(raw);
        if let Some(id) = names.get(bare).or_else(|| names.get(&safe_id(bare, ""))) {
            *value = json!(id);
        }
    }
}

fn normalize_npc_cards(
    seed: &mut Value,
    ids: &mut BTreeSet<String>,
    names: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    if let Some(raw) = seed.get_mut("npcs") {
        if let Some(cards) = raw.as_object_mut() {
            let mut list = Vec::with_capacity(cards.len());
            for (id, mut card) in std::mem::take(cards) {
                let fields = card.as_object_mut().ok_or("Fate NPC must be an object")?;
                fields.entry("id").or_insert(json!(id));
                fields.entry("name").or_insert(json!(id));
                list.push(card);
            }
            *raw = Value::Array(list);
        }
        for (i, npc) in raw
            .as_array_mut()
            .ok_or("Fate story npcs must be an array")?
            .iter_mut()
            .enumerate()
        {
            let item = npc.as_object_mut().ok_or("Fate NPC must be an object")?;
            if text(item, "name").is_none() {
                return Err(format!("Fate NPC #{} needs a name", i + 1));
            }
            let raw_id = text(item, "id").unwrap_or("").to_owned();
            let id = safe_id(&raw_id, &format!("npc_{}", i + 1));
            if matches!(id.as_str(), "player" | "gm" | "public" | "scene")
                || !ids.insert(id.clone())
            {
                return Err(format!(
                    "Duplicate or reserved Fate NPC id '{id}'. Give each NPC a distinct id."
                ));
            }
            if !raw_id.is_empty()
                && names
                    .insert(raw_id.clone(), id.clone())
                    .is_some_and(|prev| prev != id)
            {
                return Err(format!("Ambiguous Fate NPC id '{raw_id}'"));
            }
            names.insert(id.clone(), id.clone());
            item.insert("id".into(), json!(id));
        }
    }
    Ok(())
}

fn normalize_native_roster(
    seed: &mut Value,
    ids: &mut BTreeSet<String>,
    names: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let mut extra = Vec::new();
    if let Some(fate) = seed.get_mut("fate") {
        if !fate.is_object() {
            return Err("story.fate must be an object".into());
        }
        if let Some(sheets) = fate.get_mut("npcs") {
            let map = sheets
                .as_object_mut()
                .ok_or("story.fate.npcs must be keyed by NPC id")?;
            let mut merged = Map::new();
            for (raw_id, sheet) in std::mem::take(map) {
                let id = names
                    .get(raw_id.trim())
                    .cloned()
                    .unwrap_or_else(|| safe_id(&raw_id, ""));
                let id = if id.is_empty() {
                    let mut ordinal = ids.len() + 1;
                    while ids.contains(&format!("npc_{ordinal}")) {
                        ordinal += 1;
                    }
                    format!("npc_{ordinal}")
                } else {
                    id
                };
                if matches!(id.as_str(), "gm" | "public" | "scene" | "player")
                    || merged.contains_key(&id)
                {
                    return Err(format!("Ambiguous Fate sheet id '{raw_id}'"));
                }
                if !ids.contains(&id) {
                    let mut npc = sheet
                        .as_object()
                        .cloned()
                        .ok_or("Fate NPC sheet must be an object")?;
                    if text(&npc, "name").is_none() {
                        return Err(format!("Fate NPC '{raw_id}' needs a name"));
                    }
                    npc.insert("id".into(), json!(id));
                    extra.push(Value::Object(npc));
                    ids.insert(id.clone());
                }
                names.insert(id.clone(), id.clone());
                names.insert(raw_id, id.clone());
                merged.insert(id, sheet);
            }
            *map = merged;
        }
        for fact in fate
            .get_mut("facts")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(subject) = fact.get_mut("subject") {
                rename_ref(subject, names);
            }
            for reader in fact
                .get_mut("readers")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                rename_ref(reader, names);
            }
        }
        for technique in fate
            .get_mut("techniques")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(actor) = technique.get_mut("actor") {
                rename_ref(actor, names);
            }
        }
    }
    if !extra.is_empty() {
        seed.as_object_mut()
            .unwrap()
            .entry("npcs")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .extend(extra);
    }
    Ok(())
}

fn normalize_scene_cast(
    seed: &mut Value,
    has_cards: bool,
    names: &BTreeMap<String, String>,
) -> Result<(), String> {
    if let Some(scene) = seed.get_mut("scene").and_then(Value::as_object_mut) {
        if has_cards {
            if !scene.contains_key("title") {
                let title = text(scene, "location")
                    .or_else(|| text(scene, "location_id"))
                    .unwrap_or("")
                    .to_owned();
                scene.insert("title".into(), json!(title));
            }
            scene.entry("items").or_insert_with(|| json!([]));
            scene.entry("exits").or_insert_with(|| json!([]));
        }
        if let Some(rows) = scene.get_mut("present_npcs") {
            for id in rows
                .as_array_mut()
                .ok_or("scene.present_npcs must be an array of NPC ids")?
            {
                if !id.is_string() {
                    return Err("scene.present_npcs must contain NPC ids".into());
                }
                rename_ref(id, names);
            }
        }
        if let Some(rows) = scene.get_mut("npc_presence") {
            let map = rows
                .as_object_mut()
                .ok_or("scene.npc_presence must be keyed by NPC id")?;
            let mut merged = Map::new();
            for (id, v) in std::mem::take(map) {
                let canonical = names.get(&id).cloned().unwrap_or(id);
                if merged.insert(canonical.clone(), v).is_some() {
                    return Err(format!("Duplicate scene presence for '{canonical}'"));
                }
            }
            *map = merged;
        }
    }
    Ok(())
}

fn canonical_npcs(seed: &mut Value) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut aliases = BTreeMap::new();
    normalize_npc_cards(seed, &mut ids, &mut aliases)?;
    normalize_native_roster(seed, &mut ids, &mut aliases)?;
    normalize_scene_cast(seed, !ids.is_empty(), &aliases)
}

pub fn story_fate_seed(plot: &Value, selected: Option<&Value>) -> Result<Value, String> {
    let mut launch = plot.get("fate").cloned().unwrap_or_else(|| json!({}));
    if !launch.is_object() {
        return Err("story.fate must be an object".into());
    }
    if let Some(sheet) = selected
        .or_else(|| plot.get("player_character"))
        .or_else(|| plot.get("player"))
    {
        if !sheet.is_null() && !sheet.as_object().is_some_and(Map::is_empty) {
            launch["player_character"] = sheet.clone();
        }
    }
    let overrides = launch.get("npcs").and_then(Value::as_object);
    let mut actors = Map::new();
    for npc in plot
        .get("npcs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(id) = npc.get("id").and_then(Value::as_str) {
            let mut sheet = npc
                .as_object()
                .cloned()
                .ok_or("Fate NPC sheet must be an object")?;
            if let Some(v) = overrides.and_then(|map| map.get(id)) {
                let overlay = v.as_object().ok_or("Fate NPC sheet must be an object")?;
                for (key, value) in overlay {
                    if key != "name" && key != "id" {
                        sheet.insert(key.clone(), value.clone());
                    }
                }
            }
            actors.insert(id.into(), Value::Object(sheet));
        }
    }
    launch["npcs"] = Value::Object(actors);
    Ok(launch)
}

pub fn validate_sheet_fields(sheet: &Value) -> Result<(), String> {
    let fields = sheet
        .as_object()
        .ok_or("Fate character sheet must be an object")?;
    if fields
        .get("ruleset_id")
        .is_some_and(|mode| mode != gml_types::Ruleset::FateCondensed.id())
    {
        return Err("incompatible character ruleset".into());
    }
    if [
        "ac",
        "abilities",
        "saving_throws",
        "spell_slots",
        "spell_slots_max",
        "hp",
        "class_role",
        "passive_perception",
        "concentration",
        "spells",
        "level",
        "mana",
        "max_mana",
        "casts_per_scene",
    ]
    .iter()
    .any(|key| fields.contains_key(*key))
    {
        return Err("DnD character fields are incompatible with Fate Condensed".into());
    }
    Ok(())
}

pub fn normalize_story_draft(plot: &mut Value) -> Result<(), String> {
    if !plot.is_object() {
        return Err("Fate story draft must be an object".into());
    }
    canonical_npcs(plot)?;
    let nested = plot
        .get_mut("fate")
        .and_then(Value::as_object_mut)
        .and_then(|block| {
            let pc = block.remove("player_character");
            pc.or(block.remove("player"))
        });
    let fields = plot.as_object_mut().unwrap();
    let primary = fields.remove("player_character");
    let alias = fields.remove("player");
    if let Some(pc) = primary.or(alias).or(nested) {
        if !pc.is_null() && !pc.as_object().is_some_and(Map::is_empty) {
            validate_sheet_fields(&pc)?;
            FateState::from_seed(&json!({"player_character":pc})).map_err(|error|
                format!("Invalid Fate protagonist ({error}). Supply a name, an aspect and supported skill columns, or omit player_character to select a library hero."))?;
            fields.insert("player_character".into(), pc);
        }
    }
    let seed = story_fate_seed(plot, None)?;
    if let Some(npcs) = seed["npcs"].as_object() {
        for npc in npcs.values() {
            validate_sheet_fields(npc)?;
        }
    }
    FateState::from_seed(&seed).map_err(|err| format!("Invalid Fate story: {err}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;

    #[test]
    fn world_handoff_accepts_matching_summary_or_lore_and_rejects_empty_canon() {
        for mut draft in [
            json!({"title":"Drift","public_premise":"The river vanished."}),
            json!({"world_lore":{"name":"Drift","public_premise":"The river vanished."}}),
        ] {
            normalize_world_draft(&mut draft).unwrap();
            validate_world_handoff(&draft).unwrap();
            assert_eq!(draft["world_lore"]["name"], draft["title"]);
            assert_eq!(
                draft["public_premise"],
                draft["world_lore"]["public_premise"]
            );
        }
        let mut original =
            json!({"title":"Лисья пристань","public_premise":"Шлюз хранят вдовы моряков."});
        normalize_world_draft(&mut original).unwrap();
        assert_eq!(original["world_lore"]["name"], "Лисья пристань");
        assert_eq!(
            original["world_lore"]["public_premise"],
            "Шлюз хранят вдовы моряков."
        );
        let mut title_only =
            json!({"title":"Drift","genre":"Mystery","world_lore":{"regions":[" "] }});
        normalize_world_draft(&mut title_only).unwrap();
        assert!(validate_world_handoff(&title_only).is_err());
        title_only["world_lore"]["world_laws"] = json!(["Rain flows upward"]);
        validate_world_handoff(&title_only).unwrap();
    }

    #[test]
    fn normalized_story_materializes_one_actor_per_id_and_keeps_private_readers() {
        let mut plot = json!({
            "npcs":[{"id":"Mara One","name":"Mara","persona":"Lighthouse keeper"}],
            "scene":{"title":"Quay","location_id":"pier","present_npcs":["Mara One"],"npc_presence":{"Mara One":{"activity":"Lights a beacon"}}},
            "fate":{"npcs":{"Mara One":{"aspects":["Keeps watch"],"skills":{"Notice":2}},"Harbor Watch":{"name":"Ilya","skills":{"Fight":2}}},
                "facts":[{"subject":"Mara One","key":"debt","text":"She owes the guards.","readers":["Harbor Watch"]}]}
        });
        normalize_story_draft(&mut plot).unwrap();
        let normalized = plot.clone();
        normalize_story_draft(&mut plot).unwrap();
        assert_eq!(plot, normalized);
        assert!(plot["scene"]["npc_presence"].get("mara_one").is_some());
        let mut world = World::from_seed(&plot);
        world
            .activate_fate(&story_fate_seed(&plot, None).unwrap())
            .unwrap();
        assert_eq!(world.npcs.len(), 2);
        assert_eq!(world.npcs["harbor_watch"].name, "Ilya");
        assert_eq!(world.npcs["mara_one"].name, "Mara");
        assert_eq!(
            world.scene.present_npcs.iter().collect::<Vec<_>>(),
            vec!["mara_one"]
        );
        let fate = world.fate.unwrap();
        assert_eq!(fate.gm_view()["npcs"]["mara_one"]["skills"]["Notice"], 2);
        assert_eq!(fate.gm_view()["npcs"].as_object().unwrap().len(), 2);
        assert_eq!(
            fate.npc_view("harbor_watch")["facts"][0]["subject"],
            "mara_one"
        );
        assert_eq!(fate.player_view()["facts"], json!([]));
    }

    #[test]
    fn stories_validate_optional_hero_ids_and_facts_before_publication() {
        for mut bad in [
            json!({"player_character":{"name":"Wren"}}),
            json!({"player_character":{"name":"Wren","aspects":["Courier"],"skills":{"Notice":4}}}),
            json!({"npcs":[{"id":"Guard-A","name":"A"},{"id":"guard a","name":"B"}]}),
            json!({"fate":{"npcs":{"player":{"name":"Guard"}}}}),
            json!({"npcs":[{"id":"watch","name":"Guard","spell_slots":{}}]}),
            json!({"fate":{"facts":[{"text":"Missing subject"}]}}),
        ] {
            assert!(normalize_story_draft(&mut bad).is_err(), "{bad}");
        }
        for pc in [Value::Null, json!({})] {
            let mut plot = json!({"player_character":pc});
            normalize_story_draft(&mut plot).unwrap();
            assert!(plot.get("player_character").is_none());
        }
        let hero = json!({"name":"Wren","aspects":["Courier"],"skills":{"Notice":1}});
        let mut old = json!({"fate":{"player_character":hero}});
        normalize_story_draft(&mut old).unwrap();
        assert_eq!(old["player_character"], hero);
        assert!(old["fate"].get("player_character").is_none());
    }
}
