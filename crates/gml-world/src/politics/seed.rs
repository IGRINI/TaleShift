use super::*;
use crate::atlas::{AtlasFaction, AtlasSite, SiteKind};
use crate::canon::ids::{stable_id, DetRng};
use crate::WorldLore;

#[cfg(test)]
mod tests;

impl Form {
    pub(super) fn hereditary(self) -> bool {
        self == Self::Monarchy
    }

    pub(super) fn ruler_title(self, ru: bool) -> String {
        match self {
            Self::Monarchy => local(ru, "Монарх", "Monarch"),
            Self::Council => local(ru, "Председатель совета", "Council Speaker"),
            Self::Confederation => local(ru, "Старшина собрания", "Assembly Elder"),
            Self::Dominion => local(ru, "Владыка", "Overlord"),
            Self::Republic => local(ru, "Первый консул", "First Consul"),
        }
    }
}

fn contains(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|s| text.contains(s))
}

fn mentions(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    !name.is_empty()
        && text
            .match_indices(name)
            .any(|(i, _)| !text[..i].ends_with(word) && !text[i + name.len()..].starts_with(word))
}

fn government_form(state: &AtlasFaction, lore: &WorldLore) -> (Form, bool) {
    let name = state.name.to_lowercase();
    let mut cues = name.clone();
    for line in &lore.power_centers {
        for clause in line.to_lowercase().split(['.', ';', '!', '?']) {
            let subject = clause.split(['—', ':', ',']).next().unwrap_or_default();
            if mentions(subject, &name) || mentions(subject, &state.id) {
                cues.push(' ');
                cues.push_str(clause);
            }
        }
    }
    let academy = contains(&name, &["академи", "academy"]);
    let form = if contains(&cues, &["республик", "republic"]) {
        Form::Republic
    } else if contains(
        &cues,
        &[
            "конфедерац",
            "кантон",
            "собрание родов",
            "confeder",
            "canton",
            "clan assembly",
        ],
    ) {
        Form::Confederation
    } else if academy
        || contains(
            &cues,
            &[
                "управляет совет",
                "по хартии",
                "ruled by a council",
                "governed by a council",
                "by charter",
            ],
        )
    {
        Form::Council
    } else if contains(
        &cues,
        &[
            "монархи",
            "королевство",
            "княжество",
            "империя",
            "monarchy",
            "kingdom",
            "principality",
            "empire",
        ],
    ) {
        Form::Monarchy
    } else if contains(&cues, &["владык", "доминион", "dominion", "overlord"]) {
        Form::Dominion
    } else {
        Form::Council
    };
    (form, academy)
}

fn capital(lore: &WorldLore, sites: &[&AtlasSite]) -> Option<String> {
    for line in lore.regions.iter().chain(&lore.power_centers) {
        for sentence in line.to_lowercase().split(['.', ';', '!', '?']) {
            if !(mentions(sentence, "столица") || mentions(sentence, "capital"))
                || contains(
                    sentence,
                    &["бывшая столица", "former capital", "capital market"],
                )
            {
                continue;
            }
            let mut candidates = sites.iter().filter(|s| {
                if sentence.contains("atlas_") {
                    mentions(sentence, &s.place_id.to_lowercase())
                } else {
                    mentions(sentence, &s.name.to_lowercase())
                }
            });
            if let Some(site) = candidates.next() {
                if candidates.next().is_none() {
                    return Some(site.place_id.clone());
                }
            }
        }
    }
    None
}

