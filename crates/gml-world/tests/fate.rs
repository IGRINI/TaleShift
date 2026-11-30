use gml_world::{fate::FateState, MersenneTwister};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn rng() -> MersenneTwister {
    MersenneTwister::from_u128_seed(3)
}

#[test]
fn explicitly_scoped_personal_facts_and_aspects_remain_private_at_launch_and_export() {
    let seed = json!({
        "player_character":{"name":"Marta","aspects":["Ferry pilot",
            {"name":"Missing twin","readers":["gm","npc:doctor"]},{"name":"Unseen oath","readers":[]},
            {"name":"Harbor badge","readers":["public"]}],
            "personal_facts":[{"key":"origin","text":"Mirror-born","readers":["gm","npc:doctor"],"aspect":"Mirror soul"},
                {"key":"night","text":"Night vision"},{"key":"private","text":"Casket key","readers":[]},
                {"key":"known","text":"City license","readers":["public"]}]},
        "npcs":{"doctor":{"name":"Doctor"},"porter":{"name":"Porter"}}
    });
    let state = FateState::from_seed(&seed).unwrap();
    let loaded = FateState::from_payload(serde_json::to_value(&state).unwrap()).unwrap();
    for current in [&state, &loaded] {
        let player = current.player_view().to_string();
        let gm = current.gm_view().to_string();
        let doctor = current.npc_view("doctor").to_string();
        let porter = current.npc_view("porter").to_string();
        assert!(player.contains("Ferry pilot") && player.contains("Night vision"));
        for hidden in [
            "Missing twin",
            "Mirror-born",
            "Mirror soul",
            "Unseen oath",
            "Casket key",
        ] {
            assert!(gm.contains(hidden));
            assert!(!player.contains(hidden));
            assert!(!porter.contains(hidden));
            assert!(!current.character_package().to_string().contains(hidden));
        }
        for known in [
            "Missing twin",
            "Mirror-born",
            "Mirror soul",
            "Harbor badge",
            "City license",
        ] {
            assert!(doctor.contains(known), "{known}");
        }
        assert!(!doctor.contains("Casket key"));
    }
    let moved = FateState::from_seed(
        &json!({"player_character":loaded.character_package(),"npcs":{"porter":{"name":"Porter"}}}),
    )
    .unwrap();
    let porter = moved.npc_view("porter").to_string();
    assert!(porter.contains("Harbor badge") && porter.contains("City license"));
    assert!(!porter.contains("Mirror-born") && !porter.contains("Night vision"));
}

#[test]
fn all_eighty_one_four_die_results_use_the_condensed_ladder() {
    let template = FateState::default();
    let mut faces = BTreeSet::new();
    let mut frequencies = [0; 9];
    for seed in 0..8000 {
        let mut rng = MersenneTwister::from_u128_seed(seed);
        let mut s = template.clone();
        let open=s.gm_act("open",&json!({"request_id":"r","action":"overcome","actor":"player","skill":"Athletics","difficulty":4,"intent":"reach the ferry"}),&mut rng).unwrap();
        let dice: Vec<i64> = serde_json::from_value(open["dice"].clone()).unwrap();
        if !faces.insert(dice.clone()) {
            continue;
        }
        assert_eq!(dice.len(), 4);
        assert!(dice.iter().all(|n| (-1..=1).contains(n)));
        let sum: i64 = dice.iter().sum();
        frequencies[(sum + 4) as usize] += 1;
        let result = s
            .player_act(
                "conclude",
                &json!({"request_id":"done","check_id":"r"}),
                &mut rng,
            )
            .unwrap();
        let expected = match sum {
            i64::MIN..=-1 => "failure",
            0 => "tie",
            1..=2 => "success",
            _ => "success_with_style",
        };
        assert_eq!(result["outcome"], expected);
        assert_eq!(result["shifts"], sum);
        if faces.len() == 81 {
            break;
        }
    }
    assert_eq!(frequencies, [1, 4, 10, 16, 19, 16, 10, 4, 1]);
}

