//! ApplyWeaponPoison's poison given by the weapon's hits (#9202; ext-jg10.md §1): an NPC's
//! poisoned weapon gives the poison on a hit, for the player's number of hits
//! (`weapon_poison::POISON_HITS`) [hypothesis], and clearing it stops it. Synthetic ALCH
//! (TestPoison) and WEAP (TestBlade) records from the batch's fixture.

use super::{fixture, game, n, q, ALCH, NPC, WEAP_MELEE};
use fnv_game::game::{Game, RunCtx};
use fnv_game::weapon_poison::POISON_HITS;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// `expr`'s value with `npc` as the calling reference.
fn on(g: &mut Game, npc: FormId, expr: &str) -> f64 {
    let ctx = RunCtx { self_ref: Some(npc), ..RunCtx::default() };
    match g.run_query(&format!("Begin Function {{ }}\nSetFunctionValue ({expr})\nEnd\n"), ctx).unwrap_or_else(|e| panic!("{expr}: {e}")) {
        XVal::Num(x) => x,
        XVal::Ref(r) => f64::from(r),
        v => panic!("{expr}: {v:?}"),
    }
}

/// An NPC (TestFace) placed by the player, the blade in hand, poisoned by a script.
fn poisoned_npc(g: &mut Game) -> FormId {
    let npc = match q(g, "ref r\nlet r := PlayerREF.PlaceAtMe TestFace 1\nSetFunctionValue r") {
        XVal::Ref(r) if r != 0 => FormId(r),
        v => panic!("PlaceAtMe TestFace: {v:?}"),
    };
    assert_ne!(npc, FormId(NPC), "a reference, not the base");
    on(g, npc, "AddItem TestBlade 1 1");
    on(g, npc, "EquipItem TestBlade 0 1");
    assert_eq!(on(g, npc, "ApplyWeaponPoison TestPoison"), 1.0);
    assert_eq!(on(g, npc, "GetEquippedWeaponPoison"), f64::from(ALCH));
    npc
}

#[test]
fn an_npcs_poisoned_weapon_gives_the_poison_on_a_hit() {
    let f = fixture();
    let mut g = game(&f);
    let npc = poisoned_npc(&mut g);
    let blade = FormId(WEAP_MELEE);
    assert_eq!(g.take_hit_poison(npc, blade), Some(FormId(ALCH)));
    // Another actor's hit with the same kind of blade carries nothing.
    assert_eq!(g.take_hit_poison(FormId::PLAYER_REF, blade), None);
}

#[test]
fn the_poison_runs_out_after_the_set_hits() {
    let f = fixture();
    let mut g = game(&f);
    let npc = poisoned_npc(&mut g);
    let blade = FormId(WEAP_MELEE);
    for i in 0..POISON_HITS {
        assert_eq!(g.take_hit_poison(npc, blade), Some(FormId(ALCH)), "hit {}", i + 1);
    }
    assert_eq!(g.take_hit_poison(npc, blade), None, "spent after {POISON_HITS} hits");
    assert_eq!(on(&mut g, npc, "GetEquippedWeaponPoison"), 0.0);
    // Applied again, it lasts the full count again.
    assert_eq!(on(&mut g, npc, "ApplyWeaponPoison TestPoison"), 1.0);
    assert_eq!(g.take_hit_poison(npc, blade), Some(FormId(ALCH)));
}

#[test]
fn clearing_the_poison_stops_it() {
    let f = fixture();
    let mut g = game(&f);
    let npc = poisoned_npc(&mut g);
    let blade = FormId(WEAP_MELEE);
    assert_eq!(g.take_hit_poison(npc, blade), Some(FormId(ALCH)));
    assert_eq!(on(&mut g, npc, "ApplyWeaponPoison"), 1.0);
    assert_eq!(g.take_hit_poison(npc, blade), None);
}

#[test]
fn a_script_poison_on_the_players_weapon_is_given_by_the_players_hits() {
    let f = fixture();
    let mut g = game(&f);
    q(&mut g, "PlayerREF.AddItem TestBlade 1 1\nPlayerREF.EquipItem TestBlade 0 1");
    assert_eq!(n(&mut g, "PlayerREF.ApplyWeaponPoison TestPoison"), 1.0);
    let blade = FormId(WEAP_MELEE);
    for _ in 0..POISON_HITS {
        assert_eq!(g.take_hit_poison(FormId::PLAYER_REF, blade), Some(FormId(ALCH)));
    }
    assert_eq!(g.take_hit_poison(FormId::PLAYER_REF, blade), None);
}
