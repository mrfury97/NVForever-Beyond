//! The per-frame walks over a playthrough's touched references follow the loaded cells
//! (#1992): their results stay those of the full walks they replace.

use crate::data::{ActorDef, GameData};
use crate::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::refs::PlacedRef;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use std::collections::BTreeSet;

const LOADED: FormId = FormId(0x9001);
/// Unloaded cells the playthrough left behind.
const AWAY: [FormId; 4] = [FormId(0x9002), FormId(0x9003), FormId(0x9004), FormId(0x9005)];
const BASE: FormId = FormId(0x9010);
const PACKAGE: FormId = FormId(0x9011);
const ITEM_BASE: FormId = FormId(0x9012);
const FIRST_ACTOR: u32 = 0x0001_0000;

fn placed(id: FormId, sig: &[u8; 4], base: FormId, cell: FormId) -> PlacedRef {
    PlacedRef {
        id,
        sig: *sig,
        edid: None,
        base,
        cell: Some(cell),
        stored_in: Some(cell),
        plugin: 0,
        flags: 0,
        in_persistent_group: false,
        pos: [0.0; 3],
        rot: [0.0; 3],
        scale: None,
        count: None,
        ammo: None,
        health: None,
        owner: None,
        lock: None,
        teleport: None,
        enable_parent: None,
        linked: None,
        patrol_idle: None,
        patrol_topic: None,
        merchant_container: None,
        marker_reputation: None,
        open_by_default: false,
        primitive: None,
        activate_parents: vec![],
        parent_activate_only: false,
        ignored_by_sandbox: false,
        prompt: None,
        radiation: None,
        radius: None,
        encounter_zone: None,
        level_modifier: None,
        map_marker: None,
        radio: None,
    }
}

/// Placed non-actors in the loaded cell; the rest of a fixture's are in unloaded ones.
const LOADED_ITEMS: u32 = 300;

/// A world of `away` placed actors in unloaded cells, a few in the loaded one, and
/// `items` placed non-actors.
fn fixture(away: u32, items: u32) -> (GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut forms = FormStore::build(&lo, &schema);
    let mut refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    data.actors.insert(BASE, ActorDef { packages: vec![PACKAGE], ..Default::default() });
    data.sigs.insert(BASE, *b"NPC_");
    forms.sigs.insert(BASE, *b"NPC_");
    data.sigs.insert(ITEM_BASE, *b"MISC");
    forms.sigs.insert(ITEM_BASE, *b"MISC");
    let mut add = |id: FormId, sig: &[u8; 4], base: FormId, cell: FormId| {
        refs.refs.insert(id, placed(id, sig, base, cell));
        refs.by_cell.entry(cell).or_default().push(id);
    };
    for i in 0..away {
        add(FormId(FIRST_ACTOR + i), b"ACHR", BASE, AWAY[i as usize % AWAY.len()]);
    }
    for i in 0..4 {
        add(FormId(FIRST_ACTOR + away + i), b"ACHR", BASE, LOADED);
    }
    for i in 0..items {
        add(FormId(0x0080_0000 + i), b"REFR", ITEM_BASE, if i < LOADED_ITEMS { LOADED } else { AWAY[i as usize % AWAY.len()] });
    }
    (data, forms, refs)
}

/// `package_actors` as it was before #1992: every moved and created reference walked,
/// then every `RefExtra`.
fn package_actors_full_walk(g: &Game) -> BTreeSet<FormId> {
    let placed = g.world.placed;
    let is_actor = |r: &FormId| placed.get(*r).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
    let mut out: BTreeSet<FormId> = BTreeSet::new();
    for c in &g.loaded_cells {
        out.extend(placed.by_cell.get(c).into_iter().flatten().filter(|r| is_actor(r)));
    }
    out.extend(g.moved.iter().filter(|r| is_actor(r)));
    out.extend(g.created_actors());
    out.retain(|r| g.cell_of(*r).is_some_and(|c| g.loaded_cells.contains(&c)));
    out.extend(g.extra.iter().filter(|(r, e)| e.current_package.is_some() && is_actor(r)).map(|(r, _)| *r));
    out
}

