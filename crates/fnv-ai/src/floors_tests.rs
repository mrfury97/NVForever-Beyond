//! Furniture and idle markers on another floor of the cell (#7367): a package of the whole
//! cell ("in cell") uses every floor of it, one with a radius keeps to the actor's floor.

use super::*;
use crate::furniture::Eligibility;
use fnv_esm::{LoadOrder, Schema};
use fnv_game::package::{furniture, Location, LocationKind, PackageType};
use fnv_game::{game::GameConfig, GameData};
use fnv_nav::Space;
use fnv_script::FunctionTable;
use fnv_sim::refs::PlacedRef;
use fnv_sim::{FormStore, RefTable, World};
use std::path::Path;

const CELL: FormId = FormId(0x800);
const ACTOR: FormId = FormId(0x801);
const PACKAGE: FormId = FormId(0x802);
const BED: FormId = FormId(0x810);
const CHAIR: FormId = FormId(0x811);
const AT: Place = Place { space: Space::Interior(0x800), pos: [0.0; 3] };

pub(super) fn placed(id: FormId, base: FormId, pos: [f32; 3]) -> PlacedRef {
    PlacedRef {
        id,
        sig: *b"REFR",
        edid: None,
        base,
        cell: Some(CELL),
        stored_in: Some(CELL),
        plugin: 0,
        flags: 0,
        in_persistent_group: false,
        pos,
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

/// A game whose interior cell holds `objects` (reference, base, position); the actor
/// stands at the origin.
fn with_cell(objects: &[(u32, FormId, [f32; 3])], test: impl FnOnce(&Game)) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let functions = root.join("schemas/script/functions.json");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let order = LoadOrder::new(&[]).unwrap();
    let mut refs = RefTable::default();
    for &(id, base, pos) in objects {
        refs.refs.insert(FormId(id), placed(FormId(id), base, pos));
        refs.by_cell.entry(CELL).or_default().push(FormId(id));
    }
    let mut data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(),
        &serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap(), &refs);
    data.furniture.insert(BED, furniture::SLEEP);
    data.furniture.insert(CHAIR, furniture::SIT);
    let forms = FormStore::default();
    let game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig::default());
    test(&game);
}

fn sleep_package(kind: LocationKind, radius: i32) -> PackageDef {
    PackageDef { ty: PackageType::Sleep, location: Some(Location { kind, radius }), ..Default::default() }
}

fn bed_for(game: &Game, def: &PackageDef) -> Option<FormId> {
    goal::package_furniture(game, &crate::furniture::Held::default(), ACTOR, def, AT, &mut Eligibility::default())
}

#[test]
fn an_in_cell_sleep_package_finds_the_bed_a_floor_up() {
    with_cell(&[(0x900, BED, [64.0, 0.0, 400.0])], |game| {
        assert_eq!(bed_for(game, &sleep_package(LocationKind::InCell(Some(CELL)), 0)), Some(FormId(0x900)));
    });
    // Downstairs too.
    with_cell(&[(0x900, BED, [64.0, 0.0, -400.0])], |game| {
        assert_eq!(bed_for(game, &sleep_package(LocationKind::InCell(Some(CELL)), 0)), Some(FormId(0x900)));
    });
}

#[test]
fn a_sleep_package_with_a_radius_keeps_to_the_actors_floor() {
    with_cell(&[(0x900, BED, [64.0, 0.0, 400.0])], |game| {
        assert_eq!(bed_for(game, &sleep_package(LocationKind::NearCurrent, 1024)), None);
    });
    with_cell(&[(0x900, BED, [64.0, 0.0, 150.0])], |game| {
        assert_eq!(bed_for(game, &sleep_package(LocationKind::NearCurrent, 1024)), Some(FormId(0x900)));
    });
}

#[test]
fn an_in_cell_sleep_package_prefers_the_bed_on_the_actors_floor() {
    // Straight overhead (0 across, 400 away) and across the room (350 across and away):
    // nearest across the floor alone, the one upstairs would win.
    with_cell(&[(0x900, BED, [0.0, 0.0, 400.0]), (0x901, BED, [350.0, 0.0, 0.0])], |game| {
        assert_eq!(bed_for(game, &sleep_package(LocationKind::InCell(Some(CELL)), 0)), Some(FormId(0x901)));
    });
}

#[test]
fn an_in_cell_sandbox_finds_the_objects_a_floor_up_and_a_radius_one_does_not() {
    let objects = [(0x900, BED, [64.0, 0.0, 400.0]), (0x901, CHAIR, [128.0, 0.0, -400.0]), (0x902, CHAIR, [32.0, 0.0, 0.0])];
    with_cell(&objects, |game| {
        let ids = |s: &Sandbox| s.objects(game, &crate::furniture::Held::default(), &Eligibility::default(), AT).into_iter().map(|o| o.0).collect::<Vec<_>>();
        let def = PackageDef { ty: PackageType::Sandbox, ..Default::default() };
        let in_cell = Sandbox::start(game, ACTOR, PACKAGE, &def, &Goal::Inside { space: AT.space, at: AT }, AT);
        assert!(in_cell.radius.is_infinite());
        assert_eq!(ids(&in_cell), [FormId(0x900), FormId(0x901), FormId(0x902)]);
        let near = Sandbox::start(game, ACTOR, PACKAGE, &def, &Goal::Near { place: AT, radius: 1024.0, reference: None }, AT);
        assert_eq!(ids(&near), [FormId(0x902)]);
    });
}

#[test]
fn the_height_cap_is_lifted_only_for_the_whole_cell() {
    assert!(goal::on_reachable_floor(f32::INFINITY, 400.0));
    assert!(goal::on_reachable_floor(f32::INFINITY, -4000.0));
    assert!(goal::on_reachable_floor(512.0, 199.0));
    assert!(!goal::on_reachable_floor(512.0, 400.0));
    assert!(!goal::on_reachable_floor(4096.0, -200.0));
}
