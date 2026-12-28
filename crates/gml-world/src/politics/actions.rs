use super::*;
use crate::canon::ids::{hash_parts, stable_id};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Reveal {
        state_id: String,
    },
    Government {
        state_id: String,
        form: Option<Form>,
        capital_id: Option<String>,
        council: Option<String>,
        laws: Option<Vec<String>>,
        succession: Option<String>,
    },
    House {
        state_id: String,
        name: String,
        founder_id: String,
        motto: String,
        arms: String,
        tradition: String,
        goal: String,
        overlord_id: Option<String>,
    },
    Charter {
        house_id: String,
        name: Option<String>,
        motto: Option<String>,
        arms: Option<String>,
        tradition: Option<String>,
        goal: Option<String>,
        head_id: Option<String>,
    },
    Person {
        name: String,
        title: String,
        house_id: String,
        #[serde(default)]
        parents: Vec<String>,
        npc_id: Option<String>,
    },
    Bind {
        person_id: String,
        npc_id: String,
    },
    Identity {
        person_id: String,
        name: String,
        title: String,
    },
    Marriage {
        person_id: String,
        spouse_id: String,
    },
    Vassal {
        house_id: String,
        overlord_id: Option<String>,
    },
    Grant {
        site_id: String,
        person_id: String,
        title: String,
    },
    Appoint {
        state_id: String,
        person_id: String,
        title: String,
    },
    Heirs {
        state_id: String,
        heirs: Vec<String>,
    },
    Enthrone {
        state_id: String,
        person_id: String,
    },
    Death {
        person_id: String,
    },
    Diplomacy {
        a: String,
        b: String,
        status: Status,
    },
    Coup {
        state_id: String,
        person_id: String,
    },
    Transfer {
        site_id: String,
        state_id: String,
    },
    FoundState {
        site_id: String,
        name: String,
        form: Form,
        person_id: String,
        council: String,
        laws: Vec<String>,
        succession: String,
    },
    Cancel {
        order_id: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    op: String,
    request_id: Option<String>,
    reason: Option<String>,
    #[serde(default)]
    delay_days: u16,
    #[serde(default)]
    player_consent: bool,
    #[serde(default)]
    args: serde_json::Map<String, Value>,
}

fn text(value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().count() > max || value.chars().any(char::is_control)
    {
        return Err(format!("Expected 1–{max} visible characters"));
    }
    Ok(())
}

fn validate_laws(laws: &[String]) -> Result<(), String> {
    if laws.is_empty() || laws.len() > 8 {
        return Err("Supply one to eight public laws".into());
    }
    for law in laws {
        text(law, 240)?;
    }
    Ok(())
}

impl Action {
    fn needs_consent(&self) -> bool {
        match self {
            Self::House { founder_id, .. } => founder_id == "player",
            Self::Person { parents, .. } => parents.iter().any(|id| id == "player"),
            Self::Marriage {
                person_id,
                spouse_id,
            } => person_id == "player" || spouse_id == "player",
            Self::Heirs { heirs, .. } => heirs.iter().any(|id| id == "player"),
            Self::Charter { head_id, .. } => head_id.as_deref() == Some("player"),
            Self::Grant { person_id, .. }
            | Self::Appoint { person_id, .. }
            | Self::Enthrone { person_id, .. }
            | Self::Coup { person_id, .. }
            | Self::FoundState { person_id, .. } => person_id == "player",
            _ => false,
        }
    }

    pub(super) fn guard(
        &self,
        politics: &Politics,
    ) -> Result<(Option<String>, Option<String>, Option<Status>), String> {
        let mut ruler = None;
        let mut owner = None;
        let mut relation = None;
        match self {
            Self::Coup { state_id, .. } => ruler = politics.government(state_id)?.ruler_id.clone(),
            Self::Transfer { site_id, state_id } => {
                let estate = politics.estates.get(site_id).ok_or("Unknown estate")?;
                owner = Some(estate.state_id.clone());
                relation = Some(politics.relation(&estate.state_id, state_id));
            }
            Self::Diplomacy { a, b, .. } => relation = Some(politics.relation(a, b)),
            Self::Marriage { .. } => (),
            _ => {
                return Err(
                    "Only a marriage, coup, transfer or diplomatic change can be scheduled".into(),
                )
            }
        }
        Ok((ruler, owner, relation))
    }
}

