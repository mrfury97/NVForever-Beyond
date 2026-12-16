//! Regression tests verifying that Pip-Boy STATS aid hints display, count,
//! and activate the winning `DOBJ` item first, falling back to vanilla Editor IDs
//! only when the `DOBJ` slot is empty or absent (and leaving Rad-X unbuilt).

use super::*;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::actor_values as av;
use fnv_game::functions as gf;
use fnv_world::WorldIndex;

const P: FormId = FormId::PLAYER_REF;

const VANILLA_STIMPAK: FormId = FormId(0x900);
const VANILLA_DRBAG: FormId = FormId(0x901);
const VANILLA_RADAWAY: FormId = FormId(0x902);
const VANILLA_RADX: FormId = FormId(0x903);

const CUSTOM_STIMPAK: FormId = FormId(0x910);
const CUSTOM_DRBAG: FormId = FormId(0x911);
const CUSTOM_RADAWAY: FormId = FormId(0x912);
const CUSTOM_RADX: FormId = FormId(0x913);
const ALT_RADAWAY: FormId = FormId(0x914);
const MISC_ITEM: FormId = FormId(0x915);
const UNKNOWN_FORM: FormId = FormId(0x999);
const UNMAPPED_MASTER_FORM: FormId = FormId(0x0500_0123);

const DOBJ_RECORD: u32 = 0x920;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

