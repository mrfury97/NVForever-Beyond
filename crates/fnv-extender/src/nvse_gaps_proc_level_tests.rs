//! Regression tests for `GetActorsByProcessingLevel`: level 0 returns only enabled actors
//! currently in loaded cells (excluding unloaded actors that previously ran AI packages),
//! level 3 returns enabled unloaded placed actors (including unloaded package actors), and
//! levels 1, 2, and unsupported values return `ar_Null`.

use fnv_game::common::*;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::XVal;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const CELL_LOADED: FormId = FormId(0x200);
const CELL_FAR: FormId = FormId(0x201);
const NPC_BASE: FormId = FormId(0x400);
const ACTOR_LOADED: FormId = FormId(0x500);
const ACTOR_DISABLED: FormId = FormId(0x501);
const ACTOR_FAR_PKG: FormId = FormId(0x502);
const ACTOR_FAR_IDLE: FormId = FormId(0x503);
const PKG: FormId = FormId(0x600);

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    fixture_with_far_idle_flags(0, PERSISTENT_CHILDREN)
}

/// The fixture, with `flags` the record flags of `ACTOR_FAR_IDLE` (0x400 Persistent).
/// The cell child groups the references sit in: persistent (type 8) or temporary (type 9).
/// A reference in a persistent group counts as persistent (`Game::persistent`).
const PERSISTENT_CHILDREN: i32 = 8;
const TEMPORARY_CHILDREN: i32 = 9;

fn fixture_with_far_idle_flags(far_idle_flags: u32, children: i32) -> Fixture {
    let achr = |id: FormId, edid: &str, flags: u32| {
        record(b"ACHR", flags, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", NPC_BASE.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
    };
    let loaded_refs = [achr(ACTOR_LOADED, "ActorLoaded", 0), achr(ACTOR_DISABLED, "ActorDisabled", 0x0800)].concat();
    let far_refs = [achr(ACTOR_FAR_PKG, "ActorFarPkg", 0), achr(ACTOR_FAR_IDLE, "ActorFarIdle", far_idle_flags)].concat();
    let cell_loaded = [
        record(b"CELL", 0, CELL_LOADED.0, &[sub(b"DATA", vec![1])]),
        group(CELL_LOADED.0.to_le_bytes(), 6, &group(CELL_LOADED.0.to_le_bytes(), children, &loaded_refs)),
    ]
    .concat();
    let cell_far = [
        record(b"CELL", 0, CELL_FAR.0, &[sub(b"DATA", vec![1])]),
        group(CELL_FAR.0.to_le_bytes(), 6, &group(CELL_FAR.0.to_le_bytes(), children, &far_refs)),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(
            b"NPC_",
            &[
                record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]),
                record(b"NPC_", 0, NPC_BASE.0, &[sub(b"EDID", z("Guard"))]),
            ]
            .concat(),
        ),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell_loaded, cell_far].concat()))),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "ProcLevel.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn query_num(g: &mut Game<'_>, expr: &str) -> f64 {
    let v = g
        .run_query(&format!("Begin Function {{}}\nSetFunctionValue ({expr})\nEnd\n"), RunCtx { self_ref: Some(FormId::PLAYER_REF), ..Default::default() })
        .unwrap_or_else(|e| panic!("{expr}: {e}"));
    match v {
        XVal::Num(n) => n,
        XVal::Ref(r) => f64::from(r),
        other => panic!("{expr}: unexpected {other:?}"),
    }
}

fn proc_level_refs(g: &mut Game<'_>, level: i32) -> Option<Vec<FormId>> {
    let size = query_num(g, &format!("ar_Size (GetActorsByProcessingLevel {level})")) as i32;
    if size < 0 {
        return None;
    }
    let mut out = Vec::with_capacity(size as usize);
    for i in 0..size {
        let id = query_num(g, &format!("(GetActorsByProcessingLevel {level})[{i}]")) as u32;
        out.push(FormId(id));
    }
    Some(out)
}

