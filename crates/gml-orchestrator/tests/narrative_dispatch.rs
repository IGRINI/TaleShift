use std::sync::Arc;

use gml_config::{Config, RuntimeSettings};
use gml_llm::Backend;
use gml_mock::MockClient;
use gml_orchestrator::{run_tool_collect, run_turn, ClientFactory, Session};
use gml_types::Ruleset;
use gml_world::{bestiary::starter_pack, encounters::CreatureInstance, World, WorldSpec};
use serde_json::{json, Value};

fn client() -> Arc<dyn Backend> {
    Arc::new(MockClient::new())
}
fn factory() -> ClientFactory {
    Arc::new(client)
}

fn session() -> Session {
    let mut world = World::from_worldgen_with_dice_seed(&WorldSpec::from_seed("1234"), 1234);
    world.activate_narrative(&json!({"player_character":{"name":"Ferrymaster","abilities":{"STR":8,"dex":12},
        "skills":{"ferrying":6},"facts":[{"key":"family","text":"Protects the passengers","readers":["player"]}]}})).unwrap();
    let mut orc = starter_pack()
        .creatures
        .into_iter()
        .find(|c| c.id == "orc_sentry")
        .unwrap();
    orc.skills.insert("ferrying".into(), 0);
    let place = world.encounter_place_id().to_owned();
    world.creatures.insert(
        "guard".into(),
        CreatureInstance::from_template("guard", "Gatekeeper", &place, Arc::new(orc), true)
            .unwrap(),
    );
    Session::with_world(client(), world, factory())
}

async fn action(session: &mut Session, op: &str, mut args: Value, id: &str) -> Value {
    args["request_id"] = json!(id);
    let (_, result) =
        run_tool_collect(session, "narrative_action", &json!({"op":op,"args":args})).await;
    serde_json::from_str(&result.model).unwrap_or_else(|_| panic!("{}", result.model))
}

fn mage() -> Session {
    let mut world = World::from_seed_with_dice_seed(&json!({}), 12);
    world.activate_narrative(&json!({"player_character":{
        "name":"Sky","abilities":{"wis":12},
        "skills":{"магия воды":29,"магия воздуха":50},
        "skill_types":{"магия воды":"magical","магия воздуха":"magical"},
        "facts":[
            {"key":"gift","text":"Quick learner","xp_multiplier":2,"mana":{"capacity_multiplier":10}},
            {"key":"early_trial","text":"Once made a droplet. Longer range untested."}
        ],
        "techniques":[{"name":"Сбор влаги","school":"магия воды","unique":true,
            "effect":"Collected a drop over a palm","spell_power":"simple"}]
    }})).unwrap();
    Session::with_world(client(), world, factory())
}

#[tokio::test]
async fn combined_training_emits_one_discovery_and_accounts_for_the_childs_minutes() {
    let mut s = mage();
    let _ = run_tool_collect(
        &mut s,
        "advance_time",
        &json!({"minutes":15,"reason":"Ice practice"}),
    )
    .await;
    let lesson = json!({"op":"practice","args":{"skill":"магия воды","combine_with":["магия воздуха"],
        "focus":"Freezing mist","reason":"Cold wind","training_minutes":15,"casts":1,"spell_power":"simple","request_id":"ice"}});
    let (events, result) = run_tool_collect(&mut s, "narrative_action", &lesson).await;
    let gain = events
        .iter()
        .find(|e| e.kind == "skill_gain")
        .unwrap_or_else(|| panic!("{}", result.model));
    let data = json!(gain)["data"].clone();
    assert_eq!(data["discovered"], true);
    assert_eq!(data["skill"], "магия льда");
    assert_eq!(data["parents"][0]["rank"], 29);
    assert_eq!(data["xp_earned"], 30.6);
    let (replay, _) = run_tool_collect(&mut s, "narrative_action", &lesson).await;
    assert!(!replay.iter().any(|e| e.kind == "skill_gain"));
    let (_,extra) = run_tool_collect(&mut s,"narrative_action",&json!({"op":"practice","args":{
        "skill":"магия воды","focus":"Wave","reason":"test","training_minutes":1,"casts":1,"spell_power":"minor","request_id":"extra"}})).await;
    assert!(extra.model.contains("Only 0 minutes"), "{}", extra.model);
}

