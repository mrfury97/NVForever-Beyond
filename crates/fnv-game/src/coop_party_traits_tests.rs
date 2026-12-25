//! #8660: a result script run for a guest in Party mode (`AddReputation`, `RewardKarma`,
//! `AddPerk`) changes the guest's character, and not the host's. The host's `party_swap` stands
//! the guest's perks and reputations in for the player's, runs the script, puts the host's own
//! back and reports what changed ([`crate::coop_party::TraitChange`]); the guest's game applies
//! it ([`Game::party_apply_traits`]).

use crate::actor_values::KARMA;
use crate::coop_party::{TraitChange, Traits};
use crate::data::{GameData, PerkDef};
use crate::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;

const P: FormId = FormId::PLAYER_REF;
/// A reputation (scale 100) and a perk with one rank.
const REP: FormId = FormId(0x0000_7201);
const PERK: FormId = FormId(0x0000_7202);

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
    data.reputations.insert(REP, 100.0);
    data.perks.insert(PERK, PerkDef { name: "Perk".into(), description: String::new(), icon: None, is_trait: false, min_level: 0, ranks: 1, playable: true, hidden: false, conditions: Some(Vec::new()), entries: Vec::new() });
    (data, forms, refs)
}

fn karma(g: &mut Game) -> f64 {
    crate::functions::actor::actor_value(g, P, KARMA).unwrap_or(0.0)
}

fn fame(g: &Game) -> f64 {
    g.player.reputation.get(&REP).map_or(0.0, |v| v[1])
}

/// A guest's result script gains reputation, karma and a perk: the host's own stay as they were,
/// the change is kept for the guest, and the host's next read of the guest is the new character.
#[test]
fn a_result_script_for_a_guest_changes_the_guest_and_not_the_host() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.reputation.insert(REP, [0.0, 7.0]);
    let host_karma = karma(&mut g);
    g.party.traits.insert(1, Traits { stats: BTreeMap::from([(KARMA, 10.0)]), reps: BTreeMap::from([(REP, [0.0, 5.0])]), ..Traits::default() });
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        assert_eq!(fame(g), 5.0, "the guest's own standing reads for the line");
        g.change_karma(10.0, "the script");
        assert_eq!(karma(g), 20.0, "the next call reads the changed karma");
        g.change_karma(15.0, "the script");
        crate::functions::reputation::change(g, REP, 1, 10.0);
        crate::perks::gain_rank(g, PERK);
    });
    assert_eq!(fame(&g), 7.0, "the host's standing is its own again");
    assert!(g.player.perks.is_empty(), "no perk reaches the host");
    assert_eq!(karma(&mut g), host_karma, "the host's karma did not move");
    assert!(g.crimes.notes.is_empty(), "the host is not told of the guest's karma");
    assert_eq!(g.party.changed.len(), 1);
    let (guest, c) = g.party.changed.remove(0);
    assert_eq!(guest, 1);
    assert_eq!(c, TraitChange { karma: 25.0, perks: vec![(PERK, 1)], reps: vec![(REP, [0.0, 10.0])], source: None });
    let t = &g.party.traits[&1];
    assert_eq!(t.reps[&REP][1], 15.0, "the guest's next line reads its raised standing");
    assert_eq!(t.perks.get(&PERK), Some(&1));
    assert_eq!(t.stats[&KARMA], 35.0);
}

/// A script that changes nothing in the character reports nothing.
#[test]
fn a_run_that_changes_no_trait_reports_nothing() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.party.traits.insert(1, Traits::default());
    g.party_swap(1, &BTreeMap::new(), None, |_| ());
    assert!(g.party.changed.is_empty());
}