pub(super) fn institutions(form: Form, academy: bool, ru: bool) -> (String, String, Vec<String>) {
    let t = |a, b| local(ru, a, b);
    let (council, succession, tax, duty) = match form {
        Form::Monarchy => (
            t("Коронный совет", "Crown Council"),
            t(
                "Трон переходит по старшинству к живым наследникам династии.",
                "The eldest surviving dynastic heir succeeds to the throne.",
            ),
            t(
                "Новые пошлины требуют королевской печати.",
                "New tolls require the royal seal.",
            ),
            t(
                "Держатель лена выставляет дружину по призыву короны.",
                "Each fief owes a levy when the crown calls.",
            ),
        ),
        Form::Confederation => (
            t("Собрание родов", "Assembly of Clans"),
            t(
                "Старшину избирают делегаты родов.",
                "Clan delegates elect the elder.",
            ),
            t(
                "Общий сбор утверждают роды на собрании.",
                "The clans vote on common levies.",
            ),
            t(
                "Условия доступа к угодьям закрепляют договорами родов.",
                "Clans settle resource rights by treaty.",
            ),
        ),
        Form::Council if academy => (
            t("Совет наставников", "Council of Mentors"),
            t(
                "Наставники выбирают председателя по хартии.",
                "Mentors elect the speaker under the charter.",
            ),
            t(
                "Хартия гарантирует школам самоуправление.",
                "The charter guarantees autonomy to the schools.",
            ),
            t(
                "Споры между школами разбирает совет.",
                "The council hears disputes between schools.",
            ),
        ),
        Form::Council => (
            t("Совет представителей", "Council of Delegates"),
            t(
                "Представители выбирают председателя из своего числа.",
                "Delegates choose a speaker from their ranks.",
            ),
            t(
                "Расходы казны утверждает совет.",
                "The council approves treasury spending.",
            ),
            t(
                "Каждая община вправе обжаловать решение через своего представителя.",
                "Each community may appeal through its delegate.",
            ),
        ),
        Form::Dominion => (
            t("Совет высших домов", "High Council of Houses"),
            t(
                "Главы домов признают самого сильного претендента.",
                "The heads of houses acclaim the strongest claimant.",
            ),
            t(
                "Дома содержат укрепления за свой счёт.",
                "Houses maintain their own fortifications.",
            ),
            t(
                "Каждый дом обязан нести дозор.",
                "Every house must serve on watch.",
            ),
        ),
        Form::Republic => (
            t("Сенат", "Senate"),
            t(
                "Нового консула выбирает сенат.",
                "The senate elects a new consul.",
            ),
            t(
                "Сенат утверждает налоги открытым голосованием.",
                "The senate sets taxes by public vote.",
            ),
            t(
                "Гражданин вправе требовать открытого суда.",
                "Citizens may demand a public hearing.",
            ),
        ),
    };
    (council, succession, vec![tax, duty])
}

struct Founder {
    seed: String,
    ru: bool,
    used: BTreeSet<String>,
    politics: Politics,
}

type Phrase = (&'static str, &'static str);