#[tokio::test]
async fn one_water_session_uses_the_earned_expert_rank_and_charges_only_once() {
    let mut s = mage();
    let _ = run_tool_collect(
        &mut s,
        "advance_time",
        &json!({"minutes":154,"reason":"Water practice"}),
    )
    .await;
    let lesson = json!({"skill":"магия воды","technique":"Сбор влаги","ability":"wis",
        "intent":"Form and launch a sphere of water at range","approach":"Shape water from air",
        "obstacle":"Hot crosswind","difficulty":"demanding","focus":"Ranged shaping",
        "training_minutes":154,"casts":77});
    let report = action(&mut s, "resolve", lesson.clone(), "water").await;
    assert_eq!(report["outcome"], "success");
    assert_eq!(report["assessment"]["actor"]["training"], 30);
    assert_eq!(report["assessment"]["actor"]["stage"], "expert");
    assert_eq!(report["assessment"]["actor"]["training_bonus"], 15);
    assert_eq!(report["assessment"]["margin"], 12);
    assert_eq!(report["mana_spent"], 231);
    assert_eq!(report["practice"]["xp_earned"], 354.2);
    assert_eq!(report, action(&mut s, "resolve", lesson, "water").await);
    let view = s.world.player_state_export()["narrative"].clone();
    assert_eq!(view["history"].as_array().unwrap().len(), 1);
    assert_eq!(view["history"][0]["assessment"]["actor"]["training"], 30);
    assert!(view["history"][0]["assessment"].get("margin").is_none());
    assert_eq!(view["player_character"]["skills"]["магия воды"], 30);
}

#[tokio::test]
async fn a_first_flight_can_establish_control_in_one_exchange() {
    let mut s = mage();
    let flight = json!({"skill":"магия воздуха","ability":"dex",
        "intent":"Take off and steer in sustained flight","approach":"Balance on air currents",
        "obstacle":"Strong downdraft","difficulty":"formidable","spell_power":"standard","casts":3,
        "stakes":{"success":[{"subject":"player","key":"ability.flight.magic",
            "text":"Can fly on air currents","readers":["player"]}]}});
    let report = action(&mut s, "resolve", flight, "flight").await;
    assert_eq!(report["outcome"], "success");
    assert_eq!(report["assessment"]["actor"]["training"], 50);
    assert_eq!(report["assessment"]["actor"]["stage"], "archmage");
    assert_eq!(report["mana_spent"], 30);
    assert!(s.world.narrative.as_ref().unwrap().effective_capability(
        &s.world,
        "player",
        "ability.flight.magic"
    ));
}

#[tokio::test]
async fn current_skill_ranks_precede_each_action_even_after_legacy_trials_and_reload() {
    let mut s = mage();
    s.gm_summary = "Old lessons produced droplets. Only a small lift was tested.".into();
    let dir = tempfile::tempdir().unwrap();
    let settings = RuntimeSettings::new(&Config::from_env(), dir.path().join("settings.json"));
    let mut prefix = Vec::new();
    for text in ["Поднимаюсь на потоке воздуха", "Создаю шар воды вдалеке"]
    {
        run_turn(&mut s, &settings, text).await;
        let messages = gml_agents::gm_request_messages(&s.world, &s.gm_messages, &s.gm_summary);
        assert!(messages.starts_with(&prefix));
        let pos = messages
            .iter()
            .rposition(|m| m == &gml_agents::gm_user_message(text))
            .unwrap();
        let note = &messages[pos - 1];
        let body = note["content"].as_str().unwrap();
        let ranks: Value = serde_json::from_str(
            body.lines()
                .next()
                .unwrap()
                .strip_prefix("CURRENT PLAYER skill_progress ")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            ranks["магия воздуха"],
            json!({"rank":50,"stage":"archmage","skill_type":"magical"})
        );
        assert_eq!(ranks["магия воды"]["rank"], 29);
        assert!(body.contains("whole goal") && body.contains("Old trials"));
        assert!(!body.contains("xp_multiplier"));
        assert!(gml_orchestrator::compact::msg_text_for_summary(note).is_empty());
        prefix = messages;
        s = Session::from_payload(&s.to_payload(), client(), factory()).unwrap();
    }
}