/// The guest's game makes the change the host reports.
#[test]
fn a_guest_applies_what_the_hosts_script_changed() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.player.reputation.insert(REP, [0.0, 3.0]);
    let before = karma(&mut g);
    g.party_apply_traits(&TraitChange { karma: 25.0, perks: vec![(PERK, 1), (FormId(0x9999), 1)], reps: vec![(REP, [0.0, 10.0]), (FormId(0x9998), [0.0, 4.0])], source: None });
    assert_eq!(karma(&mut g), before + 25.0);
    assert_eq!(fame(&g), 13.0);
    assert_eq!(g.player.perks.get(&PERK), Some(&1));
    assert!(!g.player.perks.contains_key(&FormId(0x9999)) && !g.player.reputation.contains_key(&FormId(0x9998)), "what the game does not know is left out");
    g.party_apply_traits(&TraitChange { perks: vec![(PERK, 0)], ..TraitChange::default() });
    assert!(g.player.perks.is_empty(), "a perk the script took away is gone");
}

/// Shared faction standing: the guest's line reads and changes the host's standing, and the
/// guest is told of no reputation of its own.
#[test]
fn with_shared_standing_a_guests_line_changes_the_hosts() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.coop_standing.on = true;
    g.player.reputation.insert(REP, [0.0, 40.0]);
    g.party.traits.insert(1, Traits::default());
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        assert_eq!(fame(g), 40.0);
        crate::functions::reputation::change(g, REP, 1, 10.0);
    });
    assert_eq!(fame(&g), 50.0);
    assert!(g.party.changed.is_empty());
}

/// The host's perks keep their order, and a companion perk a guest's line gives is the host's.
#[test]
fn a_guests_line_leaves_the_hosts_perk_order_and_a_companion_perk_is_the_hosts() {
    const OTHER: FormId = FormId(0x0000_7203);
    const COMPANION: FormId = FormId(0x0000_7204);
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let uniques = crate::coop_uniques::Uniques { companion: [COMPANION].into_iter().collect(), ..Default::default() };
    assert!(g.coop_uniques_cache.set(uniques).is_ok());
    g.player.perks = BTreeMap::from([(PERK, 1), (OTHER, 1)]);
    g.player.perk_order = vec![OTHER, PERK];
    g.party.traits.insert(1, Traits { perks: BTreeMap::from([(PERK, 1)]), ..Traits::default() });
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        g.player.perks.remove(&PERK);
        g.player.perk_order.retain(|&p| p != PERK);
        crate::perks::gain_rank(g, COMPANION);
    });
    assert_eq!(g.player.perk_order, vec![OTHER, PERK, COMPANION]);
    assert_eq!(g.player.perks, BTreeMap::from([(PERK, 1), (OTHER, 1), (COMPANION, 1)]));
    assert_eq!(g.party.changed, vec![(1, TraitChange { perks: vec![(PERK, 0)], ..TraitChange::default() })]);
    assert!(g.party.traits[&1].perks.is_empty());
}

/// The guest takes the rank the host's script left, a lower one too, and the perk is the host's
/// story's: its rank from before is kept for when the guest leaves.
#[test]
fn a_guest_takes_a_lower_rank_and_records_it_as_the_story() {
    let (mut data, forms, refs) = data();
    if let Some(p) = data.perks.get_mut(&PERK) {
        p.ranks = 2;
    }
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.coop_guest = true;
    g.player.perks.insert(PERK, 2);
    g.player.perk_order = vec![PERK];
    g.party_apply_traits(&TraitChange { perks: vec![(PERK, 1)], ..TraitChange::default() });
    assert_eq!(g.player.perks.get(&PERK), Some(&1));
    assert_eq!(g.player.perk_order, vec![PERK]);
    assert_eq!(g.coop_story.perks.get(&PERK), Some(&2));
}

/// Karma and perks go out with the stage they came from, or the line when it set a stage; a line
/// that set none names no source.
#[test]
fn a_change_names_the_stage_or_the_line_that_gave_it() {
    use crate::coop_joint::Source;
    let stage = Source::Stage { quest: FormId(0x900), stage: 10 };
    let (sets, plain) = (Source::Line { info: FormId(0xE01), end: true }, Source::Line { info: FormId(0xE02), end: true });
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.party.traits.insert(1, Traits { stats: BTreeMap::from([(KARMA, 0.0)]), ..Traits::default() });
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        g.coop_source = Some(plain);
        g.change_karma(1.0, "a line that sets nothing");
        g.coop_source = Some(sets);
        g.party_line_set_stage();
        g.change_karma(2.0, "a line that sets a stage");
        g.coop_source = Some(stage);
        g.change_karma(4.0, "the stage");
        crate::perks::gain_rank(g, PERK);
        g.party_perk_changed(PERK);
        g.coop_source = None;
    });
    let told: Vec<TraitChange> = std::mem::take(&mut g.party.changed).into_iter().map(|(_, c)| c).collect();
    assert_eq!(
        told,
        vec![
            TraitChange { karma: 1.0, ..TraitChange::default() },
            TraitChange { karma: 2.0, source: Some(sets), ..TraitChange::default() },
            TraitChange { karma: 4.0, perks: vec![(PERK, 1)], source: Some(stage), ..TraitChange::default() },
        ]
    );
    assert_eq!(g.party.traits[&1].stats[&KARMA], 7.0);
}

