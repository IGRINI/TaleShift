use super::*;
use crate::{canon::ids::hash_parts, Faction, Provenance};

impl Politics {
    fn ancestors(&self, id: &str) -> BTreeSet<String> {
        let mut stack = vec![id.to_owned()];
        let mut known = BTreeSet::new();
        while let Some(next) = stack.pop() {
            if known.insert(next.clone()) {
                if let Some(person) = self.people.get(&next) {
                    stack.extend(person.parents.iter().cloned());
                }
            }
        }
        known
    }

    pub(super) fn related(&self, first: &str, second: &str) -> bool {
        !self.ancestors(first).is_disjoint(&self.ancestors(second))
    }

    pub(super) fn repair_seats(&mut self) {
        let mut seats = BTreeMap::new();
        let mut capitals = BTreeMap::new();
        for e in self.estates.values() {
            capitals.entry(&e.state_id).or_insert(&e.id);
            if let Some(h) = &e.house_id {
                seats.entry(h).or_insert(&e.id);
            }
        }
        for h in self.houses.values_mut() {
            if h.seat_id
                .as_ref()
                .and_then(|id| self.estates.get(id))
                .and_then(|e| e.house_id.as_ref())
                != Some(&h.id)
            {
                h.seat_id = seats.get(&h.id).map(|id| (*id).clone());
            }
        }
        for g in self.governments.values_mut() {
            if g.capital_id
                .as_ref()
                .and_then(|id| self.estates.get(id))
                .is_none_or(|e| e.state_id != g.id)
            {
                g.capital_id = capitals.get(&g.id).map(|id| (*id).clone());
            }
        }
    }

    pub(super) fn reconcile_estates(&mut self, atlas: &WorldAtlas, ru: bool) {
        let mut current = BTreeSet::new();
        for site in atlas.sites.iter().filter(|s| s.kind.is_settlement()) {
            let Some(state_id) = &site.faction_id else {
                continue;
            };
            let Some(g) = self.governments.get(state_id) else {
                continue;
            };
            current.insert(site.place_id.clone());
            if self
                .estates
                .get(&site.place_id)
                .is_some_and(|e| &e.state_id == state_id)
            {
                continue;
            }
            let ruler = g.ruler_id.as_ref().and_then(|id| self.people.get(id));
            self.estates.insert(
                site.place_id.clone(),
                Estate {
                    id: site.place_id.clone(),
                    state_id: state_id.clone(),
                    house_id: ruler
                        .and_then(|r| r.house_id.clone())
                        .filter(|id| self.houses.get(id).is_some_and(|h| h.state_id == *state_id)),
                    holder_id: ruler.map(|r| r.id.clone()),
                    title: local(ru, "Прямое управление", "Direct administration"),
                },
            );
        }
        self.estates.retain(|id, _| current.contains(id));
        self.repair_seats();
    }

    pub(super) fn enthrone(&mut self, state_id: &str, leader: Option<String>, ru: bool) {
        let Some(g) = self.governments.get_mut(state_id) else {
            return;
        };
        let previous = std::mem::replace(&mut g.ruler_id, leader.clone());
        let dynasty = previous
            .as_ref()
            .and_then(|id| self.people.get(id))
            .and_then(|p| p.house_id.clone());
        if let Some(former) = previous.as_ref().and_then(|id| self.people.get_mut(id)) {
            if former.alive {
                former.title = local(ru, "Прежний глава государства", "Former ruler");
            }
        }
        let Some(id) = leader else {
            return;
        };
        g.heirs.retain(|h| h != &id);
        g.offices.retain(|o| o.person_id != id);
        if let Some(p) = self.people.get_mut(&id) {
            p.title = g.form.ruler_title(ru);
            if let Some(house) = p.house_id.as_ref().and_then(|h| self.houses.get_mut(h)) {
                if g.form.hereditary() && house.state_id == state_id {
                    if dynasty.as_ref() != Some(&house.id) {
                        g.heirs.clear();
                    }
                    house.head_id = Some(id.clone());
                    house.overlord_id = None;
                }
            }
            if let Some(seat) = g
                .capital_id
                .as_ref()
                .and_then(|id| self.estates.get_mut(id))
            {
                if seat.holder_id == previous {
                    seat.holder_id = Some(id.clone());
                    seat.house_id = p
                        .house_id
                        .clone()
                        .filter(|h| self.houses.get(h).is_some_and(|h| h.state_id == state_id));
                }
            }
        }
        self.repair_seats();
    }

