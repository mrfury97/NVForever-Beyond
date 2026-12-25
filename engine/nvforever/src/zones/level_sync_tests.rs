//! #2866: the copy of the actors' levels, kept from what changed, equals a full pass over
//! every placed actor after each kind of step. Authored forms only; no game data.
use super::{full_levels, LevelSync, LevelUpdate};
use fnv_sim::forms::ZoneDef;
use fnv_sim::refs::PlacedRef;
use fnv_sim::settings::Setting;
use fnv_sim::zones::LevelAt;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::HashMap;

const ZONE_A: FormId = FormId(0x50);
const ZONE_B: FormId = FormId(0x51);
const ZONE_C: FormId = FormId(0x52);
const CELL_B: FormId = FormId(0x60);
const CELL_WILD: FormId = FormId(0x61);
const CELL_WORLD: FormId = FormId(0x62);
const WORLD: FormId = FormId(0x70);

fn placed(id: u32, sig: &[u8; 4], cell: FormId, zone: Option<FormId>, modifier: Option<i32>) -> PlacedRef {
    PlacedRef {
        id: FormId(id), sig: *sig, edid: None, base: FormId(0x10), cell: Some(cell), stored_in: Some(cell),
        plugin: 0, flags: 0, in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
        health: None, owner: None, lock: None, teleport: None,
        enable_parent: None, linked: None, patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
        open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false, prompt: None, radiation: None,
        radius: None, encounter_zone: zone, level_modifier: modifier, map_marker: None, radio: None,
    }
}

/// Zones A (minimum 10), B (minimum 3, its cell's zone) and C (the worldspace's, minimum
/// 20 matching a lower player); actors in each, one with no zone, one not an actor.
fn tables() -> (FormStore, RefTable) {
    let mut forms = FormStore::default();
    forms.zones.insert(ZONE_A, ZoneDef { min_level: 10, ..Default::default() });
    forms.zones.insert(ZONE_B, ZoneDef { min_level: 3, ..Default::default() });
    forms.zones.insert(ZONE_C, ZoneDef { min_level: 20, match_pc_below_min: true, ..Default::default() });
    forms.settings.insert("fleveledactormulthard".into(), Setting::Float(1.25));
    let mut refs = RefTable::default();
    refs.cell_zones.insert(CELL_B, ZONE_B);
    refs.world_zones.insert(WORLD, ZONE_C);
    refs.cell_world.insert(CELL_WORLD, WORLD);
    for r in [
        placed(0x100, b"ACHR", CELL_WILD, Some(ZONE_A), None),
        placed(0x101, b"ACRE", CELL_WILD, Some(ZONE_A), Some(2)),
        placed(0x102, b"ACHR", CELL_B, None, Some(0)),
        placed(0x103, b"ACRE", CELL_B, None, None),
        placed(0x104, b"ACHR", CELL_WORLD, None, Some(2)),
        placed(0x105, b"ACHR", CELL_WILD, None, None),
        placed(0x106, b"ACHR", CELL_WILD, None, Some(0)),
        placed(0x107, b"REFR", CELL_B, None, None),
    ] {
        refs.refs.insert(r.id, r);
    }
    (forms, refs)
}

/// Run one sync into `copy` and check it against a full pass; what the update was.
fn step(sync: &mut LevelSync, w: &World<'_>, player: u16, lock: bool, copy: &mut HashMap<u32, LevelAt>) -> Option<&'static str> {
    let kind = sync.sync(w, player, lock).map(|u| {
        let kind = if matches!(u, LevelUpdate::Full(_)) { "full" } else { "some" };
        u.apply(copy);
        kind
    });
    assert_eq!(*copy, full_levels(w, player, lock), "the copy equals a full pass after a {kind:?} update");
    kind
}

fn read_again(sync: &mut LevelSync, w: &World<'_>, player: u16, lock: bool) -> Vec<u32> {
    let mut rs: Vec<_> = match sync.sync(w, player, lock) {
        Some(LevelUpdate::Some(changed)) => changed.into_iter().map(|(r, _)| r).collect(),
        Some(LevelUpdate::Full(_)) => panic!("a full pass"),
        None => Vec::new(),
    };
    rs.sort_unstable();
    rs
}

#[test]
fn only_changes_to_actor_level_multipliers_require_a_new_pass_over_settings() {
    let (mut forms, refs) = tables();
    forms.settings.insert("funrelated".into(), Setting::Float(1.0));
    let mut w = World::new(&forms, &refs, SimConfig::default());
    let mut sync = LevelSync::default();
    let mut copy = HashMap::new();
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), Some("full"));
    w.change_setting("fUnrelated", Setting::Float(2.0)).unwrap();
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), None);
    w.change_setting("fLeveledActorMultHard", Setting::Float(1.25)).unwrap();
    w.enter_zone(ZONE_A, 4);
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), Some("some"));
    w.change_setting("fLeveledActorMultHard", Setting::Float(2.0)).unwrap();
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), Some("full"));
    w.change_setting("fLeveledActorMultHard", Setting::Float(2.0)).unwrap();
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), None);
}