fn record(sig: &[u8; 4], fid: u32, subs: &[Subrecord]) -> Vec<u8> {
    let payload = write_subrecords(subs);
    [&sig[..], &(payload.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
}

fn tes4() -> Vec<u8> {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let payload = write_subrecords(&[sub(b"HEDR", hedr)]);
    [&b"TES4"[..], &(payload.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &0u32.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
}

fn alch(fid: FormId, edid: &str, full: &str) -> Vec<u8> {
    let enit = [20i32.to_le_bytes().as_slice(), &[0, 0, 0, 0], &0u32.to_le_bytes(), &0f32.to_le_bytes(), &0u32.to_le_bytes()].concat();
    record(b"ALCH", fid.0, &[sub(b"EDID", z(edid)), sub(b"FULL", z(full)), sub(b"DATA", 0.5f32.to_le_bytes().to_vec()), sub(b"ENIT", enit)])
}

fn misc(fid: FormId, edid: &str, full: &str) -> Vec<u8> {
    let data = [5i32.to_le_bytes(), 1.0f32.to_le_bytes()].concat();
    record(b"MISC", fid.0, &[sub(b"EDID", z(edid)), sub(b"FULL", z(full)), sub(b"DATA", data)])
}

fn dobj(slots: &[(usize, FormId)]) -> Vec<u8> {
    let mut table = [0u32; 34];
    for &(slot, fid) in slots {
        table[slot] = fid.0;
    }
    let data: Vec<u8> = table.iter().flat_map(|id| id.to_le_bytes()).collect();
    record(b"DOBJ", DOBJ_RECORD, &[sub(b"EDID", z("DefaultObjectManager")), sub(b"DATA", data)])
}

fn build_load_order(dobj_slots: Option<&[(usize, FormId)]>) -> (&'static [Plugin], &'static LoadOrder<'static>) {
    let alchs = [
        alch(VANILLA_STIMPAK, "Stimpak", "Stimpak"),
        alch(VANILLA_DRBAG, "NVDoctorBag", "Doctor's Bag"),
        alch(VANILLA_RADAWAY, "RadAway", "RadAway"),
        alch(VANILLA_RADX, "RadX", "Rad-X"),
        alch(CUSTOM_STIMPAK, "CustomStimpak", "Custom Stimpak"),
        alch(CUSTOM_DRBAG, "CustomDoctorBag", "Custom Bag"),
        alch(CUSTOM_RADAWAY, "CustomRadAway", "Custom RadAway"),
        alch(CUSTOM_RADX, "CustomRadX", "Custom Rad-X"),
        alch(ALT_RADAWAY, "AltRadAway", "Alt RadAway"),
    ]
    .concat();
    let miscs = misc(MISC_ITEM, "CustomMisc", "Custom Misc");
    let player = record(b"NPC_", 0x7, &[sub(b"EDID", z("Player")), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let mut parts = vec![tes4(), top(b"ALCH", &alchs), top(b"MISC", &miscs), top(b"NPC_", &player)];
    if let Some(slots) = dobj_slots {
        parts.push(top(b"DOBJ", &dobj(slots)));
    }
    let bytes = parts.concat();

    let plugins: &'static [Plugin] = Box::leak(Box::new([Plugin::parse(&bytes, "DobjAid.esm".into()).unwrap()]));
    let lo: &'static LoadOrder<'static> = Box::leak(Box::new(LoadOrder::new(plugins).unwrap()));
    (plugins, lo)
}

fn play_world(lo: &'static LoadOrder<'static>, schema: &'static Schema, index: &'static WorldIndex) -> crate::PlayWorld {
    crate::PlayWorld(crate::PlayData {
        lo,
        schema,
        index,
        world: 0,
        interior: None,
        eye: [0.0; 3],
        heading_deg: 0.0,
        pitch_deg: 0.0,
        auto_walk: 0.0,
        start_at_cell_spot: false,
        packages: false,
    })
}

fn stats_app(dobj_slots: Option<&[(usize, FormId)]>, status: usize, items: &[(FormId, i32)], hurt_hp: bool, hurt_limb: Option<usize>) -> App {
    let (plugins, lo) = build_load_order(dobj_slots);
    let schema: &'static Schema = Box::leak(Box::new(Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()));
    let index: &'static WorldIndex = Box::leak(Box::new(WorldIndex::default()));

    let mut sim = crate::sim::SimState::new(lo, schema, index);
    for &(item, count) in items {
        if count > 0 {
            sim.world.add_item(P, item, count).unwrap();
        }
    }

    let mut script = crate::script::ScriptState::over_plugins(plugins);
    {
        let g = &mut script.rt.as_mut().unwrap().game;
        if hurt_hp {
            gf::add_actor_value_damage(g, P, av::HEALTH, 25.0);
        }
        if let Some(limb) = hurt_limb {
            gf::add_actor_value_damage(g, P, model::LIMBS[limb], 50.0);
        }
    }

    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<super::super::KeysTaken>()
        .init_resource::<crate::menu::PromptKeys>()
        .init_resource::<crate::menu::ActiveMenu>()
        .insert_resource(Time::<()>::default())
        .init_resource::<crate::pause::PlayClock>()
        .init_resource::<Prepared>()
        .insert_resource(play_world(lo, schema, index))
        .insert_resource(sim)
        .insert_resource(script)
        .insert_resource(PipBoy { page: Page::Stats, phase: super::super::Phase::Up, tabs: [0, 0, 0], ..default() })
        .insert_resource(StatsView { status, ..default() })
        .add_message::<super::super::PipBoyInput>()
        .add_message::<UseHint>()
        .add_message::<MouseWheel>()
        .add_message::<crate::ItemUsed>()
        .add_message::<crate::ui_sounds::UiSound>()
        .add_systems(Update, (prepare, use_hints).chain());

    // Frame 1: open page (`new` frame builds `Prepared.snap`).
    app.update();
    app
}

fn press_key(app: &mut App, key: KeyCode) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(key);
    app.update();
}

#[test]
fn redirected_dobj_radaway_only_custom_carried_displays_and_activates_custom() {
    let mut app = stats_app(Some(&[(3, CUSTOM_RADAWAY)]), 1, &[(CUSTOM_RADAWAY, 2)], false, None);
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::RADAWAY], "(2) Custom RadAway");
    assert_eq!(snap.hints.counts[model::RADAWAY], 2);
    assert!(snap.hints.lit[model::RADAWAY]);

    press_key(&mut app, KeyCode::KeyA);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].item, used[0].limb), (CUSTOM_RADAWAY.0, None));
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 1);
}

#[test]
fn redirected_dobj_radaway_with_both_carried_consumes_custom_leaving_vanilla_untouched() {
    let mut app = stats_app(Some(&[(3, CUSTOM_RADAWAY)]), 1, &[(CUSTOM_RADAWAY, 2), (VANILLA_RADAWAY, 3)], false, None);
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::RADAWAY], "(2) Custom RadAway");
    assert_eq!(snap.hints.counts[model::RADAWAY], 2);

    press_key(&mut app, KeyCode::KeyA);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].item, used[0].limb), (CUSTOM_RADAWAY.0, None));
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 1);
    assert_eq!(sim.world.item_count(P, VANILLA_RADAWAY).unwrap(), 3);
}