    fn successor(&self, g: &Government, former: &Person) -> Option<String> {
        if g.form.hereditary() {
            return g
                .heirs
                .iter()
                .find(|id| self.living(id).is_ok())
                .cloned()
                .or_else(|| {
                    self.people
                        .values()
                        .find(|p| p.alive && p.parents.contains(&former.id))
                        .map(|p| p.id.clone())
                });
        }
        let offices = g.offices.iter().map(|o| &o.person_id);
        let houses = self
            .houses
            .values()
            .filter(|h| h.state_id == g.id)
            .filter_map(|h| h.head_id.as_ref());
        offices
            .chain(houses)
            .filter_map(|id| self.living(id).ok())
            .filter(|p| p.id != "player")
            .max_by_key(|p| {
                p.house_id
                    .as_ref()
                    .and_then(|id| self.houses.get(id))
                    .map_or(0, |h| h.influence)
            })
            .map(|p| p.id.clone())
    }

    pub(super) fn death(&mut self, id: &str, now: i64, ru: bool) {
        let Ok(person) = self.living(id).cloned() else {
            return;
        };
        let origin = self.person_state(id);
        if let Some(record) = self.people.get_mut(id) {
            record.alive = false;
            record.spouse_id = None;
        }
        if let Some(spouse) = person
            .spouse_id
            .as_ref()
            .and_then(|id| self.people.get_mut(id))
            .filter(|p| p.spouse_id.as_deref() == Some(id))
        {
            spouse.spouse_id = None;
        }
        let states = self
            .governments
            .values()
            .filter(|g| g.ruler_id.as_deref() == Some(id))
            .map(|g| (g.id.clone(), g.name.clone(), self.successor(g, &person)))
            .collect::<Vec<_>>();
        for g in self.governments.values_mut() {
            g.heirs.retain(|h| h != id);
            g.offices.retain(|o| o.person_id != id);
        }
        if states.is_empty() {
            self.announce(
                now,
                origin.into_iter().collect(),
                vec![],
                format!("{} · {}", local(ru, "Кончина", "Death"), person.name),
            );
        }
        for (state, name, next) in states {
            self.enthrone(&state, next.clone(), ru);
            let line = match next.as_ref().and_then(|id| self.people.get(id)) {
                Some(new) => format!(
                    "{name} · {} — {} · {} — {}",
                    local(ru, "Кончина", "Death"),
                    person.name,
                    local(ru, "Преемник", "Successor"),
                    new.name
                ),
                None => format!(
                    "{name} · {} — {} · {}",
                    local(ru, "Кончина", "Death"),
                    person.name,
                    local(ru, "Вакантный престол", "Vacant throne")
                ),
            };
            self.announce(now, vec![state], vec![], line);
        }
        for house in self
            .houses
            .values_mut()
            .filter(|h| h.head_id.as_deref() == Some(id))
        {
            house.head_id = self
                .people
                .values()
                .filter(|p| p.alive && p.house_id.as_ref() == Some(&house.id))
                .max_by_key(|p| {
                    (
                        p.parents.contains(&person.id),
                        Some(&p.id) == person.spouse_id.as_ref(),
                    )
                })
                .map(|p| p.id.clone());
        }
        for e in self
            .estates
            .values_mut()
            .filter(|e| e.holder_id.as_deref() == Some(id))
        {
            e.holder_id = e
                .house_id
                .as_ref()
                .and_then(|h| self.houses.get(h))
                .and_then(|h| h.head_id.clone())
                .or_else(|| {
                    self.governments
                        .get(&e.state_id)
                        .and_then(|g| g.ruler_id.clone())
                });
            e.house_id = e
                .holder_id
                .as_ref()
                .and_then(|id| self.people.get(id))
                .and_then(|p| p.house_id.clone());
        }
        self.repair_seats();
    }

