use crate::data::GameData;
use crate::game::{Game, GameConfig};
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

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

#[test]
fn extra_index_tracks_sparse_flags_across_cold_build_and_live_mutations() {
    let (data, forms, refs) = empty_game();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let a = FormId(0x0000_6001);
    let b = FormId(0x0000_6002);
    let c = FormId(0x0000_6003);

    // Pre-populate before lazy index initialization.
    g.extra.entry(a).or_default().teammate = true;
    g.extra.entry(a).or_default().marked_for_delete = true;
    g.extra.entry(b).or_default().burning = Some(5.0);

    assert_eq!(g.teammates_indexed(), vec![a]);
    assert_eq!(g.marked_for_delete_refs(), vec![a]);
    assert!(g.extra.index.initialized);
    assert!(g.extra.index.burning.contains(&b));

    // Live mutations after initialization stay synchronized.
    g.extra.entry(c).or_default().teammate = true;
    assert_eq!(g.teammates_indexed(), vec![a, c]);

    g.extra.entry(a).or_default().teammate = false;
    assert_eq!(g.teammates_indexed(), vec![c]);

    g.extra.entry(c).or_default().marked_for_delete = true;
    assert_eq!(g.marked_for_delete_refs(), vec![a, c]);

    g.extra.entry(b).or_default().burning = None;
    g.extra.refresh_index();
    assert!(g.extra.index.burning.is_empty());

    g.extra.get_mut(&c).unwrap().av_damage.insert(crate::actor_values::FATIGUE, 30.0);
    g.tick_knockouts(0.25);
    assert!(g.extra.get(&c).unwrap().av_damage[&crate::actor_values::FATIGUE] < 30.0);

    g.extra.remove(&c);
    assert!(g.teammates_indexed().is_empty());
    assert_eq!(g.marked_for_delete_refs(), vec![a]);
    assert!(g.extra.index.fatigue_damaged.is_empty());

    g.extra.values_mut().for_each(|e| e.marked_for_delete = false);
    assert!(g.marked_for_delete_refs().is_empty());

    // Knockouts & concussions stay fast when sparse sets are empty.
    assert!(g.tick_knockouts(0.016).is_empty());
    g.tick_concussions();
    assert!(g.destruction_tick(0.016).is_empty());
}

/// `Game::followers_of` with the index cold (the full walk of every `RefExtra`) and with
/// it up (the actors filed by package plus the references written since the refresh).
fn followers_both_ways(g: &mut Game, leader: FormId) -> Vec<FormId> {
    // A pending write must be seen before the refresh ...
    let pending = g.followers_of(leader);
    g.extra.refresh_index();
    assert!(g.extra.index.initialized);
    let indexed = g.followers_of(leader);
    // ... and after it.
    assert_eq!(pending, indexed, "pending writes and the refreshed index disagree");
    // `values_mut` takes the index down: the full walk.
    g.extra.values_mut().for_each(|_| {});
    assert!(!g.extra.index.initialized);
    let walked = g.followers_of(leader);
    assert_eq!(indexed, walked, "the index and the full walk disagree");
    g.extra.refresh_index();
    walked
}

/// `Game::teammates` the same two ways.
fn teammates_both_ways(g: &mut Game) -> Vec<FormId> {
    let pending = g.teammates();
    g.extra.refresh_index();
    let indexed = g.teammates();
    assert_eq!(pending, indexed, "pending writes and the refreshed index disagree");
    g.extra.values_mut().for_each(|_| {});
    let walked = g.teammates();
    assert_eq!(indexed, walked, "the index and the full walk disagree");
    g.extra.refresh_index();
    walked
}