fn values(id: &str, form: Form, academy: bool, ru: bool) -> (String, String, String) {
    let mut rng = DetRng::from_parts(&[id, "customs"]);
    let mut choose = |choices: &[Phrase]| {
        let (a, b) = *rng.pick(choices);
        local(ru, a, b)
    };
    if academy {
        return (
            choose(&[
                ("Знание открыто каждому", "Knowledge is open to all"),
                ("Сомнение будит мысль", "Doubt awakens thought"),
                ("Умение доказывают делом", "Practice proves mastery"),
                ("Учись и учи", "Learn and teach"),
            ]),
            choose(&[
                (
                    "Открытые диспуты наставников",
                    "Public debates between mentors",
                ),
                ("Межшкольные состязания", "Inter-school contests"),
                ("Бесплатные уроки для горожан", "Free lessons for townsfolk"),
                (
                    "Совместные мастерские школ",
                    "Workshops shared between schools",
                ),
            ]),
            choose(&[
                (
                    "Сохранить нейтралитет школ",
                    "Safeguard the schools' neutrality",
                ),
                (
                    "Добиться стипендий для бедных учеников",
                    "Secure bursaries for poor students",
                ),
                (
                    "Открыть архивы для учеников",
                    "Open the archives to students",
                ),
                (
                    "Получить место в совете наставников",
                    "Win a seat on the mentors' council",
                ),
            ]),
        );
    }
    let (pledge, custom, interest) = match form {
        Form::Monarchy => (
            ("Верны присяге", "True to our oath"),
            ("Смотры дружин", "Mustering the levy"),
            ("Получить право суда", "Secure judicial rights"),
        ),
        Form::Dominion => (
            ("Сила решает", "Strength decides"),
            ("Ночные дозоры", "Night watches"),
            ("Возглавить гарнизон", "Lead the garrison"),
        ),
        Form::Confederation => (
            ("Роды стоят вместе", "Clans stand together"),
            (
                "Обмен залогами между родами",
                "Exchanging pledges between clans",
            ),
            ("Закрепить права на добычу руды", "Secure mineral rights"),
        ),
        Form::Council => (
            ("У каждого есть голос", "Every voice counts"),
            ("Наказы делегатам", "Mandates for delegates"),
            ("Расширить полномочия общин", "Extend local powers"),
        ),
        Form::Republic => (
            ("Закон один для всех", "One law for all"),
            ("Отчёты перед гражданами", "Public accounts"),
            ("Выиграть выборы в сенат", "Win a senate election"),
        ),
    };
    (
        choose(&[
            pledge,
            ("Держим рубеж", "Hold the line"),
            ("Слово крепче стали", "Our word outlasts steel"),
            ("Дороги связывают нас", "Roads bind us"),
            ("Делимся хлебом", "Share the bread"),
            ("Помним корни", "Remember our roots"),
            ("Держим весы ровно", "We keep the scales true"),
            ("Чтим труд", "Honour labour"),
            ("Храним очаг", "Guard the hearth"),
        ]),
        choose(&[
            custom,
            ("Совместные дозоры", "Joint patrols"),
            ("Публичные клятвы", "Public oaths"),
            ("Охрана караванов", "Caravan escorts"),
            ("Общие житницы", "Shared granaries"),
            ("Поручительство за сирот", "Sponsoring orphans"),
            ("Ежегодная ярмарка", "Annual fair"),
            ("Суды старейшин", "Elders' hearings"),
            ("Подготовка подмастерьев", "Training apprentices"),
        ]),
        choose(&[
            interest,
            ("Укрепить границы", "Fortify the borders"),
            ("Снизить дорожные пошлины", "Reduce road tolls"),
            ("Расширить угодья", "Expand farmland"),
            ("Договориться о праве на рынок", "Negotiate market rights"),
            ("Обеспечить поставки зерна", "Secure grain supplies"),
            ("Выкупить долги соседей", "Buy up neighbours' debts"),
            ("Открыть лечебницу", "Open a hospice"),
            ("Проложить новую дорогу", "Build a new road"),
        ]),
    )
}

const ACADEMY: &[Phrase] = &[
    ("Сова", "Owl"),
    ("Открытая книга", "Open book"),
    ("Перо", "Quill"),
    ("Светильник", "Lamp"),
    ("Свёрнутый свиток", "Rolled scroll"),
    ("Циркуль", "Compass"),
];
const EMBLEMS: &[Phrase] = &[
    ("Башня", "Tower"),
    ("Ключ", "Key"),
    ("Колесо", "Wheel"),
    ("Колос", "Wheat ear"),
    ("Сокол", "Falcon"),
    ("Журавль", "Crane"),
    ("Дуб", "Oak"),
    ("Олень", "Stag"),
    ("Якорь", "Anchor"),
    ("Мост", "Bridge"),
    ("Топор", "Axe"),
    ("Роза", "Rose"),
];
const FIELDS: &[Phrase] = &[
    ("на лазурном поле", "on azure"),
    ("на алом поле", "on scarlet"),
    ("на золотом поле", "on gold"),
    ("на белом поле", "on white"),
    ("на зелёном поле", "on green"),
    ("на чёрном поле", "on black"),
    ("на пурпурном поле", "on purple"),
    ("на серебряном поле", "on silver"),
];
const TRIMS: &[Phrase] = &[
    ("с каймой из звёзд", "edged with stars"),
    ("с зубчатой каймой", "with an embattled border"),
    ("с двумя полосами", "with two stripes"),
    ("с венком из листьев", "framed by leaves"),
    ("с тремя кольцами", "with three rings"),
    ("под полумесяцем", "beneath a crescent"),
    ("над волнами", "above waves"),
    ("с двумя стрелами", "with two arrows"),
];

