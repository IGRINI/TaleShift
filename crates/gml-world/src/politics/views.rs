use super::*;
use crate::atlas::AtlasView;
use serde_json::{json, Map};

impl WorldCanon {
    pub fn recognizes_government(&self, id: &str) -> bool {
        self.politics.discovered.contains(id) || self.reputation.knows_state(id)
    }

    pub fn founding_map(
        atlas: &WorldAtlas,
        view: &AtlasView,
        lore: crate::WorldLore,
        locale: gml_types::ContentLocale,
    ) -> (Value, Vec<Value>) {
        let mut canon = Self {
            atlas: Some(atlas.clone()),
            world_lore: lore,
            content_locale: locale,
            ..Default::default()
        };
        canon.politics = Politics::seed(&canon, 1440);
        canon
            .atlas_discovery
            .known_sites
            .extend(view.sites.iter().map(|s| s.place_id.clone()));
        (
            canon.court_view(&canon.political_states(), false),
            canon.atlas_estates(view),
        )
    }
    fn political_states(&self) -> BTreeSet<String> {
        let mut states = self.politics.discovered.clone();
        if let Some(atlas) = &self.atlas {
            states.extend(
                atlas
                    .factions
                    .iter()
                    .filter(|s| self.reputation.knows_state(&s.id))
                    .map(|s| s.id.clone()),
            );
            states.extend(
                atlas
                    .sites
                    .iter()
                    .filter(|s| self.atlas_discovery.known_sites.contains(&s.place_id))
                    .filter_map(|s| s.faction_id.clone()),
            );
        }
        states
    }

    pub fn political_house(&self, id: &str) -> Option<&str> {
        self.politics.houses.get(id).map(|h| h.name.as_str())
    }

    pub(crate) fn political_house_named(&self, name: &str) -> Option<(String, String)> {
        let key = name.trim().to_lowercase();
        self.politics
            .houses
            .values()
            .find(|h| h.name.to_lowercase() == key)
            .map(|h| (h.id.clone(), h.name.clone()))
    }

    fn current_estate(&self) -> Option<&Estate> {
        let hex = self.atlas_hex_for_place(&self.player_place_id)?;
        let site = self.atlas.as_ref()?.estate_at(hex)?;
        self.politics.estates.get(&site.place_id)
    }

    fn estate_view(&self, estate: &Estate) -> Option<Value> {
        let site = self.atlas.as_ref()?.site(&estate.id)?;
        let mut row = json!(estate);
        row["name"] = json!(site.name);
        row["hex"] = json!(site.hex());
        Some(row)
    }

    fn house_view(&self, h: &House) -> Value {
        let mut row = json!(h);
        if let Some(blazon) = super::seed::blazon(&h.arms) {
            row["blazon"] = blazon;
        }
        row["standing"] = json!(self.factions.get(&h.id).map_or(0, |f| f.attitude_to_player));
        row
    }

