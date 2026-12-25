//! The character revision and traits: #6551, the revision keeps every trait and the
//! trait menu's Done gives and takes them through the perk path; #6142, a trait whose
//! ability's script effect adds with ModActorValue in ScriptEffectStart only (Old World
//! Blues' Skilled).

use crate::data::{GameData, PerkDef, PerkEffect, PerkEntry};
use crate::functions::Ctx;
use crate::game::{ActiveEffect, Game, GameConfig, InstKey};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const P: FormId = FormId::PLAYER_REF;
const SKILLED: FormId = FormId(0x0000_7001);
const SKILLED_AE: FormId = FormId(0x0000_7002);
const SKILLED_BE: FormId = FormId(0x0000_7003);
/// A base-game trait (one VCG04ActivatorScript's RemovePerk names) with an entry point.
const BASE_TRAIT: FormId = FormId(0x0000_7004);
/// Barter's actor value code.
const BARTER: u16 = 32;

fn empty_game() -> (GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    (data, forms, refs)
}

fn ctx(unit: &str, inst: Option<InstKey>) -> Ctx {
    Ctx { unit: unit.into(), opcode: 0, on: Some(P), self_ref: None, action_ref: None, quest: None, inst, in_condition: false }
}

/// The trait's ability starts: an active effect from SKILLED_AE on the player, and its
/// script's ScriptEffectStart, `player.ModActorValue Barter 5`.
fn skilled_starts(g: &mut Game, id: u32) {
    g.effects.push(ActiveEffect {
        id,
        target: P,
        source: SKILLED_AE,
        effect: SKILLED_BE,
        index: 0,
        magnitude: 0,
        duration: 0.0,
        elapsed: 0.0,
        permanent: true,
        caster: None,
        script: None,
        change: None,
        usage: 0.0,
        worn: None,
        inactive: false,
        aid_state: Default::default(),
    });
    crate::functions::actor::add_modifier(g, P, BARTER, 5.0).unwrap();
    crate::revision::note_ability_mod(g, &ctx("OldWorldBlues.esm|SCPT 0x01012EBB", Some(InstKey::Effect { id })), P, BARTER, 5.0);
}

fn ability_ends(g: &mut Game, id: u32) {
    g.effects.retain(|e| e.id != id);
}

fn barter_mod(g: &Game) -> f64 {
    g.extra.get(&P).and_then(|x| x.av_permanent.get(&BARTER)).copied().unwrap_or(0.0)
}

fn data_with_skilled() -> (GameData, FormStore, RefTable) {
    let (mut data, forms, refs) = empty_game();
    data.spell_types.insert(SKILLED_AE, crate::abilities::SPELL_ABILITY);
    data.perks.insert(
        SKILLED,
        PerkDef {
            name: "Skilled".into(),
            description: String::new(),
            icon: None,
            is_trait: true,
            min_level: 0,
            ranks: 1,
            playable: true,
            hidden: false,
            conditions: Some(Vec::new()),
            entries: vec![PerkEntry { rank: 0, priority: 0, ordinal: 0, effect: PerkEffect::Ability(SKILLED_AE) }],
        },
    );
    data.perk_ability_spells.insert(SKILLED_AE);
    (data, forms, refs)
}

fn data_with_traits() -> (GameData, FormStore, RefTable) {
    let (mut data, forms, refs) = data_with_skilled();
    data.perks.insert(
        BASE_TRAIT,
        PerkDef {
            name: "Trigger Discipline".into(),
            description: String::new(),
            icon: None,
            is_trait: true,
            min_level: 0,
            ranks: 1,
            playable: true,
            hidden: false,
            conditions: Some(Vec::new()),
            entries: vec![PerkEntry { rank: 0, priority: 0, ordinal: 0, effect: gun_spread_plus_one() }],
        },
    );
    (data, forms, refs)
}

/// Calculate Gun Spread: add 1.
fn gun_spread_plus_one() -> PerkEffect {
    PerkEffect::EntryPoint(crate::data::EntryPointDef {
        point: crate::perks::CALCULATE_GUN_SPREAD,
        function: crate::perks::ADD_VALUE,
        value: Some(1.0),
        param_type: Some(1),
        conditions: Some(Vec::new()),
        ..Default::default()
    })
}

fn spells(g: &Game) -> Vec<FormId> {
    g.extra.get(&P).map(|x| x.spells.clone()).unwrap_or_default()
}

/// #6551: the revision script's RemovePerk keeps a base-game trait and an add-on's alike,
/// and the trait menu that follows opens with both taken.
#[test]
fn the_revision_keeps_base_and_add_on_traits_alike() {
    let (data, forms, refs) = data_with_traits();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let both = crate::chargen::TraitSheet { traits: vec![BASE_TRAIT, SKILLED], chosen: [BASE_TRAIT, SKILLED].into_iter().collect(), max: 2, free: None };
    both.apply(&mut g);
    let rev = ctx(crate::revision::REVISION_UNIT, None);
    let dlc_rev = ctx("OldWorldBlues.esm|SCPT 0x001164A4", None);
    for t in [BASE_TRAIT, SKILLED] {
        assert!(crate::revision::keeps_perk(&g, &rev, P, t), "the revision keeps {t:?}");
        assert!(crate::revision::keeps_perk(&g, &dlc_rev, P, t), "Old World Blues' copy of the script keeps {t:?}");
        assert!(!crate::revision::keeps_perk(&g, &ctx("FalloutNV.esm|SCPT 0x00000002", None), P, t), "another script's RemovePerk takes it");
    }
    let sheet = crate::chargen::TraitSheet::of_player(&g);
    assert_eq!(sheet.chosen, [BASE_TRAIT, SKILLED].into_iter().collect(), "the menu opens with both traits taken");
    assert_eq!(sheet.left(), 0);
    // A trait held at rank 0 (SetPerkRank 0) is not shown taken.
    g.player.perks.insert(SKILLED, 0);
    assert_eq!(crate::chargen::TraitSheet::of_player(&g).chosen, [BASE_TRAIT].into_iter().collect());
}

