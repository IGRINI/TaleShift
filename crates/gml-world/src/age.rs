use crate::World;
use regex::Regex;
use std::sync::LazyLock;

static YEARS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^
        (?:(?:на\s+вид|выглядит\s+на|appears|looks|aged?|age:)\s+)?
        (?P<approx>около\s+|примерно\s+|about\s+|around\s+|roughly\s+|[~≈]\s*)?
        (?:
            (?P<min>[0-9]{2,4})(?:\+|\s*[-–—]\s*(?P<max>[0-9]{2,4}))?
            |(?P<eighteen>восемнадцать|восемнадцати|eighteen)
            |девятнадцать|девятнадцати|nineteen
            |(?:двадцать|двадцати|тридцать|тридцати|сорок|сорока|пятьдесят|пятидесяти
                |шестьдесят|шестидесяти|семьдесят|семидесяти|восемьдесят|восьмидесяти|девяносто|девяноста)
                (?:\s+(?:один|одного|два|двух|три|трех|четыре|четырех|пять|пяти|шесть|шести|семь|семи|восемь|восьми|девять|девяти))?
            |(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)
                (?:[-\s](?:one|two|three|four|five|six|seven|eight|nine))?
        )
        (?:\s*(?:лет|год|года|years?(?:\s+old)?|yrs?|y/o)|-year-old|-летн(?:ий|яя|ее))?$",
    )
    .unwrap()
});

static ADULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^(?:на\s+вид\s+)?(?:
            (?:взросл(?:ый|ая|ое)|совершеннолетн(?:ий|яя|ее)|пожил(?:ой|ая))
                (?:\s+(?:мужчина|женщина|персонаж))?
            |взрослый\s+персонаж;\s+точный\s+возраст\s+не\s+задан
            |средних\s+лет(?:\s+по\s+меркам\s+\p{L}+)?
            |(?:young\s+adult|adult|middle[-\s]aged|elderly)(?:\s+(?:man|woman|character))?
            |adult\s+character;\s+exact\s+age\s+is\s+unspecified
            |(?:in\s+(?:his|her|their)\s+)?(?:(?:early|mid|late)[-\s])?
                (?:[2-9]0s|twenties|thirties|forties|fifties|sixties|seventies|eighties|nineties)
        )$",
    )
    .unwrap()
});

static YOUNG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:
            child(?:like|ren)?|kid|little\s+(?:girl|boy)|teen(?:age[rd]?)?|underage|preteen|infant|toddler|school(?:girl|boy)|minor
            |реб[её]н(?:ок|ка)|детск\p{L}*|девочк\p{L}*|мальчик\p{L}*|подрост\p{L}*|школьни\p{L}*|несовершеннолетн\p{L}*
            |(?:looks|appears|на\s+вид|выглядит\s+на)\s+(?:[0-9]|1[0-7])
            |(?:thirteen|fourteen|fifteen|sixteen|seventeen)[-\s]years?
            |(?:тринадцати|четырнадцати|пятнадцати|шестнадцати|семнадцати)летн\p{L}*
            |(?:[0-9]|1[0-7])[-\s]*(?:лет\p{L}*|год[а]?|years?(?:[-\s]old)?|y/o)
        )\b",
    )
    .unwrap()
});

pub fn is_adult(age: &str, description: &[&str]) -> bool {
    let age = age
        .trim()
        .trim_end_matches('.')
        .to_lowercase()
        .replace('ё', "е");
    let adult = ADULT.is_match(&age)
        || YEARS.captures(&age).is_some_and(|years| {
            let min = years
                .name("min")
                .and_then(|n| n.as_str().parse::<u16>().ok());
            let max = years
                .name("max")
                .and_then(|n| n.as_str().parse::<u16>().ok());
            let approximate = years.name("approx").is_some();
            match min {
                Some(n) => n >= 18 && (!approximate || n > 18) && max.is_none_or(|m| m >= n),
                None => !approximate || years.name("eighteen").is_none(),
            }
        });
    adult && !description.iter().any(|text| YOUNG.is_match(text))
}

impl World {
    pub fn romance_available(&self) -> bool {
        self.adult_character("player")
            && self.player_character.life_status == "alive"
            && self.local_creatures(false).is_empty()
            && !self.scene.present_npcs.is_empty()
            && self.scene.present_npcs.iter().all(|id| {
                self.adult_character(id)
                    && self
                        .npcs
                        .get(id)
                        .is_some_and(|npc| npc.life_status == "alive")
                    && self
                        .scene
                        .presence
                        .get(id)
                        .is_some_and(|p| p.visible && p.can_hear)
            })
    }

    pub fn adult_scene_ids(&self) -> Vec<&str> {
        std::iter::once("player")
            .chain(self.scene.present_npcs.iter().map(String::as_str))
            .filter(|id| self.adult_character(id))
            .collect()
    }

    pub fn adult_character(&self, id: &str) -> bool {
        let (age, role, body, features, appearance) = if id == "player" {
            let p = &self.player_character;
            (
                &p.age,
                &p.class_role,
                &p.physical_type,
                &p.distinctive_features,
                &p.current_appearance,
            )
        } else if let Some(n) = self.npcs.get(id) {
            (
                &n.age,
                &n.role,
                &n.physical_type,
                &n.distinctive_features,
                &n.current_appearance,
            )
        } else {
            return false;
        };
        is_adult(
            age,
            &[
                role,
                body,
                features,
                &self.visual_appearance(id, appearance),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_requires_an_unambiguous_adult_description() {
        for age in [
            "18",
            "18+",
            "18 лет",
            "18 years old",
            "18–20",
            "19-year-old",
            "восемнадцать лет",
            "На вид около двадцати четырёх лет.",
            "На вид двадцать два года.",
            "21 год",
            "На вид около 47 лет.",
            "около пятидесяти лет",
            "На вид средних лет по меркам дварфов.",
            "Взрослая",
            "young adult",
            "Mid-thirties",
            "twenty-one years old",
            "120",
        ] {
            assert!(is_adult(age, &[]), "{age}");
        }
        for age in [
            "",
            "?",
            "young",
            "teen",
            "17",
            "17 лет",
            "семнадцать лет",
            "16–20",
            "18–16",
            "около 18 лет",
            "about eighteen",
            "18 months",
            "17, looks 25",
            "возраст неизвестен",
            "взрослый на вид, 16 лет",
            "adult, looks like a child",
            "born in 2010",
        ] {
            assert!(!is_adult(age, &[]), "{age}");
        }
        for appearance in [
            "childlike",
            "мальчик",
            "на вид 16 лет",
            "a 15-year-old",
            "подросток",
            "looks 14",
            "семнадцатилетняя",
        ] {
            assert!(!is_adult("120", &[appearance]), "{appearance}");
        }
    }
}