impl World {
    pub fn politics_action(&mut self, input: &Value) -> Result<Value, String> {
        let command: Command = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
        if command.op == "inspect" {
            return self.inspect_politics(command.args);
        }
        let key = command
            .request_id
            .ok_or("Mutations need a unique request_id")?;
        if key.is_empty()
            || key.len() > 96
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(
                "Use 1–96 ASCII letters, digits, hyphens or underscores for request_id".into(),
            );
        }
        let reason = command
            .reason
            .ok_or("Explain the established cause of this change")?;
        text(&reason, 360)?;
        let mut fields = command.args;
        if fields
            .insert("op".into(), Value::String(command.op))
            .is_some()
        {
            return Err("Put op outside args".into());
        }
        let action: Action =
            serde_json::from_value(Value::Object(fields)).map_err(|e| e.to_string())?;
        let fingerprint =
            hash_parts(&[
                &json!([action, reason, command.delay_days, command.player_consent]).to_string(),
            ]);
        let canon = &self.world_canon;
        if let Some(done) = canon.politics.receipts.get(&key) {
            return if done.fingerprint == fingerprint {
                Ok(done.result.clone())
            } else {
                Err("request_id already used for a different political action".into())
            };
        }
        let consent = action.needs_consent()
            || match &action {
                Action::Vassal { house_id, .. } => canon
                    .politics
                    .houses
                    .get(house_id)
                    .is_some_and(|h| h.head_id.as_deref() == Some("player")),
                _ => false,
            };
        if consent && (!command.player_consent || command.delay_days > 0) {
            return Err(
                "This commitment requires explicit current player consent and immediate resolution"
                    .into(),
            );
        }
        let now = canon.clock_minutes;
        let ru = canon.content_locale.is_russian();
        let mut politics = canon.politics.clone();
        let mut atlas = canon
            .atlas
            .clone()
            .ok_or("A political action needs a campaign map")?;
        if let Action::House { founder_id, .. }
        | Action::FoundState {
            person_id: founder_id,
            ..
        } = &action
        {
            if founder_id != "player" && !politics.people.contains_key(founder_id) {
                let npc = self
                    .npcs
                    .get(founder_id)
                    .filter(|n| n.life_status != "dead")
                    .ok_or("Unknown founder")?;
                if politics
                    .people
                    .values()
                    .any(|p| p.npc_id.as_ref() == Some(founder_id))
                {
                    return Err("Use the existing political person ID for this founder".into());
                }
                politics.people.insert(
                    founder_id.clone(),
                    Person {
                        id: founder_id.clone(),
                        name: npc.name.clone(),
                        house_id: None,
                        title: npc.role.clone(),
                        parents: vec![],
                        spouse_id: None,
                        alive: true,
                        npc_id: Some(founder_id.clone()),
                    },
                );
            }
        }
        let npc = match &action {
            Action::Bind { npc_id, .. }
            | Action::Person {
                npc_id: Some(npc_id),
                ..
            } => {
                if politics
                    .people
                    .values()
                    .any(|p| p.npc_id.as_ref() == Some(npc_id))
                {
                    return Err("This NPC already has a political identity".into());
                }
                let npc = self
                    .npcs
                    .get(npc_id)
                    .filter(|n| n.life_status != "dead")
                    .ok_or("Use a living NPC from the roster")?;
                Some(npc.name.clone())
            }
            _ => None,
        };
        if consent && !politics.people.contains_key("player") {
            if self.player_character.life_status == "dead" {
                return Err("The hero is deceased".into());
            }
            politics.people.insert(
                "player".into(),
                Person {
                    id: "player".into(),
                    name: self.player_character.name.clone(),
                    house_id: None,
                    parents: vec![],
                    spouse_id: None,
                    title: String::new(),
                    alive: true,
                    npc_id: None,
                },
            );
        }
        let result = if command.delay_days > 0 {
            if command.delay_days > 365 || politics.orders.len() >= 32 {
                return Err("Schedule within 365 days, up to 32 pending events".into());
            }
            let (ruler, owner, relation) = action.guard(&politics)?;
            politics
                .clone()
                .apply(&mut atlas, &action, &key, now, ru, None)?;
            let due = now
                .saturating_add(i64::from(command.delay_days).saturating_mul(politics.day_minutes));
            politics.orders.push(Order {
                id: key.clone(),
                due,
                action,
                reason,
                ruler,
                owner,
                relation,
            });
            politics.orders.sort_by_key(|o| o.due);
            json!({"scheduled":true,"order_id":key,"due_day":politics.day(due)})
        } else {
            let result = politics.apply(&mut atlas, &action, &key, now, ru, npc)?;
            if let Action::Grant {
                site_id, person_id, ..
            }
            | Action::FoundState {
                site_id, person_id, ..
            } = &action
            {
                if person_id == "player" {
                    self.world_canon.atlas_discovery.learn_site(&atlas, site_id);
                }
            }
            if matches!(action, Action::FoundState { .. } | Action::Transfer { .. }) {
                self.world_canon.atlas = Some(atlas);
                self.world_canon.sync_estate_authority();
            }
            result
        };
        politics.receipts.insert(
            key,
            Receipt {
                fingerprint,
                result: result.clone(),
            },
        );
        self.world_canon.politics = politics;
        self.world_canon.sync_house_members();
        self.sync_court_roles();
        Ok(result)
    }
}