pub(super) fn blazon(arms: &str) -> Option<Value> {
    let (emblem, rest) = EMBLEMS.iter().chain(ACADEMY).find_map(|&(ru, en)| {
        arms.strip_prefix(ru)
            .or_else(|| arms.strip_prefix(en))
            .map(|rest| (en, rest.trim()))
    })?;
    let (field, rest) = FIELDS.iter().find_map(|&(ru, en)| {
        rest.strip_prefix(ru)
            .or_else(|| rest.strip_prefix(en))
            .map(|rest| (en.trim_start_matches("on "), rest.trim()))
    })?;
    let trim = TRIMS
        .iter()
        .position(|&(ru, en)| rest == ru || rest == en)?;
    Some(serde_json::json!({"emblem":emblem,"field":field,"trim":trim}))
}

impl Founder {
    fn arms(&mut self, id: &str, surname: &str, academy: bool) -> String {
        let mut rng = DetRng::from_parts(&[id, "arms"]);
        let emblems = if academy { ACADEMY } else { EMBLEMS };
        let text = |&(a, b): &Phrase| local(self.ru, a, b);
        for _ in 0..16 {
            let emblem = text(rng.pick(emblems));
            let field = text(rng.pick(FIELDS));
            let trim = text(rng.pick(TRIMS));
            let arms = format!("{emblem} {field} {trim}");
            if self.used.insert(arms.clone()) {
                return arms;
            }
        }
        format!(
            "{} · {surname}",
            local(self.ru, "Родовой вензель", "Family monogram")
        )
    }

    fn surname(&mut self, rng: &mut DetRng) -> String {
        let roots = [
            "Аль", "Вер", "Гар", "Дар", "Ир", "Кал", "Лор", "Мор", "Ней", "Ор", "Рен", "Сал",
            "Тар", "Фер", "Эл", "Яр",
        ];
        let starts = [
            "Al", "Ver", "Gar", "Dar", "Ir", "Cal", "Lor", "Mor", "Ney", "Or", "Ren", "Sal", "Tar",
            "Fer", "El", "Yar",
        ];
        let ends = [
            "вен", "вар", "вель", "ган", "дан", "дар", "дин", "дор", "мар", "мер", "нис", "ран",
            "рон", "сель", "тин", "тар",
        ];
        let tails = [
            "ven", "var", "vell", "gan", "dan", "dar", "din", "dor", "mar", "mer", "nis", "ran",
            "ron", "sel", "tin", "tar",
        ];
        let vowels = if self.ru {
            ["а", "е", "и", "о", "у"]
        } else {
            ["a", "e", "i", "o", "u"]
        };
        let mut name = format!(
            "{}{}{}",
            rng.pick(if self.ru { &roots } else { &starts }),
            rng.pick(&vowels),
            rng.pick(if self.ru { &ends } else { &tails })
        );
        while !self.used.insert(name.clone()) {
            name.push_str(*rng.pick(&vowels));
            name.push_str(*rng.pick(if self.ru { &ends } else { &tails }));
        }
        name
    }

