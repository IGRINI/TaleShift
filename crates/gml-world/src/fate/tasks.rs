use super::rolls::Check;
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SceneTask {
    kind: String,
    goal: String,
    readers: BTreeSet<String>,
    finished: bool,
    steps: BTreeMap<String, Option<Value>>,
    victories: BTreeMap<String, u32>,
    exchange: u32,
    target: u32,
    ticks: BTreeSet<String>,
    trigger: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    stop_on: String,
    on_finish: Option<Value>,
    winner: Option<String>,
}

impl FateState {
    pub(super) fn start_task(&mut self, a: &Value) -> FateResult<Value> {
        self.require_idle()?;
        let id = optional(a, "id", field(a, "request_id")?);
        if self.tasks.contains_key(id) {
            return Err("duplicate_task".into());
        }
        let kind = field(a, "kind")?;
        let goal = field(a, "goal")?;
        let mut steps = BTreeMap::new();
        let mut victories = BTreeMap::new();
        let mut target = 0;
        match kind {
            "challenge" | "contest" => {
                let key = if kind == "challenge" {
                    "steps"
                } else {
                    "sides"
                };
                for val in a
                    .get(key)
                    .and_then(Value::as_array)
                    .ok_or("missing_task_steps")?
                {
                    let step = val
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("invalid_step")?;
                    if steps.insert(step.to_string(), None).is_some() {
                        return Err("duplicate_task_step".into());
                    }
                    if kind == "contest" {
                        victories.insert(step.to_owned(), 0);
                    }
                }
                if steps.len() < 2 {
                    return Err("task_requires_multiple_steps_or_sides".into());
                }
                if kind == "contest" {
                    target = if a.get("target").is_some() {
                        number(a, "target", 1, 5)? as u32
                    } else {
                        3
                    };
                }
            }
            "countdown" => {
                target = number(a, "target", 1, 100)? as u32;
                field(a, "trigger")?;
            }
            _ => return Err("unknown_task_kind".into()),
        }
        let finish = a.get("on_finish").cloned();
        if finish.is_some()
            && (kind != "countdown"
                || !finish.as_ref().is_some_and(|v| {
                    v.get("key").is_some() && v.get("text").is_some() && v.get("subject").is_some()
                }))
        {
            return Err("invalid_countdown_transition".into());
        }
        self.tasks.insert(
            id.into(),
            SceneTask {
                kind: kind.into(),
                goal: goal.into(),
                readers: audience(a)?,
                finished: false,
                steps,
                victories,
                exchange: 1,
                target,
                ticks: BTreeSet::new(),
                trigger: optional(a, "trigger", "").into(),
                subject: optional(
                    a,
                    "subject",
                    finish
                        .as_ref()
                        .and_then(|v| v.get("subject"))
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                )
                .into(),
                stop_on: optional(a, "stop_on", "").into(),
                on_finish: finish,
                winner: None,
            },
        );
        Ok(json!({"task_id":id}))
    }
    pub(super) fn task_for_check(
        &self,
        a: &Value,
        action: &str,
    ) -> FateResult<Option<(String, String, Option<String>)>> {
        let Some(id) = a.get("task_id") else {
            return Ok(None);
        };
        let id = id.as_str().ok_or("invalid_task_id")?;
        let task = self
            .tasks
            .get(id)
            .filter(|t| !t.finished)
            .ok_or("no_open_task")?;
        if action != "overcome" || task.kind == "countdown" {
            return Err("task_requires_overcome".into());
        }
        let step = field(a, "step")?;
        if !matches!(task.steps.get(step), Some(None)) {
            return Err("unavailable_task_step".into());
        }
        let opposed = a
            .get("opposing_side")
            .map(|_| field(a, "opposing_side").map(str::to_owned))
            .transpose()?;
        if let Some(other) = &opposed {
            if task.kind != "contest"
                || a.get("opponent").is_none()
                || other == step
                || !matches!(task.steps.get(other), Some(None))
            {
                return Err("invalid_opposing_side".into());
            }
        }
        Ok(Some((id.into(), step.into(), opposed)))
    }
    pub(super) fn finish_task_check(
        &mut self,
        a: &Value,
        c: &Check,
        achieved: bool,
    ) -> FateResult<()> {
        let (id, step, opposed) = c.task.as_ref().ok_or("missing_task")?;
        let task = self
            .tasks
            .get_mut(id)
            .filter(|t| !t.finished)
            .ok_or("no_open_task")?;
        task.steps.insert(step.clone(),Some(json!({"check":c.id,"achieved":achieved,"total":c.total,"style":c.total-c.opposition>=3})));
        if let Some(other) = opposed {
            task.steps.insert(other.clone(),Some(json!({"check":c.id,"achieved":c.opposition>c.total,"total":c.opposition,"style":c.opposition-c.total>=3})));
        }
        if task.steps.values().any(Option::is_none) {
            return Ok(());
        }
        if task.kind == "challenge" {
            task.finished = true;
            return Ok(());
        }
        let top = task
            .steps
            .values()
            .flatten()
            .filter_map(|v| v["total"].as_i64())
            .max()
            .ok_or("empty_contest")?;
        let mut leaders = task.steps.iter().filter_map(|(id, v)| {
            v.as_ref()
                .filter(|v| v["total"].as_i64() == Some(top))
                .map(|v| (id.clone(), v["style"] == true))
        });
        let (leader, style) = leaders.next().ok_or("empty_contest")?;
        let tied = leaders.next().is_some();
        if !tied {
            let unique_style = style
                && task
                    .steps
                    .values()
                    .flatten()
                    .filter(|v| v["style"] == true)
                    .count()
                    == 1;
            let score = task
                .victories
                .get_mut(&leader)
                .ok_or("unknown_contest_side")?;
            *score += if unique_style { 2 } else { 1 };
            if *score >= task.target {
                task.winner = Some(leader);
                task.finished = true;
            }
        }
        if !task.finished {
            task.exchange += 1;
            task.steps.values_mut().for_each(|result| *result = None);
        }
        if tied {
            let readers = task.readers.clone();
            let display = format!("{}: ничья, обстоятельства изменились", task.goal);
            let aid = format!("contest.{}.{}", id, task.exchange);
            self.aspects.insert(
                aid,
                Aspect {
                    label: optional(a, "twist", &display).into(),
                    owner: "scene".into(),
                    kind: "situation".into(),
                    readers,
                    free: BTreeMap::new(),
                    active: true,
                    boost: false,
                },
            );
        }
        Ok(())
    }
    pub(super) fn record_trigger(&mut self, a: &Value) -> FateResult<Value> {
        let kind = field(a, "kind")?;
        let subject = field(a, "subject")?;
        let event = field(a, "request_id")?;
        self.record(a, kind, subject, field(a, "text")?, audience(a)?)?;
        let affected: Vec<_> = self
            .tasks
            .iter()
            .filter(|(_, t)| {
                !t.finished
                    && t.kind == "countdown"
                    && (t.subject.is_empty() || t.subject == subject)
                    && (t.trigger == kind || t.stop_on == kind)
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut transitions = Vec::new();
        for id in affected {
            if self.tasks[&id].stop_on == kind {
                self.tasks.get_mut(&id).ok_or("unknown_task")?.finished = true;
                transitions.push(json!({"task_id":id,"cancelled":true}));
            } else {
                transitions.push(self.tick_countdown(&json!({"request_id":format!("{event}.countdown.{id}"),"task_id":id,"source_event":event}))?);
            }
        }
        Ok(json!({"event":event,"transitions":transitions}))
    }
    pub(super) fn tick_countdown(&mut self, a: &Value) -> FateResult<Value> {
        let id = field(a, "task_id")?;
        let source = field(a, "source_event")?;
        let task = self
            .tasks
            .get_mut(id)
            .filter(|t| t.kind == "countdown")
            .ok_or("no_open_countdown")?;
        if task.ticks.contains(source) {
            return Ok(
                json!({"task_id":id,"count":task.ticks.len(),"finished":task.finished,"already_applied":true}),
            );
        }
        if task.finished {
            return Err("no_open_countdown".into());
        }
        if !self.events.iter().any(|e| {
            e.id == source
                && e.kind == task.trigger
                && (task.subject.is_empty() || task.subject == e.subject)
        }) {
            return Err("countdown_trigger_missing".into());
        }
        if !task.ticks.insert(source.to_owned()) {
            return Err("source_event_already_counted".into());
        }
        let count = task.ticks.len();
        let finished = count >= task.target as usize;
        task.finished = finished;
        if finished {
            if let Some(mut f) = task.on_finish.clone() {
                f["request_id"] = json!(field(a, "request_id")?);
                self.record_fact(&f)?;
            }
        }
        Ok(json!({"task_id":id,"count":count,"finished":finished}))
    }
    pub(super) fn task_view(&self, reader: &str) -> Value {
        Value::Array(self.tasks.iter().filter(|(_,t)|reader=="gm"||t.readers.contains("public")||t.readers.contains(reader)).map(|(id,t)|
            json!({"id":id,"kind":t.kind,"goal":t.goal,"finished":t.finished,"steps":t.steps,"victories":t.victories,"winner":t.winner,"exchange":t.exchange,"target":t.target,"count":t.ticks.len()})).collect())
    }
}
