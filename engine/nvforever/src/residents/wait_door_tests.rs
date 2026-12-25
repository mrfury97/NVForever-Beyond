use super::{Clock, LoadDoorUse, Residents};
use bevy::{ecs::system::RunSystemOnce, prelude::*};
use fnv_esm::raw::{Subrecord, write_subrecords};
use fnv_game::package::type_flags;
use fnv_nav::record::{DoorLink, NavMeshRecord, Triangle, tri_flags};
use fnv_nav::{NavGraph, Space};
use fnv_sim::FormId;
use nvf_play::world_sounds::DoorPassed;

const CELL: u32 = 0x810;
const NPC: FormId = FormId(0x811);
const BED: FormId = FormId(0x812);
const NPC_BASE: u32 = 0x820;
const BED_BASE: u32 = 0x821;
const PACKAGE: u32 = 0x822;
const DOOR: u32 = 0x830;
const OTHER_DOOR: u32 = 0x831;
const HOUR: FormId = FormId(0x843);
const DAYS: FormId = FormId(0x844);
const START: [f32; 3] = [50.0, 50.0, 0.0];
const LANDING: [f32; 3] = [650.0, 50.0, 0.0];
const BED_AT: [f32; 3] = [850.0, 50.0, 0.0];
const SPACE: Space = Space::Interior(CELL);

fn sub(sig: &[u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord {
        sig: *sig,
        data: data.into(),
        extended: false,
    }
}

fn record(sig: &[u8; 4], id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let data = write_subrecords(subs);
    [
        &sig[..],
        &(data.len() as u32).to_le_bytes(),
        &[0; 4],
        &id.to_le_bytes(),
        &[0; 4],
        &15u16.to_le_bytes(),
        &[0; 2],
        &data,
    ]
    .concat()
}

fn group(label: [u8; 4], kind: u32, body: &[u8]) -> Vec<u8> {
    [
        &b"GRUP"[..],
        &((24 + body.len()) as u32).to_le_bytes(),
        &label,
        &kind.to_le_bytes(),
        &[0; 8],
        body,
    ]
    .concat()
}

fn placed(sig: &[u8; 4], id: FormId, base: u32, at: [f32; 3]) -> Vec<u8> {
    let data = [
        at[0].to_le_bytes(),
        at[1].to_le_bytes(),
        at[2].to_le_bytes(),
        [0; 4],
        [0; 4],
        [0; 4],
    ]
    .concat();
    record(
        sig,
        id.0,
        &[sub(b"NAME", base.to_le_bytes()), sub(b"DATA", data)],
    )
}

fn plugin() -> fnv_esm::Plugin {
    let header = record(
        b"TES4",
        0,
        &[sub(
            b"HEDR",
            [1.34f32.to_le_bytes(), [0; 4], 0x900u32.to_le_bytes()].concat(),
        )],
    );
    let globals = [
        (0x840, b"GameYear\0".as_slice(), 2281.0f32),
        (0x841, b"GameMonth\0", 9.0),
        (0x842, b"GameDay\0", 19.0),
        (HOUR.0, b"GameHour\0", 16.5),
        (DAYS.0, b"GameDaysPassed\0", 5.7),
    ]
    .into_iter()
    .flat_map(|(id, name, value)| {
        record(
            b"GLOB",
            id,
            &[
                sub(b"EDID", name),
                sub(b"FNAM", b"f"),
                sub(b"FLTV", value.to_le_bytes()),
            ],
        )
    })
    .collect::<Vec<_>>();
    let flags = type_flags::NO_WANDERING
        | type_flags::NO_EATING
        | type_flags::NO_CONVERSATION
        | type_flags::NO_IDLE_MARKERS;
    let package = record(
        b"PACK",
        PACKAGE,
        &[
            sub(
                b"PKDT",
                [
                    [0; 4].as_slice(),
                    &[12, 0, 0, 0],
                    &flags.to_le_bytes(),
                    &[0; 2],
                ]
                .concat(),
            ),
            sub(
                b"PLDT",
                [3i32.to_le_bytes(), [0; 4], 1200i32.to_le_bytes()].concat(),
            ),
            sub(b"PSDT", [0xFF, 0xFF, 0, 0xFF, 0, 0, 0, 0]),
        ],
    );
    let person = record(b"NPC_", NPC_BASE, &[sub(b"PKID", PACKAGE.to_le_bytes())]);
    let bed = record(
        b"FURN",
        BED_BASE,
        &[sub(b"MNAM", 0x8000_0001u32.to_le_bytes())],
    );
    let refs = [
        placed(b"ACHR", NPC, NPC_BASE, START),
        placed(b"REFR", BED, BED_BASE, BED_AT),
    ]
    .concat();
    let cell = [
        record(
            b"CELL",
            CELL,
            &[sub(b"DATA", [1]), sub(b"EDID", b"WaitDoorCell\0")],
        ),
        group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs)),
    ]
    .concat();
    let data = [
        header,
        group(*b"GLOB", 0, &globals),
        group(*b"PACK", 0, &package),
        group(*b"NPC_", 0, &person),
        group(*b"FURN", 0, &bed),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ]
    .concat();
    fnv_esm::Plugin::parse(&data, "WaitDoor.esm".into()).unwrap()
}