#[tokio::test]
async fn opposed_checks_use_local_signed_sheets_and_persist_without_randomness() {
    let mut s = session();
    let rng = s.world.rng_state();
    let fight = json!({"actor":"player","intent":"Push the guard aside","approach":"Push against his shield",
        "ability":"STR","skill":"brawling","opponent":"guard","opposition_ability":"str","opposition_skill":"shield",
        "stakes":{"failure":[{"subject":"player","key":"injury.shoulder","text":"Bruised shoulder","edge":-1,"applies_to":["str"],"readers":["player"]}]}});
    let outcome = action(&mut s, "resolve", fight.clone(), "first").await;
    assert_eq!(outcome["outcome"], "failure", "{outcome}");
    assert_eq!(
        outcome.pointer("/assessment/opposition/training"),
        Some(&json!(5))
    );
    assert_eq!(
        outcome.pointer("/assessment/actor/ability_score"),
        Some(&json!(8))
    );
    assert_eq!(outcome, action(&mut s, "resolve", fight, "first").await);
    assert_eq!(s.world.rng_state(), rng);
    let boat = json!({"intent":"Get the passengers to safety","approach":"Cast off using the practiced ferry maneuver",
        "ability":"dex","skill":"ferrying","opponent":"guard","opposition_ability":"dex","opposition_skill":"ferrying"});
    assert_eq!(
        action(&mut s, "resolve", boat.clone(), "boat").await["outcome"],
        "success"
    );
    let mut forged = boat.clone();
    forged["training"] = json!(10);
    forged["request_id"] = json!("forged");
    let (_, err) = run_tool_collect(
        &mut s,
        "narrative_action",
        &json!({"op":"resolve","args":forged}),
    )
    .await;
    assert!(err.model.contains("invalid_narrative_action") && err.full.contains("training"));
    let (events, result) = run_tool_collect(&mut s, "roll_dice", &json!({"notation":"1d20"})).await;
    assert!(result.model.contains("wrong_ruleset") && !events.iter().any(|e| e.kind == "dice"));
    let view = s.world.player_state_export();
    assert!(view["narrative"].to_string().contains("Bruised shoulder"));
    assert_eq!(
        view.pointer("/narrative/history/0/assessment/opposition/score"),
        None
    );
    let mut restored = Session::from_payload(&s.to_payload(), client(), factory()).unwrap();
    assert_eq!(restored.world.ruleset(), Ruleset::Narrative);
    assert_eq!(
        view["narrative"],
        restored.world.player_state_export()["narrative"]
    );
    restored.world.creatures.get_mut("guard").unwrap().place_id = "elsewhere".into();
    assert!(restored
        .world
        .narrative_action("resolve", "after", &boat, 2)
        .unwrap_err()
        .contains("absent"));
    assert_eq!(restored.world.rng_state(), rng);
}

#[test]
fn generated_npc_fact_accepts_skill_targets_and_saves_the_canonical_key() {
    let mut session = session();
    let state = session.world.narrative.as_mut().unwrap();
    state
        .add_npc(
            "guide",
            &json!({"name":"Guide","facts":[{
                "key":"steady_hands","text":"Sure grip","readers":["public"],
                "edge":1,"applies_to_skills":["climbing"]
            }]}),
        )
        .unwrap();
    let saved = session.to_payload();
    let fact = &saved["world"]["narrative"]["facts"]["guide/steady_hands"];
    assert_eq!(fact["applies_to"], json!(["climbing"]));
    assert!(fact.get("applies_to_skills").is_none());
}

#[test]
fn scoped_facts_and_conditions_change_a_repeatable_exchange_and_hide_private_sources() {
    let mut s = session();
    let w = &mut s.world;
    let c = json!({"intent":"Pick out a landmark","approach":"Watch the bank","ability":"wis",
        "difficulty":"tricky","obstacle":"Mist obscures the bank"});
    let first = w.narrative_action("resolve", "watch", &c, 1).unwrap();
    assert_eq!(first["outcome"], "setback");
    for (id, key, n, readers) in [
        ("reed", "high_ground", 2, json!(["public"])),
        ("mist", "curse", -1, json!([])),
    ] {
        w.narrative_action("record_fact",id,&json!({"reason":"Changed footing and visibility","fact":{
            "subject":"scene","key":key,"text":key,"applies_to":["wis"],"edge":n,"readers":readers}}),1).unwrap();
    }
    let next = w.narrative_action("resolve", "watch-again", &c, 2).unwrap();
    assert_eq!(next["outcome"], "stalemate");
    let view = w.player_state_export()["narrative"].clone();
    assert!(!view.to_string().contains("curse"));
    assert!(view["history"][1]
        .pointer("/assessment/actor/score")
        .is_none());
    w.narrative_action(
        "close_fact",
        "clear",
        &json!({"subject":"scene","key":"curse","reason":"The mist lifts"}),
        2,
    )
    .unwrap();
    assert_eq!(
        w.narrative_action("resolve", "third", &c, 3).unwrap()["outcome"],
        "partial"
    );
}