/// The moved references in `cells` as the full walk found them.
fn moved_in_full_walk(g: &Game, cells: &BTreeSet<FormId>) -> BTreeSet<FormId> {
    g.moved.iter().copied().filter(|&r| g.cell_of(r).is_some_and(|c| cells.contains(&c))).collect()
}

/// A long playthrough's state: `away` actors moved about the unloaded cells, half of
/// them once given a package; created actors left behind, some deleted; touched items;
/// and a few of each in the loaded cell.
fn play(g: &mut Game, away: u32) -> Vec<FormId> {
    g.loaded_cells.insert(LOADED);
    for i in 0..away {
        let r = FormId(FIRST_ACTOR + i);
        // Walked from its cell to the next unloaded one (`set_actor_place`).
        let to = AWAY[(i as usize + 1) % AWAY.len()];
        g.world.get(r).unwrap().cell = Some(to);
        g.moved.insert(r);
        if i % 2 == 0 {
            g.extra.entry(r).or_default().current_package = Some(PACKAGE);
        } else {
            g.extra.entry(r).or_default().package_due = Some(1.0);
        }
    }
    // Created actors: most left in unloaded cells, some of those deleted.
    let mut created = Vec::new();
    for i in 0..away / 4 {
        let cell = AWAY[i as usize % AWAY.len()];
        let r = g.create_at(BASE, Some(cell), [0.0; 3], [0.0; 3]).unwrap();
        if i % 3 == 0 {
            g.world.set_deleted(r, true).unwrap();
        }
        created.push(r);
    }
    // In the loaded cell: one walked in, one placed there that walked out, one created
    // there, one created there and deleted, one placed there in `moved` with no runtime
    // state (its cell's reset dropped it), and one walked in that runs a package.
    let walked_in = FormId(FIRST_ACTOR + 1);
    g.world.get(walked_in).unwrap().cell = Some(LOADED);
    let walked_out = FormId(FIRST_ACTOR + away);
    g.world.get(walked_out).unwrap().cell = Some(AWAY[0]);
    g.moved.insert(walked_out);
    let here = g.create_at(BASE, Some(LOADED), [0.0; 3], [0.0; 3]).unwrap();
    let gone = g.create_at(BASE, Some(LOADED), [0.0; 3], [0.0; 3]).unwrap();
    g.world.set_deleted(gone, true).unwrap();
    let stateless = FormId(FIRST_ACTOR + away + 1);
    g.moved.insert(stateless);
    let running = FormId(FIRST_ACTOR + 2);
    g.world.get(running).unwrap().cell = Some(LOADED);
    created.extend([here, gone]);
    // Items the player touched everywhere, in `extra` and in `moved`.
    for i in 0..away {
        let r = FormId(0x0080_0000 + i);
        g.extra.entry(r).or_default().marked_for_delete = false;
        if i % 5 == 0 || i < 40 {
            g.world.get(r).unwrap().pos = [1.0; 3];
            g.moved.insert(r);
        }
    }
    created
}

#[test]
fn package_actors_are_the_full_walks_on_a_long_playthrough() {
    let away = 3000;
    let (data, forms, refs) = fixture(away, away);
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    play(&mut g, away);
    let expected = package_actors_full_walk(&g);
    // Loaded: the four placed there but the one that walked out, the two that walked
    // in, the stateless one (counted with the placed), the created one not deleted; and
    // the 1500 that run a package, wherever they are.
    assert_eq!(expected.len(), 3 + 2 + 1 + (away as usize).div_ceil(2) - 1);
    // Before the `ExtraIndex` is first built: the walk over `extra`.
    assert!(!g.extra.index.initialized);
    assert_eq!(g.package_actors(), expected);
    // From the index.
    g.extra.refresh_index();
    assert_eq!(g.extra.index.packaged.len(), (away as usize).div_ceil(2));
    assert_eq!(g.package_actors(), expected);
    // Writes the index has not taken yet count.
    let newly = FormId(FIRST_ACTOR + 3);
    g.extra.entry(newly).or_default().current_package = Some(PACKAGE);
    g.extra.entry(FormId(FIRST_ACTOR)).or_default().current_package = None;
    let expected = package_actors_full_walk(&g);
    assert!(expected.contains(&newly) && !expected.contains(&FormId(FIRST_ACTOR)));
    assert_eq!(g.package_actors(), expected);
    g.extra.refresh_index();
    assert_eq!(g.package_actors(), expected);
}