#[test]
fn challenge_resolves_each_distinct_step_and_contest_awards_one_side() {
    let mut s = FateState::default();
    let mut rng = rng();
    s.gm_act("start_task",&json!({"request_id":"cross","kind":"challenge","goal":"rescue a scout","steps":["roof","river"],"readers":["player"]}),&mut rng).unwrap();
    for step in ["roof", "river"] {
        s.gm_act("open",&json!({"request_id":step,"task_id":"cross","step":step,"action":"overcome","difficulty":-4,"skill":"Athletics","intent":"reach scout"}),&mut rng).unwrap();
        s.player_act(
            "conclude",
            &json!({"request_id":format!("finish-{step}"),"check_id":step}),
            &mut rng,
        )
        .unwrap();
    }
    assert_eq!(s.gm_view()["tasks"][0]["finished"], true);
    s.add_npc("scout", &json!({"name":"Scout"})).unwrap();
    s.gm_act("start_task",&json!({"request_id":"race","kind":"contest","goal":"catch the boat","sides":["couriers","scouts"],"target":1,"readers":["public"]}),&mut rng).unwrap();
    s.gm_act("open",&json!({"request_id":"sprint","task_id":"race","step":"couriers","opposing_side":"scouts","opponent":"scout","opposition_skill":"Athletics","skill":"Athletics","intent":"outpace scout","action":"overcome"}),&mut rng).unwrap();
    s.gm_act(
        "pass",
        &json!({"request_id":"gm","check_id":"sprint"}),
        &mut rng,
    )
    .unwrap();
    s.player_act(
        "conclude",
        &json!({"request_id":"race-result","check_id":"sprint"}),
        &mut rng,
    )
    .unwrap();
    let task = s.gm_view()["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "race")
        .unwrap()
        .clone();
    assert_eq!(task["finished"], true);
    assert_eq!(task["winner"], "couriers");
}

#[test]
fn rejected_ritual_leaves_no_facts_and_personal_gift_round_trips() {
    let mut state = FateState::default();
    let mut rng = rng();
    let wrong = json!({"request_id":"ritual","reason":"agreed at the chapel","changes":[
        {"op":"record_fact","id":"gift","subject":"player","key":"nature","text":"vampire","aspect":"Hunger in the dark","readers":["player"]},
        {"op":"observe","fact_id":"gift","who":"stranger","text":"saw the rite","source":"witnessed"}
    ]});
    let before = state.clone();
    assert!(state.gm_act("record_fiction", &wrong, &mut rng).is_err());
    assert_eq!(before, state);
    state
        .add_npc("stranger", &json!({"name":"Doctor"}))
        .unwrap();
    state.gm_act("record_fiction", &wrong, &mut rng).unwrap();
    let exported = state.character_package();
    assert!(!exported.to_string().contains("Doctor"));
    let new_campaign = FateState::from_seed(&json!({"player_character":exported})).unwrap();
    assert_eq!(new_campaign.player_view()["facts"][0]["text"], "vampire");
    assert!(!new_campaign.gm_view().to_string().contains("saw the rite"));
}

#[test]
fn breakthrough_only_raises_supported_skills_and_never_awards_on_reload() {
    let mut s = FateState::default();
    let mut rng = rng();
    let close = json!({"request_id":"arc.1","scene":1,"session":1,"breakthrough":true,"reason":"The courier returns"});
    s.gm_act("end_session", &close, &mut rng).unwrap();
    assert_eq!(s.player_view()["player_character"]["banked_skills"], 1);
    let attempt =
        json!({"request_id":"upgrade","id":"arc.1","choice":"skip","improve":["Athletics"]});
    let old = s.clone();
    assert!(s.player_act("advance", &attempt, &mut rng).is_err());
    assert_eq!(old, s);
    let valid = json!({"request_id":"upgrade","id":"arc.1","choice":"skip","improve":["Will"]});
    s.player_act("advance", &valid, &mut rng).unwrap();
    s.player_act("advance", &valid, &mut rng).unwrap();
    assert_eq!(s.player_view()["player_character"]["skills"]["Will"], 1);
    assert_eq!(s.player_view()["player_character"]["banked_skills"], 0);
    assert!(s.player_view()["advancement"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn only_offered_costs_can_be_selected() {
    let mut state = FateState::default();
    let mut rng = rng();
    let open = json!({"request_id":"gate","action":"overcome","actor":"player","skill":"Athletics","difficulty":12,"intent":"hold the gate","major_cost":"trembling hands"});
    state.gm_act("open", &open, &mut rng).unwrap();
    let fake =
        json!({"request_id":"accept","check_id":"gate","choice":"cost","price":"a minor delay"});
    assert!(state.player_act("conclude", &fake, &mut rng).is_err());
    let agreed = json!({"request_id":"accept","check_id":"gate","choice":"cost"});
    assert_eq!(
        state.player_act("conclude", &agreed, &mut rng).unwrap()["price"],
        "trembling hands"
    );
    let fatigue = json!({"request_id":"tremor","key":"magic_fatigue","subject":"player","text":"Trembling","basis":"accepted_cost","cost_event":"accept","limits":"fine drawing","recovery":"rest","readers":["player"]});
    state.gm_act("record_fact", &fatigue, &mut rng).unwrap();
}

#[test]
fn a_countdown_requires_distinct_matching_world_events_and_preserves_a_hidden_source() {
    let mut s = FateState::default();
    let mut rng = rng();
    s.gm_act("start_task",&json!({"request_id":"blight","kind":"countdown","goal":"The aquifer is fouled","target":2,"trigger":"drought",
      "on_finish":{"id":"earth","subject":"village","key":"biome","text":"cursed"}}),&mut rng).unwrap();
    assert!(s.player_view()["tasks"].as_array().unwrap().is_empty());
    s.gm_act(
        "record_event",
        &json!({"request_id":"dry1","kind":"drought","subject":"village","text":"First drought"}),
        &mut rng,
    )
    .unwrap();
    let one = json!({"request_id":"tick1","task_id":"blight","source_event":"dry1"});
    s.gm_act("tick_countdown", &one, &mut rng).unwrap();
    assert_eq!(
        s.gm_act(
            "tick_countdown",
            &json!({"request_id":"duplicate","task_id":"blight","source_event":"dry1"}),
            &mut rng
        )
        .unwrap()["count"],
        1
    );
    let mut branch = s.clone();
    branch.gm_act("record_event",&json!({"request_id":"neighbor","subject":"other_village","kind":"drought","text":"Other aquifer"}),&mut rng).unwrap();
    assert_eq!(branch.gm_view()["tasks"][0]["count"], 1);
    s.gm_act(
        "record_event",
        &json!({"request_id":"dry2","kind":"drought","subject":"village","text":"Second drought"}),
        &mut rng,
    )
    .unwrap();
    s.gm_act(
        "tick_countdown",
        &json!({"request_id":"tick2","task_id":"blight","source_event":"dry2"}),
        &mut rng,
    )
    .unwrap();
    assert_eq!(s.gm_view()["facts"][0]["text"], "cursed");
    assert!(s.player_view()["facts"].as_array().unwrap().is_empty());
}

#[test]
fn simultaneous_mild_consequences_belong_to_individual_targets() {
    let mut s = FateState::default();
    let mut rng = rng();
    s.add_npc("mage",&json!({"name":"Mage","skills":{"Shoot":8},"stunts":[{"name":"Wave","action":"attack","skill":"Shoot","condition":"in front of flame","zone_attack":true}]})).unwrap();
    s.add_npc("second", &json!({"name":"Scout"})).unwrap();
    s.gm_act("begin_conflict",&json!({"request_id":"start","first":"mage","goal":"control the roof","participants":[{"id":"mage","side":"enemy","zone":"street"},{"id":"player","side":"hero","zone":"roof"},{"id":"second","side":"hero","zone":"roof"}]}),&mut rng).unwrap();
    s.gm_act("open_zone",&json!({"request_id":"wave","actor":"mage","zone":"roof","intent":"scorch roof","stunt":"Wave","skill":"Shoot","stunt_reason":"burning lamp"}),&mut rng).unwrap();
    let mut conceded = s.clone();
    conceded
        .gm_act(
            "concede",
            &json!({"request_id":"exit","actor":"second","terms":"surrender"}),
            &mut rng,
        )
        .unwrap();
    assert_eq!(conceded.gm_view()["pending"], Value::Null);
    s.player_act(
        "roll",
        &json!({"request_id":"roll","check_id":"wave"}),
        &mut rng,
    )
    .unwrap();
    for (i, id) in ["player", "second"].iter().enumerate() {
        let args = json!({"request_id":format!("finish{i}"),"check_id":"wave","choice":"default"});
        let result = if i == 0 {
            assert_eq!(
                s.player_act("conclude", &args, &mut rng).unwrap()["stage"],
                "gm_response"
            );
            s.gm_act(
                "conclude",
                &json!({"check_id":"wave","request_id":"choose_attack"}),
                &mut rng,
            )
        } else {
            s.gm_act("conclude", &args, &mut rng)
        }
        .unwrap();
        let hit = result["hit"].as_i64().unwrap();
        assert!(hit > 0);
        let mut consequences = vec![json!({"severity":"mild","name":format!("Scorched {id}")})];
        if hit > 2 {
            consequences.push(json!({"severity":"severe","name":"Flaming coat"}));
        }
        if hit > 8 {
            consequences.push(json!({"severity":"moderate","name":"Bad burns"}));
        }
        let args = json!({"request_id":format!("absorb{i}"),"check_id":"wave","stress":0,"consequences":consequences});
        if i == 0 {
            s.player_act("absorb", &args, &mut rng)
        } else {
            s.gm_act("absorb", &args, &mut rng)
        }
        .unwrap();
    }
    let view = s.gm_view();
    assert_ne!(
        view["player_character"]["consequences"]["mild"]["aspect_id"],
        view["npcs"]["second"]["consequences"]["mild"]["aspect_id"]
    );
}

#[test]
fn npc_attack_style_and_responses_remain_with_the_right_party() {
    let mut s = FateState::default();
    let mut rng = rng();
    s.add_npc(
        "captain",
        &json!({"name":"Captain","aspects":["On my own tower"],"skills":{"Shoot":8}}),
    )
    .unwrap();
    s.gm_act("begin_conflict",&json!({"request_id":"duel","participants":["captain","player"],"goal":"capture the bridge"}),&mut rng).unwrap();
    s.gm_act("open",&json!({"request_id":"shot","actor":"captain","action":"attack","opponent":"player","skill":"Shoot","intent":"take out courier"}),&mut rng).unwrap();
    s.player_act(
        "roll",
        &json!({"request_id":"roll","check_id":"shot"}),
        &mut rng,
    )
    .unwrap();
    assert!(s
        .player_act(
            "conclude",
            &json!({"request_id":"fake","check_id":"shot","choice":"reduce_hit"}),
            &mut rng
        )
        .is_err());
    s.player_act(
        "pass",
        &json!({"request_id":"p1","check_id":"shot"}),
        &mut rng,
    )
    .unwrap();
    assert!(!s.awaiting_player());
    s.gm_act("invoke",&json!({"request_id":"counter","check_id":"shot","actor":"captain","aspect_id":"captain.aspect.0"}),&mut rng).unwrap();
    assert!(s.awaiting_player());
    assert!(s
        .gm_act(
            "conclude",
            &json!({"request_id":"skip","check_id":"shot","choice":"reduce_hit"}),
            &mut rng
        )
        .is_err());
    s.player_act(
        "pass",
        &json!({"request_id":"p2","check_id":"shot"}),
        &mut rng,
    )
    .unwrap();
    let result = s
        .gm_act(
            "conclude",
            &json!({"request_id":"gm_choice","check_id":"shot","choice":"reduce_hit"}),
            &mut rng,
        )
        .unwrap();
    assert_eq!(result["outcome"], "success_with_style");
    assert_eq!(
        result["hit"].as_i64().unwrap(),
        result["shifts"].as_i64().unwrap() - 1
    );
    assert!(s.awaiting_player());
}

#[test]
fn closed_and_retried_checks_keep_the_original_roll_and_cost() {
    let mut state = FateState::default();
    let mut rng = rng();
    let open = json!({"request_id":"roll","action":"overcome","actor":"player","skill":"Athletics","difficulty":-4,"intent":"reach the ferry"});
    let first = state.gm_act("open", &open, &mut rng).unwrap();
    let after = rng.getstate();
    let mut restored: FateState =
        serde_json::from_value(serde_json::to_value(state).unwrap()).unwrap();
    assert_eq!(first, restored.gm_act("open", &open, &mut rng).unwrap());
    assert_eq!(after, rng.getstate());
    let pay =
        json!({"check_id":"roll","request_id":"spend","aspect_id":"player.aspect.0","mode":"add"});
    assert!(restored.gm_act("invoke", &pay, &mut rng).is_err());
    let modified = restored.player_act("invoke", &pay, &mut rng).unwrap();
    assert_eq!(
        modified["total"].as_i64().unwrap(),
        first["total"].as_i64().unwrap() + 2
    );
    assert_eq!(
        modified,
        restored.player_act("invoke", &pay, &mut rng).unwrap()
    );
    assert_eq!(restored.player_view()["player_character"]["points"], 2);
    let finish = json!({"check_id":"roll","request_id":"finish"});
    assert!(restored.gm_act("conclude", &finish, &mut rng).is_err());
    assert_eq!(
        restored.player_act("conclude", &finish, &mut rng).unwrap()["outcome"],
        "success_with_style"
    );
    assert_eq!(after, rng.getstate());
}

#[test]
fn accepted_compel_is_an_immediate_player_decision() {
    let mut state = FateState::default();
    let mut rng = rng();
    state
        .gm_act(
            "compel",
            &json!({"request_id":"gift","aspect_id":"player.aspect.1","reason":"missed ferry"}),
            &mut rng,
        )
        .unwrap();
    let args = json!({"request_id":"choice","id":"gift","answer":"accept"});
    assert!(state.gm_act("answer_compel", &args, &mut rng).is_err());
    state.player_act("answer_compel", &args, &mut rng).unwrap();
    assert_eq!(state.player_view()["player_character"]["points"], 4);
    state
        .gm_act(
            "end_session",
            &json!({"request_id":"chapter","reason":"homecoming","scene":1,"session":1}),
            &mut rng,
        )
        .unwrap();
    assert_eq!(state.player_view()["player_character"]["points"], 4);
}

#[test]
fn fatigue_facts_end_on_fictional_recovery_and_witnesses_see_their_own_words() {
    let mut state = FateState::default();
    let mut rng = rng();
    state
        .add_npc("ferryman", &json!({"name":"Ferryman","minor":true}))
        .unwrap();
    let args = json!({"request_id":"tremor","key":"magic_fatigue","subject":"player","text":"Trembling after holding the fire","recovery":"quiet rest","limits":"precision only","basis":"established","readers":["player"]});
    state.gm_act("record_fact", &args, &mut rng).unwrap();
    assert!(state.npc_view("ferryman")["facts"]
        .as_array()
        .unwrap()
        .is_empty());
    state.gm_act("observe",&json!({"request_id":"eyes","fact_id":"tremor","who":"ferryman","text":"Her hands shake","source":"witnessed","key":"appearance"}),&mut rng).unwrap();
    let heard = state.npc_view("ferryman")["observations"].clone();
    assert_eq!(heard[0]["text"], "Her hands shake");
    assert!(!heard.to_string().contains("precision only"));
    state
        .gm_act(
            "end_scene",
            &json!({"request_id":"s","scene":1,"reason":"chased through the gate"}),
            &mut rng,
        )
        .unwrap();
    assert_eq!(state.player_view()["facts"].as_array().unwrap().len(), 1);
    state
        .gm_act(
            "close_fact",
            &json!({"request_id":"rest","fact_id":"tremor","reason":"quiet rest by the stove"}),
            &mut rng,
        )
        .unwrap();
    assert!(state.player_view()["facts"].as_array().unwrap().is_empty());
    assert_eq!(
        state
            .visible_facts("player", "player", 2)
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn genuine_aliases_merge_but_the_wall_is_a_distinct_technique() {
    let mut s = FateState::default();
    let mut rng = rng();
    let mut spell = json!({"request_id":"embers","id":"arrow","school":"ash","name":"Flame arrow","skill":"Shoot","action":"attack","effect":"single hit","targets":"one"});
    s.gm_act("learn_technique", &spell, &mut rng).unwrap();
    spell["request_id"] = json!("rename");
    spell["id"] = json!("new_idea");
    spell["name"] = json!("Crimson rose");
    assert_eq!(
        s.gm_act("learn_technique", &spell, &mut rng).unwrap()["technique_id"],
        "arrow"
    );
    spell["request_id"] = json!("wall");
    spell["id"] = json!("wall");
    spell["name"] = json!("Wall");
    spell["effect"] = json!("flaming curtain");
    spell["action"] = json!("create_advantage");
    s.gm_act("learn_technique", &spell, &mut rng).unwrap();
    let other = FateState::from_seed(&json!({"player_character":s.character_package()})).unwrap();
    assert_eq!(
        other.player_view()["techniques"],
        s.player_view()["techniques"]
    );
}

#[test]
fn concession_is_available_before_roll_but_not_after_and_awards_once() {
    let mut state = FateState::default();
    let mut rng = rng();
    state
        .add_npc("rival", &json!({"name":"Captain","skills":{"Shoot":4}}))
        .unwrap();
    let create =
        json!({"request_id":"c","participants":["rival","player"],"goal":"capture the bridge"});
    state.gm_act("begin_conflict", &create, &mut rng).unwrap();
    let attack = json!({"request_id":"attack","actor":"rival","opponent":"player","action":"attack","skill":"Shoot","intent":"disable the courier"});
    assert_eq!(
        state.gm_act("open", &attack, &mut rng).unwrap()["stage"],
        "before_roll"
    );
    let mut branch = state.clone();
    let concession = json!({"request_id":"give","terms":"the bridge is yours"});
    assert!(branch.gm_act("concede", &concession, &mut rng).is_err());
    branch.player_act("concede", &concession, &mut rng).unwrap();
    assert_eq!(branch.player_view()["player_character"]["points"], 4);
    state
        .player_act(
            "roll",
            &json!({"request_id":"dice","check_id":"attack"}),
            &mut rng,
        )
        .unwrap();
    assert!(state.player_act("concede", &concession, &mut rng).is_err());
}

#[test]
fn area_attack_keeps_all_defenders_including_allies_and_reuses_the_attack_roll() {
    let mut s = FateState::default();
    let mut rng = rng();
    let mut sheet = s.character_package();
    sheet["stunts"] = json!([{"name":"High flame","action":"attack","skill":"Shoot","condition":"Open flames","zone_attack":true}]);
    s = FateState::from_seed(
        &json!({"player":sheet,"npcs":{"guard":{"name":"Guard"},"ally":{"name":"Ally"}}}),
    )
    .unwrap();
    s.gm_act("begin_conflict",&json!({"request_id":"battle","participants":[{"id":"player","side":"heroes","zone":"roof"},{"id":"guard","side":"guards","zone":"yard"},{"id":"ally","side":"heroes","zone":"yard"}],"goal":"escape"}),&mut rng).unwrap();
    let mut a = json!({"request_id":"flame","actor":"player","skill":"Shoot","zone":"yard","intent":"scorch yard","stunt":"High flame","stunt_reason":"burning lamp","targets":["guard"]});
    assert!(s.gm_act("open_zone", &a, &mut rng).is_err());
    a["targets"] = json!(["guard", "ally"]);
    s.gm_act("open_zone", &a, &mut rng).unwrap();
    let rolled = s
        .player_act(
            "roll",
            &json!({"check_id":"flame","request_id":"dice"}),
            &mut rng,
        )
        .unwrap();
    let attack = rolled["total"].clone();
    for (n, target) in ["guard", "ally"].iter().enumerate() {
        let current = s.player_view()["pending"].clone();
        assert_eq!(current["opponent"], *target);
        assert_eq!(current["total"], attack);
        let result = s
            .gm_act(
                "pass",
                &json!({"check_id":"flame","request_id":format!("gm_pass{n}")}),
                &mut rng,
            )
            .unwrap();
        assert_eq!(result["stage"], "rolled");
        let result = s
            .player_act(
                "conclude",
                &json!({"check_id":"flame","request_id":format!("finish{n}")}),
                &mut rng,
            )
            .unwrap();
        if result["stage"] == "harm" {
            s.gm_act(
                "absorb",
                &json!({"check_id":"flame","request_id":format!("hit{n}"),"taken_out":true}),
                &mut rng,
            )
            .unwrap();
        }
    }
    assert_eq!(s.player_view()["pending"], Value::Null);
}
