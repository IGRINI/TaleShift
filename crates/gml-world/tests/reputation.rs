use gml_world::{atlas::WorldAtlas, MemoryUnit, World};
use serde_json::{json, Value};

fn campaign() -> World {
    let mut world = World::from_seed_with_dice_seed(
        &json!({
            "npcs":[{"id":"clerk","name":"Bell"},{"id":"guest","name":"Lee"}],
            "scene":{"title":"Market","location_id":"market","present_npcs":["clerk","guest"]}
        }),
        8,
    );
    let atlas = WorldAtlas::generate(42, Default::default()).unwrap();
    let town = atlas
        .sites
        .iter()
        .find(|s| s.faction_id.is_some())
        .unwrap()
        .clone();
    world.install_atlas(atlas);
    let c = &mut world.world_canon;
    c.player_place_id.clone_from(&town.place_id);
    c.materialize_atlas_shell(&town.place_id);
    c.atlas_discovery
        .visit_site(c.atlas.as_ref().unwrap(), &town.place_id);
    world
}

fn register(world: &mut World) -> String {
    world
        .reputation_action(&json!({"op":"register","name":"Lantern Guild"}))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn deed(faction: &str, id: &str, impact: &str, public: bool) -> Value {
    json!({"op":"deed","event_id":id,"faction_id":faction,"impact":impact,"public":public,"reason":format!("Report {id}")})
}

fn offer(world: &World, id: &str) -> Value {
    json!({"id":id,"title":"Restore the lamp","description":"Fix the lantern before sunset",
        "giver":"Lantern Guild","reward_coins":{"silver":10},"difficulty":"hard",
        "destination":"Market","destination_id":world.encounter_place_id(),"objectives":["Relight it"]})
}

fn settle(world: &mut World, id: &str) {
    world.accept_quest(id).unwrap();
    world
        .update_quest(&json!({"id":id,"action":"advance","objective_index":0}))
        .unwrap();
    world
        .update_quest(&json!({"id":id,"action":"complete"}))
        .unwrap();
}

#[test]
fn guild_confidence_is_scoped_to_members_and_kept_separate_from_personal_judgment() {
    let mut w = campaign();
    let id = register(&mut w);
    let join = json!({"op":"join","npc_id":"clerk","faction_id":id});
    for _ in 0..2 {
        w.reputation_action(&join).unwrap();
    }
    w.add_memory_unit(MemoryUnit {
        memory_id: "book".into(),
        summary: "Private account".into(),
        owner_scope: format!("faction:{id}"),
        ..Default::default()
    });
    let access = |w: &World, npc: &str| {
        w.memory_rows_for_access(&w.memory_access_for_actor(npc), "", 20, false, false)
            .iter()
            .any(|e| e["memory_id"] == "book")
    };
    assert!(access(&w, "clerk") && !access(&w, "guest"));
    for i in 0..3 {
        w.reputation_action(&deed(&id, &format!("quiet_{i}"), "feat", false))
            .unwrap();
    }
    assert_eq!(w.world_canon.factions[&id].member_ids.len(), 1);
    let reports = w.npc_reputation("clerk").unwrap();
    assert_eq!(reports["your_factions"][0]["standing"], "honored");
    assert_eq!(reports["impression"], "trusted");
    assert!(reports.to_string().contains("quiet_2"));
    assert!(w.npc_reputation("guest").is_none());
    assert_eq!(w.local_standing().unwrap()["fame"], 0);
    assert!(!w.player_reputation().unwrap().to_string().contains("clerk"));
    w.world_canon
        .actors
        .get_mut("clerk")
        .unwrap()
        .attitude_to_player = -70;
    assert_eq!(w.npc_reputation("clerk").unwrap()["impression"], "hostile");
    assert_eq!(w.world_canon.actors["clerk"].attitude_to_player, -70);
    w.reputation_action(&json!({"op":"leave","npc_id":"clerk","faction_id":id}))
        .unwrap();
    assert!(!access(&w, "clerk"));
    assert!(w.npc_reputation("clerk").is_none());
}

#[test]
fn local_notoriety_can_disagree_with_a_guild_and_stops_at_the_border() {
    let mut w = campaign();
    let id = register(&mut w);
    w.reputation_action(&deed(&id, "quiet", "service", false))
        .unwrap();
    for i in 0..6 {
        let mut act = deed(&id, &format!("job_{i}"), "feat", true);
        act["local_reaction"] = json!("opposite");
        let applied = w.reputation_action(&act).unwrap();
        assert_eq!(w.reputation_action(&act).unwrap(), applied);
        act["impact"] = json!("offense");
        assert!(w.reputation_action(&act).is_err());
    }
    assert_eq!(w.world_canon.factions[&id].attitude_to_player, 100);
    let government = w.local_standing().unwrap();
    assert_eq!(government["standing"], -60);
    assert_eq!(government["tier"], "hunted");
    assert_eq!(government["fame"], 100);
    let guest = w.npc_reputation("guest").unwrap().to_string();
    assert!(
        guest.contains("job_5") && !guest.contains("quiet") && !guest.contains("Lantern Guild")
    );
    let c = &mut w.world_canon;
    let other = c
        .atlas
        .as_ref()
        .unwrap()
        .sites
        .iter()
        .find(|s| s.faction_id.is_some() && json!(s.faction_id) != government["id"])
        .unwrap();
    c.player_place_id.clone_from(&other.place_id);
    assert_eq!(w.local_standing().unwrap()["fame"], 0);
    assert!(w.npc_reputation("guest").is_none());
    let mut act = deed(&id, "debatable", "service", true);
    act["local_reaction"] = json!("mixed");
    w.reputation_action(&act).unwrap();
    assert_eq!(w.local_standing().unwrap()["standing"], 0);
    assert_eq!(w.local_standing().unwrap()["fame"], 10);
}

#[test]
fn new_terms_reflect_standing_but_cannot_reprice_old_work_or_replay_rewards() {
    let mut w = campaign();
    let id = register(&mut w);
    let old = offer(&w, "old");
    let promised = w.offer_quest(&old).unwrap();
    for i in 0..3 {
        w.reputation_action(&deed(&id, &format!("help_{i}"), "feat", false))
            .unwrap();
    }
    let job = offer(&w, "new");
    let issued = w.offer_quest(&job).unwrap();
    assert_eq!(issued["contract_percent"], 20);
    assert_eq!(issued["reward_coins"]["silver"], 12);
    assert_eq!(w.offer_quest(&old).unwrap(), promised);
    for i in 0..5 {
        w.reputation_action(&deed(&id, &format!("loss_{i}"), "atrocity", false))
            .unwrap();
    }
    let penalty = w.offer_quest(&offer(&w, "penalty")).unwrap();
    assert_eq!(penalty["reward_coins"]["silver"], 9);
    w.reputation_action(&deed(&id, "last", "atrocity", false))
        .unwrap();
    assert!(w.offer_quest(&offer(&w, "blocked")).is_err());
    assert_eq!(w.offer_quest(&job).unwrap(), issued);
    settle(&mut w, "new");
    assert_eq!(w.local_standing().unwrap()["standing"], 5);
    assert_eq!(w.world_canon.factions[&id].attitude_to_player, -50);
    let saved = json!(w.quests);
    let ledger = w.player_reputation();
    w.restore_quests(&saved).unwrap();
    w.update_quest(&json!({"id":"new","action":"complete"}))
        .unwrap();
    assert_eq!(json!(w.player_character.wallet)["silver"], 12);
    assert_eq!(ledger, w.player_reputation());
}

#[test]
fn private_contracts_failure_and_abandonment_have_distinct_consequences() {
    let mut w = campaign();
    let id = register(&mut w);
    let mut secret = offer(&w, "secret");
    secret["discreet"] = json!(true);
    w.offer_quest(&secret).unwrap();
    settle(&mut w, "secret");
    assert_eq!(w.local_standing().unwrap()["fame"], 0);
    w.offer_quest(&offer(&w, "skip")).unwrap();
    w.abandon_quest("skip").unwrap();
    assert_eq!(w.world_canon.factions[&id].attitude_to_player, 10);
    w.offer_quest(&offer(&w, "fail")).unwrap();
    w.accept_quest("fail").unwrap();
    for _ in 0..2 {
        w.update_quest(&json!({"id":"fail","action":"fail","reason":"The lamp broke"}))
            .unwrap();
    }
    assert_eq!(w.world_canon.factions[&id].attitude_to_player, 5);
    assert_eq!(w.local_standing().unwrap()["standing"], -3);
    assert_eq!(w.local_standing().unwrap()["fame"], 5);
    assert_eq!(
        w.player_reputation().unwrap()["recent"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn historical_guild_work_credits_the_destination_and_never_touches_wallet_or_secret_data() {
    let mut w = campaign();
    let c = &mut w.world_canon;
    c.world_lore
        .power_centers
        .push("Гильдия Искателей выдаёт поручения".into());
    let here = c.current_state().unwrap().id.clone();
    let other = c
        .atlas
        .as_ref()
        .unwrap()
        .sites
        .iter()
        .find(|s| s.faction_id.is_some() && s.faction_id.as_ref() != Some(&here))
        .unwrap();
    let there = other.faction_id.clone().unwrap();
    let target = other.hex();
    let wallet = w.player_character.wallet;
    let inventory = w.player_character.inventory.clone();
    assert!(!w.player_reputation().unwrap().to_string().contains(&there));
    let jobs = (0..5).map(|i|json!({
        "id":format!("contract_{i}"),"title":"Снять блокаду","description":"Доставить припасы",
        "giver":match i { 1 => "Гильдия Искателей Астры", 4 => "Капитан", _ => "Гильдия Искателей Астры, от имени ратуши" },
        "difficulty":"extreme","destination_hex":target,"destination":"Тракт", "reward":"Сапоги",
        "objectives":[{"text":"Дойти","done":i!=3}], "arrived":i!=3, "status":if i==3 {"offered"} else {"completed"}
    })).collect::<Vec<_>>();
    w.restore_quests(&json!(jobs)).unwrap();
    let view = w.player_reputation().unwrap();
    assert_eq!(view["factions"].as_array().unwrap().len(), 1);
    assert_eq!(view["factions"][0]["name"], "Гильдия Искателей");
    assert_eq!(view["factions"][0]["standing"], 45);
    assert_eq!(view["recent"][0]["state_id"], there);
    assert_eq!(view["recent"].as_array().unwrap().len(), 3);
    assert_eq!(w.local_standing().unwrap()["fame"], 0);
    w.npcs.get_mut("clerk").unwrap().role =
        "Распорядительница заданий главного отделения Гильдии Искателей в Астре".into();
    let faction = view["factions"][0]["id"].as_str().unwrap();
    w.reputation_action(&deed(faction, "secret", "atrocity", false))
        .unwrap();
    let report = w.npc_reputation("clerk").unwrap();
    assert_eq!(report["trade_news"][0]["public_record"], "trusted");
    assert_eq!(report["your_factions"], json!([]));
    assert!(!report.to_string().contains("secret"));
    assert!(w.npc_reputation("guest").is_none());
    let view = w.player_reputation().unwrap();
    w.restore_quests(&json!(jobs)).unwrap();
    assert_eq!(w.player_reputation().unwrap(), view);
    assert_eq!(w.player_character.wallet, wallet);
    assert_eq!(w.player_character.inventory, inventory);
}

#[test]
fn invalid_deeds_and_offers_have_no_side_effects_and_state_deeds_need_a_country() {
    let mut w = campaign();
    let mut job = offer(&w, "wrong");
    job["destination_id"] = json!("unknown");
    assert!(w.offer_quest(&job).is_err());
    assert!(w.world_canon.factions.is_empty());
    let id = register(&mut w);
    let before = w.world_canon.clone();
    for invalid in [
        json!({"op":"join","npc_id":"nobody","faction_id":id}),
        json!({"op":"register","name":"  "}),
        deed("unknown", "oops", "favor", false),
        deed(&id, "bad id", "favor", true),
        json!({"op":"deed","impact":"feat","event_id":"private","reason":"Unknown","public":false}),
        json!({"op":"deed","impact":"feat","event_id":"override","reason":"Here","public":true,"state_id":"fake"}),
    ] {
        assert!(w.reputation_action(&invalid).is_err(), "{invalid}");
    }
    assert_eq!(before, w.world_canon);
    let act = json!({"op":"deed","impact":"feat","event_id":"rescue","reason":"Rescued townsfolk","public":true});
    w.reputation_action(&act).unwrap();
    assert_eq!(w.local_standing().unwrap()["standing"], 20);
    w.world_canon.atlas = None;
    let mut other = act;
    other["event_id"] = json!("second");
    assert!(w.reputation_action(&other).is_err());
}
