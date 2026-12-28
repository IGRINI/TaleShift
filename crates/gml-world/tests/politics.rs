use gml_world::{
    atlas::{AtlasSettings, WorldAtlas},
    World,
};
use serde_json::{json, Value};

fn campaign() -> World {
    let mut world = World::from_seed_with_dice_seed(
        &json!({
            "npcs":[{"id":"scribe","name":"Oak"}],
            "scene":{"title":"Market","location_id":"market","present_npcs":["scribe"]}
        }),
        8,
    );
    world.player_character.name = "Robin".into();
    let mut atlas = WorldAtlas::generate(
        42,
        AtlasSettings {
            settlement_density: Some(16),
            dungeon_density: Some(0),
            ..Default::default()
        },
    )
    .unwrap();
    atlas.factions.truncate(2);
    for (state, (id, name)) in atlas
        .factions
        .iter_mut()
        .zip([("vale", "Vale"), ("ridge", "Republic of the Ridge")])
    {
        state.id = id.into();
        state.name = name.into();
    }
    for (i, site) in atlas
        .sites
        .iter_mut()
        .filter(|s| s.kind.is_settlement())
        .enumerate()
    {
        site.place_id = format!("atlas_town_{i}");
        site.name = format!("Town {i}");
        site.faction_id = Some(if i < 3 { "vale" } else { "ridge" }.into());
    }
    atlas.validate().unwrap();
    world.world_canon.world_lore.regions =
        vec!["Town 0 (atlas_town_0) is the capital of Vale.".into()];
    world.install_atlas(atlas);
    let c = &mut world.world_canon;
    c.atlas_discovery = Default::default();
    c.player_place_id = "atlas_town_1".into();
    c.materialize_atlas_shell("atlas_town_1");
    c.atlas_discovery
        .visit_site(c.atlas.as_ref().unwrap(), "atlas_town_1");
    world
}

fn command(id: &str, op: &str, args: Value) -> Value {
    json!({"request_id":id,"op":op,"reason":"The assembly recorded its decision.","args":args})
}

#[test]
fn a_free_town_can_choose_a_founder_before_any_dynasty_exists() {
    let mut w = campaign();
    let canon = &mut w.world_canon;
    for site in &mut canon.atlas.as_mut().unwrap().sites {
        site.faction_id = None;
    }
    canon.politics = Default::default();
    w.initialize_politics();
    let mut founding = command(
        "town",
        "found_state",
        json!({
            "site_id":"atlas_town_1","name":"Freeport","form":"council","person_id":"player",
            "council":"Assembly","laws":["Every resident votes."],"succession":"Election"
        }),
    );
    founding["player_consent"] = json!(true);
    let state = w.politics_action(&founding).unwrap();
    let after = w.player_politics().unwrap();
    assert_eq!(after["current_state_id"], state["state_id"]);
    assert_eq!(after["estates"][0]["holder_id"], "player");
    let mut charter = command(
        "charter",
        "house",
        json!({
            "state_id":state["state_id"],"name":"House Pine","founder_id":"player","arms":"Pine",
            "tradition":"Debate","motto":"Grow tall","goal":"Build schools"
        }),
    );
    charter["player_consent"] = json!(true);
    let house = w.politics_action(&charter).unwrap();
    assert_eq!(
        w.player_politics().unwrap()["estates"][0]["house_id"],
        house["house_id"]
    );
}