    fn court_view(&self, states: &BTreeSet<String>, gm: bool) -> Value {
        let p = &self.politics;
        let known = |id: &str| gm || self.atlas_discovery.known_sites.contains(id);
        let location = |id: &Option<String>| {
            id.as_ref()
                .filter(|id| known(id))
                .and_then(|id| self.atlas.as_ref()?.site(id))
                .map(|s| &s.name)
        };
        let mut ids = BTreeSet::new();
        let governments = p
            .governments
            .values()
            .filter(|g| states.contains(&g.id))
            .map(|g| {
                ids.extend(g.ruler_id.iter().cloned());
                ids.extend(g.heirs.iter().cloned());
                ids.extend(g.offices.iter().map(|o| o.person_id.clone()));
                let mut row = json!(g);
                row["capital"] = json!(location(&g.capital_id));
                if !gm {
                    row.as_object_mut().unwrap().remove("capital_id");
                }
                row
            })
            .collect::<Vec<_>>();
        let mut houses = BTreeSet::new();
        let profiles = p
            .houses
            .values()
            .filter(|h| states.contains(&h.state_id))
            .map(|h| {
                houses.insert(h.id.clone());
                ids.extend(h.head_id.iter().cloned());
                let mut row = self.house_view(h);
                row["seat"] = json!(location(&h.seat_id));
                if !gm {
                    row.as_object_mut().unwrap().remove("seat_id");
                }
                row
            })
            .collect::<Vec<_>>();
        let estates = p
            .estates
            .values()
            .filter(|e| states.contains(&e.state_id) && known(&e.id))
            .filter_map(|e| {
                ids.extend(e.holder_id.iter().cloned());
                self.estate_view(e)
            })
            .collect::<Vec<_>>();
        ids.extend(
            p.people
                .values()
                .filter(|person| {
                    person.id == "player"
                        || person
                            .house_id
                            .as_ref()
                            .is_some_and(|id| houses.contains(id))
                })
                .map(|person| person.id.clone()),
        );
        let people = p
            .people
            .values()
            .filter(|person| ids.contains(&person.id))
            .map(|person| {
                let mut row = json!(person);
                if !gm {
                    row.as_object_mut().unwrap().remove("npc_id");
                    row["parents"] = json!(person
                        .parents
                        .iter()
                        .filter(|id| ids.contains(*id))
                        .collect::<Vec<_>>());
                    if !person.spouse_id.as_ref().is_some_and(|id| ids.contains(id)) {
                        row["spouse_id"] = Value::Null;
                    }
                    if !person
                        .house_id
                        .as_ref()
                        .is_some_and(|id| houses.contains(id))
                    {
                        row["house_id"] = Value::Null;
                    }
                }
                row
            })
            .collect::<Vec<_>>();
        let visible = |id: &str| states.contains(id) || houses.contains(id);
        let relations = p
            .relations
            .iter()
            .filter(|r| {
                (visible(&r.a) && visible(&r.b)) || (gm && (visible(&r.a) || visible(&r.b)))
            })
            .collect::<Vec<_>>();
        let events = p
            .events
            .iter()
            .rev()
            .filter(|e| {
                if gm {
                    e.states.is_empty() || e.states.iter().any(|id| states.contains(id))
                } else {
                    !e.states.is_empty()
                        && e.states.iter().all(|id| states.contains(id))
                        && e.sites.iter().all(|id| known(id))
                }
            })
            .take(20)
            .map(|e| json!({"day":e.day,"text":e.text}))
            .collect::<Vec<_>>();
        let current = self.current_state().filter(|s| states.contains(&s.id));
        let current_estate = self
            .current_estate()
            .filter(|e| known(&e.id) && states.contains(&e.state_id));
        json!({"governments":governments,"houses":profiles,"estates":estates,"people":people,"relations":relations,
            "current_state_id":current.map(|g|&g.id),"current_estate_id":current_estate.map(|e|&e.id),"events":events})
    }

    pub fn political_identity(&self, id: &str) -> Result<Value, String> {
        let p = self.politics.living(id)?;
        if p.id == "player" {
            return Err("The hero already has a character sheet".into());
        }
        if let Some(npc) = &p.npc_id {
            return Err(format!("Already linked to {npc}. Use the existing NPC."));
        }
        let mut row = json!(p);
        row["house"] = json!(p.house_id.as_ref().and_then(|id| self.political_house(id)));
        let name = |id: &String| self.politics.people.get(id).map(|r| r.name.clone());
        row["parents"] = json!(p.parents.iter().filter_map(name).collect::<Vec<_>>());
        row["spouse"] = json!(p.spouse_id.as_ref().and_then(name));
        Ok(row)
    }

    pub fn political_id_for_name(&self, name: &str) -> Option<&str> {
        if name.trim().is_empty() {
            return None;
        }
        let name = name.trim().to_lowercase();
        self.politics
            .people
            .values()
            .find(|person| person.id != "player" && person.name.to_lowercase() == name)
            .map(|p| p.id.as_str())
    }
}

impl World {
    pub fn player_politics(&self) -> Option<Value> {
        let c = &self.world_canon;
        if c.politics.is_empty() {
            return None;
        }
        Some(c.court_view(&c.political_states(), false))
    }
}

impl WorldCanon {
    pub fn atlas_estates(&self, view: &AtlasView) -> Vec<Value> {
        let Some(atlas) = self.atlas.as_ref() else {
            return Vec::new();
        };
        atlas
            .visible_estates(&view.tiles, &view.sites)
            .into_iter()
            .filter_map(|entry| {
                let e = self.politics.estates.get(&entry.id)?;
                let mut row = json!(entry);
                row["holder_id"] = json!(e.holder_id);
                row["house_id"] = json!(e.house_id);
                row["title"] = json!(e.title);
                Some(row)
            })
            .collect()
    }
}

impl World {
    pub(super) fn inspect_politics(&self, mut args: Map<String, Value>) -> Result<Value, String> {
        let canon = &self.world_canon;
        let p = &canon.politics;
        let states = if let Some(value) = args.remove("state_id") {
            let id = value.as_str().ok_or("state_id must be a string")?;
            p.government(id)?;
            BTreeSet::from([id.to_owned()])
        } else {
            p.governments.keys().cloned().collect()
        };
        if !args.is_empty() {
            return Err("Inspect accepts only state_id".into());
        }
        let mut report = canon.court_view(&states, true);
        report["pending"] = json!(p.orders);
        report["available_states"] = json!(p
            .governments
            .values()
            .map(|g| json!({"id":g.id,"name":g.name}))
            .collect::<Vec<_>>());
        Ok(report)
    }