    fn month_end(&mut self, atlas: &WorldAtlas, now: i64, ru: bool) {
        self.month += 1;
        let season = self.month.to_string();
        let seed = atlas.seed.to_string();
        let mut wars = BTreeSet::new();
        let mut allies = BTreeSet::new();
        for pair in &self.relations {
            match pair.status {
                Status::War => wars.extend([pair.a.as_str(), pair.b.as_str()]),
                Status::Alliance => allies.extend([pair.a.as_str(), pair.b.as_str()]),
                _ => (),
            }
        }
        for g in self.governments.values_mut() {
            let at_war = wars.contains(g.id.as_str());
            let support = i32::from(allies.contains(g.id.as_str()));
            let income = if g.capital_id.is_none() {
                -2
            } else if at_war {
                -6 + support
            } else {
                2 + support
            };
            g.treasury = (g.treasury + income).clamp(0, 100);
            let recruitment = if g.treasury < 10 {
                -3
            } else if at_war {
                -2
            } else {
                1
            };
            g.army = (g.army + recruitment).clamp(0, 100);
        }
        let mut reports = BTreeMap::new();
        for h in self.houses.values_mut() {
            let pressure = wars.contains(h.id.as_str()) || wars.contains(h.state_id.as_str());
            let fortune = hash_parts(&[&seed, &season, &h.id, "court"]);
            let income = if pressure {
                -5
            } else if h.seat_id.is_none() {
                -2
            } else {
                (fortune % 7) as i32 - 2
            };
            let support = i32::from(allies.contains(h.id.as_str()));
            h.wealth = (h.wealth + income).clamp(0, 100);
            h.army = (h.army
                + if pressure || h.wealth < 10 {
                    -2
                } else {
                    support
                })
            .clamp(0, 100);
            let change = (income + support) / 2;
            h.influence = (h.influence + change).clamp(0, 100);
            if change != 0
                && reports
                    .get(&h.state_id)
                    .is_none_or(|(roll, _)| fortune > *roll)
            {
                let text = if pressure {
                    local(
                        ru,
                        "Война истощает казну дома",
                        "War depletes the household treasury",
                    )
                } else if change > 0 {
                    local(ru, "Влияние дома растёт", "The house gains influence")
                } else {
                    local(ru, "Дом теряет влияние", "The house loses influence")
                };
                reports.insert(
                    h.state_id.clone(),
                    (fortune, format!("{} · {text}", h.name)),
                );
            }
        }
        for (state, (_, text)) in reports {
            self.announce(now, vec![state], vec![], text);
        }
    }