/// GetFollowers and GetTeammates read the lazy `ExtraIndex` and give what the full walk
/// gives, in the same order, while packages, deaths, presence, removals and package
/// changes by script come and go [observed: 2026-12-12, the script profiler,
/// `getfollowers` 80 to 90 µs and `getteammates` 90 µs a call on a 244-plugin load order].
#[test]
fn followers_and_teammates_from_the_index_match_the_full_walk() {
    use crate::data::ActorDef;
    use crate::package::{PackageDef, PackageType, Target, TargetKind};

    let player = FormId::PLAYER_REF;
    let to_player = Some(Target { kind: TargetKind::Reference(Some(player)), count_distance: 0 });
    let (mut data, mut forms, refs) = empty_game();
    let cell = FormId(0x9001);
    let follow = FormId(0x9002);
    let wander = FormId(0x9003);
    let accompany = FormId(0x9004);
    let base = FormId(0x9005);
    data.package_defs.insert(follow, PackageDef { ty: PackageType::Follow, target: to_player, ..PackageDef::default() });
    data.package_defs.insert(wander, PackageDef { ty: PackageType::Wander, ..PackageDef::default() });
    data.package_defs.insert(accompany, PackageDef { ty: PackageType::Accompany, target: to_player, ..PackageDef::default() });
    data.actors.insert(base, ActorDef::default());
    data.sigs.insert(base, *b"NPC_");
    forms.sigs.insert(base, *b"NPC_");
    // A script's change of the Wander package into a Follow package (`package_overrides`).
    let wander_follows = PackageDef { ty: PackageType::Follow, target: to_player, ..PackageDef::default() };
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.loaded_cells.insert(cell);
    let [a, b, c, d, e] = std::array::from_fn::<_, 5, _>(|_| g.create_at(base, Some(cell), [0.0; 3], [0.0; 3]).unwrap());
    let mut sorted = vec![a, b, c, d, e];
    sorted.sort_unstable();
    assert_eq!(sorted, vec![a, b, c, d, e], "created in FormID order");

    // Before the index is ever built: the full walk.
    g.extra.entry(a).or_default().current_package = Some(follow);
    g.extra.entry(b).or_default().current_package = Some(wander);
    g.extra.entry(c).or_default().current_package = Some(accompany);
    g.extra.entry(d).or_default().current_package = Some(follow);
    g.extra.entry(d).or_default().dead = true;
    assert!(!g.extra.index.initialized);
    assert_eq!(g.followers_of(player), vec![a, c]);
    assert_eq!(followers_both_ways(&mut g, player), vec![a, c]);
    assert_eq!(g.extra.index.by_package[&follow].iter().copied().collect::<Vec<_>>(), vec![a, d]);
    assert_eq!(g.extra.index.package_of.get(&b), Some(&wander));
    // Nobody follows another leader.
    assert!(followers_both_ways(&mut g, a).is_empty());

    // A package chosen after the refresh counts at once, and is filed again.
    g.extra.entry(b).or_default().current_package = Some(follow);
    assert_eq!(followers_both_ways(&mut g, player), vec![a, b, c]);
    assert!(!g.extra.index.by_package.contains_key(&wander), "an empty package's list goes");
    assert_eq!(g.extra.index.package_of.get(&b), Some(&follow));

    // A package let go of leaves the index; the dead one comes back to life.
    g.extra.get_mut(&a).unwrap().current_package = None;
    g.extra.get_mut(&d).unwrap().dead = false;
    assert_eq!(followers_both_ways(&mut g, player), vec![b, c, d]);
    assert_eq!(g.extra.index.package_of.get(&a), None);

    // A package whose definition a script turned into a Follow package: read now.
    g.extra.entry(e).or_default().current_package = Some(wander);
    assert_eq!(followers_both_ways(&mut g, player), vec![b, c, d]);
    g.package_overrides.insert(wander, &wander_follows);
    assert_eq!(followers_both_ways(&mut g, player), vec![b, c, d, e]);
    g.package_overrides.remove(&wander);

    // A disabled actor is not present; a removed one has no package.
    g.world.set_enabled(c, false).unwrap();
    g.extra.remove(&d);
    assert_eq!(followers_both_ways(&mut g, player), vec![b]);
    assert_eq!(g.extra.index.package_of.get(&d), None);

    // GetTeammates: the flag, a death, a mod companion with and without a `RefExtra`.
    assert!(teammates_both_ways(&mut g).is_empty());
    g.extra.entry(a).or_default().teammate = true;
    g.extra.entry(c).or_default().teammate = true;
    g.extra.entry(c).or_default().dead = true;
    assert_eq!(teammates_both_ways(&mut g), vec![a]);
    g.companions.mod_companions.insert(b, Default::default());
    g.companions.mod_companions.insert(FormId(0x9100), Default::default());
    g.companions.mod_companions.insert(player, Default::default());
    let mut want = vec![a, b, FormId(0x9100)];
    want.sort_unstable();
    assert_eq!(teammates_both_ways(&mut g), want, "in FormID order");
    g.extra.get_mut(&a).unwrap().teammate = false;
    g.extra.entry(b).or_default().dead = true;
    assert_eq!(teammates_both_ways(&mut g), vec![FormId(0x9100)]);
}