/// #6551: the trait menu's Done gives a trait through the perk path, so its ability and
/// entry point apply at once, and takes one back the same way.
#[test]
fn applying_traits_runs_the_perk_path() {
    let (data, forms, refs) = data_with_traits();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let spread = |g: &mut Game| g.entry_point(P, crate::perks::CALCULATE_GUN_SPREAD, 10.0).0;
    assert!((spread(&mut g) - 10.0).abs() < 1e-6);
    let mut sheet = crate::chargen::TraitSheet { traits: vec![BASE_TRAIT, SKILLED], chosen: [BASE_TRAIT, SKILLED].into_iter().collect(), max: 2, free: None };
    sheet.apply(&mut g);
    assert_eq!(g.player.perks.get(&BASE_TRAIT), Some(&1));
    assert_eq!(g.player.perk_order, vec![BASE_TRAIT, SKILLED]);
    assert!(spells(&g).contains(&SKILLED_AE), "the trait's ability joins the player's spells at once");
    assert!((spread(&mut g) - 11.0).abs() < 1e-6, "the trait's entry point applies");
    skilled_starts(&mut g, 1);
    // Done again with both kept: nothing changes, the ability stays, its bonus once.
    sheet.apply(&mut g);
    assert!(spells(&g).contains(&SKILLED_AE));
    assert_eq!(barter_mod(&g), 5.0);
    // A rank above 1 comes down to 1.
    g.player.perks.insert(BASE_TRAIT, 3);
    sheet.apply(&mut g);
    assert_eq!(g.player.perks.get(&BASE_TRAIT), Some(&1));
    // Both given back: the ability leaves at once, its script's +5 is taken back, the
    // entry point stops.
    sheet.chosen.clear();
    sheet.apply(&mut g);
    assert!(g.player.perks.is_empty());
    assert!(g.player.perk_order.is_empty());
    assert!(!spells(&g).contains(&SKILLED_AE), "the ability leaves at once");
    assert_eq!(barter_mod(&g), 0.0);
    assert!((spread(&mut g) - 10.0).abs() < 1e-6);
}

/// #6142: a trait kept at the revision keeps its ability, so its script's bonus is not
/// added again; dropped and taken again in the menu, it is added once.
#[test]
fn a_trait_kept_or_retaken_at_the_revision_adds_its_script_bonus_once() {
    let (data, forms, refs) = data_with_skilled();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let mut sheet = crate::chargen::TraitSheet { traits: vec![SKILLED], chosen: [SKILLED].into_iter().collect(), max: 2, free: None };
    sheet.apply(&mut g);
    skilled_starts(&mut g, 1);
    assert_eq!(barter_mod(&g), 5.0);
    // The revision script's RemovePerk keeps it; the menu opens with it taken and Done
    // keeps it.
    assert!(crate::revision::keeps_perk(&g, &ctx(crate::revision::REVISION_UNIT, None), P, SKILLED));
    crate::chargen::TraitSheet::of_player(&g).apply(&mut g);
    assert_eq!(barter_mod(&g), 5.0, "kept: +5 once");
    // Given back, then taken again in a later menu: a new effect, its Start adds +5 once.
    sheet.chosen.clear();
    sheet.apply(&mut g);
    ability_ends(&mut g, 1);
    assert_eq!(barter_mod(&g), 0.0);
    sheet.chosen.insert(SKILLED);
    sheet.apply(&mut g);
    skilled_starts(&mut g, 2);
    assert_eq!(barter_mod(&g), 5.0, "+5 once, not +10");
}

#[test]
fn a_trait_given_back_leaves_no_bonus_and_others_keep_theirs() {
    let (data, forms, refs) = data_with_skilled();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.perks.insert(SKILLED, 1);
    skilled_starts(&mut g, 1);
    // A ModActorValue of the player's own (a quest's reward), not an ability's.
    crate::functions::actor::add_modifier(&mut g, P, BARTER, 3.0).unwrap();
    crate::revision::note_ability_mod(&mut g, &ctx("FalloutNV.esm|SCPT 0x00000001", None), P, BARTER, 3.0);
    assert_eq!(barter_mod(&g), 8.0);
    let sheet = crate::chargen::TraitSheet { traits: vec![SKILLED], chosen: Default::default(), max: 2, free: None };
    sheet.apply(&mut g);
    ability_ends(&mut g, 1);
    assert_eq!(barter_mod(&g), 3.0, "the quest's +3 stays, Skilled's +5 is gone");
}
