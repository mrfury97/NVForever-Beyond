use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::{actor_values::HEALTH, combat::{HitInfo, PendingScriptedKill}, Game, GameConfig, GameData};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};

const TARGET: FormId = FormId(0x810);
const PLAYER: FormId = FormId::PLAYER_REF;

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let target = record(b"ACHR", 0, TARGET.0, &[
        sub(b"EDID", z("ProbeTarget")),
        sub(b"NAME", FormId::PLAYER_BASE.0.to_le_bytes().to_vec()),
        sub(b"DATA", vec![0; 24]),
    ]);
    let cell = record(b"CELL", 0, 0x800, &[sub(b"DATA", vec![1])]);
    let child = group(0x800u32.to_le_bytes(), 6, &group(0x800u32.to_le_bytes(), 9, &target));
    let cells = top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &[cell, child].concat())));
    let stats = [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat();
    let actor = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player")), sub(b"DATA", stats)]);
    let plugin = Plugin::parse(&[tes4(), top(b"NPC_", &actor), cells].concat(), "PreDamage.esm".into()).unwrap();
    let plugins = [plugin];
    let load = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let table = FunctionTable::load(&functions).unwrap();
    let json = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let forms = FormStore::build(&load, &schema);
    let refs = RefTable::build(&load, &schema);
    let data = GameData::build(&load, &schema, table, &json, &refs);
    let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    test(&mut g);
}

fn health(g: &mut Game<'_>, actor: FormId) -> f64 {
    fnv_game::functions::actor_value(g, actor, HEALTH).unwrap()
}

#[test]
fn scripted_and_combat_damage_observe_pre_change_health_and_use_multipliers() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreHealthDamage" (Begin Function {ref target, ref source, float delta}
float before
let before := target.GetAV Health
PrintC "%i|%i|%g|%g" target source delta before
SetFunctionValue 0.5
End)"#, Default::default()).unwrap();
        let before = health(g, PLAYER);
        assert!(before > 20.0, "the fixture must survive both damage paths");
        g.run_source("Player.DamageAV Health 10", Default::default()).unwrap();
        assert_eq!(g.console_out, [format!("00000014|00000000|-10|{before}")]);
        assert_eq!(health(g, PLAYER), before - 5.0);

        let before = health(g, PLAYER);
        let hit = g.hit(PLAYER, 8.0, HitInfo { attacker: Some(TARGET), ..Default::default() });
        assert_eq!(hit.dealt, 4.0);
        assert_eq!(g.console_out[1], format!("00000014|00000810|-8|{before}"));
        assert_eq!(health(g, PLAYER), before - 4.0);
    });
}

#[test]
fn killactor_dispatches_before_death_and_only_once_for_the_reference() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
if target.GetDead == 0
PrintC "%i|%i" target killer
endif
End)"#, Default::default()).unwrap();
        g.run_source("ProbeTarget.KillActor Player", Default::default()).unwrap();
        assert!(g.is_dead(TARGET));
        assert!(!g.kill(TARGET, Some(PLAYER)));
        assert_eq!(g.console_out, ["00000810|00000014"]);
    });
}

#[test]
fn lethal_combat_dispatches_health_then_death_once() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreHealthDamage" (Begin Function {ref target, ref source, float delta}
PrintC "health"
End)
SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
if target.GetDead == 0
PrintC "death"
endif
End)"#, Default::default()).unwrap();
        let info = HitInfo { attacker: Some(PLAYER), ..Default::default() };
        assert!(g.hit(TARGET, 1000.0, info).died);
        assert!(!g.hit(TARGET, 1000.0, info).died);
        assert_eq!(g.console_out, ["health", "death"]);
    });
}

#[test]
fn predeath_veto_keeps_a_nonessential_actor_alive_and_down() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
SetFunctionValue 0
End)"#, Default::default()).unwrap();
        assert!(!g.kill(TARGET, Some(PLAYER)));
        assert!(!g.is_dead(TARGET));
        assert!(g.knockout(TARGET).is_some());
    });
}


