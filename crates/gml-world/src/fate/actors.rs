use super::*;

pub const SKILLS: &[&str] = &[
    "Academics",
    "Athletics",
    "Burglary",
    "Contacts",
    "Crafts",
    "Deceive",
    "Drive",
    "Empathy",
    "Fight",
    "Investigate",
    "Lore",
    "Notice",
    "Physique",
    "Provoke",
    "Rapport",
    "Resources",
    "Shoot",
    "Stealth",
    "Will",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stunt {
    pub name: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub skill: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub bonus: i32,
    #[serde(default)]
    pub zone_attack: bool,
}

impl Stunt {
    pub(super) fn read(v: &Value) -> FateResult<Self> {
        let stunt = if let Some(name) = v.as_str() {
            Self {
                name: name.trim().into(),
                action: String::new(),
                skill: String::new(),
                condition: String::new(),
                bonus: 0,
                zone_attack: false,
            }
        } else {
            serde_json::from_value(v.clone()).map_err(|_| "invalid_stunt")?
        };
        if stunt.name.trim().is_empty() || !(0..=2).contains(&stunt.bonus) {
            return Err("invalid_stunt".into());
        }
        if stunt.zone_attack
            && (stunt.action != "attack"
                || stunt.skill.trim().is_empty()
                || stunt.condition.trim().is_empty())
        {
            return Err("invalid_zone_stunt".into());
        }
        if stunt.bonus > 0
            && (!matches!(
                stunt.action.as_str(),
                "overcome" | "attack" | "defend" | "create_advantage"
            ) || stunt.condition.trim().is_empty()
                || stunt.skill.trim().is_empty())
        {
            return Err("stunt_requires_condition_skill_and_action".into());
        }
        Ok(stunt)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Consequence {
    pub label: String,
    pub shifts: i32,
    pub track: String,
    pub aspect_id: String,
    pub recovering: bool,
    pub treated_scene: u64,
    pub treated_session: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FateActor {
    pub name: String,
    pub skills: BTreeMap<String, i32>,
    pub stunts: Vec<Stunt>,
    pub refresh: i32,
    pub points: i32,
    pub(super) aspects: Vec<String>,
    pub(super) physical: i32,
    pub(super) mental: i32,
    pub(super) consequences: BTreeMap<String, Consequence>,
    pub(super) minor: bool,
    pub(super) stress_limit: Option<i32>,
    pub(super) pending_income: i32,
    pub(super) banked_skills: u32,
}

impl FateActor {
    pub(super) fn skill(&self, name: &str) -> FateResult<i32> {
        if let Some(v) = self
            .skills
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
        {
            return Ok(v);
        }
        if SKILLS.iter().any(|k| k.eq_ignore_ascii_case(name)) {
            return Ok(0);
        }
        Err("unknown_skill".into())
    }
    pub(super) fn capacity(&self, track: &str) -> FateResult<i32> {
        let skill = match track {
            "physical" => "Physique",
            "mental" => "Will",
            _ => return Err("invalid_stress_track".into()),
        };
        Ok(self.stress_limit.unwrap_or(match self.skill(skill)? {
            0 => 3,
            1 | 2 => 4,
            _ => 6,
        }))
    }
    pub(super) fn columns(&self) -> bool {
        let mut counts = [0usize; 9];
        for v in self.skills.values() {
            counts[*v as usize] += 1;
        }
        (2..=8).all(|n| counts[n] <= counts[n - 1])
    }
}

pub(super) fn courier() -> Value {
    json!({"name":"Курьер","aspects":[{"kind":"concept","name":"Курьер затопленных кварталов"},{"kind":"trouble","name":"Возвращаюсь за отставшими"},{"kind":"relationship","name":"Я в долгу у паромщика"},"Знаю каждый причал","Письмо должно дойти"],
        "skills":{"Athletics":4,"Notice":3,"Stealth":3,"Shoot":2,"Contacts":2,"Rapport":2,"Fight":1,"Physique":1,"Lore":1,"Empathy":1},
        "stunts":[{"name":"По знакомым крышам","action":"overcome","skill":"Athletics","condition":"Прыжок между крышами знакомого квартала","bonus":2}],"refresh":3})
}

impl FateState {
    pub(crate) fn rename_actor(&mut self, id: &str, fields: &Value) -> FateResult<()> {
        let name = field(fields, "name")?;
        if let Some(actor) = self.actors.get_mut(id) {
            name.clone_into(&mut actor.name);
        }
        Ok(())
    }

    pub fn add_npc(&mut self, id: &str, sheet: &Value) -> FateResult<()> {
        self.add_encounter_actors(std::iter::once((id, sheet.clone())))
    }

    pub(crate) fn add_encounter_actors<'a>(
        &mut self,
        actors: impl Iterator<Item = (&'a str, Value)>,
    ) -> FateResult<()> {
        let mut actors = actors.peekable();
        if actors.peek().is_none() {
            return Ok(());
        }
        let mut staged = self.clone();
        staged.revision = staged.revision.checked_add(1).ok_or("revision_overflow")?;
        for (id, sheet) in actors {
            if id.trim().is_empty() || matches!(id, "gm" | "player" | "public" | "scene")
                || staged.actors.contains_key(id) {
                return Err("duplicate_or_reserved_actor_id".into());
            }
            staged.add_actor(id, &sheet)?;
        }
        *self = staged;
        Ok(())
    }

    pub(super) fn add_actor(&mut self, id: &str, v: &Value) -> FateResult<()> {
        let name = field(v, "name")?.to_owned();
        if [
            "spell_slots",
            "spell_slots_max",
            "hp",
            "ac",
            "abilities",
            "saving_throws",
            "class_role",
        ]
        .iter()
        .any(|k| v.get(k).is_some())
        {
            return Err("incompatible_character_ruleset".into());
        }
        let refresh = if v.get("refresh").is_some() {
            number(v, "refresh", 1, 20)?
        } else {
            3
        };
        let mut skills = BTreeMap::new();
        if let Some(raw) = v.get("skills") {
            for (k, n) in raw.as_object().ok_or("invalid_skills")? {
                let score = n
                    .as_u64()
                    .filter(|n| *n <= 8)
                    .ok_or("invalid_skill_rating")? as i32;
                if k.trim().is_empty() || skills.keys().any(|s: &String| s.eq_ignore_ascii_case(k))
                {
                    return Err("invalid_skill_name".into());
                }
                let name = SKILLS
                    .iter()
                    .find(|x| x.eq_ignore_ascii_case(k))
                    .copied()
                    .unwrap_or(k);
                skills.insert(name.to_owned(), score);
            }
        }
        let stunts = match v.get("stunts") {
            None => Vec::new(),
            Some(raw) => raw
                .as_array()
                .ok_or("invalid_stunts")?
                .iter()
                .map(Stunt::read)
                .collect::<FateResult<Vec<_>>>()?,
        };
        let mut aspects = Vec::new();
        let minor = id != PLAYER && v.get("minor").and_then(Value::as_bool) == Some(true);
        if id == PLAYER
            && !v
                .get("aspects")
                .and_then(Value::as_array)
                .is_some_and(|v| !v.is_empty())
        {
            return Err("player_requires_fate_aspects".into());
        }
        if let Some(raw) = v.get("aspects") {
            for (i, val) in raw.as_array().ok_or("invalid_aspects")?.iter().enumerate() {
                let label = val
                    .as_str()
                    .or_else(|| val.get("name").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("invalid_aspect")?;
                let kind = optional(
                    val,
                    "kind",
                    ["concept", "trouble", "relationship", "free", "free"]
                        .get(i)
                        .copied()
                        .unwrap_or("free"),
                );
                let aid = format!("{id}.aspect.{i}");
                self.aspects.insert(
                    aid.clone(),
                    Aspect {
                        label: label.into(),
                        owner: id.into(),
                        kind: kind.into(),
                        readers: personal_readers(id, val)?,
                        free: BTreeMap::new(),
                        active: true,
                        boost: false,
                    },
                );
                aspects.push(aid);
            }
        }
        let stress_limit = if minor {
            Some(if v.get("stress_limit").is_some() {
                number(v, "stress_limit", 0, 3)?
            } else {
                2
            })
        } else {
            None
        };
        let points = if v.get("points").is_some() {
            number(v, "points", 0, 10000)?
        } else {
            refresh
        };
        let actor = FateActor {
            name,
            skills,
            stunts,
            refresh,
            points,
            aspects,
            minor,
            stress_limit,
            physical: 0,
            mental: 0,
            consequences: BTreeMap::new(),
            pending_income: 0,
            banked_skills: 0,
        };
        if id == PLAYER && !actor.columns() {
            return Err("unsupported_skill_column".into());
        }
        self.actors.insert(id.into(), actor);
        if let Some(personal) = v.get("personal_facts") {
            for (index, fact) in personal
                .as_array()
                .ok_or("invalid_personal_facts")?
                .iter()
                .enumerate()
            {
                if !fact.is_object() {
                    return Err("invalid_personal_fact".into());
                }
                let mut args = fact.clone();
                args["request_id"] = json!(format!("seed.{id}.personal.{index}"));
                args["subject"] = json!(id);
                args["readers"] = json!(personal_readers(id, fact)?);
                if args.get("portable").is_none() {
                    args["portable"] = json!(true);
                }
                self.record_fact(&args)?;
            }
        }
        if let Some(items) = v.get("techniques") {
            for (i, v) in items
                .as_array()
                .ok_or("invalid_techniques")?
                .iter()
                .enumerate()
            {
                if !v.is_object() {
                    return Err("invalid_technique".into());
                }
                let mut args = v.clone();
                args["request_id"] = json!(format!("seed.{id}.technique.{i}"));
                args["actor"] = json!(id);
                self.learn_technique(&args)?;
            }
        }
        Ok(())
    }

    pub fn character_package(&self) -> Value {
        let a = &self.actors[PLAYER];
        let aspects: Vec<_> = a
            .aspects
            .iter()
            .filter_map(|id| self.aspects.get(id))
            .filter(|v| v.active && v.visible(PLAYER))
            .map(|v| {
                let mut row = json!({"kind":v.kind,"name":v.label});
                if v.readers.contains("public") {
                    row["readers"] = json!(["public"]);
                }
                row
            })
            .collect();
        let techniques: Vec<_> = self
            .techniques
            .iter()
            .filter(|(_, t)| t.students.contains(PLAYER))
            .map(|(id, t)| t.export(id))
            .collect();
        let personal:Vec<_>=self.facts.values().filter(|f| f.subject==PLAYER && f.until.is_none() && f.portable && (f.readers.contains(PLAYER)||f.readers.contains("public")))
            .map(|f|{
                let mut row=json!({"key":f.key,"text":f.text,"aspect":f.aspect_id.as_ref().and_then(|id|self.aspects.get(id)).map(|a|&a.label)});
                if f.readers.contains("public"){row["readers"]=json!(["public"]);}
                row
            }).collect();
        json!({"name":a.name,"skills":a.skills,"aspects":aspects,"stunts":a.stunts,"refresh":a.refresh,"techniques":techniques,"personal_facts":personal})
    }
}

fn personal_readers(owner: &str, row: &Value) -> FateResult<BTreeSet<String>> {
    if row.get("readers").is_none() {
        return Ok(BTreeSet::from([owner.into()]));
    }
    let mut readers = BTreeSet::new();
    for raw in audience(row)? {
        let name = raw.trim();
        let id = name
            .strip_prefix("actor:")
            .or_else(|| name.strip_prefix("npc:"))
            .unwrap_or(name);
        if id.is_empty() {
            return Err("invalid_reader".into());
        }
        readers.insert(if id == "self" { owner } else { id }.into());
    }
    if readers.is_empty() {
        readers.insert("gm".into());
    }
    Ok(readers)
}
