//! Bed ownership in the beds an actor chooses for itself (#5582): a sandbox at night and a
//! Sleep package's search take a bed that nobody owns, that the actor owns, or that a
//! faction it is in owns at the rank asked for; never one another NPC, a faction the actor
//! is not in, or the player owns. A reference with no owner of its own takes its cell's.
//! What a Sleep package names is used whoever owns it.
//! The original: docs/spec-notes/npc-behaviour-compare.md §17.3; the rule:
//! docs/spec-notes/furniture.md §10.

use super::floors_tests::placed;
use super::*;
use crate::furniture::Eligibility;
use fnv_esm::{LoadOrder, Schema};
use fnv_game::crime::CellDef;
use fnv_game::package::{furniture, Location, LocationKind, PackageType};
use fnv_game::{game::GameConfig, GameData};
use fnv_nav::Space;
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, World};
use std::path::Path;

const CELL: FormId = FormId(0x800);
const ACTOR: FormId = FormId(0x801);
const PACKAGE: FormId = FormId(0x802);
const ACTOR_BASE: FormId = FormId(0x803);
const OTHER_NPC: FormId = FormId(0x804);
const FACTION: FormId = FormId(0x805);
const BED: FormId = FormId(0x810);
const CHAIR: FormId = FormId(0x811);
const NEAR_BED: FormId = FormId(0x900);
const FAR_BED: FormId = FormId(0x901);
const SEAT: FormId = FormId(0x902);
const AT: Place = Place { space: Space::Interior(0x800), pos: [0.0; 3] };

/// Who owns a bed, as the reference's XOWN (and XRNK) carries it.
#[derive(Clone, Copy)]
enum Owner {
    Nobody,
    Npc(FormId),
    Faction(FormId, Option<i32>),
}

/// The world for one case: a near bed owned by `near` and a far one nobody owns, the
/// actor (base `ACTOR_BASE`) at the origin in `FACTION` at `rank` (none: not in it), and
/// the cell owned by `cell`.
struct Case {
    near: Owner,
    rank: Option<i8>,
    cell: Option<FormId>,
    far_bed: bool,
    /// A chair beside the actor, owned by this NPC.
    chair: Option<FormId>,
}

impl Case {
    fn new(near: Owner) -> Case {
        Case { near, rank: None, cell: None, far_bed: true, chair: None }
    }

    fn run<T>(&self, test: impl FnOnce(&Game) -> T) -> T {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let functions = root.join("schemas/script/functions.json");
        let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
        let order = LoadOrder::new(&[]).unwrap();
        let mut refs = RefTable::default();
        let mut near = placed(NEAR_BED, BED, [64.0, 0.0, 0.0]);
        near.owner = match self.near {
            Owner::Nobody => None,
            Owner::Npc(o) | Owner::Faction(o, _) => Some(o),
        };
        let mut objects = vec![near];
        if self.far_bed {
            objects.push(placed(FAR_BED, BED, [400.0, 0.0, 0.0]));
        }
        if let Some(owner) = self.chair {
            let mut chair = placed(SEAT, CHAIR, [32.0, 0.0, 0.0]);
            chair.owner = Some(owner);
            objects.push(chair);
        }
        for p in objects {
            refs.by_cell.entry(CELL).or_default().push(p.id);
            refs.refs.insert(p.id, p);
        }
        // The actor: placed, so that its base is known, and not among the cell's objects.
        let mut actor = placed(ACTOR, ACTOR_BASE, [0.0; 3]);
        actor.sig = *b"ACHR";
        refs.refs.insert(ACTOR, actor);
        let mut data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(),
            &serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap(), &refs);
        data.furniture.insert(BED, furniture::SLEEP);
        data.furniture.insert(CHAIR, furniture::SIT);
        data.sigs.insert(ACTOR_BASE, *b"NPC_");
        data.sigs.insert(OTHER_NPC, *b"NPC_");
        data.sigs.insert(FACTION, *b"FACT");
        if let Owner::Faction(_, Some(rank)) = self.near {
            data.owner_ranks.insert(NEAR_BED, rank);
        }
        if let Some(owner) = self.cell {
            data.cells.insert(CELL, CellDef { owner: Some(owner), interior: true, ..Default::default() });
        }
        let forms = FormStore::default();
        let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, Default::default()), GameConfig::default());
        if let Some(rank) = self.rank {
            game.extra.entry(ACTOR).or_default().factions.insert(FACTION, rank);
        }
        test(&game)
    }

    /// The bed a sandbox in its sleep window sends the actor to.
    fn sandbox_bed(&self) -> Option<FormId> {
        self.run(|game| {
            let def = PackageDef { ty: PackageType::Sandbox, ..Default::default() };
            let mut s = Sandbox::start(game, ACTOR, PACKAGE, &def, &Goal::Inside { space: AT.space, at: AT }, AT);
            // No calendar in this world: the hour reads as 12, inside this window.
            s.sleep = (11.0, 2.0);
            let nav = NavGraph::default();
            match s.next(game, &nav, &crate::furniture::Held::default(), ACTOR, AT, &mut Eligibility::default()).doing {
                Doing::Sleeping(bed) => Some(bed),
                _ => None,
            }
        })
    }

    /// The bed a Sleep package's search finds in the cell.
    fn sleep_package_bed(&self) -> Option<FormId> {
        self.run(|game| {
            let def = PackageDef { ty: PackageType::Sleep, location: Some(Location { kind: LocationKind::InCell(Some(CELL)), radius: 0 }), ..Default::default() };
            goal::package_furniture(game, &crate::furniture::Held::default(), ACTOR, &def, AT, &mut Eligibility::default())
        })
    }

    /// Both searches agree; their answer.
    fn bed(&self) -> Option<FormId> {
        let (a, b) = (self.sandbox_bed(), self.sleep_package_bed());
        assert_eq!(a, b, "the sandbox and the Sleep package chose differently");
        a
    }
}

