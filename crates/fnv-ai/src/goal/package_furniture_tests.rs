use super::*;
use crate::furniture::Eligibility;
use fnv_esm::{LoadOrder, Schema};
use fnv_game::{GameData, game::GameConfig};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, World, refs::PlacedRef};
use std::{collections::BTreeMap, path::Path};

const ACTOR: FormId = FormId(0x800);
const MARKER: FormId = FormId(0x801);
const CHAIR: FormId = FormId(0x802);
const BED: FormId = FormId(0x803);
const CELL: FormId = FormId(0x810);
const NEXT: FormId = FormId(0x811);
const WORLD: FormId = FormId(0x812);

fn placed(id: FormId, cell: FormId, pos: [f32; 3]) -> PlacedRef {
    PlacedRef {
        id, cell: Some(cell), stored_in: Some(cell), pos,
        sig: *b"REFR", base: id, edid: None, plugin: 0, flags: 0,
        in_persistent_group: false, rot: [0.0; 3], scale: None, count: None,
        ammo: None, health: None, owner: None, lock: None, teleport: None,
        enable_parent: None, linked: None, patrol_idle: None, patrol_topic: None,
        merchant_container: None, marker_reputation: None, open_by_default: false,
        primitive: None, activate_parents: vec![], parent_activate_only: false, ignored_by_sandbox: false,
        prompt: None, radiation: None, radius: None, encounter_zone: None,
        level_modifier: None, map_marker: None, radio: None,
    }
}

fn with_furniture(exterior: bool, placed: &[PlacedRef], test: impl FnOnce(&Game, Space)) {
    let mut refs = RefTable::default();
    for r in placed {
        refs.by_cell.entry(r.cell.unwrap()).or_default().push(r.id);
        refs.refs.insert(r.id, r.clone());
    }
    let space = if exterior {
        refs.cell_world.extend([(CELL, WORLD), (NEXT, WORLD)]);
        refs.world_grid.insert(WORLD, BTreeMap::from([((0, 0), CELL), ((1, 0), NEXT)]));
        Space::World(WORLD.0)
    } else {
        Space::Interior(CELL.0)
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let functions = root.join("script/functions.json");
    let order = LoadOrder::new(&[]).unwrap();
    let mut data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(),
        &serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap(), &refs);
    data.furniture.extend([(CHAIR, furniture::SIT), (BED, furniture::SLEEP)]);
    let forms = FormStore::default();
    test(&fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig::default()), space);
}

fn package(ty: PackageType, kind: LocationKind, radius: i32) -> PackageDef {
    PackageDef { ty, location: Some(Location { kind, radius }), ..Default::default() }
}

fn choose(game: &Game, def: &PackageDef, at: Place) -> Option<FormId> {
    package_furniture(game, &crate::furniture::Held::default(), ACTOR, def, at, &mut Eligibility::default())
}

#[test]
fn eat_at_the_outer_edge_chooses_the_chair_at_the_package_centre() {
    let centre = [0.0; 3];
    with_furniture(false, &[placed(MARKER, CELL, centre), placed(CHAIR, CELL, centre)], |game, space| {
        let def = package(PackageType::Eat, LocationKind::NearReference(Some(MARKER)), 512);
        let at = Place { space, pos: [500.0, 0.0, 0.0] };
        assert_eq!(choose(game, &def, at), Some(CHAIR));

        // The caller retains the goal already resolved on package entry.
        let goal = Goal::Near { place: Place { space, pos: centre }, radius: 512.0, reference: Some(MARKER) };
        let def = package(PackageType::Eat, LocationKind::ObjectId(Some(MARKER)), 512);
        assert_eq!(package_furniture_at_goal(game, &crate::furniture::Held::default(), ACTOR, &def, at, Some(&goal), &mut Eligibility::default()), Some(CHAIR));
    });
}

#[test]
fn eat_in_cell_searches_the_entire_named_cell() {
    with_furniture(false, &[placed(CHAIR, CELL, [1800.0, 0.0, 300.0])], |game, space| {
        let def = package(PackageType::Eat, LocationKind::InCell(Some(CELL)), 32);
        assert_eq!(choose(game, &def, Place { space, pos: [0.0; 3] }), Some(CHAIR));
    });
}

#[test]
fn an_exterior_bed_and_chair_across_the_cell_border_are_in_range() {
    let point = [4000.0, 0.0, 0.0];
    with_furniture(true, &[
        placed(MARKER, CELL, point),
        placed(CHAIR, NEXT, [4160.0, 0.0, 0.0]),
        placed(BED, NEXT, [4200.0, 0.0, 0.0]),
    ], |game, space| {
        let at = Place { space, pos: point };
        for (ty, furniture) in [(PackageType::Eat, CHAIR), (PackageType::Sleep, BED)] {
            let def = package(ty, LocationKind::NearReference(Some(MARKER)), 256);
            assert_eq!(choose(game, &def, at), Some(furniture));
            let def = package(ty, LocationKind::InCell(Some(CELL)), 0);
            assert_eq!(choose(game, &def, at), None);
        }
    });
}

#[test]
fn a_positive_radius_excludes_a_chair_outside_it_even_if_beside_the_actor() {
    with_furniture(false, &[
        placed(MARKER, CELL, [0.0; 3]),
        placed(CHAIR, CELL, [80.0, 0.0, 0.0]),
    ], |game, space| {
        let def = package(PackageType::Eat, LocationKind::NearReference(Some(MARKER)), 64);
        assert_eq!(choose(game, &def, Place { space, pos: [64.0, 0.0, 0.0] }), None);
    });
}

#[test]
fn no_radius_uses_256_units_about_the_arrival_for_near_current() {
    with_furniture(false, &[placed(CHAIR, CELL, [256.0, 0.0, 0.0])], |game, space| {
        let def = package(PackageType::Eat, LocationKind::NearCurrent, 0);
        assert_eq!(choose(game, &def, Place { space, pos: [0.0; 3] }), Some(CHAIR));
        assert_eq!(choose(game, &def, Place { space, pos: [-1.0, 0.0, 0.0] }), None);
    });
}

#[test]
fn unresolved_explicit_locations_do_not_search_near_the_actor() {
    let pos = [0.0; 3];
    with_furniture(false, &[placed(ACTOR, CELL, pos), placed(CHAIR, CELL, pos)], |game, space| {
        let at = Place { space, pos };
        assert_eq!(choose(game, &package(PackageType::Eat, LocationKind::NearCurrent, 128), at), Some(CHAIR));
        for kind in [
            LocationKind::InCell(None),
            LocationKind::NearReference(None),
            LocationKind::NearReference(Some(MARKER)),
            LocationKind::NearLinked,
            LocationKind::ObjectId(Some(MARKER)),
        ] {
            assert_eq!(choose(game, &package(PackageType::Eat, kind, 128), at), None, "{kind:?}");
        }
    });
}

#[test]
fn a_radius_search_ranks_chairs_across_the_border_in_three_dimensions() {
    let point = [4090.0, 0.0, 0.0];
    let mut across = placed(FormId(0x804), NEXT, [4140.0, 0.0, 0.0]);
    across.base = CHAIR;
    with_furniture(true, &[
        placed(MARKER, CELL, point),
        placed(CHAIR, CELL, [4090.0, 0.0, 100.0]),
        across,
    ], |game, space| {
        let at = Place { space, pos: [4030.0, 0.0, 0.0] };
        let def = package(PackageType::Eat, LocationKind::NearReference(Some(MARKER)), 64);
        assert_eq!(choose(game, &def, at), Some(FormId(0x804)));
    });
}