#[test]
fn chartered_house_contracts_award_reputation_and_bound_kin_use_their_own_card() {
    let mut w = campaign();
    let view = inspect(&mut w);
    let estate = row(&view, "estates", "atlas_town_1");
    let id = estate["house_id"].as_str().unwrap();
    let person = &estate["holder_id"];
    reject(
        &mut w,
        &command(
            "bind",
            "bind",
            json!({"person_id":person,"npc_id":"scribe"}),
        ),
    );
    apply(
        &mut w,
        "restore",
        "identity",
        json!({"person_id":person,"name":"Oak","title":"Count"}),
    );
    apply(
        &mut w,
        "bind",
        "bind",
        json!({"person_id":person,"npc_id":"scribe"}),
    );
    w.offer_quest(
        &json!({"id":"watch","giver":"Oak","faction_id":id,"title":"Night watch",
        "description":"Guard the road.","destination":"Town 1","destination_id":"atlas_town_1",
        "reward":"Token","difficulty":"hard","objectives":["Patrol"]}),
    )
    .unwrap();
    w.accept_quest("watch").unwrap();
    w.update_quest(&json!({"id":"watch","action":"advance","objective_index":0}))
        .unwrap();
    w.update_quest(&json!({"id":"watch","action":"complete"}))
        .unwrap();
    assert_eq!(
        row(&w.player_politics().unwrap(), "houses", id)["standing"],
        10
    );
    assert!(w
        .npc_reputation("scribe")
        .unwrap()
        .to_string()
        .contains("Night watch"));
}

fn apply(w: &mut World, id: &str, op: &str, args: Value) -> Value {
    w.politics_action(&command(id, op, args)).unwrap()
}

fn inspect(w: &mut World) -> Value {
    w.politics_action(&json!({"op":"inspect","args":{}}))
        .unwrap()
}

fn row<'a>(view: &'a Value, table: &str, id: &str) -> &'a Value {
    view[table]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or_else(|| panic!("Missing {id} in {table}"))
}

fn relation<'a>(view: &'a Value, a: &str, b: &str) -> &'a Value {
    let ties: Vec<_> = view["relations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["a"] == a && r["b"] == b || r["a"] == b && r["b"] == a)
        .collect();
    assert_eq!(ties.len(), 1);
    &ties[0]["status"]
}

fn reject(w: &mut World, action: &Value) {
    let before = w.world_canon.clone();
    assert!(
        w.politics_action(action).is_err(),
        "unexpected success: {action}"
    );
    assert!(
        w.world_canon == before,
        "failed action mutated canon: {action}"
    );
}