    pub fn political_context(&self) -> Option<Value> {
        let c = &self.world_canon;
        let p = &c.politics;
        if p.is_empty() {
            return None;
        }
        let local = c.current_state().and_then(|s| p.governments.get(&s.id));
        let local_house = c
            .current_estate()
            .and_then(|e| e.house_id.as_ref())
            .and_then(|id| p.houses.get(id));
        let who = |id: &String| {
            p.people.get(id).map(|person|json!({"id":id,"name":person.name,"title":person.title,"npc_id":person.npc_id,"house_id":person.house_id}))
        };
        let local_law=local.map(|g|json!({"id":g.id,"form":g.form,"ruler":g.ruler_id.as_ref().and_then(who),"council":g.council,"laws":g.laws,
            "public_deeds":c.public_accounts(&g.id)}));
        let holder=local_house.map(|h|json!({"id":h.id,"name":h.name,"goal":h.goal,"head":h.head_id.as_ref().and_then(who)}));
        let news = p
            .events
            .iter()
            .rev()
            .filter(|e| local.is_some_and(|g| e.states.contains(&g.id)))
            .take(3)
            .map(|e| &e.text)
            .collect::<Vec<_>>();
        Some(
            json!({"government":local_law,"local_house":holder,"hero":p.people.get("player"),
            "recent_local_news":news,"pending_plans":p.orders.len()}),
        )
    }

    pub fn npc_politics(&self, npc_id: &str) -> Option<Value> {
        let c = &self.world_canon;
        let p = &c.politics;
        let me = p
            .people
            .values()
            .find(|person| person.npc_id.as_deref() == Some(npc_id));
        let my_house = me
            .and_then(|m| m.house_id.as_ref())
            .and_then(|id| p.houses.get(id));
        let local = c.current_state().and_then(|s| p.governments.get(&s.id));
        if me.is_none() && local.is_none() {
            return None;
        }
        let name = |id: &String| p.people.get(id).map(|r| r.name.clone());
        let state=local.map(|g|json!({"name":g.name,"council":g.council,"ruler":g.ruler_id.as_ref().and_then(name),"laws":g.laws}));
        let official_reports = me.and_then(|m| {
            let g = p.governments.values().find(|g| {
                g.ruler_id.as_ref() == Some(&m.id)
                    || g.offices.iter().any(|o| o.person_id == m.id)
                    || my_house
                        .is_some_and(|h| h.state_id == g.id && h.head_id.as_ref() == Some(&m.id))
            })?;
            Some(c.public_accounts(&g.id))
        });
        let family=me.map(|person|json!({"title":person.title,"parents":person.parents.iter().filter_map(name).collect::<Vec<_>>(),
            "spouse":person.spouse_id.as_ref().and_then(name),
            "children":p.people.values().filter(|v|v.parents.contains(&person.id)).map(|v|&v.name).collect::<Vec<_>>(),
            "offices":p.governments.values().flat_map(|g|&g.offices).filter(|o|o.person_id==person.id).map(|o|&o.title).collect::<Vec<_>>() }));
        let house=my_house.map(|h|{
            let ties=p.relations.iter().filter_map(|r|{
                let other=if r.a==h.id{&r.b}else if r.b==h.id{&r.a}else{return None;};
                Some(json!({"house":p.houses.get(other)?.name,"status":r.status}))
            }).collect::<Vec<_>>();
            json!({"name":h.name,"head":h.head_id.as_ref().and_then(name),"goal":h.goal,"custom":h.tradition,
                "liege":h.overlord_id.as_ref().and_then(|id|c.political_house(id)),"relations":ties})
        });
        let hero = p.people.get("player").filter(|player| {
            my_house.is_some_and(|h| player.house_id.as_ref() == Some(&h.id))
                || me.is_some_and(|m| {
                    m.spouse_id.as_deref() == Some("player")
                        || m.parents.iter().any(|id| id == "player")
                })
                || local.is_some_and(|g| {
                    g.ruler_id.as_deref() == Some("player")
                        || g.offices.iter().any(|o| o.person_id == "player")
                })
                || c.current_estate()
                    .is_some_and(|e| e.holder_id.as_deref() == Some("player"))
        });
        Some(
            json!({"local_authority":state,"your_family":family,"your_house":house,"public_reports_at_court":official_reports,
            "known_hero":hero.map(|h|json!({"name":h.name,"title":h.title,"house":h.house_id.as_ref().and_then(|id|c.political_house(id))}))}),
        )
    }
}
