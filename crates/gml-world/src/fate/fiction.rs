use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Fact {
    pub subject: String,
    pub key: String,
    pub text: String,
    pub readers: BTreeSet<String>,
    pub source: String,
    pub since: u64,
    pub until: Option<u64>,
    pub aspect_id: Option<String>,
    pub recovery: String,
    pub limits: String,
    #[serde(default)]
    pub portable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Observation {
    pub who: String,
    pub fact_id: String,
    pub text: String,
    pub key: String,
    pub source: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Technique {
    pub name: String,
    pub school: String,
    pub action: String,
    pub skill: String,
    pub effect: String,
    pub permission: String,
    pub targets: String,
    pub conditions: String,
    pub aliases: BTreeSet<String>,
    pub students: BTreeSet<String>,
}
impl Technique {
    fn equivalent(&self, other: &Self) -> bool {
        self.school == other.school
            && self.action == other.action
            && self.skill == other.skill
            && self.effect == other.effect
            && self.permission == other.permission
            && self.targets == other.targets
            && self.conditions == other.conditions
    }
    pub(super) fn export(&self, id: &str) -> Value {
        json!({"id":id,"name":self.name,"school":self.school,"action":self.action,"skill":self.skill,"effect":self.effect,
        "permission":self.permission,"targets":self.targets,"conditions":self.conditions,"aliases":self.aliases})
    }
}

impl FateState {
    pub(super) fn record_fiction(&mut self, a: &Value) -> FateResult<Value> {
        let event = field(a, "request_id")?;
        let reason = field(a, "reason")?;
        let steps = a
            .get("changes")
            .and_then(Value::as_array)
            .filter(|s| !s.is_empty() && s.len() <= 32)
            .ok_or("invalid_fiction_changes")?;
        let mut results = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let mut item = step.clone();
            if !item.is_object() {
                return Err("invalid_fiction_change".into());
            }
            item["request_id"] = json!(format!("{event}.{index}"));
            let result = match field(step, "op")? {
                "record_fact" => self.record_fact(&item)?,
                "record_event" => self.record_trigger(&item)?,
                "close_fact" => self.close_fact(&item)?,
                "observe" => self.observe(&item)?,
                "learn_technique" => self.learn_technique(&item)?,
                "alias_technique" => self.alias_technique(&item)?,
                _ => return Err("unsupported_fiction_change".into()),
            };
            results.push(result);
        }
        self.record(
            a,
            "fiction",
            optional(a, "subject", "world"),
            reason,
            audience(a)?,
        )?;
        Ok(json!({"event":event,"changes":results}))
    }

    pub(super) fn record_fact(&mut self, a: &Value) -> FateResult<Value> {
        let id = optional(a, "id", field(a, "request_id")?);
        if self.facts.contains_key(id) {
            return Err("duplicate_fact".into());
        }
        let subject = field(a, "subject")?;
        let key = field(a, "key")?;
        let text = field(a, "text")?;
        let readers = audience(a)?;
        let fatigue = key == "magic_fatigue";
        if fatigue {
            field(a, "recovery")?;
            field(a, "limits")?;
            if !matches!(field(a, "basis")?, "established" | "accepted_cost") {
                return Err("fatigue_requires_fictional_basis".into());
            }
            if a["basis"] == "accepted_cost" && subject == PLAYER {
                let id = field(a, "cost_event")?;
                let accepted = self.receipts.iter().any(|(key, r)| {
                    matches!(r.op.as_str(), "conclude" | "pass")
                        && r.result["price"].is_string()
                        && ((key == id
                            && (r.args["_source"] == "player"
                                || r.result["player_choice_id"].is_string()))
                            || r.result["player_choice_id"].as_str() == Some(id))
                });
                if !accepted {
                    return Err("missing_accepted_player_cost".into());
                }
            }
        }
        let existing = self
            .facts
            .iter()
            .find(|(_, f)| f.subject == subject && f.key == key && f.until.is_none())
            .map(|(id, _)| id.clone());
        if let Some(old) = existing {
            if a.get("replaces").and_then(Value::as_str) != Some(&old) {
                return Err("fact_requires_explicit_replacement".into());
            }
            self.retire_fact(&old)?;
        } else if a.get("replaces").is_some() {
            return Err("stale_fact".into());
        }
        let aspect_id = match a
            .get("aspect")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            Some(label) => {
                let aid = format!("fact.{id}");
                self.aspects.insert(
                    aid.clone(),
                    Aspect {
                        label: label.into(),
                        owner: subject.into(),
                        kind: "situational".into(),
                        readers: readers.clone(),
                        free: BTreeMap::new(),
                        active: true,
                        boost: false,
                    },
                );
                Some(aid)
            }
            None => None,
        };
        let fact = Fact {
            subject: subject.into(),
            key: key.into(),
            text: text.into(),
            readers: readers.clone(),
            source: field(a, "request_id")?.into(),
            since: self.revision,
            until: None,
            aspect_id: aspect_id.clone(),
            limits: optional(a, "limits", "").into(),
            recovery: optional(a, "recovery", "").into(),
            portable: !fatigue
                && a.get("portable")
                    .and_then(Value::as_bool)
                    .unwrap_or(key.starts_with("ability.") || matches!(
                        key,
                        "nature" | "origin" | "heritage" | "ability" | "appearance"
                    )),
        };
        self.facts.insert(id.to_owned(), fact);
        self.record(a, "record_fact", subject, text, readers)?;
        Ok(json!({"fact_id":id,"aspect_id":aspect_id}))
    }
    fn retire_fact(&mut self, id: &str) -> FateResult<()> {
        let f = self.facts.get_mut(id).ok_or("unknown_fact")?;
        if f.until.is_some() {
            return Err("fact_already_closed".into());
        }
        f.until = Some(self.revision);
        if let Some(asp) = f.aspect_id.as_ref().and_then(|id| self.aspects.get_mut(id)) {
            asp.active = false;
        }
        Ok(())
    }
    pub(super) fn close_fact(&mut self, a: &Value) -> FateResult<Value> {
        let id = field(a, "fact_id")?;
        let reason = field(a, "reason")?;
        let f = self.facts.get(id).ok_or("unknown_fact")?.clone();
        self.retire_fact(id)?;
        self.record(a, "close_fact", &f.subject, reason, f.readers)?;
        Ok(json!({"closed":id}))
    }
    pub(super) fn observe(&mut self, a: &Value) -> FateResult<Value> {
        let who = field(a, "who")?;
        self.actor(who)?;
        let fid = field(a, "fact_id")?;
        if !self.facts.contains_key(fid) {
            return Err("unknown_fact".into());
        }
        let text = field(a, "text")?;
        let source = field(a, "source")?;
        self.observations.push(Observation {
            who: who.into(),
            fact_id: fid.into(),
            text: text.into(),
            key: optional(a, "key", "observation").into(),
            source: source.into(),
            revision: self.revision,
        });
        self.record(a, "observation", who, text, BTreeSet::from([who.into()]))?;
        Ok(json!({"witness":who}))
    }
    pub(super) fn learn_technique(&mut self, a: &Value) -> FateResult<Value> {
        let actor = optional(a, "actor", PLAYER);
        self.actor(actor)?;
        let name = field(a, "name")?;
        let action = field(a, "action")?;
        if !matches!(
            action,
            "attack" | "defend" | "overcome" | "create_advantage"
        ) {
            return Err("invalid_action".into());
        }
        let aliases: BTreeSet<String> = match a.get("aliases") {
            None => BTreeSet::new(),
            Some(v) => v
                .as_array()
                .ok_or("invalid_aliases")?
                .iter()
                .map(|s| {
                    s.as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| String::from("invalid_alias"))
                })
                .collect::<FateResult<_>>()?,
        };
        let mut t = Technique {
            name: name.into(),
            school: field(a, "school")?.into(),
            action: action.into(),
            skill: field(a, "skill")?.into(),
            effect: field(a, "effect")?.into(),
            permission: optional(a, "permission", "").into(),
            targets: optional(a, "targets", "").into(),
            conditions: optional(a, "conditions", "").into(),
            aliases,
            students: BTreeSet::from([actor.into()]),
        };
        self.actor(actor)?.skill(&t.skill)?;
        let requested = optional(a, "id", field(a, "request_id")?);
        let wanted = self
            .technique_redirects
            .get(requested)
            .map(String::as_str)
            .unwrap_or(requested);
        if self
            .techniques
            .get(wanted)
            .is_some_and(|old| !old.equivalent(&t))
        {
            return Err("technique_id_conflict".into());
        }
        let id = if let Some((id, old)) = self.techniques.iter_mut().find(|(_, x)| x.equivalent(&t))
        {
            old.students.insert(actor.into());
            old.aliases.append(&mut t.aliases);
            if old.name != name {
                old.aliases.insert(name.into());
            }
            id.clone()
        } else {
            self.techniques.insert(wanted.into(), t);
            wanted.to_string()
        };
        if id != requested {
            self.technique_redirects
                .insert(requested.into(), id.clone());
        }
        self.record(a, "technique", actor, name, BTreeSet::from([actor.into()]))?;
        Ok(json!({"technique_id":id}))
    }
    pub(super) fn alias_technique(&mut self, a: &Value) -> FateResult<Value> {
        let requested = field(a, "technique_id")?;
        let id = self
            .technique_redirects
            .get(requested)
            .map(String::as_str)
            .unwrap_or(requested)
            .to_owned();
        if let Some(other) = a.get("merge_id").and_then(Value::as_str) {
            field(a, "reason")?;
            if other == id || self.technique_redirects.contains_key(other) {
                return Err("already_canonicalized".into());
            }
            let old = self.techniques.get(other).ok_or("unknown_technique")?;
            let keep = self.techniques.get(&id).ok_or("unknown_technique")?;
            if old.school != keep.school
                || old.action != keep.action
                || !old.skill.eq_ignore_ascii_case(&keep.skill)
                || old.permission != keep.permission
                || old.conditions != keep.conditions
                || old.targets != keep.targets
            {
                return Err("incompatible_technique_profile".into());
            }
            let mut merged = self.techniques.remove(other).ok_or("unknown_technique")?;
            let keep = self.techniques.get_mut(&id).ok_or("unknown_technique")?;
            keep.aliases.insert(merged.name);
            keep.aliases.append(&mut merged.aliases);
            keep.students.append(&mut merged.students);
            for dest in self.technique_redirects.values_mut() {
                if dest == other {
                    dest.clone_from(&id);
                }
            }
            self.technique_redirects.insert(other.into(), id.clone());
        } else {
            let alias = field(a, "alias")?;
            self.techniques
                .get_mut(&id)
                .ok_or("unknown_technique")?
                .aliases
                .insert(alias.into());
        }
        Ok(json!({"technique_id":id,"alias":a.get("alias"),"merged":a.get("merge_id")}))
    }
    pub(super) fn practice(&mut self, a: &Value) -> FateResult<Value> {
        let actor = optional(a, "actor", PLAYER);
        self.actor(actor)?;
        self.record(
            a,
            "practice",
            actor,
            field(a, "text")?,
            BTreeSet::from([actor.into()]),
        )?;
        Ok(json!({"recorded":true}))
    }
}