#[test]
fn narrative_school_advances_on_repeated_checks_and_synonyms_share_a_technique() {
    let mut s = session();
    let w = &mut s.world;
    let c = json!({"intent":"Cross against the current","approach":"Use ferrying expertise","skill":"ferrying","ability":"dex","obstacle":"Turbulent river","difficulty":"demanding"});
    for i in 0..3 {
        w.narrative_action("resolve", &format!("attempt{i}"), &c, 1)
            .unwrap();
    }
    assert_eq!(
        w.narrative_character_export()["skill_progress"]["ferrying"]["practice_turns"],
        1
    );
    for turn in 2..=3 {
        let result = w
            .narrative_action("resolve", &format!("advance{turn}"), &c, turn)
            .unwrap();
        assert_eq!(result["assessment"]["actor"]["training"], 6);
        assert_eq!(result.get("skill_gain").is_some(), turn == 3);
    }
    for name in ["Eddy turn", "Water hook"] {
        w.narrative_action(
            "learn_technique",
            name,
            &json!({"reason":"Learned a maneuver",
            "technique":{"name":name,"school":"ferrying","effect":"Cross a waterfall upstream","unique":true}}),
            6,
        )
        .unwrap();
    }
    let hero = w.narrative_character_export();
    assert_eq!(hero["techniques"].as_array().unwrap().len(), 1);
    assert_eq!(hero["techniques"][0]["aliases"][0], "Water hook");
    assert_eq!(hero["skills"]["ferrying"], 7);
    assert_eq!(hero["skill_progress"]["ferrying"]["last_gain"]["turn"], 3);
    assert!(hero["specialties"].get("ferrying").is_none());
    assert!(hero.get("hp").is_none() && hero.get("aspects").is_none());
}

#[test]
fn flight_and_location_changes_use_current_facts_and_recovery() {
    let mut s = session();
    let w = &mut s.world;
    let location = w.encounter_place_id().to_owned();
    let route = w.world_canon.exits_from(&location)[0].transition_id.clone();
    for (id, subject, key, text) in [
        (
            "passage",
            route.as_str(),
            "route.flight",
            "Only air connects the ledges",
        ),
        ("ritual", "player", "nature", "Demon"),
        (
            "wings",
            "player",
            "ability.flight.wings",
            "Wings grew in the ritual",
        ),
        ("biome", "scene", "biome", "Cursed marsh"),
    ] {
        w.narrative_action(
            "record_fact",
            id,
            &json!({"reason":"Changed in the scene","fact":{
            "subject":subject,"key":key,"text":text,"readers":["public"]}}),
            1,
        )
        .unwrap();
    }
    assert_eq!(w.flight_access(&route, None).unwrap().unwrap().0, "wings");
    let old = w.narrative_character_export()["current_appearance"].clone();
    assert!(old.as_str().unwrap_or("").is_empty());
    w.narrative_action("record_fact","wet-wings",&json!({"reason":"Soaked wings",
        "fact":{"subject":"player","key":"restriction.flight.wings","text":"Waterlogged","readers":["public"]}}),1).unwrap();
    assert!(w.flight_access(&route, None).is_err());
    let fatigue = json!({"reason":"Held the fire curtain against a storm",
        "fact":{"subject":"player","key":"magic_fatigue","text":"Cannot maintain precise flame","applies_to":["fire"],"edge":-2,"readers":["player"]}});
    assert!(w
        .narrative_action("record_fact", "price", &fatigue, 1)
        .is_err());
    let mut with_recovery = fatigue;
    with_recovery["fact"]["recovery"] = json!("Rest quietly by the hearth");
    w.narrative_action("record_fact", "price", &with_recovery, 1)
        .unwrap();
    assert_eq!(
        w.player_state_export()
            .pointer("/scene/narrative_environment/biome"),
        Some(&json!("Cursed marsh"))
    );
    w.narrative_action(
        "close_fact",
        "rest",
        &json!({"subject":"player","key":"magic_fatigue","reason":"Rested at the hearth"}),
        2,
    )
    .unwrap();
    assert!(!w
        .narrative_character_export()
        .to_string()
        .contains("magic_fatigue"));
}

