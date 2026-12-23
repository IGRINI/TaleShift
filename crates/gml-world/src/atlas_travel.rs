use crate::atlas::{AtlasHex, Biome, WorldAtlas};
use crate::bestiary::{CreatureSize, CreatureTemplate};
use crate::{Place, Provenance, World, WorldCanon};
use gml_types::ContentLocale;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Serialize)]
pub struct AtlasTrip {
    pub origin: String,
    pub destination: AtlasHex,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landing_place_id: Option<String>,
    pub mode: &'static str,
    pub transport: String,
    pub kilometers: u32,
    pub minutes: i64,
    #[serde(skip)]
    mount: Option<String>,
    #[serde(skip)]
    path: Vec<AtlasHex>,
}

pub(crate) fn riding_skill(name: &str) -> bool {
    matches!(
        name,
        "riding"
            | "horsemanship"
            | "animal_handling"
            | "animal handling"
            | "верховая езда"
            | "обращение с животными"
            | "приручение"
    )
}

fn flight(card: &CreatureTemplate) -> Option<&str> {
    card.capabilities
        .iter()
        .find_map(|k| k.strip_prefix("ability.flight."))
}

fn required_rank(card: &CreatureTemplate) -> Option<u8> {
    let trained = card.capabilities.iter().any(|k| k == "ability.mount");
    let aerial = flight(card).is_some();
    if !matches!(
        card.size,
        CreatureSize::Large | CreatureSize::Huge | CreatureSize::Gargantuan
    ) || !(trained
        || aerial
        || card.skills.contains_key("running")
        || card.creature_type.as_deref() == Some("beast"))
    {
        return None;
    }
    let base = if trained { 0 } else { 2 };
    Some(base + card.aggression + card.strength.saturating_sub(4) + if aerial { 3 } else { 0 })
}

impl World {
    fn riding_rank(&self) -> u8 {
        if let Some(state) = &self.narrative {
            return state.riding_rank();
        }
        self.player_character
            .skills
            .iter()
            .filter(|(k, _)| riding_skill(&k.to_lowercase()))
            .filter_map(|(_, n)| u8::try_from(n.as_u64()?).ok())
            .max()
            .unwrap_or_default()
    }

    fn healthy_mount(&self, id: &str) -> bool {
        self.narrative.as_ref().is_none_or(|s| {
            !s.is_taken_out(id)
                && !s.restricted(id, "movement")
                && !s.restricted(id, "mount")
                && !s.has_resolved_condition(id, "condition.withdrawal")
        })
    }

    pub fn set_player_mount(&mut self, id: &str, owned: bool) -> Result<Value, String> {
        let c = self
            .present_creature(id)
            .filter(|c| c.visible)
            .ok_or("Select a visible encounter individual here")?;
        if c.player_mount == owned {
            return Err("The mount already has that ownership state".into());
        }
        if owned {
            let rank = required_rank(&c.template).ok_or("This species cannot carry a rider")?;
            if !self.healthy_mount(id)
                || self
                    .narrative
                    .as_ref()
                    .is_some_and(|s| s.is_taken_out("player"))
            {
                return Err("Rider or mount is incapacitated".into());
            }
            if self.riding_rank() < rank {
                return Err(format!(
                    "Requires riding or animal_handling rank {rank}, current rank {}",
                    self.riding_rank()
                ));
            }
        }
        let c = self.creatures.get_mut(id).unwrap();
        c.player_mount = owned;
        Ok(json!({"id":id,"name":c.name,"player_mount":owned,"template_id":c.template.id}))
    }

    pub(crate) fn lead_local_mounts(&mut self, from: &str, to: &str) {
        let canon = &self.world_canon;
        let Some(hex) = canon.atlas_hex_for_place(from) else {
            return;
        };
        if canon.atlas_hex_for_place(to) != Some(hex) {
            return;
        }
        let ids: Vec<_> = self
            .creatures
            .values()
            .filter(|c| {
                c.player_mount
                    && c.visible
                    && c.active
                    && c.place_id == from
                    && self.healthy_mount(&c.id)
            })
            .map(|c| c.id.clone())
            .collect();
        for id in ids {
            self.creatures.get_mut(&id).unwrap().place_id = to.into();
        }
    }