    fn person(
        &mut self,
        house: &str,
        surname: &str,
        role: &str,
        title: String,
        female: bool,
    ) -> String {
        let id = stable_id(&self.seed, house, "person", &format!("seed/{role}"));
        let mut rng = DetRng::from_parts(&[&id, "given"]);
        let names = match (self.ru, female) {
            (true, true) => "Адела Брина Грета Дейра Ильва Лея Мира Рената Тильда Элина Веста Галла Илона Лиана Мелия Нора Ольда Рея Сильва Эмма",
            (true, false) => "Арден Брен Вальтер Герд Дарий Леон Марек Ролан Терен Эрик Альвар Берн Виктор Дарен Ивар Кай Лоран Мирон Робер Северин",
            (false, true) => "Adela Brina Greta Deira Ylva Lea Mira Renata Tilda Elina Vesta Galla Ilona Liana Melia Nora Olda Rhea Silva Emma",
            (false, false) => "Arden Bren Walter Gerd Darius Leon Marek Roland Teren Erik Alvar Bern Victor Daren Ivar Kai Laurent Miron Robert Severin",
        };
        let given = names.split_whitespace();
        let count = given.clone().count();
        let name = given
            .cycle()
            .skip(rng.below(count))
            .take(count)
            .map(|first| format!("{first} {surname}"))
            .find(|candidate| self.used.insert(candidate.clone()))
            .unwrap_or_else(|| format!("{title} {surname}"));
        self.politics.people.insert(
            id.clone(),
            Person {
                id: id.clone(),
                name,
                house_id: Some(house.into()),
                title,
                parents: Vec::new(),
                spouse_id: None,
                alive: true,
                npc_id: None,
            },
        );
        id
    }

    fn dynasty(&mut self, house: &str, surname: &str, ruler: &str) -> Vec<String> {
        let ru = self.ru;
        let spouse = self.person(
            house,
            surname,
            "consort",
            local(ru, "Супруга монарха", "Royal Consort"),
            true,
        );
        self.politics.people.get_mut(ruler).unwrap().spouse_id = Some(spouse.clone());
        self.politics.people.get_mut(&spouse).unwrap().spouse_id = Some(ruler.into());
        let heirs = vec![
            self.person(
                house,
                surname,
                "eldest",
                local(ru, "Наследница престола", "Crown Princess"),
                true,
            ),
            self.person(
                house,
                surname,
                "younger",
                local(ru, "Принц", "Prince"),
                false,
            ),
        ];
        for id in &heirs {
            self.politics.people.get_mut(id).unwrap().parents = vec![ruler.into(), spouse.clone()];
        }
        heirs
    }

    fn house_id(&self, site: &AtlasSite) -> String {
        stable_id(&self.seed, &site.place_id, "house", "seed/seat")
    }

    fn house(
        &mut self,
        state: &AtlasFaction,
        site: &AtlasSite,
        form: Form,
        academy: bool,
        liege: Option<String>,
    ) -> (String, String, String) {
        let ru = self.ru;
        let id = self.house_id(site);
        let mut rng = DetRng::from_parts(&[&id, "household"]);
        let surname = self.surname(&mut rng);
        let city = site.kind == SiteKind::City;
        let capital = liege.is_none();
        let title = match form {
            _ if capital => form.ruler_title(ru),
            Form::Council if academy => local(ru, "Наставник", "Mentor"),
            Form::Monarchy if city => local(ru, "Граф", "Count"),
            Form::Monarchy => local(ru, "Барон", "Baron"),
            Form::Dominion => local(ru, "Наместник", "Warden"),
            Form::Confederation => local(ru, "Глава рода", "Clan Chief"),
            _ => local(ru, "Староста", "Magistrate"),
        };
        let head = self.person(&id, &surname, "head", title, false);
        let rank = if capital {
            60
        } else if city {
            38
        } else {
            14
        };
        let label = if form == Form::Confederation {
            local(ru, "Род", "Clan")
        } else {
            local(ru, "Дом", "House")
        };
        let (motto, tradition, mut goal) = values(&id, form, academy, ru);
        if academy && capital {
            goal = local(
                ru,
                "Сохранить нейтралитет школ",
                "Safeguard the schools' neutrality",
            );
        }
        let arms = self.arms(&id, &surname, academy);
        self.politics.houses.insert(
            id.clone(),
            House {
                id: id.clone(),
                state_id: state.id.clone(),
                name: format!("{label} {surname}"),
                motto,
                arms,
                tradition,
                goal,
                seat_id: Some(site.place_id.clone()),
                overlord_id: liege,
                head_id: Some(head.clone()),
                wealth: rank + rng.range(1, 35) as i32,
                army: rank + rng.range(1, 30) as i32,
                influence: rank + rng.range(1, 40) as i32,
            },
        );
        let title = match (form, city) {
            (Form::Monarchy, _) if capital => local(ru, "Коронная земля", "Crown land"),
            (Form::Monarchy, true) => local(ru, "Графство", "County"),
            (Form::Monarchy, false) => local(ru, "Баронство", "Barony"),
            (Form::Confederation, _) => local(ru, "Родовая земля", "Clan lands"),
            (_, true) => local(ru, "Городской округ", "City district"),
            _ => local(ru, "Община", "Commune"),
        };
        self.politics.estates.insert(
            site.place_id.clone(),
            Estate {
                id: site.place_id.clone(),
                state_id: state.id.clone(),
                house_id: Some(id.clone()),
                holder_id: Some(head.clone()),
                title,
            },
        );
        (id, surname, head)
    }