/// The destroyed references from the index match the walk of every `RefExtra`: with a write
/// the index has not taken yet, after it has, and with the index down.
#[test]
fn destroyed_refs_from_the_index_match_the_full_walk() {
    use std::collections::HashSet;

    fn both_ways(g: &mut Game, want: &[FormId]) {
        let want: HashSet<FormId> = want.iter().copied().collect();
        assert_eq!(g.destroyed_refs(), want, "a pending write");
        g.extra.refresh_index();
        assert!(g.extra.index.initialized);
        assert_eq!(g.destroyed_refs(), want, "the refreshed index");
        g.extra.values_mut().for_each(|_| {});
        assert!(!g.extra.index.initialized);
        assert_eq!(g.destroyed_refs(), want, "the full walk");
        g.extra.refresh_index();
    }

    let (data, forms, refs) = empty_game();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    let [a, b, c] = [0x6001, 0x6002, 0x6003].map(FormId);
    both_ways(&mut g, &[]);
    g.extra.entry(a).or_default().destroyed = true;
    g.extra.entry(b).or_default().teammate = true;
    both_ways(&mut g, &[a]);
    g.extra.entry(c).or_default().destroyed = true;
    both_ways(&mut g, &[a, c]);
    g.extra.get_mut(&a).unwrap().destroyed = false;
    both_ways(&mut g, &[c]);
    g.extra.remove(&c);
    both_ways(&mut g, &[]);
    g.extra.values_mut().for_each(|e| e.destroyed = true);
    both_ways(&mut g, &[a, b]);
}

#[test]
fn newly_eligible_actors_choose_at_the_next_periodic_scan_in_form_id_order() {
    use crate::{data::ActorDef, package::PackageDef, trace::EventKind};

    let (mut data, mut forms, refs) = empty_game();
    let cell = FormId(0x8001);
    let package = FormId(0x8002);
    let base = FormId(0x8003);
    data.package_defs.insert(package, PackageDef::default());
    data.actors.insert(base, ActorDef { packages: vec![package], ..Default::default() });
    data.sigs.insert(base, *b"NPC_");
    forms.sigs.insert(base, *b"NPC_");
    let cfg = GameConfig { package_interval: Some(10.0), ..Default::default() };
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), cfg);
    g.loaded_cells.insert(cell);
    g.time = 1.0;
    g.tick_packages();
    assert_eq!(g.package_scan_due, 11.0);

    let actors = std::array::from_fn::<_, 4, _>(|_| g.create_at(base, Some(cell), [0.0; 3], [0.0; 3]).unwrap());
    let [_, enabled, resurrected, unpaused] = actors;
    g.world.set_enabled(enabled, false).unwrap();
    g.extra.entry(resurrected).or_default().dead = true;
    g.extra.entry(unpaused).or_default().ai_off = true;

    g.time = 5.0;
    crate::functions::refs::enable_ref(&mut g, enabled, false).unwrap();
    g.resurrect(resurrected, false);
    g.extra.entry(unpaused).or_default().ai_off = false;
    let chosen = |g: &Game| {
        g.events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::PackageChosen { actor, package: Some(p) } if p == package => Some(actor),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    g.tick_packages();
    assert!(chosen(&g).is_empty());
    assert_eq!(g.package_scan_due, 11.0);

    g.time = 11.0;
    g.tick_packages();
    assert_eq!(chosen(&g), actors);
}

/// An actor a script created (PlaceAtMe) that runs a package stays in the periodic choice
/// once it is in an unloaded cell, as a placed actor does; one that runs none does not,
/// and a deleted one leaves it (#7046).
#[test]
fn unloaded_created_actors_running_a_package_stay_in_the_periodic_choice() {
    use crate::{data::ActorDef, package::PackageDef};

    let (mut data, mut forms, refs) = empty_game();
    let (cell, far) = (FormId(0x8001), FormId(0x8004));
    let package = FormId(0x8002);
    let base = FormId(0x8003);
    data.package_defs.insert(package, PackageDef::default());
    data.actors.insert(base, ActorDef { packages: vec![package], ..Default::default() });
    data.sigs.insert(base, *b"NPC_");
    forms.sigs.insert(base, *b"NPC_");
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.loaded_cells.insert(cell);
    let running = g.create_at(base, Some(far), [0.0; 3], [0.0; 3]).unwrap();
    let idle = g.create_at(base, Some(far), [0.0; 3], [0.0; 3]).unwrap();
    g.extra.entry(running).or_default().current_package = Some(package);

    let actors = g.package_actors();
    assert!(actors.contains(&running), "an unloaded created actor running a package");
    assert!(!actors.contains(&idle), "an unloaded created actor running none");

    g.world.set_deleted(running, true).unwrap();
    assert!(!g.package_actors().contains(&running), "a deleted created actor");
}