#[test]
fn sourced_then_plain_karma_stays_in_order_at_both_limits() {
    use crate::coop_joint::Source;
    use fnv_sim::settings::Setting;
    let (data, mut forms, refs) = data();
    forms.settings.insert("ikarmamin".into(), Setting::Int(-1000));
    forms.settings.insert("ikarmamax".into(), Setting::Int(1000));
    let stage = Source::Stage { quest: FormId(0x900), stage: 10 };
    for sign in [1.0, -1.0] {
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        let start = 995.0 * sign;
        let initial = karma(&mut g);
        g.change_karma(start - initial, "starting karma");
        g.party.traits.insert(1, Traits { stats: BTreeMap::from([(KARMA, start)]), ..Default::default() });
        g.party_swap(1, &BTreeMap::new(), None, |g| {
            g.coop_source = Some(stage);
            g.change_karma(-10.0 * sign, "stage");
            g.coop_source = None;
            g.change_karma(10.0 * sign, "plain line");
        });
        for (_, c) in std::mem::take(&mut g.party.changed) {
            g.party_apply_traits(&c);
        }
        assert_eq!(karma(&mut g), start);
        assert_eq!(g.party.traits[&1].stats[&KARMA], start);
        assert!(!g.player.claims.replay_karma(stage));
    }
}

#[test]
fn a_late_line_is_skipped_on_both_sides_of_its_stage_in_one_reply() {
    use crate::coop_joint::Source;
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let line = Source::Line { info: FormId(0xE01), end: true };
    let stage = Source::Stage { quest: FormId(0x900), stage: 10 };
    let before = karma(&mut g);
    assert!(g.player.claims.replay_karma(line));
    for (source, delta) in [(line, 2.0), (stage, -10.0), (line, 8.0)] {
        g.party_apply_traits(&TraitChange { source: Some(source), karma: delta, ..Default::default() });
    }
    assert_eq!(karma(&mut g), before - 10.0);
    assert!(!g.player.claims.replay_karma(stage));
    g.party_begin_traits();
    g.party_apply_traits(&TraitChange { source: Some(line), karma: 2.0, ..Default::default() });
    assert_eq!(karma(&mut g), before - 8.0);
}

#[test]
fn a_full_karma_range_and_a_capped_reward_reach_the_guest() {
    use crate::coop_joint::Source;
    use fnv_sim::settings::Setting;
    let (data, mut forms, refs) = data();
    forms.settings.insert("ikarmamin".into(), Setting::Int(-1500));
    forms.settings.insert("ikarmamax".into(), Setting::Int(1500));
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.change_karma(-5000.0, "start at minimum");
    g.party_apply_traits(&TraitChange { karma: 3000.0, ..Default::default() });
    assert_eq!(karma(&mut g), 1500.0);
    let source = Source::Stage { quest: FormId(0x900), stage: 10 };
    g.party.traits.insert(1, Traits { stats: BTreeMap::from([(KARMA, 1500.0)]), ..Default::default() });
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        g.coop_source = Some(source);
        g.change_karma(10.0, "at maximum");
        g.coop_source = None;
    });
    for (_, c) in std::mem::take(&mut g.party.changed) {
        g.party_apply_traits(&c);
    }
    g.change_karma(-20.0, "later loss");
    g.coop_replaying = true;
    g.coop_source = Some(source);
    assert_eq!(g.change_karma(10.0, "replay"), 1480.0);
}
