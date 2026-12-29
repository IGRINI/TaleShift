use crate::{canon::ids::hash_parts, Npc, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const MIN_TRAITS: usize = 5;
const MAX_TRAITS: usize = 6;

#[derive(Deserialize)]
struct Trait {
    id: String,
    ru: String,
    signals: Vec<String>,
    en_speech: String,
    ru_speech: String,
    #[serde(default)]
    fallback: bool,
}

static CATALOG: LazyLock<BTreeMap<String, Vec<Trait>>> = LazyLock::new(|| {
    let mut groups: BTreeMap<String, Vec<Trait>> =
        serde_json::from_str(include_str!("personality/traits.json"))
            .expect("NPC personality catalog");
    for t in groups.values_mut().flatten() {
        for s in &mut t.signals {
            *s = normalize(s);
        }
    }
    groups
});

#[derive(Serialize)]
pub struct TraitView {
    pub id: &'static str,
    pub ru: String,
    pub en: String,
    pub ru_speech: &'static str,
    pub en_speech: &'static str,
}

#[derive(Serialize)]
pub struct SpeechTrait {
    name: String,
    speech: &'static str,
}

impl TraitView {
    pub fn speech(self, locale: gml_types::ContentLocale) -> SpeechTrait {
        let (name, speech) = if locale.is_russian() {
            (self.ru, self.ru_speech)
        } else {
            (self.en, self.en_speech)
        };
        SpeechTrait { name, speech }
    }
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphabetic())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn inflect(ru: &str, pronouns: &str) -> String {
    let stem = ru
        .strip_suffix("ый")
        .or_else(|| ru.strip_suffix("ий"))
        .or_else(|| ru.strip_suffix("ой"))
        .expect("masculine adjective");
    let soft = ru.ends_with("ний");
    let ending = match normalize(pronouns).split_whitespace().next() {
        Some("f" | "она" | "she" | "female" | "женский" | "жен") => {
            if soft {
                "яя"
            } else {
                "ая"
            }
        }
        Some("pl" | "они" | "they" | "plural") => {
            if ru.ends_with("ий") {
                "ие"
            } else {
                "ые"
            }
        }
        Some("n" | "оно" | "it" | "neuter") => {
            if soft || ru.ends_with("щий") || ru.ends_with("чий") {
                "ее"
            } else {
                "ое"
            }
        }
        _ => return ru.to_owned(),
    };
    format!("{stem}{ending}")
}

fn conflict(a: &str, b: &str) -> bool {
    const OPPOSITES: &[(&str, &str)] = &[
        (
            "timid shy insecure inhibited",
            "uninhibited cheeky brazen boisterous familiar dominant",
        ),
        (
            "aloof cold indifferent",
            "clingy familiar empathetic caring affectionate reassuring",
        ),
        (
            "rude brusque mocking",
            "affectionate tactful courteous empathetic",
        ),
        (
            "evasive secretive deceitful hypocritical",
            "direct candid open sincere",
        ),
        ("formal proper", "casual familiar uninhibited brazen"),
        ("calm reserved dry", "fiery impulsive boisterous passionate"),
        ("concise laconic", "talkative rambling sociable"),
        ("impatient", "attentive measured patient"),
        (
            "decisive assertive dominant",
            "hesitant accommodating timid",
        ),
        ("meticulous", "carefree absentminded rambling"),
        ("trusting naive", "skeptical calculating manipulative"),
        ("kindhearted caring empathetic", "ruthless unscrupulous"),
    ];
    let contains = |list: &str, key: &str| list.split_whitespace().any(|id| id == key);
    OPPOSITES.iter().any(|(left, right)| {
        (contains(left, a) && contains(right, b)) || (contains(left, b) && contains(right, a))
    })
}

fn matches_signal(text: &str, phrase: &str, whole: bool, negative: bool) -> bool {
    text.match_indices(phrase).any(|(i, _)| {
        let before = &text[..i];
        let after = &text[i + phrase.len()..];
        (before.is_empty() || before.ends_with(' '))
            && (!whole || after.is_empty() || after.starts_with(' '))
            && negative == matches!(before.split_whitespace().next_back(), Some("не" | "not"))
    })
}

impl Trait {
    fn view(&'static self, pronouns: &str) -> TraitView {
        TraitView {
            id: &self.id,
            en: self.id.replace('_', "-"),
            ru: inflect(&self.ru, pronouns),
            ru_speech: &self.ru_speech,
            en_speech: &self.en_speech,
        }
    }

    fn score(&self, evidence: &[(String, i32)]) -> Option<i32> {
        let en = self.id.replace('_', " ");
        let ru = normalize(&self.ru);
        let stem = &ru[..ru.char_indices().rev().nth(1).unwrap().0];
        let mut points = 0;
        for (text, weight) in evidence {
            if matches_signal(text, stem, false, true) || matches_signal(text, &en, true, true) {
                return None;
            }
            if matches_signal(text, stem, false, false) || matches_signal(text, &en, true, false) {
                points += weight * 4;
            } else if self
                .signals
                .iter()
                .any(|s| matches_signal(text, s, false, false))
            {
                points += weight;
            }
        }
        (points > 0 || self.fallback).then_some(points)
    }
}

impl Npc {
    fn valid_personality_tags(&self) -> bool {
        if !(MIN_TRAITS..=MAX_TRAITS).contains(&self.personality_tags.len()) {
            return false;
        }
        let mut groups = Vec::new();
        for (index, id) in self.personality_tags.iter().enumerate() {
            let Some((group, _)) = CATALOG
                .iter()
                .find(|(_, tags)| tags.iter().any(|t| t.id == *id))
            else {
                return false;
            };
            if groups.contains(&group)
                || self.personality_tags[..index]
                    .iter()
                    .any(|prior| conflict(id, prior))
            {
                return false;
            }
            groups.push(group);
        }
        true
    }

    pub fn personality_traits(&self) -> Vec<TraitView> {
        self.personality_tags
            .iter()
            .filter_map(|id| {
                CATALOG
                    .values()
                    .flatten()
                    .find(|t| t.id == *id)
                    .map(|t| t.view(&self.pronouns))
            })
            .collect()
    }

    pub fn speech_traits(&self, locale: gml_types::ContentLocale) -> Vec<SpeechTrait> {
        self.personality_traits()
            .into_iter()
            .map(|t| t.speech(locale))
            .collect()
    }

    pub fn assign_personality(&mut self, seed: &str) {
        let evidence = [
            (&self.personality, 10),
            (&self.voice, 7),
            (&self.habits, 5),
            (&self.pressure_response, 4),
            (&self.values, 5),
            (&self.boundaries, 3),
            (&self.persona, 2),
        ]
        .map(|(text, weight)| (normalize(text), weight));
        let mut candidates = Vec::new();
        for (group, traits) in CATALOG.iter() {
            for t in traits {
                if let Some(score) = t.score(&evidence) {
                    let tie = hash_parts(&[seed, &self.npc_id, "personality", &t.id]);
                    candidates.push((score, tie, group.as_str(), t.id.as_str()));
                }
            }
        }
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        let mut chosen: Vec<(&str, &str)> = Vec::new();
        for (score, _, group, id) in candidates {
            if chosen.len() == MAX_TRAITS || (score == 0 && chosen.len() >= MIN_TRAITS) {
                break;
            }
            if chosen
                .iter()
                .any(|&(family, prior)| family == group || conflict(prior, id))
            {
                continue;
            }
            chosen.push((group, id));
        }
        self.personality_tags = chosen.into_iter().map(|(_, id)| id.to_string()).collect();
    }
}

impl World {
    pub fn mode_trait(&self, id: &str, lustful_cheat: bool) -> Option<TraitView> {
        if !lustful_cheat || !self.adult_character(id) {
            return None;
        }
        let pronouns = if id == "player" {
            &self.player_character.pronouns
        } else {
            &self.npcs.get(id)?.pronouns
        };
        Some(TraitView {
            id: "lustful",
            ru: inflect("развратный", pronouns),
            en: "lustful".into(),
            ru_speech: "Открыто выражает влечение, любит смелый флирт и двусмысленные шутки. Только со взрослыми от 18 лет при взаимном интересе. Уважает отказ.",
            en_speech: "Open about attraction, enjoys bold flirting and double entendres. Only with interested adults aged 18 or older. Respects a refusal.",
        })
    }

    pub fn add_player_mode_trait(&self, player: &mut serde_json::Value, lustful_cheat: bool) {
        if let Some(extra) = self.mode_trait("player", lustful_cheat) {
            player["personality_tags"] = serde_json::json!([extra]);
        }
    }

    pub fn ensure_personality_tags(&mut self) {
        for npc in self.npcs.values_mut() {
            if !npc.valid_personality_tags() {
                npc.assign_personality(&self.world_canon.world_seed);
            }
        }
    }
}

#[cfg(test)]
mod tests;
