use gml_types::ContentLocale;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpellEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub level: u8,
    #[serde(default)]
    pub concentration: bool,
    #[serde(default)]
    pub ritual: bool,
    #[serde(default)]
    pub effect: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerCharacter {
    pub name: String,
    pub pronouns: String,
    pub class_role: String,
    pub level: Option<i64>,
    pub background: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_site_id: Option<String>,
    pub age: String,
    pub physical_type: String,
    #[serde(default)]
    pub distinctive_features: String,
    #[serde(default)]
    pub current_appearance: String,
    pub life_status: String,
    #[serde(default)]
    pub life_status_note: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub personality: String,
    #[serde(default)]
    pub values: String,
    #[serde(default)]
    pub gm_notes: String,
    pub abilities: Map<String, Value>,
    pub skills: Map<String, Value>,
    #[serde(default)]
    pub saving_throws: Map<String, Value>,
    pub passive_perception: Option<i64>,
    pub ac: Value,
    pub hp: Map<String, Value>,
    pub speed: String,
    pub senses: String,
    pub languages: String,
    #[serde(default)]
    pub wallet: crate::wallet::Wallet,
    pub inventory: Vec<String>,
    #[serde(default)]
    pub equipment: Vec<String>,
    #[serde(default, skip_serializing_if = "crate::equipment::EquipmentSlots::is_empty")]
    pub equipment_slots: crate::equipment::EquipmentSlots,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub spells: Vec<SpellEntry>,
    #[serde(default)]
    pub spell_slots: Map<String, Value>,
    #[serde(default)]
    pub spell_slots_max: Map<String, Value>,
    #[serde(default)]
    pub concentration: String,
    #[serde(default)]
    pub card_revision: i64,
}

impl PlayerCharacter {
    pub fn for_locale(locale: ContentLocale) -> Self {
        let mut abilities = Map::new();
        for (k, v) in [
            ("STR", 10),
            ("DEX", 12),
            ("CON", 11),
            ("INT", 13),
            ("WIS", 14),
            ("CHA", 12),
        ] {
            abilities.insert(k.to_string(), Value::from(v));
        }
        let mut skills = Map::new();
        for (k, v) in [
            ("Investigation", 3),
            ("Perception", 4),
            ("Insight", 4),
            ("Persuasion", 3),
        ] {
            skills.insert(k.to_string(), Value::from(v));
        }
        let mut hp = Map::new();
        hp.insert("current".to_string(), Value::from(9));
        hp.insert("max".to_string(), Value::from(9));
        let (name, class_role, background, age, physical_type, senses, languages, inventory) =
            match locale {
                ContentLocale::Russian => (
                    "Искатель",
                    "сыщик-авантюрист",
                    "странствующий расследователь",
                    "Взрослый персонаж; точный возраст не задан.",
                    "обычный гуманоид среднего размера",
                    "обычное зрение",
                    "Общий",
                    ["дорожная одежда", "кинжал", "фонарь", "записная книжка"],
                ),
                ContentLocale::English => (
                    "Seeker",
                    "adventuring investigator",
                    "wandering investigator",
                    "Adult character; exact age is unspecified.",
                    "ordinary Medium humanoid",
                    "normal vision",
                    "Common",
                    ["traveler's clothes", "dagger", "lantern", "notebook"],
                ),
            };
        PlayerCharacter {
            name: name.to_string(),
            pronouns: "OTHER".to_string(),
            class_role: class_role.to_string(),
            level: Some(1),
            background: background.to_string(),
            origin_site_id: None,
            age: age.to_string(),
            physical_type: physical_type.to_string(),
            distinctive_features: String::new(),
            current_appearance: String::new(),
            life_status: "alive".to_string(),
            life_status_note: String::new(),
            condition: String::new(),
            personality: String::new(),
            values: String::new(),
            gm_notes: String::new(),
            abilities,
            skills,
            saving_throws: Map::new(),
            passive_perception: Some(14),
            ac: Value::from(12),
            hp,
            speed: "30 ft".to_string(),
            senses: senses.to_string(),
            languages: languages.to_string(),
            wallet: Default::default(),
            inventory: inventory.into_iter().map(str::to_string).collect(),
            equipment: Vec::new(),
            equipment_slots: Default::default(),
            features: Vec::new(),
            spells: Vec::new(),
            spell_slots: Map::new(),
            spell_slots_max: Map::new(),
            concentration: String::new(),
            card_revision: 0,
        }
    }
}

impl Default for PlayerCharacter {
    fn default() -> Self {
        Self::for_locale(ContentLocale::Russian)
    }
}