#[test]
fn an_unowned_bed_is_open() {
    assert_eq!(Case::new(Owner::Nobody).bed(), Some(NEAR_BED));
}

#[test]
fn the_actors_own_bed_is_open() {
    assert_eq!(Case::new(Owner::Npc(ACTOR_BASE)).bed(), Some(NEAR_BED));
    // Owned by the reference itself (SetOwnership on a unique actor's reference).
    assert_eq!(Case::new(Owner::Npc(ACTOR)).bed(), Some(NEAR_BED));
}

#[test]
fn another_npcs_bed_is_passed_over_for_a_farther_free_one() {
    // owned_bed_sandbox: the settler never took Doc Mitchell's beds.
    assert_eq!(Case::new(Owner::Npc(OTHER_NPC)).bed(), Some(FAR_BED));
    // With no other bed, none: the actor goes on with its other choices.
    assert_eq!(Case { far_bed: false, ..Case::new(Owner::Npc(OTHER_NPC)) }.bed(), None);
}

#[test]
fn the_players_bed_is_not_an_npcs() {
    assert_eq!(Case::new(Owner::Npc(FormId::PLAYER_BASE)).bed(), Some(FAR_BED));
}

#[test]
fn a_faction_bed_is_open_to_its_members_at_the_rank_asked() {
    // A member, no rank asked.
    assert_eq!(Case { rank: Some(0), ..Case::new(Owner::Faction(FACTION, None)) }.bed(), Some(NEAR_BED));
    // Not a member.
    assert_eq!(Case::new(Owner::Faction(FACTION, None)).bed(), Some(FAR_BED));
    // A member below the rank the reference asks for, then at it.
    assert_eq!(Case { rank: Some(1), ..Case::new(Owner::Faction(FACTION, Some(2))) }.bed(), Some(FAR_BED));
    assert_eq!(Case { rank: Some(2), ..Case::new(Owner::Faction(FACTION, Some(2))) }.bed(), Some(NEAR_BED));
}

#[test]
fn a_bed_with_no_owner_of_its_own_takes_its_cells() {
    // Both beds carry no XOWN; the cell is another NPC's: neither is open.
    assert_eq!(Case { cell: Some(OTHER_NPC), ..Case::new(Owner::Nobody) }.bed(), None);
    // The actor's own cell, and its faction's.
    assert_eq!(Case { cell: Some(ACTOR_BASE), ..Case::new(Owner::Nobody) }.bed(), Some(NEAR_BED));
    assert_eq!(Case { cell: Some(FACTION), rank: Some(0), ..Case::new(Owner::Nobody) }.bed(), Some(NEAR_BED));
    // The bed's own owner wins over the cell's.
    assert_eq!(Case { cell: Some(OTHER_NPC), ..Case::new(Owner::Npc(ACTOR_BASE)) }.bed(), Some(NEAR_BED));
}

#[test]
fn a_bed_the_package_names_is_used_whoever_owns_it() {
    let bed = Case::new(Owner::Npc(OTHER_NPC)).run(|game| {
        let def = PackageDef { ty: PackageType::Sleep, location: Some(Location { kind: LocationKind::NearReference(Some(NEAR_BED)), radius: 0 }), ..Default::default() };
        goal::package_furniture(game, &crate::furniture::Held::default(), ACTOR, &def, AT, &mut Eligibility::default())
    });
    assert_eq!(bed, Some(NEAR_BED));
}

#[test]
fn an_eat_packages_seat_is_not_held_to_its_owner() {
    // The rule is for beds: in run A the settler sat in the chairs of Doc Mitchell's house.
    let seat = Case { chair: Some(OTHER_NPC), ..Case::new(Owner::Nobody) }.run(|game| {
        let def = PackageDef { ty: PackageType::Eat, location: Some(Location { kind: LocationKind::NearCurrent, radius: 0 }), ..Default::default() };
        goal::package_furniture(game, &crate::furniture::Held::default(), ACTOR, &def, AT, &mut Eligibility::default())
    });
    assert_eq!(seat, Some(SEAT));
}
