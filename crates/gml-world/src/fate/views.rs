use super::*;

impl FateState {
    pub(super) fn player_conclude_choices(&self, c: &Check) -> Vec<&'static str> {
        let d = c.total - c.opposition;
        if c.stage != "rolled" {
            return vec![];
        }
        let mut choices = vec!["default"];
        if c.actor == PLAYER {
            match c.action.as_str() {
                "overcome" => {
                    if d == 0 {
                        choices.push("boost");
                    }
                    if d == 0 && c.minor_cost.is_some() || d < 0 && c.major_cost.is_some() {
                        choices.push("cost");
                    }
                }
                "attack" if d >= 3 => choices.push("reduce_hit"),
                "create_advantage" if d < 0 && c.existing.is_none() => choices.push("cost"),
                _ => {}
            }
        } else if c.action == "create_advantage"
            && d < 0
            && c.hidden
            && c.opponent.as_deref() == Some(PLAYER)
            && c.existing
                .as_ref()
                .and_then(|id| self.aspects.get(id))
                .is_some_and(|s| s.visible(PLAYER))
        {
            choices.push("reveal");
        }
        choices
    }
    fn aspect_view(&self, reader: &str) -> Vec<Value> {
        self.aspects.iter().filter(|(_,a)|a.active&&a.visible(reader)).map(|(id,a)|json!({
            "id":id,"name":a.label,"owner":a.owner,"kind":a.kind,"free":if reader=="gm"{json!(a.free)}else{json!(a.free.get(reader).copied().unwrap_or_default())},"boost":a.boost
        })).collect()
    }
    fn actor_view(&self, id: &str, reader: &str) -> Value {
        if !self.actors.contains_key(id) {
            return Value::Null;
        }
        let aspects: Vec<_> = self
            .aspect_view(reader)
            .into_iter()
            .filter(|v| v.get("owner").and_then(Value::as_str) == Some(id))
            .collect();
        if reader != id && reader != "gm" {
            return json!({"id":id,"aspects":aspects});
        }
        let mut v = self.sheet_view(id);
        v["aspects"] = json!(aspects);
        v
    }
    fn sheet_view(&self, id: &str) -> Value {
        let a = &self.actors[id];
        json!({"id":id,"name":a.name,"skills":a.skills,"stunts":a.stunts,"points":if id==PLAYER{a.points}else{self.gm_points},"refresh":a.refresh,
        "physical":{"used":a.physical,"max":a.capacity("physical").unwrap_or(0)},"mental":{"used":a.mental,"max":a.capacity("mental").unwrap_or(0)},
        "consequences":a.consequences,"banked_skills":a.banked_skills})
    }
    fn view(&self, reader: &str, at: u64) -> Value {
        let gm = reader == "gm";
        let readable =
            |set: &BTreeSet<String>| gm || set.contains(reader) || set.contains("public");
        let facts:Vec<_>=self.facts.iter().filter(|(_,f)|f.since<=at && f.until.is_none_or(|r|r>at) && readable(&f.readers)).map(|(id,f)|{
            let mut v=json!({"id":id,"subject":f.subject,"key":f.key,"text":f.text,"since":f.since,"limits":f.limits,"recovery":f.recovery,"aspect_id":f.aspect_id});
            if gm{v["source"]=json!(f.source);v["readers"]=json!(f.readers);}v
        }).collect();
        let observations:Vec<_>=self.observations.iter().filter(|o|o.revision<=at && (gm||o.who==reader)).map(|o|{
            let f=self.facts.get(&o.fact_id);
            let mut item=json!({"who":o.who,"subject":f.map(|f| &f.subject),"key":o.key,"text":o.text,"revision":o.revision});
            if gm{item["fact_id"]=json!(o.fact_id);item["source"]=json!(o.source);}
            item
        }).collect();
        let events:Vec<_>=self.events.iter().filter(|e|e.revision<=at && readable(&e.readers)).map(|e|{
            json!({"id":e.id,"revision":e.revision,"scene":e.scene,"session":e.session,"kind":e.kind,"subject":e.subject,"text":e.text})
        }).collect();
        let techniques: Vec<_> = self
            .techniques
            .iter()
            .filter(|(_, t)| gm || t.students.contains(reader))
            .map(|(id, t)| t.export(id))
            .collect();
        let mut v = json!({"version":self.version,"revision":self.revision,"scene":self.scene,"session":self.session,"arc":self.arc,"facts":facts,"events":events,"observations":observations});
        if at < self.revision {
            return v;
        }
        let pending = self
            .pending
            .as_ref()
            .filter(|c| {
                gm || c.actor == reader
                    || c.opponent.as_deref() == Some(reader)
                    || (reader == PLAYER && c.player_involved())
            })
            .map(|c| {
                let mut out = c.snapshot();
                if reader == PLAYER {
                    let roll_key = if c.opponent.as_deref() == Some(PLAYER) {
                        format!("opposition.{}", c.zone_index)
                    } else {
                        "actor".into()
                    };
                    let paid: Vec<_> = c
                        .paid
                        .iter()
                        .filter(|(k, id)| {
                            k == &roll_key
                                && self
                                    .aspects
                                    .get(id)
                                    .is_some_and(|s| s.active && s.visible(PLAYER))
                        })
                        .map(|(_, id)| id)
                        .collect();
                    out["paid_aspects"] = json!(paid);
                    out["conclude_choices"] = json!(self.player_conclude_choices(c));
                    if c.actor == PLAYER
                        && c.stage == "rolled"
                        && (c.zone_targets.is_empty() || c.zone_index + 1 == c.zone_targets.len())
                    {
                        if let Some(conflict) = &self.conflict {
                            let mut after = conflict.clone();
                            after.acted.extend(c.helpers.iter().cloned());
                            let allowed: Vec<_> = after
                                .participants
                                .iter()
                                .filter(|id| after.can_follow(&c.actor, id))
                                .collect();
                            out["next_actor_options"] = json!(allowed);
                        }
                    }
                }
                out
            });
        let compel = self.compel.as_ref().filter(|c| gm || c.actor == reader);
        let conflict = self
            .conflict
            .as_ref()
            .filter(|c| gm || c.participants.iter().any(|id| id == reader));
        v["aspects"] = json!(self.aspect_view(reader));
        v["techniques"] = json!(techniques);
        v["tasks"] = self.task_view(reader);
        v["pending"] = json!(pending);
        v["compel"] = json!(compel);
        v["conflict"] = if gm {
            json!(conflict)
        } else {
            conflict.map(|c|json!({"participants":c.participants,"current":c.current,"goal":c.goal,"exchange":c.exchange,"out":c.out,"zones":c.zones,"sides":c.sides})).unwrap_or(Value::Null)
        };
        if gm || reader == PLAYER {
            v["player_character"] = self.actor_view(PLAYER, reader);
            v["advancement"] = json!(self.advancement);
        }
        if gm {
            v["gm_points"] = json!(self.gm_points);
            v["npcs"] = Value::Object(
                self.actors
                    .keys()
                    .filter(|id| id.as_str() != PLAYER)
                    .map(|id| (id.clone(), self.actor_view(id, "gm")))
                    .collect(),
            );
        } else if reader != PLAYER {
            v["actor"] = self.actor_view(reader, reader);
        }
        v
    }
    pub fn player_view(&self) -> Value {
        self.view(PLAYER, self.revision)
    }
    pub fn gm_view(&self) -> Value {
        self.view("gm", self.revision)
    }
    pub fn gm_scene_context(&self, place: &str) -> Value {
        let current = |subject: &str| {
            let mut rows: Vec<_> = self
                .facts
                .iter()
                .filter(|(_, f)| !subject.is_empty() && f.subject == subject && f.until.is_none())
                .collect();
            rows.sort_by_key(|(id, f)| (std::cmp::Reverse(f.since), *id));
            rows.into_iter().take(8).map(|(id,f)|json!({"id":id,"key":f.key,"text":f.text.chars().take(240).collect::<String>()})).collect::<Vec<_>>()
        };
        json!({"ruleset":"fate_condensed_v1","scene":self.scene,"session":self.session,"arc":self.arc,"revision":self.revision,
            "gm_points":self.gm_points,"player":self.actor_view(PLAYER,"gm"),"conflict":self.conflict,"compel":self.compel,
            "pending":self.pending.as_ref().map(Check::snapshot),"facts_here":current(place),"player_facts":current(PLAYER)})
    }
    pub fn visible_facts(&self, reader: &str, subject: &str, at_revision: u64) -> Value {
        self.inspect(&json!({"reader":reader,"subject":subject,"at_revision":at_revision}))
            .ok()
            .and_then(|v| v.get("facts").cloned())
            .unwrap_or_else(|| json!([]))
    }
    pub fn npc_view(&self, id: &str) -> Value {
        if matches!(id, "gm" | "public" | "player") || !self.actors.contains_key(id) {
            return Value::Null;
        }
        self.view(id, self.revision)
    }
    pub(super) fn inspect(&self, a: &Value) -> FateResult<Value> {
        let reader = optional(a, "reader", "gm");
        if !matches!(reader, "gm" | "public") && !self.actors.contains_key(reader) {
            return Err("unknown_reader".into());
        }
        let at = a
            .get("at_revision")
            .map(|v| {
                v.as_u64()
                    .filter(|r| *r <= self.revision)
                    .ok_or("invalid_revision")
            })
            .transpose()?
            .unwrap_or(self.revision);
        let mut v = self.view(reader, at);
        let query = optional(a, "query", "").to_lowercase();
        let subject = optional(a, "subject", "");
        for (key, subject_key) in [
            ("facts", "subject"),
            ("events", "subject"),
            ("aspects", "owner"),
            ("observations", "subject"),
            ("techniques", "school"),
        ] {
            if let Some(rows) = v.get_mut(key).and_then(Value::as_array_mut) {
                rows.retain(|row| {
                    (subject.is_empty()
                        || row.get(subject_key).and_then(Value::as_str) == Some(subject))
                        && (query.is_empty() || row.to_string().to_lowercase().contains(&query))
                });
            }
        }
        Ok(v)
    }
    pub fn gm_act(&mut self, op: &str, a: &Value, rng: &mut MersenneTwister) -> FateResult<Value> {
        if self.existing_receipt(op, a, "gm")? {
            return self.bound_act(op, a, rng, "gm");
        }
        let actor = optional(a, "actor", PLAYER);
        let protected = match op {
            "conclude" | "roll" => self
                .pending
                .as_ref()
                .is_some_and(|c| c.player_involved() && c.stage != "gm_response"),
            "absorb" => self
                .pending
                .as_ref()
                .is_some_and(|c| c.opponent.as_deref() == Some(PLAYER)),
            "answer_compel" => {
                self.compel.as_ref().is_some_and(|c| c.actor == PLAYER)
                    && optional(a, "answer", "") != "withdraw"
            }
            "invoke" | "concede" | "share_invoke" => actor == PLAYER,
            "advance" => true,
            _ => false,
        };
        if protected {
            return Err("player_decision_required".into());
        }
        self.bound_act(op, a, rng, "gm")
    }
    pub fn player_act(
        &mut self,
        op: &str,
        a: &Value,
        rng: &mut MersenneTwister,
    ) -> FateResult<Value> {
        if !a.is_object() {
            return Err("invalid_args".into());
        }
        let mut own = a.clone();
        if op == "inspect" {
            own["reader"] = json!(PLAYER);
            return self.inspect(&own);
        }
        if own.get("actor").is_some_and(|v| v.as_str() != Some(PLAYER)) {
            return Err("not_player_actor".into());
        }
        if matches!(op, "concede" | "invoke" | "share_invoke") {
            own["actor"] = json!(PLAYER);
        }
        if self.existing_receipt(op, &own, "player")? {
            return self.bound_act(op, &own, rng, "player");
        }
        let permitted = match op {
            "roll" | "conclude" | "pass" | "invoke" => self
                .pending
                .as_ref()
                .is_some_and(|c| c.player_involved() && c.stage != "gm_response"),
            "absorb" => self
                .pending
                .as_ref()
                .is_some_and(|c| c.opponent.as_deref() == Some(PLAYER)),
            "answer_compel" => {
                self.compel.as_ref().is_some_and(|c| c.actor == PLAYER)
                    && matches!(
                        a.get("answer").and_then(Value::as_str),
                        Some("accept" | "refuse")
                    )
            }
            "advance" | "concede" | "share_invoke" => true,
            _ => false,
        };
        if !permitted {
            return Err("unavailable_player_action".into());
        }
        self.bound_act(op, &own, rng, "player")
    }
    fn existing_receipt(&self, op: &str, a: &Value, role: &str) -> FateResult<bool> {
        if op == "inspect" {
            return Ok(false);
        }
        let id = field(a, "request_id")?;
        let Some(prev) = self.receipts.get(id) else {
            return Ok(false);
        };
        if prev.args.get("_source").and_then(Value::as_str) != Some(role) {
            return Err("request_id_conflict".into());
        }
        Ok(true)
    }
    fn bound_act(
        &mut self,
        op: &str,
        a: &Value,
        rng: &mut MersenneTwister,
        role: &str,
    ) -> FateResult<Value> {
        if !a.is_object() {
            return Err("invalid_args".into());
        }
        let mut args = a.clone();
        args["_source"] = json!(role);
        self.act(op, &args, rng)
    }
}