#[test]
fn empty_or_absent_dobj_falls_back_to_vanilla_edid() {
    for dobj_slots in [Some(&[][..]), None] {
        let mut app = stats_app(dobj_slots, 1, &[(VANILLA_RADAWAY, 2), (CUSTOM_RADAWAY, 4)], false, None);
        let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
        assert_eq!(snap.hints.texts[model::RADAWAY], "(2) RadAway");
        assert_eq!(snap.hints.counts[model::RADAWAY], 2);

        press_key(&mut app, KeyCode::KeyA);
        let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
        assert_eq!(used.len(), 1);
        assert_eq!((used[0].item, used[0].limb), (VANILLA_RADAWAY.0, None));
        let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
        assert_eq!(sim.world.item_count(P, VANILLA_RADAWAY).unwrap(), 1);
        assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 4);
    }
}

#[test]
fn redirected_dobj_stimpak_and_doctors_bag_agree_between_display_and_activation() {
    let mut app = stats_app(
        Some(&[(0, CUSTOM_STIMPAK), (21, CUSTOM_DRBAG)]),
        0,
        &[(CUSTOM_STIMPAK, 2), (VANILLA_STIMPAK, 5), (CUSTOM_DRBAG, 2), (VANILLA_DRBAG, 4)],
        true,
        Some(2),
    );
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::STIMPAK], "(2) Custom Stimpak");
    assert_eq!(snap.hints.counts[model::STIMPAK], 2);
    assert!(snap.hints.lit[model::STIMPAK]);
    assert_eq!(snap.hints.texts[model::DOCTORS_BAG], "(2) Custom Bag");
    assert_eq!(snap.hints.counts[model::DOCTORS_BAG], 2);
    assert!(snap.hints.lit[model::DOCTORS_BAG]);

    press_key(&mut app, KeyCode::KeyS);
    press_key(&mut app, KeyCode::KeyE);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 2);
    assert_eq!((used[0].item, used[0].limb), (CUSTOM_STIMPAK.0, None));
    assert_eq!((used[1].item, used[1].limb), (CUSTOM_DRBAG.0, None));
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, CUSTOM_STIMPAK).unwrap(), 1);
    assert_eq!(sim.world.item_count(P, VANILLA_STIMPAK).unwrap(), 5);
    assert_eq!(sim.world.item_count(P, CUSTOM_DRBAG).unwrap(), 1);
    assert_eq!(sim.world.item_count(P, VANILLA_DRBAG).unwrap(), 4);
}

#[test]
fn redirected_dobj_radx_remains_unbuilt_for_activation() {
    let mut app = stats_app(Some(&[(2, CUSTOM_RADX)]), 1, &[(CUSTOM_RADX, 3)], false, None);
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[3], "(3) Custom Rad-X");
    assert_eq!(snap.hints.counts[3], 3);
    assert!(!snap.hints.lit[3]);

    // Pressing X on RAD must not emit UseHint or consume Rad-X.
    press_key(&mut app, KeyCode::KeyX);
    assert!(app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().next().is_none());
    assert_eq!(app.world_mut().resource_mut::<crate::sim::SimState>().world.item_count(P, CUSTOM_RADX).unwrap(), 3);

    // Even a direct UseHint for slot 3 must remain refused.
    app.world_mut().write_message(UseHint { hint: 3, limb: None });
    app.update();
    assert!(app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().next().is_none());
    assert_eq!(app.world_mut().resource_mut::<crate::sim::SimState>().world.item_count(P, CUSTOM_RADX).unwrap(), 3);
}

#[test]
fn carried_non_alch_dobj_radaway_shows_zero_and_refuses_without_consuming() {
    let mut app = stats_app(Some(&[(3, MISC_ITEM)]), 1, &[(MISC_ITEM, 2), (VANILLA_RADAWAY, 3)], false, None);
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.counts[model::RADAWAY], 0);
    assert!(!snap.hints.lit[model::RADAWAY]);
    assert_eq!(snap.hints.texts[model::RADAWAY], "RadAway");

    press_key(&mut app, KeyCode::KeyA);
    assert!(app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().next().is_none());
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, MISC_ITEM).unwrap(), 2, "non-ALCH item must not be consumed");
    assert_eq!(sim.world.item_count(P, VANILLA_RADAWAY).unwrap(), 3, "invalid populated DOBJ must not fall back to vanilla");
}