fn person(w: &mut World, house: &str, name: &str, parents: &[&str]) -> String {
    apply(
        w,
        name,
        "person",
        json!({
            "house_id":house, "name":name, "title":"Envoy", "parents":parents
        }),
    )["person_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn days(w: &mut World, count: i64) {
    let amount = count * w.time.minutes_per_hour * w.time.hours_per_day;
    w.advance_time(&json!(amount), "Time passes").unwrap();
}

#[test]
fn founding_a_house_and_a_state_requires_consent_and_moves_the_whole_domain_once() {
    let mut w = campaign();
    let initial = inspect(&mut w);
    let liege = &row(&initial, "estates", "atlas_town_0")["house_id"];
    let mut charter = command(
        "charter",
        "house",
        json!({
            "state_id":"vale","founder_id":"player","name":"House Winter",
            "motto":"We endure","arms":"White pine","tradition":"Hospitality",
            "goal":"Keep the passes open","overlord_id":liege
        }),
    );
    reject(&mut w, &charter);
    charter["player_consent"] = json!(true);
    let result = w.politics_action(&charter).unwrap();
    let house = result["house_id"].as_str().unwrap();
    assert_eq!(w.politics_action(&charter).unwrap(), result);
    charter["args"]["name"] = json!("Another house");
    reject(&mut w, &charter);
    reject(
        &mut w,
        &command(
            "cycle",
            "vassal",
            json!({"house_id":liege,"overlord_id":house}),
        ),
    );
    let mut found = command(
        "independence",
        "found_state",
        json!({
            "site_id":"atlas_town_1","name":"Highland League","form":"republic","person_id":"player",
            "council":"Assembly","laws":["Free passage"],"succession":"Election"
        }),
    );
    found["player_consent"] = json!(true);
    reject(&mut w, &found);
    for site in ["atlas_town_1", "atlas_town_2"] {
        let mut grant = command(
            site,
            "grant",
            json!({"site_id":site,"person_id":"player","title":"Warden"}),
        );
        reject(&mut w, &grant);
        grant["player_consent"] = json!(true);
        w.politics_action(&grant).unwrap();
    }
    let public = w.player_politics().unwrap();
    assert_eq!(row(&public, "people", "player")["title"], "Warden");
    assert_eq!(
        row(&public, "estates", "atlas_town_1")["holder_id"],
        "player"
    );
    assert_eq!(row(&public, "houses", house)["overlord_id"], *liege);
    let state = w.politics_action(&found).unwrap();
    let id = state["state_id"].as_str().unwrap();
    let snapshot = w.world_canon.clone();
    w.world_canon = serde_json::from_value(json!(snapshot)).unwrap();
    w.initialize_politics();
    assert_eq!(w.politics_action(&found).unwrap(), state);
    assert!(w.world_canon == snapshot);
    let view = inspect(&mut w);
    assert_eq!(row(&view, "governments", id)["ruler_id"], "player");
    assert_eq!(row(&view, "houses", house)["state_id"], id);
    assert!(row(&view, "houses", house)["overlord_id"].is_null());
    assert_eq!(relation(&view, "vale", id), "rivalry");
    let atlas = w.world_canon.atlas.as_ref().unwrap();
    atlas.validate().unwrap();
    for site in ["atlas_town_1", "atlas_town_2"] {
        assert_eq!(row(&view, "estates", site)["state_id"], id);
        assert_eq!(
            atlas.state_at(atlas.site(site).unwrap().hex()).unwrap().id,
            id
        );
    }
    assert_eq!(
        atlas.site("atlas_town_0").unwrap().faction_id.as_deref(),
        Some("vale")
    );
    assert_eq!(w.player_politics().unwrap()["current_state_id"], id);
}

#[test]
fn marriage_links_both_families_and_rejects_close_relatives_and_second_marriages() {
    let mut w = campaign();
    let view = inspect(&mut w);
    let house = |site| row(&view, "estates", site)["house_id"].as_str().unwrap();
    let left = house("atlas_town_1");
    let right = house("atlas_town_2");
    let parent = person(&mut w, left, "Bracken", &[]);
    let son = person(&mut w, left, "Reed", &[&parent]);
    let sister = person(&mut w, left, "Briar", &[&parent]);
    let bride = person(&mut w, right, "Aster", &[]);
    let wedding = |id: &str| {
        command(
            "wedding",
            "marriage",
            json!({"person_id":son,"spouse_id":id}),
        )
    };
    for invalid in [&son, &parent, &sister] {
        reject(&mut w, &wedding(invalid));
    }
    w.politics_action(&wedding(&bride)).unwrap();
    reject(
        &mut w,
        &command(
            "remarry",
            "marriage",
            json!({"person_id":bride,"spouse_id":sister}),
        ),
    );
    let child = person(&mut w, left, "Birch", &[&son, &bride]);
    let after = inspect(&mut w);
    assert_eq!(row(&after, "people", &son)["spouse_id"], bride);
    assert_eq!(row(&after, "people", &bride)["spouse_id"], son);
    assert_eq!(
        row(&after, "people", &child)["parents"],
        json!([son, bride])
    );
    assert_eq!(relation(&after, left, right), "alliance");
    apply(
        &mut w,
        "feud",
        "diplomacy",
        json!({"a":right,"b":left,"status":"rivalry"}),
    );
    assert_eq!(relation(&inspect(&mut w), left, right), "rivalry");
    reject(
        &mut w,
        &command(
            "mixed",
            "diplomacy",
            json!({"a":"vale","b":right,"status":"war"}),
        ),
    );
}

#[test]
fn a_monarchs_death_skips_dead_heirs_and_releases_their_offices() {
    let mut w = campaign();
    apply(
        &mut w,
        "crown",
        "government",
        json!({"state_id":"vale","form":"monarchy"}),
    );
    let view = inspect(&mut w);
    let ruler = row(&view, "governments", "vale")["ruler_id"]
        .as_str()
        .unwrap();
    let house = row(&view, "people", ruler)["house_id"].as_str().unwrap();
    let elder = person(&mut w, house, "May", &[ruler]);
    let younger = person(&mut w, house, "June", &[ruler]);
    reject(
        &mut w,
        &command(
            "claim",
            "heirs",
            json!({"state_id":"vale","heirs":["player"]}),
        ),
    );
    apply(
        &mut w,
        "office",
        "appoint",
        json!({"state_id":"vale","title":"Chancellor","person_id":elder}),
    );
    reject(
        &mut w,
        &command(
            "heirs",
            "heirs",
            json!({"state_id":"vale","heirs":[elder,elder]}),
        ),
    );
    apply(
        &mut w,
        "heirs",
        "heirs",
        json!({"state_id":"vale","heirs":[elder,younger]}),
    );
    apply(&mut w, "loss", "death", json!({"person_id":elder}));
    let interim = inspect(&mut w);
    let crown = row(&interim, "governments", "vale");
    assert_eq!(crown["ruler_id"], ruler);
    assert_eq!(crown["heirs"], json!([younger]));
    assert!(crown["offices"]
        .as_array()
        .unwrap()
        .iter()
        .all(|office| office["person_id"] != elder));
    apply(&mut w, "vacancy", "death", json!({"person_id":ruler}));
    let after = inspect(&mut w);
    assert_eq!(row(&after, "governments", "vale")["ruler_id"], younger);
    assert_eq!(row(&after, "houses", house)["head_id"], younger);
    assert_eq!(row(&after, "estates", "atlas_town_0")["holder_id"], younger);
    assert_eq!(row(&after, "people", ruler)["alive"], false);
    assert_eq!(row(&after, "people", &elder)["alive"], false);
    reject(
        &mut w,
        &command(
            "return",
            "enthrone",
            json!({"state_id":"vale","person_id":elder}),
        ),
    );
}

#[test]
fn scheduled_coups_wait_for_their_deadline_and_respect_cancellation_and_a_new_ruler() {
    let mut w = campaign();
    let initial = inspect(&mut w);
    let ruler = |view: &Value| row(view, "governments", "vale")["ruler_id"].clone();
    let claimant = &row(&initial, "estates", "atlas_town_1")["holder_id"];
    let other = &row(&initial, "estates", "atlas_town_2")["holder_id"];
    let coup = |key| {
        let mut action = command(key, "coup", json!({"state_id":"vale","person_id":claimant}));
        action["delay_days"] = json!(2);
        action
    };
    let cancelled = w.politics_action(&coup("plot")).unwrap();
    assert_eq!(cancelled["scheduled"], true);
    apply(
        &mut w,
        "pardon",
        "cancel",
        json!({"order_id":cancelled["order_id"]}),
    );
    days(&mut w, 2);
    assert_eq!(ruler(&inspect(&mut w)), ruler(&initial));
    let public = w.player_politics();
    let planned = w.politics_action(&coup("second_plot")).unwrap();
    assert_eq!(w.player_politics(), public);
    days(&mut w, 1);
    assert_eq!(ruler(&inspect(&mut w)), ruler(&initial));
    days(&mut w, 1);
    assert_eq!(ruler(&inspect(&mut w)), *claimant);
    assert_eq!(w.politics_action(&coup("second_plot")).unwrap(), planned);
    reject(
        &mut w,
        &command("late", "cancel", json!({"order_id":"second_plot"})),
    );
    apply(
        &mut w,
        "restore",
        "enthrone",
        json!({"state_id":"vale","person_id":ruler(&initial)}),
    );
    w.politics_action(&coup("obsolete")).unwrap();
    apply(
        &mut w,
        "resign",
        "enthrone",
        json!({"state_id":"vale","person_id":other}),
    );
    days(&mut w, 3);
    assert_eq!(ruler(&inspect(&mut w)), *other);
}

#[test]
fn a_peace_treaty_invalidates_a_planned_conquest_and_a_new_transfer_changes_authority() {
    let mut w = campaign();
    let terms = |status| json!({"a":"vale","b":"ridge","status":status});
    apply(&mut w, "war", "diplomacy", terms("war"));
    let transfer = json!({"site_id":"atlas_town_1","state_id":"ridge"});
    let mut invasion = command("invasion", "transfer", transfer.clone());
    invasion["delay_days"] = json!(5);
    w.politics_action(&invasion).unwrap();
    assert_eq!(w.world_canon.current_state().unwrap().id, "vale");
    apply(&mut w, "treaty", "diplomacy", terms("peace"));
    days(&mut w, 5);
    assert_eq!(w.world_canon.current_state().unwrap().id, "vale");
    let after = inspect(&mut w);
    assert_eq!(relation(&after, "ridge", "vale"), "peace");
    assert_eq!(row(&after, "estates", "atlas_town_1")["state_id"], "vale");
    apply(&mut w, "cession", "transfer", transfer);
    let transferred = inspect(&mut w);
    let estate = row(&transferred, "estates", "atlas_town_1");
    assert_eq!(w.world_canon.current_state().unwrap().id, "ridge");
    assert_eq!(estate["state_id"], "ridge");
    assert_eq!(
        estate["holder_id"],
        row(&transferred, "governments", "ridge")["ruler_id"]
    );
}

#[test]
fn monthly_pressure_and_recovery_follow_the_same_timeline_across_a_time_skip() {
    fn prepare() -> World {
        let mut w = campaign();
        apply(
            &mut w,
            "war",
            "diplomacy",
            json!({"a":"vale","b":"ridge","status":"war"}),
        );
        let mut peace = command(
            "truce",
            "diplomacy",
            json!({"a":"vale","b":"ridge","status":"peace"}),
        );
        peace["delay_days"] = json!(45);
        w.politics_action(&peace).unwrap();
        w
    }
    let mut w = prepare();
    let initial = inspect(&mut w);
    let house = row(&initial, "estates", "atlas_town_1")["house_id"]
        .as_str()
        .unwrap();
    let treasury = |view: &Value| {
        row(view, "governments", "vale")["treasury"]
            .as_i64()
            .unwrap()
    };
    let wealth = |view: &Value| row(view, "houses", house)["wealth"].as_i64().unwrap();
    days(&mut w, 29);
    assert_eq!(treasury(&inspect(&mut w)), treasury(&initial));
    days(&mut w, 1);
    let wartime = inspect(&mut w);
    assert_eq!(treasury(&wartime), treasury(&initial) - 6);
    assert_eq!(wealth(&wartime), wealth(&initial) - 5);
    days(&mut w, 30);
    let after = inspect(&mut w);
    assert_eq!(relation(&after, "vale", "ridge"), "peace");
    assert_eq!(treasury(&after), treasury(&wartime) + 2);
    let mut skip = prepare();
    days(&mut skip, 60);
    assert_eq!(skip.world_canon.politics, w.world_canon.politics);
}

#[test]
fn unknown_states_and_unvisited_estates_stay_out_of_public_reports() {
    let mut w = campaign();
    let all = inspect(&mut w);
    let other = row(&all, "governments", "ridge");
    let unseen = row(&all, "people", other["ruler_id"].as_str().unwrap())["name"]
        .as_str()
        .unwrap();
    let initial = w.player_politics().unwrap();
    let scoped = w
        .politics_action(&json!({"op":"inspect","args":{"state_id":"vale"}}))
        .unwrap();
    assert_eq!(scoped["governments"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["estates"].as_array().unwrap().len(), 3);
    assert_eq!(w.player_politics().unwrap(), initial);
    assert_eq!(initial["current_state_id"], "vale");
    assert_eq!(initial["current_estate_id"], "atlas_town_1");
    assert_eq!(initial["governments"].as_array().unwrap().len(), 1);
    assert_eq!(initial["estates"].as_array().unwrap().len(), 1);
    apply(
        &mut w,
        "alliance",
        "diplomacy",
        json!({"a":"vale","b":"ridge","status":"alliance"}),
    );
    let hidden = w.player_politics().unwrap().to_string();
    for private in [
        unseen,
        "Republic of the Ridge",
        "atlas_town_3",
        "Town 3",
        "The assembly recorded its decision.",
    ] {
        assert!(!hidden.contains(private), "leaked {private}");
    }
    apply(&mut w, "envoy", "reveal", json!({"state_id":"ridge"}));
    let revealed = w.player_politics().unwrap();
    assert_eq!(
        row(&revealed, "governments", "ridge")["name"],
        "Republic of the Ridge"
    );
    assert_eq!(relation(&revealed, "vale", "ridge"), "alliance");
    assert!(!revealed.to_string().contains("Town 3"));
    let c = &mut w.world_canon;
    c.atlas_discovery
        .learn_site(c.atlas.as_ref().unwrap(), "atlas_town_3");
    let learned = w.player_politics().unwrap();
    assert_eq!(row(&learned, "estates", "atlas_town_3")["name"], "Town 3");
}

#[test]
fn a_bound_courtier_uses_the_same_house_standing_and_life_status_as_their_npc_card() {
    let mut w = campaign();
    let initial = inspect(&mut w);
    let estate = row(&initial, "estates", "atlas_town_1");
    let house = estate["house_id"].as_str().unwrap();
    let member = person(&mut w, house, "Oak", &[]);
    let bind = command(
        "link",
        "bind",
        json!({"person_id":member,"npc_id":"scribe"}),
    );
    w.politics_action(&bind).unwrap();
    w.politics_action(&bind).unwrap();
    assert_eq!(w.world_canon.factions[house].member_ids, ["scribe"]);
    assert_eq!(
        w.npc_politics("scribe").unwrap()["your_house"]["name"],
        row(&initial, "houses", house)["name"]
    );
    assert!(w.world_canon.political_identity(&member).is_err());
    w.reputation_action(&json!({
        "op":"deed","event_id":"aid","faction_id":house,
        "reason":"Recovered the seal","impact":"feat","public":false
    }))
    .unwrap();
    let public = w.player_politics().unwrap();
    assert_eq!(row(&public, "houses", house)["standing"], 20);
    assert!(row(&public, "people", &member).get("npc_id").is_none());
    assert!(w
        .npc_reputation("scribe")
        .unwrap()
        .to_string()
        .contains("Recovered the seal"));
    reject(
        &mut w,
        &command("bypass", "death", json!({"person_id":member})),
    );
    w.update_npc_character(
        "scribe",
        &json!({"life_status":"dead"}),
        "Died in the siege",
    )
    .unwrap();
    assert_eq!(row(&inspect(&mut w), "people", &member)["alive"], false);
}

#[test]
fn invalid_mutations_cannot_leave_partial_charter_changes_or_poison_retries() {
    let mut w = campaign();
    let initial = inspect(&mut w);
    let house = &row(&initial, "estates", "atlas_town_1")["house_id"];
    for action in [
        command(
            "edit",
            "charter",
            json!({"house_id":house,"name":"Rain","motto":"Rise","arms":""}),
        ),
        command(
            "edit",
            "government",
            json!({"state_id":"vale","form":"monarchy","laws":[]}),
        ),
        command(
            "edit",
            "government",
            json!({"state_id":"vale","capital_id":"atlas_town_3"}),
        ),
        command(
            "edit",
            "grant",
            json!({"site_id":"atlas_town_3","person_id":"player","title":"Count"}),
        ),
        command(
            "edit",
            "transfer",
            json!({"state_id":"missing","site_id":"atlas_town_1"}),
        ),
        command(
            "edit",
            "diplomacy",
            json!({"a":"vale","b":"vale","status":"war"}),
        ),
        command("edit", "reveal", json!({"state_id":"vale","op":"inspect"})),
        json!({"op":"death","args":{"person_id":"player"}}),
    ] {
        reject(&mut w, &action);
    }
    apply(
        &mut w,
        "edit",
        "charter",
        json!({"house_id":house,"name":"Rain","motto":"Rise"}),
    );
    let after = inspect(&mut w);
    assert_eq!(
        row(&after, "houses", house.as_str().unwrap())["motto"],
        "Rise"
    );
}