fn island(form_id: u32, x: f32, door: u32) -> NavMeshRecord {
    NavMeshRecord {
        form_id,
        vertices: vec![[x, 0.0, 0.0], [x + 450.0, 0.0, 0.0], [x, 450.0, 0.0]],
        triangles: vec![Triangle {
            v: [0, 1, 2],
            edges: [-1; 3],
            flags: tri_flags::DOOR,
            cover: 0,
        }],
        door_links: vec![DoorLink { door, triangle: 0 }],
        ..Default::default()
    }
}

#[test]
fn wait_started_sandbox_walk_through_a_load_door_emits_no_door_passed() {
    let mut script = nvf_play::script::fixtures::over_plugins(&[plugin()]);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.menu = Some(nvf_play::script::MENU_SLEEP_WAIT);
    let world = crate::outfits::tests::empty_world_data();
    let clock = Clock {
        hour: Some(16.5),
        days_passed: Some(5.7),
        rate: 0.0,
    };
    let mut residents = Residents::build(&world, &[], clock, 100.0, true).unwrap();
    residents.core.prepare(game, true);
    residents.core.ai.add(game, NPC).unwrap();

    let start = island(1, 0.0, DOOR);
    let end = island(2, 600.0, OTHER_DOOR);
    let input = [
        (&start, Some(CELL), Some(SPACE)),
        (&end, Some(CELL), Some(SPACE)),
    ];
    let mut nav = crate::nav::NavState::without_graph();
    let mut graph = NavGraph::assemble(&input);
    graph.join_doors(&input, |door| match door {
        DOOR => Some((OTHER_DOOR, LANDING, 0.0, SPACE)),
        OTHER_DOOR => Some((DOOR, START, 0.0, SPACE)),
        _ => None,
    });
    nav.graph = graph.into();

    residents
        .core
        .pass_hours(game, &nav, &world, 1, None, &default(), 0.0);
    assert!(residents.core.ai.agents[&NPC].sandbox.is_some());
    assert!(residents.core.door_uses.is_empty());
    assert!(residents.core.ai.agents[&NPC].walker.follower.is_none());
    assert_eq!(residents.core.ai.agents[&NPC].walker.feet, START);
    game.world.set_global(HOUR, 2.0).unwrap();
    game.world.set_global(DAYS, 6.1).unwrap();
    let sandbox = residents
        .core
        .ai
        .agents
        .get_mut(&NPC)
        .unwrap()
        .sandbox
        .as_mut()
        .unwrap();
    let mut schedule = sandbox.schedule();
    schedule.day = 6;
    schedule.sleep = (0.0, 8.0);
    sandbox.set_schedule(&schedule);

    residents
        .core
        .pass_hours(game, &nav, &world, 1, None, &default(), 1.0);
    assert_eq!(residents.core.ai.agents[&NPC].using, Some(BED));
    let passages = std::mem::take(&mut residents.core.door_uses);
    assert_eq!(
        passages
            .iter()
            .map(|p| (p.actor, p.door, p.to_door))
            .collect::<Vec<_>>(),
        [(NPC, DOOR, OTHER_DOOR)]
    );

    let mut app = App::new();
    app.add_message::<DoorPassed>();
    let mut cursor = app.world().resource::<Messages<DoorPassed>>().get_cursor();
    app.world_mut()
        .run_system_once(move |mut writer: MessageWriter<DoorPassed>| {
            for passage in &passages {
                passage.sounds(&mut writer, |_, _| Some(LANDING));
            }
        })
        .unwrap();
    assert_eq!(
        cursor
            .read(app.world().resource::<Messages<DoorPassed>>())
            .count(),
        0
    );

    app.world_mut()
        .run_system_once(|mut writer: MessageWriter<DoorPassed>| {
            LoadDoorUse {
                actor: NPC,
                door: DOOR,
                to_door: OTHER_DOOR,
                quiet: false,
            }
            .sounds(&mut writer, |_, _| Some(LANDING));
        })
        .unwrap();
    let played: Vec<_> = cursor
        .read(app.world().resource::<Messages<DoorPassed>>())
        .map(|event| event.door)
        .collect();
    assert_eq!(played, [DOOR, OTHER_DOOR]);
}