    fn government(&mut self, state: &AtlasFaction, lore: &WorldLore, sites: &mut [&AtlasSite]) {
        let ru = self.ru;
        let (form, academy) = government_form(state, lore);
        let named = capital(lore, sites);
        sites.sort_unstable_by_key(|s| {
            (
                Some(&s.place_id) != named.as_ref(),
                s.kind != SiteKind::City,
                &s.place_id,
            )
        });
        let capital = sites[0];
        let (house, surname, ruler) = self.house(state, capital, form, academy, None);
        let heirs = if form.hereditary() {
            self.dynasty(&house, &surname, &ruler)
        } else {
            Vec::new()
        };
        let mut nobles = Vec::new();
        let cities: Vec<_> = sites
            .iter()
            .copied()
            .filter(|s| s.kind == SiteKind::City)
            .collect();
        let duchy = form.hereditary() && sites.len() >= 4;
        for (index, &site) in sites[1..].iter().enumerate() {
            let liege = if duchy && index > 0 {
                if index > 1 && site.kind == SiteKind::Village {
                    sites[2..=index]
                        .iter()
                        .copied()
                        .filter(|s| s.kind == SiteKind::City || s.place_id == sites[2].place_id)
                        .min_by_key(|s| s.hex().distance(site.hex()))
                        .unwrap_or(sites[1])
                } else {
                    sites[1]
                }
            } else if site.kind == SiteKind::City {
                capital
            } else {
                cities
                    .iter()
                    .copied()
                    .min_by_key(|s| s.hex().distance(site.hex()))
                    .unwrap_or(capital)
            };
            let (id, family, head) =
                self.house(state, site, form, academy, Some(self.house_id(liege)));
            if duchy && index < 2 {
                let (title, holding) = if index == 0 {
                    (
                        local(ru, "Герцог", "Duke"),
                        local(ru, "Герцогство", "Duchy"),
                    )
                } else {
                    (local(ru, "Граф", "Count"), local(ru, "Графство", "County"))
                };
                self.politics.people.get_mut(&head).unwrap().title = title;
                self.politics.estates.get_mut(&site.place_id).unwrap().title = holding;
            }
            if form.hereditary() {
                let female = index % 2 == 0;
                let title = if female {
                    local(ru, "Наследница дома", "House heiress")
                } else {
                    local(ru, "Наследник дома", "House heir")
                };
                let child = self.person(&id, &family, "child", title, female);
                self.politics
                    .people
                    .get_mut(&child)
                    .unwrap()
                    .parents
                    .push(head);
            }
            if nobles.len() < 2 {
                nobles.push((id, family));
            }
        }
        if let Some((a, _)) = nobles.first() {
            let b = nobles.get(1).map_or(&house, |(id, _)| id);
            self.politics
                .set_relation(a.min(b), a.max(b), Status::Rivalry);
        }
        let (council, succession, laws) = institutions(form, academy, ru);
        let offices = [
            ("treasurer", local(ru, "Казначей", "Treasurer"), true),
            (
                "warden",
                local(ru, "Начальник стражи", "Captain of the Watch"),
                false,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (role, title, female))| {
            let (id, family) = nobles
                .get(i)
                .map_or((&house, &surname), |(id, family)| (id, family));
            Office {
                person_id: self.person(id, family, role, title.clone(), female),
                title,
            }
        })
        .collect();
        let strength = (sites.len() + cities.len() * 2).min(30) as i32;
        let mut rng = DetRng::from_parts(&[&self.seed, &state.id, "strength"]);
        self.politics.governments.insert(
            state.id.clone(),
            Government {
                id: state.id.clone(),
                name: state.name.clone(),
                form,
                capital_id: Some(capital.place_id.clone()),
                ruler_id: Some(ruler),
                heirs,
                council,
                offices,
                laws,
                succession,
                army: rng.range(25, 40) as i32 + strength * 2,
                treasury: rng.range(25, 40) as i32 + strength * 2,
            },
        );
    }
}