#[test]
fn level_zero_excludes_unloaded_package_actors_and_tracks_loaded_relocations_and_created_actors() {
    let f = fixture();
    let mut g = game(&f);
    g.loaded_cells.insert(CELL_LOADED);
    // Simulate a long playthrough where an unloaded actor previously chose an AI package.
    g.extra.entry(ACTOR_FAR_PKG).or_default().current_package = Some(PKG);

    // Level 0 must contain only enabled actors currently in loaded cells (not ACTOR_FAR_PKG or disabled ACTOR_DISABLED).
    assert_eq!(proc_level_refs(&mut g, 0), Some(vec![ACTOR_LOADED]));
    // Unloaded package actor belongs in level 3 alongside other enabled unloaded placed actors.
    assert_eq!(proc_level_refs(&mut g, 3), Some(vec![ACTOR_FAR_PKG, ACTOR_FAR_IDLE]));
    // Levels 1, 2, and unsupported -1 return ar_Null.
    assert_eq!(proc_level_refs(&mut g, 1), None);
    assert_eq!(proc_level_refs(&mut g, 2), None);
    assert_eq!(proc_level_refs(&mut g, -1), None);

    // Walking ACTOR_FAR_PKG into CELL_LOADED moves it from level 3 to level 0.
    g.set_actor_place(ACTOR_FAR_PKG, Some(CELL_LOADED), [10.0, 20.0, 0.0], 0.0).unwrap();
    assert_eq!(proc_level_refs(&mut g, 0), Some(vec![ACTOR_LOADED, ACTOR_FAR_PKG]));
    assert_eq!(proc_level_refs(&mut g, 3), Some(vec![ACTOR_FAR_IDLE]));

    // Moving ACTOR_LOADED out to unloaded CELL_FAR moves it out of level 0 and into level 3.
    g.set_actor_place(ACTOR_LOADED, Some(CELL_FAR), [0.0; 3], 0.0).unwrap();
    assert_eq!(proc_level_refs(&mut g, 0), Some(vec![ACTOR_FAR_PKG]));
    assert_eq!(proc_level_refs(&mut g, 3), Some(vec![ACTOR_LOADED, ACTOR_FAR_IDLE]));

    // Created actors in loaded cells appear in level 0; created actors in unloaded cells or deleted do not.
    let spawned_loaded = g.world.place(NPC_BASE, Some(CELL_LOADED), [0.0; 3], [0.0; 3], 1).unwrap();
    let spawned_far = g.world.place(NPC_BASE, Some(CELL_FAR), [0.0; 3], [0.0; 3], 1).unwrap();
    assert_eq!(proc_level_refs(&mut g, 0), Some(vec![ACTOR_FAR_PKG, spawned_loaded]));
    assert!(!proc_level_refs(&mut g, 0).unwrap().contains(&spawned_far));

    g.world.set_deleted(spawned_loaded, true).unwrap();
    assert_eq!(proc_level_refs(&mut g, 0), Some(vec![ACTOR_FAR_PKG]));
}