#[test]
fn moved_references_in_cells_are_the_full_walks_either_way() {
    let away = 2000;
    let (data, forms, refs) = fixture(away, away);
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    play(&mut g, away);
    let loaded = g.loaded_cells.clone();
    // `moved` outgrows the loaded cell's placed references: the cell index answers.
    let placed_there = refs.by_cell[&LOADED].len();
    assert!(g.moved.len() > placed_there);
    let found = g.moved_in(&loaded);
    assert_eq!(found.len(), found.iter().collect::<BTreeSet<_>>().len());
    assert_eq!(found.into_iter().collect::<BTreeSet<_>>(), moved_in_full_walk(&g, &loaded));
    assert!(moved_in_full_walk(&g, &loaded).contains(&FormId(FIRST_ACTOR + away + 1)));
    // Every cell: more placed references than moved ones, so `moved` is walked.
    let all: BTreeSet<FormId> = AWAY.iter().copied().chain([LOADED]).collect();
    assert_eq!(g.moved_in(&all).into_iter().collect::<BTreeSet<_>>(), moved_in_full_walk(&g, &all));
    // The scripted references in the loaded cells take the same moved ones.
    let scripted: BTreeSet<FormId> = g.scripted_refs_in(&loaded).into_iter().collect();
    let expected: BTreeSet<FormId> = moved_in_full_walk(&g, &loaded).into_iter().filter(|&r| g.world.peek(r).is_none_or(|s| !s.deleted())).collect();
    assert_eq!(scripted, expected);
}

#[test]
fn effects_sync_takes_the_moved_actors_in_the_loaded_cells_alone() {
    let away = 1000;
    let (data, forms, refs) = fixture(away, away);
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    play(&mut g, away);
    let actors = g.effects_actors();
    assert!(actors.contains(&FormId(FIRST_ACTOR + 1)), "walked into the loaded cell");
    assert!(!actors.contains(&FormId(FIRST_ACTOR + 5)), "moved, in an unloaded cell");
    assert!(actors.iter().all(|&r| g.effects_loaded(r)));
}

/// `cargo test --release -p fnv-game --lib loaded_walks -- --ignored --nocapture`:
/// the cost of one `package_actors` call, the full walk against this one, as the
/// playthrough's touched actors grow.
#[test]
#[ignore = "micro-benchmark; prints timings"]
fn bench_package_actors_on_long_playthroughs() {
    for away in [1_000u32, 5_000, 20_000] {
        let (data, forms, refs) = fixture(away, away);
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        play(&mut g, away);
        g.extra.refresh_index();
        assert_eq!(g.package_actors(), package_actors_full_walk(&g));
        let runs = 200;
        let time = |f: &dyn Fn() -> usize| {
            let start = std::time::Instant::now();
            let mut n = 0;
            for _ in 0..runs {
                n += std::hint::black_box(f());
            }
            (start.elapsed() / runs, n)
        };
        let (full, _) = time(&|| package_actors_full_walk(&g).len());
        let (now, _) = time(&|| g.package_actors().len());
        let loaded = g.loaded_cells.clone();
        let (moved_full, _) = time(&|| moved_in_full_walk(&g, &loaded).len());
        let (moved_now, _) = time(&|| g.moved_in(&loaded).len());
        println!(
            "{away} touched actors (moved {}, extra {}): package_actors {full:?} -> {now:?}; moved in loaded cells {moved_full:?} -> {moved_now:?}",
            g.moved.len(),
            g.extra.len()
        );
    }
}