    fn settle_wars(&mut self, atlas: &mut WorldAtlas, now: i64, ru: bool) -> bool {
        let mut changed = false;
        let wars = self
            .relations
            .iter()
            .filter(|r| r.status == Status::War)
            .cloned()
            .collect::<Vec<_>>();
        for war in wars {
            let (a, b) = (&war.a, &war.b);
            let state_pair = self.governments.contains_key(a) && self.governments.contains_key(b);
            let power = |id: &str| {
                if let Some(g) = self.governments.get(id) {
                    Some((g.army, g.treasury, g.ruler_id.as_deref() == Some("player")))
                } else {
                    self.houses
                        .get(id)
                        .map(|h| (h.army, h.wealth, h.head_id.as_deref() == Some("player")))
                }
            };
            let (Some(left), Some(right)) = (power(a), power(b)) else {
                continue;
            };
            if left.2 || right.2 || (left.1 > 10 && right.1 > 10) {
                continue;
            }
            let margin = (left.0 + left.1) - (right.0 + right.1);
            let (winner, loser) = if margin > 0 { (a, b) } else { (b, a) };
            if margin.abs() >= 15 && state_pair {
                let seat = &self.governments[loser].capital_id;
                let frontier = atlas
                    .border_estates(loser, winner)
                    .into_iter()
                    .find(|site| {
                        Some(site) != seat.as_ref()
                            && self.estates.get(site).is_some_and(|e| {
                                e.holder_id.as_deref() != Some("player")
                                    && e.house_id
                                        .as_ref()
                                        .and_then(|id| self.houses.get(id))
                                        .is_none_or(|h| h.head_id.as_deref() != Some("player"))
                            })
                    });
                if let Some(site_id) = frontier {
                    let annex = actions::Action::Transfer {
                        site_id,
                        state_id: winner.clone(),
                    };
                    changed |= self.apply(atlas, &annex, "", now, ru, None).is_ok();
                }
            } else if margin.abs() >= 15 && !state_pair {
                let h = self.houses.get_mut(loser).unwrap();
                h.influence = (h.influence - 12).max(0);
                let victor = self.houses.get_mut(winner).unwrap();
                victor.influence = (victor.influence + 12).min(100);
            }
            let peace = actions::Action::Diplomacy {
                a: a.clone(),
                b: b.clone(),
                status: Status::Peace,
            };
            let _ = self.apply(atlas, &peace, "", now, ru, None);
        }
        changed
    }

    fn run_until(&mut self, atlas: &mut WorldAtlas, now: i64, ru: bool) -> bool {
        if self.day_minutes <= 0 || self.next_month <= 0 {
            return false;
        }
        let period = self.day_minutes.saturating_mul(30);
        let mut changed = false;
        let mut steps = 0;
        loop {
            let due = self.orders.first().map(|o| o.due);
            if due.is_some_and(|time| time <= now && time <= self.next_month) {
                let order = self.orders.remove(0);
                if order
                    .action
                    .guard(self)
                    .is_ok_and(|(ruler, owner, relation)| {
                        ruler == order.ruler && owner == order.owner && relation == order.relation
                    })
                {
                    let result = self.apply(atlas, &order.action, &order.id, order.due, ru, None);
                    if result.is_ok() && matches!(order.action, actions::Action::Transfer { .. }) {
                        changed = true;
                    }
                }
            } else if self.next_month <= now && self.next_month < i64::MAX {
                let end = self.next_month;
                self.next_month = end.saturating_add(period);
                self.month_end(atlas, end, ru);
                if self.month.is_multiple_of(3) {
                    changed |= self.settle_wars(atlas, end, ru);
                }
                steps += 1;
                if steps >= 240 {
                    let skip = (now - self.next_month).div_euclid(period) + 1;
                    if skip > 0 {
                        self.next_month =
                            self.next_month.saturating_add(skip.saturating_mul(period));
                        self.month = self.month.saturating_add(skip as u64);
                    }
                }
            } else {
                break;
            }
        }
        changed
    }
}

impl WorldCanon {
    pub fn materialize_house(&mut self, id: &str) {
        if let Some(h) = self.politics.houses.get(id) {
            self.factions.entry(id.into()).or_insert_with(|| Faction {
                faction_id: h.id.clone(),
                name: h.name.clone(),
                provenance: Provenance::by("politics", "household", 0),
                ..Default::default()
            });
        }
    }

    pub(crate) fn is_dynast(&self, npc_id: &str, house_id: &str) -> bool {
        self.politics
            .people
            .values()
            .any(|p| p.npc_id.as_deref() == Some(npc_id) && p.house_id.as_deref() == Some(house_id))
    }
    pub(crate) fn advance_politics(&mut self, now: i64) {
        if let Some(atlas) = &mut self.atlas {
            if self
                .politics
                .run_until(atlas, now, self.content_locale.is_russian())
            {
                self.sync_estate_authority();
            }
        }
    }

    pub fn reconcile_political_map(&mut self) {
        if let Some(atlas) = &self.atlas {
            self.politics.include_new_states(
                atlas,
                &self.world_lore,
                self.content_locale.is_russian(),
            );
            self.politics
                .reconcile_estates(atlas, self.content_locale.is_russian());
        }
    }

