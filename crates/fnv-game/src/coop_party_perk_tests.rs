//! #8166: a co-op guest's character stands for the player's while its talk runs on the
//! host (Party mode's `party_swap`, a companion leader's `coop_with_leader`), but the
//! guest's traits' abilities are never cast on the host's player. Old World Blues'
//! Skilled's ability runs `player.ModActorValue <skill> 5` in its ScriptEffectStart and
//! never takes it back [documented: #6142], so each cast on the host added +5 for good.

use crate::data::{GameData, PerkDef, PerkEffect, PerkEntry};
use crate::game::Game;
use crate::game::GameConfig;
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;

const P: FormId = FormId::PLAYER_REF;
/// The guest's trait (Skilled) and its ability.
const SKILLED: FormId = FormId(0x0000_7101);
const SKILLED_AE: FormId = FormId(0x0000_7102);
/// The host's own trait (Good Natured) and its ability.
const GOOD_NATURED: FormId = FormId(0x0000_7103);
const GOOD_NATURED_AE: FormId = FormId(0x0000_7104);
/// Barter's actor value code.
const BARTER: u16 = 32;

fn trait_def(name: &str, ability: FormId) -> PerkDef {
    PerkDef {
        name: name.into(),
        description: String::new(),
        icon: None,
        is_trait: true,
        min_level: 0,
        ranks: 1,
        playable: true,
        hidden: false,
        conditions: Some(Vec::new()),
        entries: vec![PerkEntry { rank: 0, priority: 0, ordinal: 0, effect: PerkEffect::Ability(ability) }],
    }
}

fn data() -> (GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    for (perk, name, ability) in [(SKILLED, "Skilled", SKILLED_AE), (GOOD_NATURED, "Good Natured", GOOD_NATURED_AE)] {
        data.spell_types.insert(ability, crate::abilities::SPELL_ABILITY);
        data.perks.insert(perk, trait_def(name, ability));
        data.perk_ability_spells.insert(ability);
    }
    (data, forms, refs)
}

fn spells(g: &Game) -> Vec<FormId> {
    g.extra.get(&P).map(|x| x.spells.clone()).unwrap_or_default()
}

fn barter(g: &Game) -> f64 {
    g.extra.get(&P).and_then(|x| x.av_permanent.get(&BARTER)).copied().unwrap_or(0.0)
}

/// What the player's frame does with its abilities, with Skilled's ScriptEffectStart
/// standing in for its script: each time its ability joins the player's spells (a new
/// cast), `player.ModActorValue Barter 5`.
fn frame(g: &mut Game) {
    let had = spells(g).contains(&SKILLED_AE);
    g.sync_actor_effects(P);
    if !had && spells(g).contains(&SKILLED_AE) {
        crate::functions::actor::add_modifier(g, P, BARTER, 5.0).unwrap();
    }
}


fn guest_traits() -> crate::coop_party::Traits {
    crate::coop_party::Traits { perks: [(SKILLED, 1)].into_iter().collect(), ..Default::default() }
}

/// Party mode: a guest with Skilled talks to an NPC twice (each open and pick runs the
/// player's frame while the guest's perks stand for the host's); the host's skills and
/// abilities do not move.
#[test]
fn a_guest_with_skilled_talking_twice_leaves_the_host_skills_alone() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.perks.insert(GOOD_NATURED, 1);
    frame(&mut g);
    assert_eq!(spells(&g), vec![GOOD_NATURED_AE]);
    let before = barter(&g);
    g.party.traits.insert(1, guest_traits());
    for _ in 0..2 {
        let (seen, _, _) = g.party_swap(1, &BTreeMap::new(), None, |g| {
            assert!(g.guest_acting());
            assert_eq!(g.player.perks.get(&SKILLED), Some(&1), "the guest's perks read for the conditions");
            frame(g);
            spells(g)
        });
        assert_eq!(seen, vec![GOOD_NATURED_AE], "no guest ability cast on the host, the host's stays");
        assert!(!g.guest_acting());
        frame(&mut g);
        assert_eq!(spells(&g), vec![GOOD_NATURED_AE]);
        assert_eq!(barter(&g), before, "the host's skills stay put");
    }
    assert!(!g.effects.iter().any(|e| e.source == SKILLED_AE), "no effect of the guest's trait on the host");
}

/// The companions' leader turn swaps the guest's perks in the same way.
#[test]
fn a_companion_leader_turn_casts_no_guest_trait_on_the_host() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.perks.insert(GOOD_NATURED, 1);
    frame(&mut g);
    let leader: crate::coop_joint::CharacterId = 7;
    g.coop_set_traits(leader, &[], &[(SKILLED, 1)]);
    for _ in 0..2 {
        let seen = g.coop_with_leader(leader, |g| {
            assert!(g.guest_acting());
            frame(g);
            spells(g)
        });
        assert_eq!(seen, vec![GOOD_NATURED_AE]);
        frame(&mut g);
    }
    assert_eq!(spells(&g), vec![GOOD_NATURED_AE]);
    assert_eq!(barter(&g), 0.0);
}

/// Out of a guest's turn the host's own traits still follow its perks.
#[test]
fn the_host_own_trait_still_syncs_outside_a_guest_turn() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.perks.insert(SKILLED, 1);
    frame(&mut g);
    frame(&mut g);
    assert!(spells(&g).contains(&SKILLED_AE));
    assert_eq!(barter(&g), 5.0, "the host's own Skilled: +5 once");
}