/// `loaded_processing_actors` as it was before the cell index: a walk of every reference
/// with run-time state. The oracle for the indexed version.
fn loaded_processing_actors_by_walk(g: &Game<'_>) -> std::collections::BTreeSet<FormId> {
    let mut out = std::collections::BTreeSet::new();
    if g.loaded_cells.is_empty() {
        return out;
    }
    let placed = g.world.placed;
    let is_placed_actor = |r: FormId| placed.get(r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
    for c in &g.loaded_cells {
        for &r in placed.by_cell.get(c).into_iter().flatten() {
            if is_placed_actor(r) {
                out.insert(r);
            }
        }
    }
    for (r, s) in g.world.changed() {
        if !s.cell.is_some_and(|c| g.loaded_cells.contains(&c)) {
            continue;
        }
        if r >= FormId::FIRST_DYNAMIC {
            if !s.deleted() && fnv_game::ai::is_actor_base(g.world.forms, s.base) {
                out.insert(r);
            }
        } else if is_placed_actor(r) {
            out.insert(r);
        }
    }
    out.retain(|&r| g.cell_of(r).is_some_and(|c| g.loaded_cells.contains(&c)));
    out
}

/// `GetActorsByProcessingLevel 3` as it was: a walk of every placed reference.
fn level_three_by_walk(g: &Game<'_>) -> Option<Vec<FormId>> {
    let high = loaded_processing_actors_by_walk(g);
    let on = |r: &FormId| g.world.is_enabled(*r).unwrap_or(false);
    let out: Vec<FormId> = g.world.placed.refs.iter().filter(|(r, p)| matches!(&p.sig, b"ACHR" | b"ACRE") && !high.contains(r) && on(r)).map(|(r, _)| *r).collect();
    (!out.is_empty()).then_some(out)
}

/// `loaded_refs_of` (GetLoadedTypeArray's references) as it was: a walk of every placed
/// reference for the persistent ones.
fn loaded_refs_of_by_walk(g: &Game<'_>, sig: [u8; 4]) -> Vec<FormId> {
    let mut refs: Vec<FormId> = g.loaded_cells.iter().flat_map(|&c| g.refs_in_cell(c, false)).collect();
    refs.extend(g.world.placed.refs.iter().filter(|&(&r, p)| p.sig == sig && g.persistent(r) && !g.world.peek(r).is_some_and(|s| s.deleted())).map(|(&r, _)| r));
    refs.sort();
    refs.dedup();
    refs.retain(|&r| super::ref_sig(g, r) == Some(sig));
    refs
}

/// The indexed lists against the walks they replace.
fn assert_same_as_walks(g: &mut Game<'_>, when: &str) {
    assert_eq!(super::loaded_processing_actors(g), loaded_processing_actors_by_walk(g), "level 0, {when}");
    let level_zero: Vec<FormId> = loaded_processing_actors_by_walk(g).into_iter().filter(|r| g.world.is_enabled(*r).unwrap_or(false)).collect();
    assert_eq!(proc_level_refs(g, 0), (!level_zero.is_empty()).then_some(level_zero), "GetActorsByProcessingLevel 0, {when}");
    let level_three = level_three_by_walk(g);
    assert_eq!(proc_level_refs(g, 3), level_three, "GetActorsByProcessingLevel 3, {when}");
    for sig in [*b"ACHR", *b"ACRE", *b"REFR"] {
        assert_eq!(super::loaded_refs_of(g, sig), loaded_refs_of_by_walk(g, sig), "{} references, {when}", String::from_utf8_lossy(&sig));
    }
}

/// GetActorsByProcessingLevel and GetLoadedTypeArray's reference lists read indexes
/// (the placed references by type, the references with state by cell) instead of walking
/// every reference, and give the same lists as the walks did, in the same order: with no
/// cell loaded, a cell loaded, a persistent actor far away, SetPersistent turning
/// persistence on and off, actors moving between cells, and created actors placed and
/// deleted [observed: 2026-12-12, the script profiler, 244 plugins: the walks cost
/// GetLoadedTypeArray 4.5 to 7.3 ms a call and GetActorsByProcessingLevel about 330 µs].
#[test]
fn indexed_reference_lists_match_the_walks_they_replace() {
    // Temporary children: persistence comes only from the record flag (and SetPersistent).
    let f = fixture_with_far_idle_flags(fnv_sim::refs::FLAG_PERSISTENT, TEMPORARY_CHILDREN);
    let mut g = game(&f);
    assert_same_as_walks(&mut g, "no cell loaded");
    // The persistent actor is listed from anywhere; the others only from a loaded cell.
    assert_eq!(super::loaded_refs_of(&g, *b"ACHR"), vec![ACTOR_FAR_IDLE]);

    g.loaded_cells.insert(CELL_LOADED);
    assert_same_as_walks(&mut g, "one cell loaded");
    assert_eq!(super::loaded_refs_of(&g, *b"ACHR"), vec![ACTOR_LOADED, ACTOR_DISABLED, ACTOR_FAR_IDLE]);

    // SetPersistent: on for an actor whose record is not persistent, off for one whose is.
    g.other.persistent_overrides.insert(ACTOR_FAR_PKG, true);
    g.other.persistent_overrides.insert(ACTOR_FAR_IDLE, false);
    assert_same_as_walks(&mut g, "SetPersistent changes");
    assert_eq!(super::loaded_refs_of(&g, *b"ACHR"), vec![ACTOR_LOADED, ACTOR_DISABLED, ACTOR_FAR_PKG]);
    g.other.persistent_overrides.clear();

    g.set_actor_place(ACTOR_FAR_PKG, Some(CELL_LOADED), [10.0, 20.0, 0.0], 0.0).unwrap();
    assert_same_as_walks(&mut g, "an actor walked into the loaded cell");
    g.set_actor_place(ACTOR_LOADED, Some(CELL_FAR), [0.0; 3], 0.0).unwrap();
    assert_same_as_walks(&mut g, "an actor walked out of it");

    let spawned_loaded = g.world.place(NPC_BASE, Some(CELL_LOADED), [0.0; 3], [0.0; 3], 1).unwrap();
    let _spawned_far = g.world.place(NPC_BASE, Some(CELL_FAR), [0.0; 3], [0.0; 3], 1).unwrap();
    assert_same_as_walks(&mut g, "created actors");
    g.world.set_deleted(spawned_loaded, true).unwrap();
    assert_same_as_walks(&mut g, "a created actor deleted");

    g.loaded_cells.insert(CELL_FAR);
    assert_same_as_walks(&mut g, "both cells loaded");
    g.loaded_cells.clear();
    assert_same_as_walks(&mut g, "no cell loaded again");
}