#[test]
fn dismembering_killactor_notifies_predeath_once_and_ignores_veto() {
    with_game(|g| {
        g.cfg.resolve_scripted_dismemberment = true;
        g.run_source(r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
PrintC "%i|%i|%g" target killer (target.GetDead)
SetFunctionValue 0
End)
SetEventHandler "OnDeath" (Begin Function {ref target, ref killer}
PrintC "cause=%g" (target.GetCauseofDeath)
End)"#, Default::default()).unwrap();

        g.run_source("ProbeTarget.KillActor Player 1 7", Default::default()).unwrap();
        assert_eq!(g.console_out, ["00000810|00000014|0"]);
        assert!(!g.is_dead(TARGET));
        assert!(g.knockout(TARGET).is_none());

        let requests = std::mem::take(&mut g.pending_scripted_kills);
        assert_eq!(requests, [PendingScriptedKill { actor: TARGET, location: 1, by: Some(PLAYER), cause: Some(7) }]);
        assert_eq!(g.finish_vetoed_scripted_kill(requests[0], &[(1, false)]), [(1, false)]);
        assert!(g.is_dead(TARGET));
        assert_eq!(g.limbs_gone(TARGET), [(1, false)]);
        assert_eq!(g.console_out, ["00000810|00000014|0", "cause=7"]);
    });
}

#[test]
fn out_of_range_killactor_limb_preserves_the_predeath_veto() {
    with_game(|g| {
        g.run_source(r#"SetEventHandler "ITR:OnPreDeath" (Begin Function {ref target, ref killer}
PrintC "%i|%i" target killer
SetFunctionValue 0
End)"#, Default::default()).unwrap();

        g.run_source("ProbeTarget.KillActor Player 99", Default::default()).unwrap();
        assert_eq!(g.console_out, ["00000810|00000014"]);
        assert!(!g.is_dead(TARGET));
        assert!(g.knockout(TARGET).is_some());
        assert!(g.combat_requests.is_empty());
        assert!(g.limbs_gone(TARGET).is_empty());
    });
}

const ON_DEATH_HEAD: &str = r#"SetEventHandler "OnDeath" (Begin Function {ref target, ref killer}
PrintC "head gone %g" (target.IsLimbGone 1)
End)"#;

/// #7230: where the host rolls dismemberment after the hit, a killing hit's OnDeath waits
/// for the roll, so it sees the head the shot took (the bounty Fiends' OnDeath blocks pick
/// the mangled head by IsLimbGone 1). The actor is dead from the hit on.
#[test]
fn a_killing_hits_ondeath_waits_for_its_dismemberment_roll() {
    with_game(|g| {
        g.cfg.resolve_scripted_dismemberment = true;
        g.run_source(ON_DEATH_HEAD, Default::default()).unwrap();
        assert!(g.hit(TARGET, 1000.0, HitInfo { attacker: Some(PLAYER), ..Default::default() }).died);
        assert!(g.is_dead(TARGET));
        assert!(g.console_out.is_empty(), "OnDeath waits for the roll: {:?}", g.console_out);
        g.dismember(TARGET, &[(1, true)], Some(PLAYER));
        g.run_held_deaths();
        assert_eq!(g.console_out, ["head gone 1"]);
        // Once only.
        g.run_held_deaths();
        g.tick();
        assert_eq!(g.console_out, ["head gone 1"]);
    });
}

/// A held OnDeath whose roll never came runs at the next frame.
#[test]
fn a_held_ondeath_runs_at_the_next_tick() {
    with_game(|g| {
        g.cfg.resolve_scripted_dismemberment = true;
        g.run_source(ON_DEATH_HEAD, Default::default()).unwrap();
        assert!(g.hit(TARGET, 1000.0, HitInfo { attacker: Some(PLAYER), ..Default::default() }).died);
        assert!(g.console_out.is_empty());
        g.tick();
        assert_eq!(g.console_out, ["head gone 0"]);
    });
}

/// Without the host's rolls (headless runs) OnDeath runs with the hit, as before.
#[test]
fn without_host_dismemberment_ondeath_runs_with_the_hit() {
    with_game(|g| {
        g.run_source(ON_DEATH_HEAD, Default::default()).unwrap();
        assert!(g.hit(TARGET, 1000.0, HitInfo { attacker: Some(PLAYER), ..Default::default() }).died);
        assert_eq!(g.console_out, ["head gone 0"]);
    });
}
