use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod collection;
mod concepts;
mod loot;
mod size;
pub use collection::*;
pub use concepts::same_species_concept;
pub use loot::{LootQuality, LootType, STANDARD_CREATURE_TYPES};
pub use size::CreatureSize;

pub const PACK_FORMAT: &str = "taleshift.bestiary.v1";
pub const MAX_STRENGTH: u8 = 15;
pub const MAX_PACK_SIZE: usize = 256;
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PACK_BYTES: usize = 16 * 1024 * 1024;
pub const ABILITIES: [&str; 6] = ["str", "dex", "con", "int", "wis", "cha"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct CreatureTemplate {
    pub id: String,
    pub name: String,
    pub description: String,
    pub size: CreatureSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creature_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loot_quality: Option<LootQuality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loot_type: Option<LootType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loot_notes: Option<String>,
    #[serde(skip)]
    size_was_omitted: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    #[serde(default)]
    pub biomes: Vec<String>,
    #[serde(default)]
    pub factions: Vec<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    pub strength: u8,
    pub aggression: u8,
    pub initiative: u8,
    pub intelligence: String,
    pub can_speak: bool,
    pub behavior: String,
    pub abilities: BTreeMap<String, u8>,
    #[serde(default)]
    pub skills: BTreeMap<String, u8>,
    #[serde(default)]
    pub facts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

impl Serialize for CreatureTemplate {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for CreatureTemplate {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut value = serde_json::Value::deserialize(deserializer)?;
        let omitted = value.get("size").is_none();
        if omitted {
            let id = value
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let size = CreatureSize::legacy_default(id);
            let object = value
                .as_object_mut()
                .ok_or_else(|| D::Error::custom("expected a creature object"))?;
            object.insert("size".into(), serde_json::Value::from(size.as_str()));
        }
        let mut card = Self::deserialize(value).map_err(D::Error::custom)?;
        card.size_was_omitted = omitted;
        Ok(card)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BestiaryPack {
    pub format: String,
    pub creatures: Vec<CreatureTemplate>,
}

impl BestiaryPack {
    pub fn new(creatures: Vec<CreatureTemplate>) -> Self {
        Self {
            format: PACK_FORMAT.into(),
            creatures,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.format != PACK_FORMAT {
            return Err("unsupported bestiary pack format".into());
        }
        if self.creatures.is_empty() || self.creatures.len() > MAX_PACK_SIZE {
            return Err(format!(
                "a bestiary pack must contain 1 to {MAX_PACK_SIZE} creatures"
            ));
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_PACK_BYTES {
            return Err("bestiary pack exceeds 16 MiB".into());
        }
        let mut ids = BTreeSet::new();
        for creature in &self.creatures {
            creature.validate()?;
            if !ids.insert(&creature.id) {
                return Err(format!("duplicate bestiary id: {}", creature.id));
            }
        }
        Ok(())
    }
}

impl CreatureTemplate {
    pub fn match_missing_loot_fields(&mut self, incoming: &Self) {
        if incoming.creature_type.is_none() {
            self.creature_type = None;
        }
        if incoming.loot_quality.is_none() {
            self.loot_quality = None;
        }
        if incoming.loot_type.is_none() {
            self.loot_type = None;
        }
        if incoming.loot_notes.is_none() {
            self.loot_notes = None;
        }
    }

    pub fn size_was_omitted(&self) -> bool {
        self.size_was_omitted
    }

    pub fn confirm_size(&mut self) {
        self.size_was_omitted = false;
    }

    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err(
                "use a distinct 1–64 character lowercase ASCII creature id; import, export and generate are reserved".into(),
            );
        }
        if self
            .creature_type
            .as_deref()
            .is_some_and(|s| !loot::valid_creature_type(s))
        {
            return Err(format!(
                "{}: creature_type must be a lowercase snake_case key of 1–64 characters",
                self.id
            ));
        }
        if self
            .loot_notes
            .as_deref()
            .is_some_and(|s| !valid_text(s, 600))
        {
            return Err(format!(
                "{}: expected 1–600 characters of loot notes",
                self.id
            ));
        }
        for (key, value, max) in [
            ("name", &self.name, 160),
            ("description", &self.description, 4000),
            ("behavior", &self.behavior, 2000),
            ("intelligence", &self.intelligence, 240),
        ] {
            if !valid_text(value, max) {
                return Err(format!("{}: invalid {key}", self.id));
            }
        }
        if !(1..=MAX_STRENGTH).contains(&self.strength)
            || self.aggression > 4
            || self.initiative > 4
        {
            return Err(format!(
                "{}: strength is 1–{MAX_STRENGTH}; aggression and initiative are 0–4",
                self.id
            ));
        }
        if self.abilities.len() != ABILITIES.len()
            || ABILITIES.iter().any(|key| {
                !self
                    .abilities
                    .get(*key)
                    .is_some_and(|n| (1..=30).contains(n))
            })
        {
            return Err(format!(
                "{}: provide str, dex, con, int, wis, cha in 1–30",
                self.id
            ));
        }
        if self.skills.len() > 40
            || self
                .skills
                .iter()
                .any(|(key, n)| !valid_text(key, 80) || *n > 10)
            || !unique_labels(self.skills.keys())
        {
            return Err(format!(
                "{}: invalid skill key, duplicate name or rating outside 0–10",
                self.id
            ));
        }
        for (kind, list, length) in [
            ("biomes", &self.biomes, 100),
            ("factions", &self.factions, 100),
            ("groups", &self.groups, 100),
            ("facts", &self.facts, 600),
        ] {
            if list.len() > 40
                || !list.iter().all(|s| valid_text(s, length))
                || !unique_labels(list.iter())
            {
                return Err(format!("{}: invalid or duplicate {kind}", self.id));
            }
        }
        if self.capabilities.len() > 40
            || !unique_labels(self.capabilities.iter())
            || self.capabilities.iter().any(|key| !valid_capability(key))
        {
            return Err(format!(
                "{}: use distinct ability.<key> capability identifiers",
                self.id
            ));
        }
        if !self.image.is_empty() {
            image_bytes(&self.image)?;
        }
        Ok(())
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && !matches!(id, "import" | "export" | "generate")
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn valid_capability(key: &str) -> bool {
    key.len() <= 120
        && key.strip_prefix("ability.").is_some_and(|path| {
            path.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            })
        })
}

fn valid_text(s: &str, max_len: usize) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= max_len
        && !s
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
}

fn unique_labels<'a>(values: impl Iterator<Item = &'a String>) -> bool {
    let mut labels = BTreeSet::new();
    values
        .map(|s| s.trim().to_lowercase())
        .all(|s| labels.insert(s))
}

pub fn image_bytes(data: &str) -> Result<(&'static str, Vec<u8>), String> {
    let (meta, data) = data
        .split_once(',')
        .ok_or("expected an embedded PNG, JPEG or WebP image")?;
    if data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
        return Err("creature image exceeds 2 MiB".into());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "invalid base64 creature image")?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("creature image exceeds 2 MiB".into());
    }
    let mime = match meta {
        "data:image/png;base64" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        "data:image/jpeg;base64" if bytes.starts_with(&[0xff, 0xd8, 0xff]) => "image/jpeg",
        "data:image/webp;base64"
            if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") =>
        {
            "image/webp"
        }
        _ => {
            return Err(
                "creature image must be an embedded PNG, JPEG or WebP matching its media type"
                    .into(),
            )
        }
    };
    Ok((mime, bytes))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BestiaryQuery {
    pub world_id: Option<String>,
    pub collection_id: Option<String>,
    pub q: Option<String>,
    pub biome: Option<String>,
    pub faction: Option<String>,
    pub group: Option<String>,
    pub creature_type: Option<String>,
    pub size: Option<CreatureSize>,
    pub min_strength: Option<u8>,
    pub max_strength: Option<u8>,
    pub aggression: Option<u8>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

impl BestiaryQuery {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .creature_type
            .as_deref()
            .is_some_and(|s| !loot::valid_creature_type(s))
        {
            return Err("invalid bestiary creature type".into());
        }
        if self
            .collection_id
            .as_deref()
            .is_some_and(|id| !valid_id(id))
        {
            return Err("invalid bestiary collection id".into());
        }
        if self
            .min_strength
            .is_some_and(|n| !(1..=MAX_STRENGTH).contains(&n))
            || self
                .max_strength
                .is_some_and(|n| !(1..=MAX_STRENGTH).contains(&n))
            || self.min_strength.unwrap_or(1) > self.max_strength.unwrap_or(MAX_STRENGTH)
            || self.aggression.is_some_and(|n| n > 4)
        {
            return Err("invalid bestiary strength range or aggression".into());
        }
        if self.limit.is_some_and(|n| n == 0 || n > MAX_PACK_SIZE)
            || self.offset.is_some_and(|n| n > i64::MAX as usize)
        {
            return Err("invalid bestiary pagination".into());
        }
        Ok(())
    }
}

pub trait BestiaryCatalog: Send + Sync {
    fn creature_types(&self) -> Result<Vec<String>, String> {
        Ok(STANDARD_CREATURE_TYPES
            .into_iter()
            .map(String::from)
            .collect())
    }
    fn search(&self, query: &BestiaryQuery) -> Result<Vec<CreatureTemplate>, String>;
    fn import(&self, world_id: Option<&str>, pack: &BestiaryPack) -> Result<(), String>;
    fn publish(&self, world_id: Option<&str>, pack: &BestiaryPack) -> Result<(), String> {
        self.import(world_id, pack)
    }
    fn get(&self, world_id: Option<&str>, id: &str) -> Result<Option<CreatureTemplate>, String>;
    fn for_encounter(
        &self,
        world_id: &str,
        id: &str,
    ) -> Result<Option<(CreatureTemplate, bool)>, String> {
        Ok(self.get(Some(world_id), id)?.map(|card| (card, false)))
    }
}

pub fn starter_pack() -> BestiaryPack {
    let mut pack: BestiaryPack = serde_json::from_str(include_str!("bestiary_starters.json"))
        .expect("embedded bestiary pack");
    for (id, bytes) in [
        ("deer", include_bytes!("bestiary_art/deer.webp").as_slice()),
        (
            "orc_sentry",
            include_bytes!("bestiary_art/orc_sentry.webp").as_slice(),
        ),
        (
            "dragon",
            include_bytes!("bestiary_art/dragon.webp").as_slice(),
        ),
    ] {
        let species = pack
            .creatures
            .iter_mut()
            .find(|c| c.id == id)
            .expect("illustrated starter species");
        species.image = format!("data:image/webp;base64,{}", STANDARD.encode(bytes));
    }
    pack
}

pub fn creature_schema() -> serde_json::Value {
    use serde_json::json;
    let text = json!({"type":"string","minLength":1});
    let labels = json!({"type":"array","items":text,"maxItems":40,"uniqueItems":true});
    let mut scores = serde_json::Map::new();
    for key in ABILITIES {
        scores.insert(
            key.into(),
            json!({"type":"integer","minimum":1,"maximum":30}),
        );
    }
    json!({
        "type":"object","additionalProperties":false,
        "required":["id","name","description","size","creature_type","loot_quality","loot_type","strength","aggression","initiative","intelligence","can_speak","behavior","abilities"],
        "properties":{
            "id":{"type":"string","pattern":"^[a-z0-9_-]{1,64}$","description":"Stable template id, lowercase ASCII."},
            "name":text,"description":text,"biomes":labels,"factions":labels,"groups":labels,
            "creature_type":{"type":"string","maxLength":64,"pattern":"^[a-z][a-z0-9]*(_[a-z0-9]+)*$","description":format!("Reuse a known type. Standard types: {}. If none fit, coin a distinct lowercase snake_case key.", STANDARD_CREATURE_TYPES.join(", "))},
            "loot_quality":{"type":"string","enum":LootQuality::ALL,"description":"Species rarity and the value tier of its ordinary drops. Match its strength and rarity in this setting."},
            "loot_type":{"type":"string","enum":LootType::ALL,"description":"Usual source of loot on defeat. Use none for a species with no ordinary drops."},
            "loot_notes":{"type":"string","minLength":1,"maxLength":600,"description":"Species-specific examples and physical limits, e.g. one full-sized pelt, paired fangs or equipment actually carried."},
            "size":{"type":"string","enum":CreatureSize::ALL,"description":"Physical scale of a typical adult of this species. Tiny: hand or forearm scale; small: child or small dog; medium: adult human; large: horse; huge: elephant; gargantuan: building or larger. Choose independently of strength."},
            "strength":{"type":"integer","minimum":1,"maximum":MAX_STRENGTH,"description":"Relative individual encounter strength: 1 fragile, 3 trained, 5 formidable, 7 exceptional, 10 legendary, 11–12 archmage rival, 13–14 demigod, 15 world threat. Above 10, specify trained skills for signature attacks and defenses, limits and exploitable weaknesses."},
            "aggression":{"type":"integer","minimum":0,"maximum":4,"description":"Disposition: 0 avoids violence, 1 defensive, 2 confrontational if challenged, 3 hostile, 4 actively hunts."},
            "initiative":{"type":"integer","minimum":0,"maximum":4,"description":"Propensity to initiate an encounter: 0 retreats, 2 reacts to its trigger, 4 acts at the first opportunity."},
            "intelligence":text,"can_speak":{"type":"boolean"},
            "behavior":{"type":"string","description":"Describe perceived triggers, first reaction and when the creature flees or stops."},
            "abilities":{"type":"object","properties":scores,"additionalProperties":false,"required":ABILITIES},
            "skills":{"type":"object","additionalProperties":{"type":"integer","minimum":0,"maximum":10}},
            "facts":labels,
            "capabilities":{"type":"array","maxItems":40,"uniqueItems":true,"items":{"type":"string","maxLength":120,"pattern":"^ability([.][a-z0-9_]+)+$"},"description":"Stable permissions such as ability.flight.wings or ability.darkvision. Narrative defenses include ability.anchored, ability.magic_resistance, ability.layered_armor, ability.spatial_ward, ability.air_control and ability.breathless. For a specific effect use ability.resist.<effect>, ability.immune.<effect> or ability.vulnerable.<effect>. Replace <effect> with physical, magic, lift, displacement, suffocation, air, fire, cold, lightning or vibration."}
        }
    })
}