#[test]
fn missing_or_unmapped_dobj_radaway_shows_zero_and_does_not_fall_back_to_vanilla() {
    for bad_id in [UNKNOWN_FORM, UNMAPPED_MASTER_FORM] {
        let mut app = stats_app(Some(&[(3, bad_id)]), 1, &[(VANILLA_RADAWAY, 3)], false, None);
        let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
        assert_eq!(snap.hints.counts[model::RADAWAY], 0, "bad DOBJ {bad_id:?}");
        assert!(!snap.hints.lit[model::RADAWAY], "bad DOBJ {bad_id:?}");
        assert_eq!(snap.hints.texts[model::RADAWAY], "RadAway", "bad DOBJ {bad_id:?}");

        press_key(&mut app, KeyCode::KeyA);
        assert!(app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().next().is_none(), "bad DOBJ {bad_id:?}");
        let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
        assert_eq!(sim.world.item_count(P, VANILLA_RADAWAY).unwrap(), 3, "bad DOBJ {bad_id:?}");
    }
}

#[test]
fn redirected_dobj_alch_not_carried_shows_zero_and_does_not_fall_back_to_vanilla() {
    let mut app = stats_app(Some(&[(3, CUSTOM_RADAWAY)]), 1, &[(VANILLA_RADAWAY, 3)], false, None);
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.counts[model::RADAWAY], 0);
    assert!(!snap.hints.lit[model::RADAWAY]);
    assert_eq!(snap.hints.texts[model::RADAWAY], "Custom RadAway");

    press_key(&mut app, KeyCode::KeyA);
    assert!(app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().next().is_none());
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, VANILLA_RADAWAY).unwrap(), 3);
}

#[test]
fn replacing_play_world_updates_both_display_and_activation_dobj_cache() {
    let mut app = stats_app(Some(&[(3, CUSTOM_RADAWAY)]), 1, &[(CUSTOM_RADAWAY, 2), (ALT_RADAWAY, 3)], false, None);
    let (schema, index) = {
        let pw = app.world().resource::<crate::PlayWorld>();
        (pw.schema, pw.index)
    };
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::RADAWAY], "(2) Custom RadAway");
    assert_eq!(snap.hints.counts[model::RADAWAY], 2);
    assert!(snap.hints.lit[model::RADAWAY]);

    press_key(&mut app, KeyCode::KeyA);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].item, used[0].limb), (CUSTOM_RADAWAY.0, None));
    {
        let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
        assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 1);
        assert_eq!(sim.world.item_count(P, ALT_RADAWAY).unwrap(), 3);
    }

    // Replace PlayWorld with a different LoadOrder redirecting DOBJ slot 3 to ALT_RADAWAY.
    let (_, lo2) = build_load_order(Some(&[(3, ALT_RADAWAY)]));
    app.world_mut().insert_resource(play_world(lo2, schema, index));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    app.update();

    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::RADAWAY], "(3) Alt RadAway");
    assert_eq!(snap.hints.counts[model::RADAWAY], 3);
    assert!(snap.hints.lit[model::RADAWAY]);

    press_key(&mut app, KeyCode::KeyA);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].item, used[0].limb), (ALT_RADAWAY.0, None));
    {
        let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
        assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 1);
        assert_eq!(sim.world.item_count(P, ALT_RADAWAY).unwrap(), 2);
    }

    // Also verify replacement while Pip-Boy is closed (prepare skips the replacement frame).
    app.world_mut().resource_mut::<PipBoy>().phase = super::super::Phase::Down;
    let (_, lo3) = build_load_order(Some(&[(3, CUSTOM_RADAWAY)]));
    app.world_mut().insert_resource(play_world(lo3, schema, index));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    app.update();

    app.world_mut().resource_mut::<PipBoy>().phase = super::super::Phase::Up;
    app.update();
    let snap = app.world().resource::<Prepared>().snap.as_ref().unwrap();
    assert_eq!(snap.hints.texts[model::RADAWAY], "(1) Custom RadAway");
    assert_eq!(snap.hints.counts[model::RADAWAY], 1);
    assert!(snap.hints.lit[model::RADAWAY]);

    press_key(&mut app, KeyCode::KeyA);
    let used: Vec<_> = app.world_mut().resource_mut::<Messages<crate::ItemUsed>>().drain().collect();
    assert_eq!(used.len(), 1);
    assert_eq!((used[0].item, used[0].limb), (CUSTOM_RADAWAY.0, None));
    let mut sim = app.world_mut().resource_mut::<crate::sim::SimState>();
    assert_eq!(sim.world.item_count(P, CUSTOM_RADAWAY).unwrap(), 0);
    assert_eq!(sim.world.item_count(P, ALT_RADAWAY).unwrap(), 2);
}