impl Politics {
    pub(super) fn apply(
        &mut self,
        atlas: &mut WorldAtlas,
        action: &Action,
        key: &str,
        now: i64,
        ru: bool,
        npc_name: Option<String>,
    ) -> Result<Value, String> {
        use Action::*;
        let mut states = Vec::new();
        let mut sites = Vec::new();
        let mut result = json!({"ok":true});
        let message = match action {
            Reveal { state_id } => {
                self.government(state_id)?;
                self.discovered.insert(state_id.clone());
                return Ok(json!({"ok":true,"state_id":state_id}));
            }
            Government {
                state_id,
                form,
                capital_id,
                council,
                laws,
                succession,
            } => {
                self.government(state_id)?;
                if let Some(id) = capital_id {
                    if self.estates.get(id).is_none_or(|e| e.state_id != *state_id) {
                        return Err(
                            "The capital must be a governed settlement of this state".into()
                        );
                    }
                }
                let government = self.governments.get_mut(state_id).unwrap();
                if let Some(form) = form {
                    if government.form != *form {
                        (government.council, government.succession, government.laws) =
                            super::seed::institutions(*form, false, ru);
                    }
                    government.form = *form;
                    if !form.hereditary() {
                        government.heirs.clear();
                    }
                    if let Some(person) = government
                        .ruler_id
                        .as_ref()
                        .and_then(|id| self.people.get_mut(id))
                    {
                        person.title = form.ruler_title(ru);
                    }
                }
                if let Some(id) = capital_id {
                    government.capital_id = Some(id.clone());
                }
                if let Some(council) = council {
                    text(council, 120)?;
                    government.council.clone_from(council);
                }
                if let Some(laws) = laws {
                    validate_laws(laws)?;
                    government.laws.clone_from(laws);
                }
                if let Some(rule) = succession {
                    text(rule, 240)?;
                    government.succession.clone_from(rule);
                }
                states.push(state_id.clone());
                format!(
                    "{} · {}",
                    government.name,
                    local(
                        ru,
                        "Изменилось государственное устройство",
                        "The constitution changed"
                    )
                )
            }
            House {
                state_id,
                name,
                founder_id,
                motto,
                arms,
                tradition,
                goal,
                overlord_id,
            } => {
                self.government(state_id)?;
                let founder = self.living(founder_id)?;
                if founder.house_id.is_some() {
                    return Err("The founder already belongs to a house".into());
                }
                text(name, 100)?;
                for value in [motto, arms, tradition, goal] {
                    text(value, 200)?;
                }
                if self
                    .houses
                    .values()
                    .any(|h| h.name.to_lowercase() == name.trim().to_lowercase())
                {
                    return Err("House name is already in use".into());
                }
                if let Some(id) = overlord_id {
                    if self.house(id)?.state_id != *state_id {
                        return Err("The liege must belong to this state".into());
                    }
                }
                let id = stable_id(&atlas.seed.to_string(), state_id, "house", key);
                if self.houses.contains_key(&id) {
                    return Err("House id conflict".into());
                }
                self.houses.insert(
                    id.clone(),
                    super::House {
                        id: id.clone(),
                        state_id: state_id.clone(),
                        name: name.trim().into(),
                        motto: motto.clone(),
                        arms: arms.clone(),
                        tradition: tradition.clone(),
                        goal: goal.clone(),
                        head_id: Some(founder_id.clone()),
                        overlord_id: overlord_id.clone(),
                        seat_id: None,
                        wealth: 10,
                        army: 5,
                        influence: 10,
                    },
                );
                self.people.get_mut(founder_id).unwrap().house_id = Some(id.clone());
                for e in self.estates.values_mut().filter(|e| {
                    e.state_id == *state_id
                        && e.holder_id.as_ref() == Some(founder_id)
                        && e.house_id.is_none()
                }) {
                    e.house_id = Some(id.clone());
                }
                self.repair_seats();
                result["house_id"] = json!(id);
                states.push(state_id.clone());
                format!(
                    "{} · {name}",
                    local(ru, "Основан новый род", "A house was founded")
                )
            }
            Charter {
                house_id,
                name,
                motto,
                arms,
                tradition,
                goal,
                head_id,
            } => {
                self.house(house_id)?;
                if let Some(id) = head_id {
                    if self.living(id)?.house_id.as_ref() != Some(house_id) {
                        return Err("Choose a living member as head".into());
                    }
                }
                if let Some(name) = name {
                    text(name, 100)?;
                    if self.houses.values().any(|h| {
                        h.id != *house_id && h.name.to_lowercase() == name.trim().to_lowercase()
                    }) {
                        return Err("Duplicate house name".into());
                    }
                }
                let h = self.houses.get_mut(house_id).unwrap();
                if let Some(name) = name {
                    h.name = name.trim().into();
                }
                for (value, field) in [
                    (motto, &mut h.motto),
                    (arms, &mut h.arms),
                    (tradition, &mut h.tradition),
                    (goal, &mut h.goal),
                ] {
                    if let Some(value) = value {
                        text(value, 200)?;
                        field.clone_from(value);
                    }
                }
                if head_id.is_some() {
                    h.head_id.clone_from(head_id);
                }
                states.push(h.state_id.clone());
                format!(
                    "{} · {}",
                    h.name,
                    local(ru, "Обновлена родовая хартия", "House charter revised")
                )
            }
            Person {
                name,
                title,
                house_id,
                parents,
                npc_id,
            } => {
                let state_id = self.house(house_id)?.state_id.clone();
                text(name, 100)?;
                text(title, 100)?;
                if parents.len() > 2 || (parents.len() == 2 && parents[0] == parents[1]) {
                    return Err("Provide up to two distinct parents".into());
                }
                for id in parents {
                    if !self.people.contains_key(id) {
                        return Err("Unknown parent".into());
                    }
                }
                if npc_name.as_ref().is_some_and(|n| n != name) {
                    return Err("Use the existing NPC's exact name".into());
                }
                if self
                    .people
                    .values()
                    .any(|p| p.name.to_lowercase() == name.trim().to_lowercase())
                {
                    return Err("This person already exists. Bind their existing identity".into());
                }
                let id = stable_id(&atlas.seed.to_string(), house_id, "person", key);
                if self.people.contains_key(&id) {
                    return Err("Person id conflict".into());
                }
                self.people.insert(
                    id.clone(),
                    super::Person {
                        id: id.clone(),
                        name: name.trim().into(),
                        title: title.clone(),
                        house_id: Some(house_id.clone()),
                        parents: parents.clone(),
                        spouse_id: None,
                        alive: true,
                        npc_id: npc_id.clone(),
                    },
                );
                result["person_id"] = json!(id);
                states.push(state_id);
                format!("{} · {name}, {title}", self.house(house_id)?.name)
            }
            Bind { person_id, npc_id } => {
                if self.living(person_id)?.npc_id.is_some() || person_id == "player" {
                    return Err("This person already has a card".into());
                }
                let person = self.people.get_mut(person_id).unwrap();
                if Some(&person.name) != npc_name.as_ref() {
                    return Err(
                        "The political figure and NPC need the same established name".into(),
                    );
                }
                person.npc_id = Some(npc_id.clone());
                return Ok(json!({"ok":true,"npc_id":npc_id,"person_id":person_id}));
            }
            Identity {
                person_id,
                name,
                title,
            } => {
                text(name, 100)?;
                text(title, 100)?;
                if person_id == "player" || self.living(person_id)?.npc_id.is_some() {
                    return Err("Update an existing character through their card".into());
                }
                if self.people.values().any(|p| {
                    p.id != *person_id && p.name.to_lowercase() == name.trim().to_lowercase()
                }) {
                    return Err("A different person already has this name".into());
                }
                let person = self.people.get_mut(person_id).unwrap();
                person.name = name.trim().into();
                person.title = title.trim().into();
                return Ok(json!({"ok":true,"person_id":person_id}));
            }
            Marriage {
                person_id,
                spouse_id,
            } => {
                let left = self.living(person_id)?;
                let right = self.living(spouse_id)?;
                if left.spouse_id.is_some()
                    || right.spouse_id.is_some()
                    || self.related(person_id, spouse_id)
                {
                    return Err("Marriage requires two unmarried, unrelated living people".into());
                }
                let names = format!(
                    "{} · {} × {}",
                    local(ru, "Брак", "Marriage"),
                    left.name,
                    right.name
                );
                let houses = left.house_id.clone().zip(right.house_id.clone());
                states.extend(self.person_state(person_id));
                states.extend(self.person_state(spouse_id));
                self.people.get_mut(person_id).unwrap().spouse_id = Some(spouse_id.clone());
                self.people.get_mut(spouse_id).unwrap().spouse_id = Some(person_id.clone());
                if let Some((a, b)) = houses.filter(|(a, b)| a != b) {
                    self.set_relation(&a, &b, Status::Alliance);
                }
                names
            }
            Vassal {
                house_id,
                overlord_id,
            } => {
                let state = self.house(house_id)?.state_id.clone();
                let mut next = overlord_id.as_deref();
                let mut seen = BTreeSet::from([house_id.as_str()]);
                while let Some(id) = next {
                    let h = self.house(id)?;
                    if h.state_id != state || !seen.insert(id) {
                        return Err("Vassalage must be acyclic and within one state".into());
                    }
                    next = h.overlord_id.as_deref();
                }
                let h = self.houses.get_mut(house_id).unwrap();
                h.overlord_id.clone_from(overlord_id);
                states.push(state);
                format!(
                    "{} · {}",
                    h.name,
                    local(
                        ru,
                        "Изменены вассальные обязательства",
                        "Oath of fealty changed"
                    )
                )
            }
            Grant {
                site_id,
                person_id,
                title,
            } => {
                text(title, 100)?;
                let p = self.living(person_id)?;
                let house_id = p.house_id.clone().ok_or("An estate holder needs a house")?;
                let state = self.house(&house_id)?.state_id.clone();
                let e = self.estates.get_mut(site_id).ok_or("Unknown fief")?;
                if e.state_id != state {
                    return Err("Choose a house of the governing state".into());
                }
                let name = atlas.site(site_id).ok_or("Unknown site")?.name.clone();
                e.holder_id = Some(person_id.clone());
                e.house_id = Some(house_id.clone());
                e.title = title.clone();
                let lord = self.people.get_mut(person_id).unwrap();
                if !self
                    .governments
                    .values()
                    .any(|g| g.ruler_id.as_deref() == Some(person_id))
                {
                    lord.title = title.clone();
                }
                let message = format!("{name} · {title} {}", lord.name);
                let h = self.houses.get_mut(&house_id).unwrap();
                h.seat_id.get_or_insert_with(|| site_id.clone());
                self.repair_seats();
                states.push(state);
                sites.push(site_id.clone());
                message
            }
            Appoint {
                state_id,
                person_id,
                title,
            } => {
                text(title, 100)?;
                let name = self.living(person_id)?.name.clone();
                let g = self.governments.get_mut(state_id).ok_or("Unknown state")?;
                g.offices
                    .retain(|o| o.title.to_lowercase() != title.to_lowercase());
                g.offices.push(Office {
                    title: title.clone(),
                    person_id: person_id.clone(),
                });
                states.push(state_id.clone());
                format!("{} · {title} — {name}", g.name)
            }
            Heirs { state_id, heirs } => {
                let g = self.government(state_id)?;
                if !g.form.hereditary() || heirs.len() > 20 {
                    return Err(
                        "Set a line of succession for a hereditary state only, up to 20 people"
                            .into(),
                    );
                }
                let mut seen = BTreeSet::new();
                for id in heirs {
                    self.living(id)?;
                    if Some(id) == g.ruler_id.as_ref() || !seen.insert(id) {
                        return Err("Invalid order of succession".into());
                    }
                }
                let message = format!(
                    "{} · {}",
                    g.name,
                    local(ru, "Объявлен порядок наследования", "Succession announced")
                );
                self.governments
                    .get_mut(state_id)
                    .unwrap()
                    .heirs
                    .clone_from(heirs);
                states.push(state_id.clone());
                message
            }
            Enthrone {
                state_id,
                person_id,
            }
            | Coup {
                state_id,
                person_id,
            } => {
                self.living(person_id)?;
                let g = self.government(state_id)?;
                if g.ruler_id.as_ref() == Some(person_id) {
                    return Err("Already in power".into());
                }
                let coup = matches!(action, Coup { .. });
                if coup && self.person_state(person_id).as_ref() != Some(state_id) {
                    return Err("A coup needs a local claimant".into());
                }
                let verb = if coup {
                    local(ru, "Переворот", "Coup")
                } else {
                    local(ru, "Смена власти", "Change of ruler")
                };
                let message = format!("{} · {verb} · {}", g.name, self.people[person_id].name);
                self.enthrone(state_id, Some(person_id.clone()), ru);
                states.push(state_id.clone());
                message
            }
            Death { person_id } => {
                let p = self.living(person_id)?;
                if p.npc_id.is_some() || person_id == "player" {
                    return Err("Resolve death through the character's life_status first".into());
                }
                self.death(person_id, now, ru);
                return Ok(
                    json!({"ok":true,"deceased":person_id,"successions":self.governments.values().map(|g|json!({"state_id":g.id,"ruler_id":g.ruler_id})).collect::<Vec<_>>()}),
                );
            }
            Diplomacy { a, b, status } => {
                let state_pair =
                    self.governments.contains_key(a) && self.governments.contains_key(b);
                if a == b {
                    return Err("Choose two different governments or houses".into());
                }
                let (left, right) = if state_pair {
                    states.extend([a.clone(), b.clone()]);
                    (
                        self.government(a)?.name.clone(),
                        self.government(b)?.name.clone(),
                    )
                } else {
                    let h = self.house(a)?;
                    let k = self.house(b)?;
                    states.extend([h.state_id.clone(), k.state_id.clone()]);
                    (h.name.clone(), k.name.clone())
                };
                self.set_relation(a, b, *status);
                let label = match status {
                    Status::Alliance => local(ru, "Союз", "Alliance"),
                    Status::Peace => local(ru, "Мир", "Peace"),
                    Status::Rivalry => local(ru, "Соперничество", "Rivalry"),
                    Status::War => local(ru, "Война", "War"),
                };
                format!("{label} · {left} — {right}")
            }
            Transfer { site_id, state_id } => {
                self.government(state_id)?;
                let from = self
                    .estates
                    .get(site_id)
                    .ok_or("Unknown estate")?
                    .state_id
                    .clone();
                atlas.transfer_settlement(site_id, state_id)?;
                self.reconcile_estates(atlas, ru);
                states.extend([from, state_id.clone()]);
                sites.push(site_id.clone());
                format!(
                    "{} · {} — {}",
                    local(ru, "Смена границы", "Territorial change"),
                    atlas.site(site_id).unwrap().name,
                    self.government(state_id)?.name
                )
            }
            FoundState {
                site_id,
                name,
                form,
                person_id,
                council,
                laws,
                succession,
            } => {
                text(name, 100)?;
                text(council, 120)?;
                text(succession, 240)?;
                validate_laws(laws)?;
                let seat = atlas
                    .site(site_id)
                    .filter(|s| s.kind.is_settlement())
                    .ok_or("Found at a mapped settlement")?;
                let house_id = self.living(person_id)?.house_id.clone();
                if self
                    .governments
                    .values()
                    .any(|g| g.ruler_id.as_ref() == Some(person_id))
                {
                    return Err("Relinquish the prior throne first".into());
                }
                let (army, treasury) = if let Some(h) = &house_id {
                    let house = self.house(h)?;
                    if house.head_id.as_deref() != Some(person_id)
                        || self
                            .estates
                            .get(site_id)
                            .is_none_or(|e| e.holder_id.as_ref() != Some(person_id))
                    {
                        return Err(
                            "A founder must lead the house and hold the founding settlement".into(),
                        );
                    }
                    states.push(house.state_id.clone());
                    (house.army, house.wealth)
                } else if seat.faction_id.is_none() {
                    (5, 10)
                } else {
                    return Err(
                        "Establish the founder's house and secure a settlement first".into(),
                    );
                };
                let id = stable_id(&atlas.seed.to_string(), site_id, "state", key);
                let government = super::Government {
                    id: id.clone(),
                    name: name.trim().into(),
                    form: *form,
                    capital_id: Some(site_id.clone()),
                    ruler_id: Some(person_id.clone()),
                    heirs: vec![],
                    council: council.clone(),
                    offices: vec![],
                    laws: laws.clone(),
                    army,
                    treasury,
                    succession: succession.clone(),
                };
                atlas.found_state(site_id, &id, name)?;
                if let Some(h) = house_id {
                    for domain in self
                        .estates
                        .values_mut()
                        .filter(|e| e.house_id.as_ref() == Some(&h))
                    {
                        if &domain.id != site_id {
                            atlas.transfer_settlement(&domain.id, &id)?;
                        }
                        domain.state_id = id.clone();
                    }
                    for v in self
                        .houses
                        .values_mut()
                        .filter(|v| v.overlord_id.as_ref() == Some(&h))
                    {
                        v.overlord_id = None;
                    }
                    let house = self.houses.get_mut(&h).unwrap();
                    let former = std::mem::replace(&mut house.state_id, id.clone());
                    house.overlord_id = None;
                    house.seat_id = Some(site_id.clone());
                    self.set_relation(&former, &id, Status::Rivalry);
                }
                self.people.get_mut(person_id).unwrap().title = form.ruler_title(ru);
                self.governments.insert(id.clone(), government);
                self.reconcile_estates(atlas, ru);
                result["state_id"] = json!(id);
                states.push(id);
                format!(
                    "{} · {name}",
                    local(ru, "Провозглашено государство", "New state proclaimed")
                )
            }
            Cancel { order_id } => {
                let index = self
                    .orders
                    .iter()
                    .position(|o| o.id == *order_id)
                    .ok_or("No pending plan with that ID")?;
                self.orders.remove(index);
                return Ok(json!({"ok":true,"cancelled":order_id}));
            }
        };
        if action.needs_consent() {
            self.discovered.extend(states.iter().cloned());
        }
        result["outcome"] = json!(message);
        self.announce(now, states, sites, message);
        Ok(result)
    }
}