#[test]
fn opening_alias_is_place_bound_and_hidden_actor_never_appears_in_player_audit() {
    let mut s = session();
    let w = &mut s.world;
    let home = w.encounter_place_id().to_string();
    w.activate_narrative(&json!({"player_character":{"name":"Seeker"},"narrative":{"facts":[{
        "subject":"scene","key":"cloud","text":"Cloud shadow","readers":["public"],"applies_to":["dex"],"edge":-1
    }]}})).unwrap();
    let secret = "Unseen watcher behind the reeds";
    w.creatures.get_mut("guard").unwrap().visible = false;
    let args = json!({"intent":secret,"approach":secret,"ability":"dex","opponent":"guard","opposition_ability":"dex"});
    let result = w
        .narrative_action("resolve", "private_sentry", &args, 1)
        .unwrap();
    assert_eq!(result["assessment"]["actor"]["score"], -1);
    let public = w.player_state_export()["narrative"].clone();
    assert!(public["history"].as_array().unwrap().is_empty());
    assert!(!public.to_string().contains(secret));
    assert_eq!(public["facts"][0]["subject"], home);
    w.world_canon.player_place_id = "other_bank".into();
    let with_stakes = json!({"intent":"Watch the bank","approach":"Stand still","ability":"dex",
        "difficulty":"routine","obstacle":"Fog","stakes":{"partial":[{"subject":"scene","key":"wet","text":"Wet bank","readers":["public"]}]}});
    let next = w
        .narrative_action("resolve", "look", &with_stakes, 2)
        .unwrap();
    assert_eq!(next["assessment"]["actor"]["score"], 0);
    assert_eq!(next["consequences"][0]["subject"], "other_bank");
    let public = w.player_state_export()["narrative"].clone();
    assert!(!public["facts"].to_string().contains("Cloud shadow"));
    assert!(public["facts"].to_string().contains("Wet bank"));
}

#[test]
fn encounter_capability_checks_use_the_template_and_live_instance_restrictions() {
    let mut s = session();
    let w = &mut s.world;
    let dragon = starter_pack()
        .creatures
        .into_iter()
        .find(|c| c.id == "dragon")
        .unwrap();
    let place = w.encounter_place_id().to_owned();
    w.creatures.insert(
        "ember".into(),
        CreatureInstance::from_template("ember", "Ember", &place, Arc::new(dragon), true).unwrap(),
    );
    let inspection = w
        .narrative_action("inspect", "", &json!({"subject":"ember"}), 1)
        .unwrap();
    assert_eq!(inspection["size"], "huge");
    assert!(w.encounter_context().contains(r#""size":"huge""#));
    let flight = json!({"actor":"ember","intent":"Cross the ravine","approach":"Use the updraft",
        "requires":"ability.flight.wings","ability":"dex","skill":"flight","difficulty":"demanding","obstacle":"Crosswind"});
    assert_eq!(
        w.narrative_action("resolve", "soar", &flight, 1).unwrap()["outcome"],
        "success"
    );
    w.narrative_action("record_fact","low_arch",&json!({"reason":"Ember landed beneath the low bridge",
        "fact":{"subject":"ember","key":"restriction.flight.wings","text":"The huge wings cannot open between the pillars",
        "recovery":"Move clear of the arch","readers":["public"]}}),2).unwrap();
    assert!(w
        .narrative_action("resolve", "grounded", &flight, 2)
        .unwrap_err()
        .contains("capability"));
    let mut impossible = flight;
    impossible["actor"] = json!("guard");
    assert!(w
        .narrative_action("resolve", "orc-fly", &impossible, 2)
        .is_err());
}

#[test]
fn decisive_opposed_results_can_remove_a_participant_and_reject_post_hoc_victory() {
    let mut s = session();
    let w = &mut s.world;
    let harm = json!({"subject":"player","key":"taken_out","text":"Pinned and unable to continue","readers":["player"]});
    assert!(w
        .narrative_action(
            "record_fact",
            "arbitrary",
            &json!({"fact":harm,"reason":"GM chose a winner"}),
            1
        )
        .is_err());
    let mut exchange = json!({"intent":"Dislodge the sentry","approach":"Lean into the shield","ability":"str",
        "opponent":"guard","opposition_ability":"str","opposition_skill":"shield","stakes":{"stalemate":[harm.clone()]}});
    assert!(w
        .narrative_action("resolve", "wrong-branch", &exchange, 1)
        .is_err());
    exchange["stakes"] = json!({"failure":[harm]});
    let result = w
        .narrative_action("resolve", "pinned", &exchange, 1)
        .unwrap();
    assert_eq!(result["outcome"], "failure");
    assert!(w.narrative.as_ref().unwrap().is_taken_out("player"));
    assert!(w
        .narrative_action("resolve", "retry-pinned", &exchange, 2)
        .is_err());
}