    pub(super) fn sync_estate_authority(&mut self) {
        let updates = self
            .settlements
            .keys()
            .filter_map(|id| {
                let site = self.atlas_site_for_place(id)?;
                Some((
                    id.clone(),
                    self.atlas
                        .as_ref()?
                        .faction_for(site)
                        .map(|f| f.name.clone())
                        .unwrap_or_default(),
                ))
            })
            .collect::<Vec<_>>();
        for (id, power) in updates {
            if let Some(town) = self.settlements.get_mut(&id) {
                town.power = power;
            }
        }
    }

    pub(super) fn sync_house_members(&mut self) {
        for h in self.politics.houses.values() {
            if let Some(f) = self.factions.get_mut(&h.id) {
                f.name.clone_from(&h.name);
            }
        }
        for person in self.politics.people.values() {
            let Some(id) = &person.npc_id else {
                continue;
            };
            let Some(h) = person
                .house_id
                .as_ref()
                .and_then(|id| self.politics.houses.get(id))
            else {
                continue;
            };
            let faction = self
                .factions
                .entry(h.id.clone())
                .or_insert_with(|| Faction {
                    faction_id: h.id.clone(),
                    name: h.name.clone(),
                    provenance: Provenance::by("politics", "household", 0),
                    ..Default::default()
                });
            if !faction.member_ids.contains(id) {
                faction.member_ids.push(id.clone());
            }
        }
    }

    pub fn bind_court_npc(&mut self, person_id: &str, npc_id: &str) -> Result<(), String> {
        if self
            .politics
            .people
            .values()
            .any(|p| p.npc_id.as_deref() == Some(npc_id))
        {
            return Err("The NPC already has a political identity".into());
        }
        let person = self
            .politics
            .people
            .get_mut(person_id)
            .filter(|p| p.alive && p.id != "player" && p.npc_id.is_none())
            .ok_or("Unknown, deceased or already bound political person")?;
        person.npc_id = Some(npc_id.into());
        self.politics
            .card_roles
            .insert(npc_id.into(), person.title.clone());
        self.sync_house_members();
        Ok(())
    }
}

impl World {
    pub(crate) fn sync_court_roles(&mut self) {
        let canon = &mut self.world_canon;
        if canon.politics.card_roles.is_empty() {
            return;
        }
        for person in canon.politics.people.values() {
            let Some(id) = &person.npc_id else {
                continue;
            };
            let Some(previous) = canon.politics.card_roles.get_mut(id) else {
                continue;
            };
            if *previous == person.title {
                continue;
            }
            if let Some(npc) = self.npcs.get_mut(id).filter(|npc| npc.role == *previous) {
                npc.role.clone_from(&person.title);
                npc.card_revision += 1;
            }
            if let Some(actor) = canon
                .actors
                .get_mut(id)
                .filter(|actor| actor.role == *previous)
            {
                actor.role.clone_from(&person.title);
            }
            previous.clone_from(&person.title);
        }
    }

    pub(crate) fn sync_political_person(&mut self, id: &str) {
        let canon = &mut self.world_canon;
        if canon.politics.people.is_empty() {
            return;
        }
        let (person_id, name, dead) = if id == "player" {
            (
                id.to_owned(),
                self.player_character.name.clone(),
                self.player_character.life_status == "dead",
            )
        } else {
            let Some(npc) = self.npcs.get(id) else {
                return;
            };
            let Some(p) = canon
                .politics
                .people
                .values()
                .find(|p| p.npc_id.as_deref() == Some(id))
            else {
                return;
            };
            (p.id.clone(), npc.name.clone(), npc.life_status == "dead")
        };
        let Some(p) = canon.politics.people.get_mut(&person_id) else {
            return;
        };
        p.name = name;
        if dead {
            canon.politics.death(
                &person_id,
                canon.clock_minutes,
                canon.content_locale.is_russian(),
            );
            self.sync_court_roles();
        } else {
            p.alive = true;
        }
    }
}