    pub fn plan_atlas_trip(&self, destination: AtlasHex) -> Result<AtlasTrip, &'static str> {
        self.plan_trip(destination, true, None, None)
    }

    pub fn atlas_landings(&self, destination: AtlasHex) -> Vec<Value> {
        self.world_canon.places.values()
            .filter(|p| p.is_visited() && p.sky_access() == Some(true)
                && self.world_canon.atlas_hex_for_place(&p.place_id) == Some(destination))
            .filter_map(|p| {
                let trip = self.plan_trip(destination, false, None, Some(&p.place_id)).ok()?;
                Some(json!({"place_id":p.place_id,"name":p.name,"mode":trip.mode,
                    "minutes":trip.minutes,"kilometers":trip.kilometers,"transport":trip.transport}))
            })
            .collect()
    }

    fn plan_trip(
        &self,
        destination: AtlasHex,
        allow_teleport: bool,
        requested: Option<&str>,
        landing: Option<&str>,
    ) -> Result<AtlasTrip, &'static str> {
        let canon = &self.world_canon;
        let atlas = canon.atlas.as_ref().ok_or("unmapped")?;
        let from = canon
            .atlas_hex_for_place(&canon.player_place_id)
            .ok_or("unmapped")?;
        if from == destination {
            return Err("current");
        }
        if !canon.known_hex(destination) {
            return Err("unseen");
        }
        if !atlas.tile(destination).is_some_and(|t| t.biome.is_land()) {
            return Err("water");
        }
        let state = self.narrative.as_ref();
        let origin = canon.place(&canon.player_place_id).ok_or("blocked")?;
        let interrupted = canon.active_journey.is_some() || origin.has_flag("temporary");
        if state.is_some_and(|s| s.is_taken_out("player") || s.restricted("player", "movement")) {
            return Err("blocked");
        }
        if let Some(id) = landing {
            if !canon
                .place(id)
                .is_some_and(|p| p.is_visited() && p.sky_access() == Some(true))
                || canon.atlas_hex_for_place(id) != Some(destination)
            {
                return Err("invalid_landing");
            }
        }
        let target = landing.or_else(|| canon.atlas_gateway(destination));
        let site = canon.entry_site(destination);
        let accepts = |mode: &str| requested.is_none_or(|wanted| wanted == mode);
        if allow_teleport
            && !interrupted
            && landing.is_none()
            && accepts("teleport")
            && target.is_some_and(|id| self.can_teleport_to(id))
        {
            return Ok(AtlasTrip {
                origin: canon.player_place_id.clone(),
                destination,
                landing_place_id: None,
                mode: "teleport",
                transport: String::new(),
                kilometers: u32::from(from.distance(destination))
                    * u32::from(atlas.settings.km_per_hex),
                minutes: 0,
                mount: None,
                path: Vec::new(),
            });
        }
        let away_from_gateway = canon
            .atlas_gateway(from)
            .is_some_and(|id| id != canon.player_place_id);
        let can_fly = |method: &str| {
            if origin.sky_access() != Some(true)
                || target
                    .is_some_and(|id| canon.place(id).and_then(|p| p.sky_access()) != Some(true))
            {
                return false;
            }
            if let Some(s) = state {
                !s.restricted("player", "flight")
                    && !s.restricted("player", &format!("flight.{method}"))
                    && self.flight_endpoint_allowed(&canon.player_place_id, method)
                    && target.is_none_or(|id| self.flight_endpoint_allowed(id, method))
                    && site.is_none_or(|site| {
                        !s.restricted(&site.place_id, "flight")
                            && !s.restricted(&site.place_id, &format!("flight.{method}"))
                    })
            } else {
                true
            }
        };
        let mut air = None;
        let mut ground = accepts("walk").then_some((5u32, "walk", "", None));
        let mut consider_air = |speed, mode, name, mount| {
            if accepts(mode) && air.as_ref().is_none_or(|&(best, _, _, _)| speed > best) {
                air = Some((speed, mode, name, mount));
            }
        };
        if let Some(s) = state {
            for (method, speed) in [("wings", 35), ("magic", 45)] {
                if s.flight_source(Some(method)).is_ok() && can_fly(method) {
                    consider_air(speed, method, "", None);
                }
            }
            if let Some(name) = s
                .travel_fact("transport.airship")
                .filter(|_| can_fly("vehicle") && !s.restricted("player", "vehicle"))
            {
                consider_air(65, "airship", name, None);
            }
            if let Some(name) = s
                .travel_fact("transport.vehicle")
                .filter(|_| accepts("vehicle") && !s.restricted("player", "vehicle"))
            {
                ground = Some((25, "vehicle", name, None));
            }
        }
        for c in self.creatures.values().filter(|c| {
            c.player_mount && c.active && c.visible && c.place_id == canon.player_place_id
        }) {
            if !self.healthy_mount(&c.id)
                || state.is_some_and(|s| s.restricted("player", "riding"))
                || required_rank(&c.template).is_none_or(|required| self.riding_rank() < required)
            {
                continue;
            }
            let skill = |key| u32::from(c.template.skills.get(key).copied().unwrap_or_default());
            if let Some(method) = flight(&c.template) {
                if can_fly(method)
                    && can_fly("mount")
                    && state.is_none_or(|s| {
                        !s.restricted(&c.id, "flight")
                            && !s.restricted(&c.id, &format!("flight.{method}"))
                    })
                {
                    consider_air(
                        32 + 3 * skill("flight"),
                        "flying_mount",
                        &c.name,
                        Some(&c.id),
                    );
                }
                if !c.template.skills.contains_key("running") {
                    continue;
                }
            }
            let speed = 10 + skill("running");
            if accepts("mount") && ground.is_none_or(|(best, _, _, _)| speed > best) {
                ground = Some((speed, "mount", &c.name, Some(&c.id)));
            }
        }
        let (choice, path) = if let Some(air) = air {
            (air, atlas.hex_path(from, destination, false))
        } else if landing.is_some() {
            return Err("flight_unavailable");
        } else if interrupted {
            return Err("blocked");
        } else if away_from_gateway {
            return Err("gateway");
        } else {
            (
                ground.ok_or("mode_unavailable")?,
                canon
                    .overland_path(atlas, from, destination)
                    .ok_or("no_route")?,
            )
        };
        let (speed, mode, transport, mount) = choice;
        let kilometers = (path.len() as u32 - 1) * u32::from(atlas.settings.km_per_hex);
        let minutes = (u64::from(kilometers) * 60).div_ceil(u64::from(speed)) as i64;
        if minutes == 0 || canon.clock_minutes.checked_add(minutes).is_none() {
            return Err("blocked");
        }
        Ok(AtlasTrip {
            origin: canon.player_place_id.clone(),
            destination,
            landing_place_id: landing.map(str::to_owned),
            mode,
            transport: transport.into(),
            kilometers,
            minutes,
            mount: mount.cloned(),
            path,
        })
    }

    pub fn travel_atlas(
        &mut self,
        origin: &str,
        destination: AtlasHex,
        turn: i64,
    ) -> Result<AtlasTrip, &'static str> {
        let trip = self.plan_atlas_trip(destination)?;
        self.commit_atlas_trip(Some(origin), trip, turn)
    }

    pub fn travel_atlas_checked(
        &mut self,
        origin: &str,
        destination: AtlasHex,
        turn: i64,
        expected_mode: Option<&str>,
    ) -> Result<AtlasTrip, &'static str> {
        let trip = self.plan_trip(destination, expected_mode.is_some(), None, None)?;
        if expected_mode.is_some_and(|mode| mode != trip.mode) {
            return Err("stale");
        }
        self.commit_atlas_trip(Some(origin), trip, turn)
    }

    pub fn plan_atlas_mode(
        &self,
        destination: AtlasHex,
        mode: &str,
    ) -> Result<AtlasTrip, &'static str> {
        self.plan_trip(destination, true, Some(mode), None)
    }

    pub fn travel_atlas_flight(
        &mut self,
        expected_origin: Option<&str>,
        destination: AtlasHex,
        landing: &str,
        mode: &str,
        turn: i64,
    ) -> Result<AtlasTrip, &'static str> {
        if expected_origin.is_none() && self.world_canon.planned_destination != Some(destination) {
            return Err("no_matching_selection");
        }
        let requested = expected_origin.is_none().then_some(mode);
        let trip = self.plan_trip(destination, false, requested, Some(landing))?;
        if trip.mode != mode {
            return Err("stale");
        }
        self.commit_atlas_trip(expected_origin, trip, turn)
    }

    pub fn travel_planned(
        &mut self,
        destination: AtlasHex,
        mode: &str,
        turn: i64,
    ) -> Result<AtlasTrip, &'static str> {
        if self.world_canon.planned_destination != Some(destination) {
            return Err("no_matching_selection");
        }
        let trip = self.plan_atlas_mode(destination, mode)?;
        self.commit_atlas_trip(None, trip, turn)
    }

    fn commit_atlas_trip(
        &mut self,
        expected_origin: Option<&str>,
        trip: AtlasTrip,
        turn: i64,
    ) -> Result<AtlasTrip, &'static str> {
        if expected_origin.is_some_and(|origin| origin != trip.origin) {
            return Err("stale");
        }
        let canon = &mut self.world_canon;
        let id = match &trip.landing_place_id {
            Some(id) => id.clone(),
            None => canon.ensure_gateway(trip.destination, turn)?,
        };
        if trip.mode == "teleport" {
            self.teleport_player(&id, turn)?;
            self.world_canon.planned_destination = None;
            return Ok(trip);
        }
        canon.planned_destination = None;
        canon
            .atlas_discovery
            .reveal_path(canon.atlas.as_ref().unwrap(), &trip.path);
        crate::canon::engine::arrive_atlas(canon, &id, trip.minutes, turn, trip.mode);
        self.time.absolute_minutes = canon.clock_minutes;
        self.time.last_advance_minutes = trip.minutes;
        if let Some(mount) = &trip.mount {
            self.creatures.get_mut(mount).unwrap().place_id = id;
        }
        self.refresh_scene_from_canon();
        Ok(trip)
    }

    pub fn teleport_player(&mut self, destination: &str, turn: i64) -> Result<(), &'static str> {
        if !self.can_teleport_to(destination) {
            return Err("Teleportation requires a usable ability.teleport and an unrestricted visited destination.");
        }
        crate::canon::engine::arrive_atlas(&mut self.world_canon, destination, 0, turn, "teleport");
        self.time.absolute_minutes = self.world_canon.clock_minutes;
        self.time.last_advance_minutes = 0;
        self.refresh_scene_after_teleport();
        Ok(())
    }
}