#[test]
fn entering_a_zone_reads_again_only_that_zones_actors() {
    let (forms, refs) = tables();
    let mut w = World::new(&forms, &refs, SimConfig::default());
    let mut sync = LevelSync::default();
    sync.sync(&w, 4, true);
    w.enter_zone(ZONE_A, 4);
    assert_eq!(read_again(&mut sync, &w, 4, true), vec![0x100, 0x101]);
    w.enter_zone(ZONE_C, 4);
    assert_eq!(read_again(&mut sync, &w, 4, true), vec![0x104]);
    w.fix_level(FormId(0x105), 4);
    w.fix_level(FormId(0x107), 4);
    assert_eq!(read_again(&mut sync, &w, 4, true), vec![0x105], "a fixed reference that is no actor is not read");
    assert!(sync.sync(&w, 4, true).is_none(), "nothing changed");
}

#[test]
fn the_copy_equals_a_full_pass_after_every_kind_of_step() {
    let (forms, refs) = tables();
    let mut w = World::new(&forms, &refs, SimConfig::default());
    let mut sync = LevelSync::default();
    let mut copy = HashMap::new();
    let (mut player, mut lock) = (4, true);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"), "the first call");
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), None);

    // Zones entered, one at a time and two with a fixed level in one step.
    w.enter_zone(ZONE_A, player);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"));
    w.enter_zone(ZONE_B, player);
    w.fix_level(FormId(0x103), player);
    w.enter_zone(ZONE_C, player);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"));

    // References fixed and unfixed, a level set as a co-op host gives it.
    for r in [0x100, 0x102, 0x105, 0x106] {
        w.fix_level(FormId(r), player);
    }
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"));
    w.unfix_level(FormId(0x100));
    w.set_level(FormId(0x102), LevelAt::plain(1));
    w.set_level(FormId(0x104), LevelAt { level: 9, all_levels: true });
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"));

    // A level-up, then a zone entered at the new level.
    player = 12;
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    w.unfix_level(FormId(0x104));
    w.set_zone_level(ZONE_C, 15);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"), "a saved zone level read in");

    // A game setting the level modifiers read, then the zone levels unlocked.
    w.change_setting("fLeveledActorMultHard", Setting::Float(3.0)).unwrap();
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    lock = false;
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    lock = true;
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));

    // Session zone overrides: a zone's minimum, a reference moved to another zone, a
    // cell's zone cleared; then a zone entered after them is read from the new index.
    w.set_zone_min_level(ZONE_B, 30);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    w.set_ref_zone(FormId(0x105), Some(ZONE_B));
    w.unfix_level(FormId(0x105));
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    w.set_cell_zone(CELL_B, None);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("full"));
    w.set_zone_level(ZONE_B, 2);
    assert_eq!(step(&mut sync, &w, player, lock, &mut copy), Some("some"));
    assert!(copy.contains_key(&0x105) && copy[&0x105] == LevelAt::plain(2), "the moved reference reads its new zone's level");
}

#[test]
fn another_worlds_tables_are_read_in_full() {
    let (forms, refs) = tables();
    let (forms2, refs2) = tables();
    let w = World::new(&forms, &refs, SimConfig::default());
    let mut sync = LevelSync::default();
    let mut copy = HashMap::new();
    assert_eq!(step(&mut sync, &w, 4, true, &mut copy), Some("full"));
    let mut w2 = World::new(&forms2, &refs2, SimConfig::default());
    w2.enter_zone(ZONE_A, 4);
    assert_eq!(step(&mut sync, &w2, 4, true, &mut copy), Some("full"));
}