impl Politics {
    pub(super) fn include_new_states(&mut self, atlas: &WorldAtlas, lore: &WorldLore, ru: bool) {
        let fresh = atlas
            .factions
            .iter()
            .filter(|s| !self.governments.contains_key(&s.id))
            .filter(|s| {
                atlas.sites.iter().any(|site| {
                    site.kind.is_settlement() && site.faction_id.as_ref() == Some(&s.id)
                })
            })
            .collect::<Vec<_>>();
        if fresh.is_empty() {
            return;
        }
        let mut founder = Founder {
            seed: atlas.seed.to_string(),
            ru,
            used: self
                .people
                .values()
                .map(|p| p.name.clone())
                .chain(self.houses.values().flat_map(|h| {
                    [
                        h.arms.clone(),
                        h.name
                            .split_once(' ')
                            .map_or(h.name.as_str(), |v| v.1)
                            .to_owned(),
                    ]
                }))
                .collect(),
            politics: Default::default(),
        };
        for state in fresh {
            let mut sites = atlas
                .sites
                .iter()
                .filter(|s| s.kind.is_settlement() && s.faction_id.as_ref() == Some(&state.id))
                .collect::<Vec<_>>();
            founder.seed = format!("{}:{}", atlas.seed, state.id);
            founder.government(state, lore, &mut sites);
        }
        self.governments.extend(founder.politics.governments);
        self.people.extend(founder.politics.people);
        self.houses.extend(founder.politics.houses);
        self.estates.extend(founder.politics.estates);
        self.relations.extend(founder.politics.relations);
    }

    pub(super) fn seed(canon: &WorldCanon, day_minutes: i64) -> Self {
        let politics = Self {
            day_minutes,
            next_month: canon
                .clock_minutes
                .saturating_add(day_minutes.saturating_mul(30)),
            ..Default::default()
        };
        let Some(atlas) = &canon.atlas else {
            return politics;
        };
        let mut founder = Founder {
            seed: atlas.seed.to_string(),
            ru: canon.content_locale.is_russian(),
            used: BTreeSet::new(),
            politics,
        };
        let mut states: Vec<_> = atlas.factions.iter().collect();
        states.sort_unstable_by_key(|s| &s.id);
        for state in states {
            let mut sites: Vec<_> = atlas
                .sites
                .iter()
                .filter(|s| s.kind.is_settlement() && s.faction_id.as_ref() == Some(&state.id))
                .collect();
            if !sites.is_empty() {
                founder.government(state, &canon.world_lore, &mut sites);
            }
        }
        let mut result = founder.politics;
        let ids: Vec<_> = result.governments.keys().collect();
        for (i, &a) in ids.iter().enumerate() {
            for &b in &ids[i + 1..] {
                result.relations.push(Relation {
                    a: a.clone(),
                    b: b.clone(),
                    status: Status::Peace,
                });
            }
        }
        result
    }
}