impl WorldCanon {
    fn known_hex(&self, hex: AtlasHex) -> bool {
        self.atlas_discovery.known_tiles.contains(&hex)
            || self.atlas_discovery.visited_tiles.contains(&hex)
    }

    fn overland_path(
        &self,
        map: &WorldAtlas,
        start: AtlasHex,
        end: AtlasHex,
    ) -> Option<Vec<AtlasHex>> {
        let mut previous = BTreeMap::from([(start, start)]);
        let mut queue = VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            if at == end {
                let mut path = vec![end];
                let mut cur = end;
                while cur != start {
                    cur = previous[&cur];
                    path.push(cur);
                }
                path.reverse();
                return Some(path);
            }
            for next in at.neighbors(map.settings.width, map.settings.height) {
                if self.known_hex(next)
                    && !previous.contains_key(&next)
                    && map.tile(next)?.biome.is_land()
                {
                    previous.insert(next, at);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    pub(crate) fn entry_site(&self, hex: AtlasHex) -> Option<&crate::atlas::AtlasSite> {
        self.atlas.as_ref()?.sites.iter().find(|s| {
            s.hex() == hex
                && (s.kind.is_settlement()
                    || self.atlas_discovery.known_sites.contains(&s.place_id))
        })
    }

    fn ensure_gateway(&mut self, hex: AtlasHex, turn: i64) -> Result<String, &'static str> {
        if let Some(id) = self.atlas_gateway(hex) {
            return Ok(id.to_owned());
        }
        let atlas = self.atlas.as_ref().unwrap();
        let id = format!("hex_gate_{}_{}", hex.x, hex.y);
        if self.places.contains_key(&id) || self.actors.contains_key(&id) {
            return Err("blocked");
        }
        let biome = atlas.biome_at(hex).ok_or("unmapped")?;
        let site = self.entry_site(hex);
        let ru = self.content_locale == ContentLocale::Russian;
        let terrain = if !biome.name.is_empty() {
            &biome.name
        } else if ru {
            match biome.terrain {
                Biome::Plains => "Равнина",
                Biome::Forest => "Лес",
                Biome::Hills => "Холмы",
                Biome::Desert => "Пустыня",
                Biome::Wetlands => "Болота",
                Biome::Mountains => "Горы",
                Biome::Tundra => "Тундра",
                _ => "Побережье",
            }
        } else {
            biome.terrain.as_str()
        };
        let name = match site {
            Some(s) if ru => format!("Окрестности — {}", s.name),
            Some(s) => format!("Outskirts of {}", s.name),
            None => format!("{terrain} ({}, {})", hex.x, hex.y),
        };
        let place = Place {
            place_id: id.clone(),
            name,
            kind: "outdoor".into(),
            parent: site.map(|s| s.place_id.clone()).unwrap_or_default(),
            default_description: biome.description.clone(),
            provenance: Provenance::by("atlas", "hex entrance", turn),
            ..Default::default()
        };
        if !place.parent.is_empty() {
            self.materialize_atlas_shell(&place.parent);
        }
        self.insert_place(place);
        self.atlas_place_hexes.insert(id.clone(), hex);
        Ok(id)
    }
}
