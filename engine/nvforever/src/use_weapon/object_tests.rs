//! [design, #2652] Run the real shooter over authored references, without assets.
//! Hit delivery below enters Game::harmless_hit directly; physical collision is
//! covered by the mainframe smoke scenario, not this fixture.

use super::*;
use bevy::ecs::system::RunSystemOnce;
use fnv_combat::data::WeaponStats;
use fnv_game::combat::HitInfo;
use fnv_game::game::event;
use fnv_game::use_weapon::WeaponUse;
use fnv_script::vm::Value;
use std::sync::Arc;

// The test plugin builder (crates/fnv-game/tests/common), loaded once as crate::authored_test_records.
use crate::authored_test_records::*;

const SHOOTER: FormId = FormId(0x801);
const TARGET: FormId = FormId(0x802);
const GUN: FormId = FormId(0x803);
const BASE: u32 = 0x804;
const SCRIPT: u32 = 0x805;
const CELL: u32 = 0x806;

fn fixture(kind: &[u8; 4], bounds: Option<[i16; 6]>) -> bevy::prelude::World {
    fixture_in_worlds(kind, bounds, None)
}

fn fixture_in_worlds(kind: &[u8; 4], bounds: Option<[i16; 6]>, parents: Option<[Option<u32>; 2]>) -> bevy::prelude::World {
    let placed = |sig, id, base, pos: [f32; 3]| record(sig, 0, id, &[
        sub(b"NAME", u32s(&[base])),
        sub(b"DATA", [pos.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>(), vec![0; 12]].concat()),
    ]);
    let mut base = vec![sub(b"EDID", z("AuthoredTarget"))];
    if let Some(bounds) = bounds {
        base.push(sub(b"OBND", bounds.into_iter().flat_map(i16::to_le_bytes).collect()));
    }
    if kind == b"ACTI" {
        base.push(sub(b"SCRI", u32s(&[SCRIPT])));
    }
    // [design: fnv-game/tests/script_events.rs] One OnHit parameter selects the
    // shooter's SCRO entry; only that shooter increments the authored local.
    let parameter = [le16(1), vec![b'r'], le16(1)].concat();
    let bump = set(var(b's', 1), ex(&[var(b's', 1), a("1"), a("+")]));
    let code = unit(0, &script(&[(event::ON_HIT, Some(parameter), bump)]), &[(1, "hits", 1)], &[SHOOTER.0]);
    let shooter = placed(b"ACHR", SHOOTER.0, 0x807, [0.0; 3]);
    let target = placed(if kind == b"CREA" { b"ACRE" } else { b"REFR" }, TARGET.0, BASE, [0.0, 500.0, 0.0]);
    let cell = |id: u32, refs: &[u8]| [record(b"CELL", 0, id, &[]), group(id.to_le_bytes(), 6, &group(id.to_le_bytes(), 9, refs))].concat();
    let cells = if let Some(parents) = parents {
        let worlds: Vec<u8> = parents.into_iter().enumerate().flat_map(|(i, parent)| {
            let id = 0x810 + i as u32;
            let subs = parent.map(|p| sub(b"WNAM", u32s(&[p]))).into_iter().collect::<Vec<_>>();
            [record(b"WRLD", 0, id, &subs), group(id.to_le_bytes(), 1, &cell(CELL + i as u32 * 0x10, if i == 0 { &shooter } else { &target }))].concat()
        }).collect();
        top(b"WRLD", &[record(b"WRLD", 0, 0x820, &[]), record(b"WRLD", 0, 0x821, &[]), worlds].concat())
    } else {
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cell(CELL, &[shooter, target].concat()))))
    };
    let weap = |id: u32, edid: &str| record(b"WEAP", 0, id, &[sub(b"EDID", z(edid))]);
    let raw = [tes4(), top(b"NPC_", &record(b"NPC_", 0, 0x807, &[sub(b"EDID", z("AuthoredShooter"))])),
        top(b"WEAP", &[weap(0x840, "TestFragGrenade"), weap(0x841, "TestMachete"), weap(0x842, "TestCramOpener"), weap(0x843, "TestRifle")].concat()),
        top(kind, &record(kind, 0, BASE, &base)), top(b"SCPT", &record(b"SCPT", 0, SCRIPT, &code)), cells].concat();
    let plugins = Box::leak(Box::new(vec![fnv_esm::Plugin::parse(&raw, "Authored.esm".into()).unwrap()]));
    let script = ScriptState::over_plugins(plugins);
    let g = &script.rt.as_ref().unwrap().game;
    let sim = SimState { forms: g.world.forms, refs: g.world.placed, world: fnv_sim::World::new(g.world.forms, g.world.placed, Default::default()) };
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()));
    let play = nvf_play::PlayData {
        lo, schema, index: Box::leak(Box::default()), world: 0, interior: Some(CELL), eye: [0.0; 3],
        heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false,
    };
    let mut combat = Combat::over_plugins(play);
    combat.forms.weapons.insert(GUN, WeaponStats {
        projectile: Some(FormId(0x808)), automatic: true, fire_rate: 5.0, clip_size: 20,
        ammo_use: 1, attack_mult: 1.0, anim_mult: 1.0, ..Default::default()
    });
    let mut world = bevy::prelude::World::new();
    let mut time = Time::<()>::default();
    time.advance_by(std::time::Duration::from_secs_f32(0.1));
    world.insert_resource(time);
    world.insert_resource(script);
    world.insert_resource(sim);
    world.insert_resource(combat);
    world.insert_resource(Shooters::default());
    world.insert_resource(AttackTimes::default());
    world.init_resource::<Messages<ActorFire>>();
    world.init_resource::<Messages<ActorStrike>>();
    world.init_resource::<Messages<PlayAttack>>();
    world.spawn((ActorRig {
        reference: SHOOTER.0, base: 0x807, body: 0x807, skeleton: String::new(),
        skel: Arc::new(nvf_assets::actor::PreparedSkeleton::default()), nodes: vec![], base_scale: 1.0,
    }, GlobalTransform::from(crate::world::game_to_bevy()), InheritedVisibility::VISIBLE));
    world
}

fn start(world: &mut bevy::prelude::World, repeat: bool) {
    let mut use_ = WeaponUse::of_script(Some(GUN), None, TARGET, 3, false, false, true, true, None);
    use_.in_place = true;
    if repeat {
        use_.source = Source::Package(FormId(0x809));
        use_.volleys = None;
    }
    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.weapon_uses.insert(SHOOTER, use_);
}

fn fire(world: &mut bevy::prelude::World) -> Vec<ActorFire> {
    for _ in 0..50 {
        world.run_system_once(shoot).unwrap();
    }
    world.resource_mut::<Messages<ActorFire>>().drain().collect()
}

#[test]
fn activator_gets_always_hit_harmless_shots_and_shooter_filtered_on_hit() {
    let mut world = fixture(b"ACTI", Some([-20, -20, 20, 20, 20, 100]));
    start(&mut world, false);
    let shots = fire(&mut world);
    assert_eq!(shots.len(), 3);
    let mut script = world.resource_mut::<ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    let info = |attacker| HitInfo { attacker: Some(attacker), weapon: Some(GUN), location: -1, ..HitInfo::default() };
    assert!(!g.harmless_hit(TARGET, info(FormId::PLAYER_REF)), "the OnHit block filters the shooter");
    for shot in shots {
        assert!(shot.harmless);
        assert_eq!(shot.cone, 0.0);
        let hit = vec::add(shot.origin, vec::scale(shot.aim, (500.0 - shot.origin[1]) / shot.aim[1]));
        assert!((hit[2] - 60.0).abs() < 0.001, "aim at OBND centre: {hit:?}");
        assert!(g.harmless_hit(TARGET, info(shot.shooter)));
    }
    let (key, _) = g.instance_of(TARGET).unwrap();
    assert_eq!(g.var(key, 1), Value::Num(3.0));
    assert!(g.weapon_use(SHOOTER).is_none());
}

#[test]
fn marker_script_fires_its_shots_and_ends_without_a_hit() {
    let mut world = fixture(b"STAT", None);
    start(&mut world, false);
    let shots = fire(&mut world);
    assert_eq!(shots.len(), 3);
    for shot in shots {
        let hit = vec::add(shot.origin, vec::scale(shot.aim, (500.0 - shot.origin[1]) / shot.aim[1]));
        assert!(hit[2].abs() < 0.001, "a marker has no chest offset: {hit:?}");
    }
    assert!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.weapon_use(SHOOTER).is_none());
    assert_eq!(world.resource::<Shooters>().stats.done, 1);
}

#[test]
fn static_target_gets_shots_and_repeat_fire_keeps_going() {
    let mut world = fixture(b"STAT", Some([-40, -10, -2, 40, 10, 202]));
    start(&mut world, true);
    let shots = fire(&mut world);
    assert!(shots.len() > 3);
    let use_ = world.resource::<ScriptState>().rt.as_ref().unwrap().game.weapon_use(SHOOTER).unwrap();
    assert_eq!(use_.fired as usize, shots.len());
    assert!(!use_.done);
}

/// (#2652; see crates/fnv-ai/src/goal.rs) Sibling worldspaces share coordinates for non-actor targets;
/// [design] authored WNAM records exercise the parent index and real shooter together.
#[test]
fn sibling_worldspace_static_gets_shots_at_its_bounds_centre() {
    let mut world = fixture_in_worlds(b"STAT", Some([-40, -10, -2, 40, 10, 202]), Some([Some(0x820); 2]));
    start(&mut world, true);
    let shots = fire(&mut world);
    assert!(shots.len() > 3);
    for shot in shots {
        assert!(shot.harmless);
        assert_eq!(shot.cone, 0.0);
        let hit = vec::add(shot.origin, vec::scale(shot.aim, (500.0 - shot.origin[1]) / shot.aim[1]));
        assert!((hit[2] - 100.0).abs() < 0.001, "sibling's OBND centre: {hit:?}");
    }
}

/// [design, #2652] Neither a different parent nor two absent parents allow projection.
#[test]
fn unrelated_worldspace_static_does_not_get_shots() {
    for parents in [[Some(0x820), Some(0x821)], [None, None], [Some(0x820), None]] {
        let mut world = fixture_in_worlds(b"STAT", Some([0, 0, 0, 0, 0, 200]), Some(parents));
        start(&mut world, true);
        assert!(fire(&mut world).is_empty(), "parents: {parents:?}");
        assert_eq!(world.resource::<Shooters>().stats.from_packages, 0);
        assert_eq!(world.resource::<ScriptState>().rt.as_ref().unwrap().game.weapon_use(SHOOTER).unwrap().fired, 0);
    }
}

#[test]
fn drawn_actor_keeps_its_posed_chest_aim_instead_of_object_bounds() {
    let mut world = fixture(b"ACTI", Some([0, 0, 0, 0, 0, 200]));
    let bone = world.spawn(GlobalTransform::from_translation(Vec3::new(5.0, 80.0, -500.0))).id();
    let mut skel = nvf_assets::actor::PreparedSkeleton::default();
    skel.by_name.insert("Bip01 Spine1".into(), 0);
    world.spawn((ActorRig {
        reference: TARGET.0, base: BASE, body: BASE, skeleton: String::new(),
        skel: Arc::new(skel), nodes: vec![bone], base_scale: 1.0,
    }, GlobalTransform::from(Transform { translation: Vec3::new(0.0, 0.0, -500.0), ..crate::world::game_to_bevy() }), InheritedVisibility::VISIBLE));
    start(&mut world, false);
    let shots = fire(&mut world);
    assert_eq!(shots.len(), 3);
    for shot in shots {
        let at = vec::add(shot.origin, vec::scale(shot.aim, (500.0 - shot.origin[1]) / shot.aim[1]));
        assert!((at[0] - 5.0).abs() < 0.001 && (at[2] - 80.0).abs() < 0.001, "posed chest: {at:?}");
    }
}

#[test]
fn fallback_tracks_moved_references_and_rejects_dead_disabled_or_missing_targets() {
    let mut world = fixture(b"ACTI", Some([10, -20, 0, 30, 20, 100]));
    let mut script = world.resource_mut::<ScriptState>();
    let g = &mut script.rt.as_mut().unwrap().game;
    assert_eq!(target_place(g, SHOOTER, TARGET), Some(([0.0, 500.0, 0.0], [20.0, 500.0, 50.0])));
    g.world.get(TARGET).unwrap().pos = [100.0, 200.0, 300.0];
    assert_eq!(target_place(g, SHOOTER, TARGET), Some(([100.0, 200.0, 300.0], [120.0, 200.0, 350.0])));
    g.extra.entry(TARGET).or_default().dead = true;
    assert!(target_place(g, SHOOTER, TARGET).is_none());
    g.extra.entry(TARGET).or_default().dead = false;
    g.world.set_enabled(TARGET, false).unwrap();
    assert!(target_place(g, SHOOTER, TARGET).is_none());
    assert!(target_place(g, SHOOTER, FormId(0xFFFF)).is_none());
}

/// [design, #2782 review] An actor target that is not drawn has no aim point: the
/// shooter does not fire, nothing counts as fired, and `acts_on` stays false so the
/// ordinary attacks keep the actor (#2145 review: never held with neither acting).
#[test]
fn undrawn_actor_target_gets_no_shots_and_leaves_the_fight_to_the_ordinary_attacks() {
    let mut world = fixture(b"CREA", Some([-20, -20, 0, 20, 20, 100]));
    {
        let script = world.resource::<ScriptState>();
        let g = &script.rt.as_ref().unwrap().game;
        assert!(g.present(TARGET), "the actor is enabled and alive");
        assert!(target_place(g, SHOOTER, TARGET).is_none(), "no aim point for an actor not drawn");
    }
    start(&mut world, true);
    assert!(fire(&mut world).is_empty());
    let script = world.resource::<ScriptState>();
    let use_ = script.rt.as_ref().unwrap().game.weapon_use(SHOOTER).unwrap();
    assert_eq!(use_.fired, 0);
    assert!(!acts_on(use_, target_place(&script.rt.as_ref().unwrap().game, SHOOTER, TARGET).is_some()));
}

/// #3062: `use_weapon::shoot` solves the ballistic arc for a thrown gravity-affected
/// weapon (such as a tomahawk) instead of aiming straight along `tchest - eyes`, and
/// passes `sure: Some(target)` with `cone == 0.0` when `Always Hit` is set.
#[test]
fn always_hit_thrown_use_weapon_emits_ballistic_aim_and_sure_target() {
    use fnv_combat::data::ProjectileStats;
    let mut world = fixture(b"ACTI", Some([-20, -20, 0, 20, 20, 120]));
    world.resource_mut::<Combat>().forms.projectiles.insert(
        FormId(0x808),
        ProjectileStats {
            kind: Some("Missile".into()),
            flags: vec!["Can Be Picked Up".into()],
            speed: 1200.0,
            gravity: 1.0,
            range: 5000.0,
            ..Default::default()
        },
    );
    let mut use_ = WeaponUse::of_script(Some(GUN), None, TARGET, 2, false, false, true, false, None);
    use_.in_place = true;
    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.weapon_uses.insert(SHOOTER, use_);
    let shots = fire(&mut world);
    assert_eq!(shots.len(), 2);
    let eyes = [0.0, 0.0, EYE_HEIGHT];
    let target_aim = [0.0, 500.0, 60.0];
    let straight = vec::normalize(vec::sub(target_aim, eyes));
    for shot in shots {
        assert_eq!(shot.sure, Some(TARGET));
        assert_eq!(shot.cone, 0.0);
        assert!(!shot.harmless);
        assert!(
            shot.aim[2] > straight[2] + 0.05,
            "ballistic throw must pitch above straight aim (got {:?} vs straight {:?})",
            shot.aim,
            straight
        );
    }
}

/// [design, #3668] Real PACK records with target 1 object types 21, 22, 23, 0 and 12
/// plus a WEAP ObjectId: `Game::package_weapon_use` maps 21 -> Unarmed, 22 -> Melee,
/// leaves 23 ("Weapons: None") and other object types unmapped (`None`) until confirmed
/// in the original, and maps a WEAP form -> explicit weapon.
#[test]
fn package_weapon_use_reads_target1_weapon_type() {
    use fnv_game::use_weapon::WeaponType;
    let pack = |id: u32, t1_kind: i32, t1_val: u32| {
        let pkw3 = [&0x0000_0100u32.to_le_bytes()[..], &[1, 1], &1u16.to_le_bytes(), &1u16.to_le_bytes(), &3u16.to_le_bytes(), &0.5f32.to_le_bytes(), &0.5f32.to_le_bytes(), &[0; 4]].concat();
        record(b"PACK", 0, id, &[
            sub(b"EDID", z(&format!("UseWeap{id:X}"))),
            sub(b"PKDT", [&0u32.to_le_bytes()[..], &[16, 0, 0, 0], &[0; 4]].concat()),
            sub(b"PTDT", [t1_kind.to_le_bytes(), t1_val.to_le_bytes(), 0i32.to_le_bytes()].concat()),
            sub(b"PKW3", pkw3),
            sub(b"PTD2", [0i32.to_le_bytes(), TARGET.0.to_le_bytes(), 0i32.to_le_bytes()].concat()),
        ])
    };
    let placed = |sig, id, base| record(sig, 0, id, &[sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0, CELL, &[]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &[placed(b"ACHR", SHOOTER.0, 0x807), placed(b"ACHR", TARGET.0, 0x807)].concat()))].concat();
    let raw = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, 0x807, &[sub(b"EDID", z("Initiate"))])),
        top(b"WEAP", &record(b"WEAP", 0, GUN.0, &[sub(b"EDID", z("TestGun"))])),
        top(b"PACK", &[
            pack(0x830, 2, 21),
            pack(0x831, 2, 22),
            pack(0x832, 2, 23),
            pack(0x833, 2, 0),
            pack(0x834, 2, 12),
            pack(0x835, 1, GUN.0),
        ].concat()),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ].concat();
    let plugins = Box::leak(Box::new(vec![fnv_esm::Plugin::parse(&raw, "PackTypes.esm".into()).unwrap()]));
    let script = ScriptState::over_plugins(plugins);
    let g = &script.rt.as_ref().unwrap().game;
    let check = |pack_id| {
        let u = g.package_weapon_use(SHOOTER, FormId(pack_id)).expect("valid Use Weapon package");
        (u.weapon, u.weapon_type)
    };
    assert_eq!(check(0x830), (None, Some(WeaponType::Unarmed)));
    assert_eq!(check(0x831), (None, Some(WeaponType::Melee)));
    assert_eq!(check(0x832), (None, None));
    assert_eq!(check(0x833), (None, None));
    assert_eq!(check(0x834), (None, None));
    assert_eq!(check(0x835), (Some(GUN), None));
}

/// [design, #3668] End-to-end `shoot` checks for Use Weapon package target 1 weapon types:
/// - Type 21 (Unarmed): an initiate holding a frag grenade swings its fists instead of
///   throwing grenades; carrying an unarmed weapon uses that unarmed weapon.
/// - Type 22 (Melee): picks a carried melee weapon over a held grenade/gun; with only a
///   gun/grenade carried, does nothing.
/// - Unmapped (`None`, including type 23 "Weapons: None" until confirmed): keeps the
///   held weapon (melee or gun) so actors carrying only melee weapons keep working.
#[test]
fn package_weapon_types_select_fists_and_melee_weapons_and_keep_unmapped_fallback() {
    use fnv_game::use_weapon::WeaponType;
    const GRENADE: FormId = FormId(0x840);
    const MACHETE: FormId = FormId(0x841);
    const CRAM_OPENER: FormId = FormId(0x842);
    const RIFLE: FormId = FormId(0x843);

    let setup = |carried: &[FormId], drawn: Option<FormId>, weapon_type: Option<WeaponType>| {
        let mut world = fixture(b"ACTI", None);
        // Place TARGET close enough (40 units ahead along +Y) for both melee blows and shots.
        world.resource_mut::<SimState>().world.get(TARGET).unwrap().pos = [0.0, 40.0, 0.0];
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.world.get(TARGET).unwrap().pos = [0.0, 40.0, 0.0];
        {
            let mut c = world.resource_mut::<Combat>();
            c.forms.weapons.insert(GRENADE, WeaponStats {
                anim_type: Some(crate::npc_grenades::GRENADE_ANIM.into()),
                projectile: Some(FormId(0x850)),
                base_damage: 100,
                fire_rate: 1.0,
                clip_size: 1,
                ammo_use: 1,
                attack_mult: 1.0,
                anim_mult: 1.0,
                ..Default::default()
            });
            c.forms.weapons.insert(MACHETE, WeaponStats {
                anim_type: Some("Melee (1 Hand)".into()),
                base_damage: 25,
                reach: 1.0,
                attack_mult: 1.0,
                anim_mult: 1.0,
                ..Default::default()
            });
            c.forms.weapons.insert(CRAM_OPENER, WeaponStats {
                anim_type: Some("Hand to Hand".into()),
                base_damage: 30,
                reach: 0.8,
                attack_mult: 1.0,
                anim_mult: 1.0,
                ..Default::default()
            });
            c.forms.weapons.insert(RIFLE, WeaponStats {
                anim_type: Some("Rifle - Ballistic (2 Hand)".into()),
                projectile: Some(FormId(0x851)),
                base_damage: 40,
                automatic: true,
                fire_rate: 5.0,
                clip_size: 10,
                ammo_use: 1,
                attack_mult: 1.0,
                anim_mult: 1.0,
                ..Default::default()
            });
        }
        {
            let mut sim = world.resource_mut::<SimState>();
            for &item in carried {
                sim.world.add_item(SHOOTER, item, 1).unwrap();
            }
        }
        if let Some(weapon) = drawn {
            world.spawn(HeldWeapon { reference: SHOOTER.0, weapon });
        }
        let mut use_ = WeaponUse::of_script(None, None, TARGET, 2, false, false, true, true, None);
        use_.source = Source::Package(FormId(0x809));
        use_.weapon_type = weapon_type;
        use_.in_place = true;
        use_.volleys = None;
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.give_weapon_use(SHOOTER, use_);
        for _ in 0..10 {
            world.run_system_once(shoot).unwrap();
        }
        let shots: Vec<ActorFire> = world.resource_mut::<Messages<ActorFire>>().drain().collect();
        let attacks: Vec<PlayAttack> = world.resource_mut::<Messages<PlayAttack>>().drain().collect();
        (shots, attacks)
    };

    // Type 21 (Unarmed) while holding a frag grenade (Citadel Initiate 05): swings fists, throws no grenade.
    let (shots, attacks) = setup(&[GRENADE], Some(GRENADE), Some(WeaponType::Unarmed));
    assert!(shots.is_empty(), "type 21 must never throw a held grenade: {shots:?}");
    assert!(!attacks.is_empty(), "type 21 should swing fists");
    assert!(attacks.iter().all(|a| a.melee && a.weapon.is_none()), "fists only: {attacks:?}");

    // Type 21 (Unarmed) carrying an unarmed weapon (Little Buster control): swings the unarmed weapon.
    let (shots, attacks) = setup(&[GRENADE, CRAM_OPENER], Some(GRENADE), Some(WeaponType::Unarmed));
    assert!(shots.is_empty());
    assert!(!attacks.is_empty());
    assert!(attacks.iter().all(|a| a.melee && a.weapon == Some(CRAM_OPENER)), "unarmed weapon: {attacks:?}");

    // Type 22 (Melee) carrying a melee weapon alongside a grenade and rifle: swings the melee weapon.
    let (shots, attacks) = setup(&[GRENADE, RIFLE, MACHETE], Some(RIFLE), Some(WeaponType::Melee));
    assert!(shots.is_empty(), "type 22 must not shoot a held gun");
    assert!(!attacks.is_empty());
    assert!(attacks.iter().all(|a| a.melee && a.weapon == Some(MACHETE)), "melee weapon: {attacks:?}");

    // Type 22 (Melee) carrying only a rifle/grenade: does nothing (GECK wiki Use Weapon Package, Notes).
    let (shots, attacks) = setup(&[GRENADE, RIFLE], Some(RIFLE), Some(WeaponType::Melee));
    assert!(shots.is_empty() && attacks.is_empty(), "no melee weapon carried -> does nothing");

    // Unmapped (`None`, including type 23 "Weapons: None" until confirmed) with only a melee weapon: swings it.
    let (shots, attacks) = setup(&[MACHETE], Some(MACHETE), None);
    assert!(shots.is_empty());
    assert!(!attacks.is_empty(), "unmapped type 23 must not stall melee-only actors");
    assert!(attacks.iter().all(|a| a.melee && a.weapon == Some(MACHETE)), "held melee weapon: {attacks:?}");
}

/// #8274: a shooter outside any fight aims as a combat gunman does, from the frame it is
/// in place, pauses between volleys included, and stops when its use is over. Without the
/// pose `attack_anims` drops its shots' clips and never bends it to its target.
#[test]
fn a_uses_shooter_aims_at_its_target_until_the_use_is_over() {
    let mut world = fixture(b"STAT", Some([-40, -10, 400, 40, 10, 600]));
    world.insert_resource(Fighters::default());
    world.spawn(HeldWeapon { reference: SHOOTER.0, weapon: GUN });
    start(&mut world, false);
    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.weapon_uses.get_mut(&SHOOTER).unwrap().in_place = false;
    world.run_system_once(shoot).unwrap();
    assert_eq!(world.resource::<Fighters>().pitch(SHOOTER.0), None, "still on its way to its stand");
    start(&mut world, true);
    {
        let mut script = world.resource_mut::<ScriptState>();
        let u = script.rt.as_mut().unwrap().game.weapon_uses.get_mut(&SHOOTER).unwrap();
        (u.shots_per_volley, u.pause) = ([1, 1], Some([60.0, 60.0]));
    }
    let want = (500.0 - EYE_HEIGHT).atan2(500.0);
    for frame in 0..20 {
        world.run_system_once(shoot).unwrap();
        let f = world.resource::<Fighters>();
        let pitch = f.pitch(SHOOTER.0).unwrap_or_else(|| panic!("no pose in frame {frame}"));
        assert!((pitch - want).abs() < 1e-3, "it looks up at its target: {pitch} of {want}");
        assert_eq!(f.weapon(SHOOTER.0), Some(GUN));
        assert!(!f.busy(SHOOTER.0) && f.distance(SHOOTER.0).is_none(), "it counts as no fighter");
    }
    assert_eq!(world.resource::<Messages<PlayAttack>>().len(), 1, "one shot, then the pause");
    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.drop_weapon_use(SHOOTER);
    world.run_system_once(shoot).unwrap();
    assert_eq!(world.resource::<Fighters>().pitch(SHOOTER.0), None);
}

/// #8274: beyond the gunmen's hip fire distance a gun with sights is aimed down them.
#[test]
fn a_uses_shooter_aims_down_its_sights_at_a_far_target() {
    for (away, sights) in [(500.0, false), (1500.0, true)] {
        let mut world = fixture(b"STAT", None);
        world.insert_resource(Fighters::default());
        world.resource_mut::<Combat>().forms.weapons.get_mut(&GUN).unwrap().sight_fov = 55.0;
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.world.get(TARGET).unwrap().pos = [0.0, away, 0.0];
        world.resource_mut::<SimState>().world.get(TARGET).unwrap().pos = [0.0, away, 0.0];
        start(&mut world, false);
        world.run_system_once(shoot).unwrap();
        assert_eq!(world.resource::<Fighters>().sights(SHOOTER.0), sights, "{away} units");
        let attacks: Vec<PlayAttack> = world.resource_mut::<Messages<PlayAttack>>().drain().collect();
        assert!(!attacks.is_empty() && attacks.iter().all(|a| a.sights == sights));
    }
}

/// #8274: a package naming a grenade its actor carries, while it holds its rifle (the
/// Misfits' grenade drill): the grenade is equipped, nothing is thrown before its model
/// is in the hand, each throw leaves at the clip's release, and the rifle is equipped
/// again when the use is over.
#[test]
fn a_packages_named_grenade_is_taken_up_before_it_is_thrown() {
    const GRENADE: FormId = FormId(0x840);
    const RIFLE: FormId = FormId(0x843);
    let mut world = fixture(b"STAT", None);
    let stats = |anim: &str| WeaponStats {
        anim_type: Some(anim.into()), projectile: Some(FormId(0x850)), clip_size: 12, ammo_use: 1,
        attack_shots_per_sec: 1.0, attack_mult: 1.0, anim_mult: 1.0, ..Default::default()
    };
    {
        let mut c = world.resource_mut::<Combat>();
        c.forms.weapons.insert(GRENADE, stats(crate::npc_grenades::GRENADE_ANIM));
        c.forms.weapons.insert(RIFLE, stats("Rifle - Ballistic (2 Hand)"));
    }
    {
        let mut sim = world.resource_mut::<SimState>();
        sim.world.add_item(SHOOTER, GRENADE, 4).unwrap();
        sim.world.add_item(SHOOTER, RIFLE, 1).unwrap();
        sim.world.equip(SHOOTER, RIFLE).unwrap();
    }
    // The release the grenade's clip has, as `attack_anims` looks it up.
    let clip = ClipTiming { attack_len: Some(1.0), hit_time: Some(0.35), ..Default::default() };
    world.resource_mut::<AttackTimes>().reloads.insert(SHOOTER.0, (GRENADE, clip));
    let held = world.spawn(HeldWeapon { reference: SHOOTER.0, weapon: RIFLE }).id();
    let mut use_ = WeaponUse::of_script(Some(GRENADE), None, TARGET, 1, false, false, true, true, None);
    (use_.source, use_.in_place) = (Source::Package(FormId(0x809)), true);
    world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.give_weapon_use(SHOOTER, use_);
    let equipped = |world: &mut bevy::prelude::World| world.resource_mut::<SimState>().world.get(SHOOTER).unwrap().inventory.as_ref().unwrap().equipped();

    // Its equipment changes at once; the rifle is still on its body for ten frames.
    for _ in 0..10 {
        world.run_system_once(shoot).unwrap();
    }
    assert!(equipped(&mut world).contains(&GRENADE) && !equipped(&mut world).contains(&RIFLE));
    assert!(world.resource::<Messages<ActorFire>>().is_empty(), "nothing thrown with the rifle in hand");
    assert!(world.resource::<Messages<PlayAttack>>().is_empty());

    // The grenade is in its hand: the throw starts, and the grenade leaves 0.35 s on
    // (frames of 0.1 s), though the use is over by then.
    world.entity_mut(held).insert(HeldWeapon { reference: SHOOTER.0, weapon: GRENADE });
    world.run_system_once(shoot).unwrap();
    assert_eq!(world.resource::<Messages<PlayAttack>>().len(), 1);
    for _ in 0..3 {
        world.run_system_once(shoot).unwrap();
        assert!(world.resource::<Messages<ActorFire>>().is_empty(), "the arm still goes back");
    }
    world.run_system_once(shoot).unwrap();
    let shots: Vec<ActorFire> = world.resource_mut::<Messages<ActorFire>>().drain().collect();
    assert_eq!(shots.iter().map(|s| s.weapon).collect::<Vec<_>>(), [GRENADE]);

    // The package over, the rifle is held again.
    world.run_system_once(|mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>| {
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.drop_weapon_use(SHOOTER));
    }).unwrap();
    assert!(equipped(&mut world).contains(&RIFLE));
}

/// #8274: a model that never comes does not hold the shots for good, and a named weapon
/// the actor does not carry is fired as before, its own weapon left equipped.
#[test]
fn a_named_weapon_without_a_model_or_not_carried_still_fires() {
    for carried in [true, false] {
        let mut world = fixture(b"STAT", None);
        if carried {
            world.resource_mut::<SimState>().world.add_item(SHOOTER, FormId(0x843), 1).unwrap();
            let gun = world.resource::<Combat>().forms.weapons[&GUN].clone();
            world.resource_mut::<Combat>().forms.weapons.insert(FormId(0x843), gun);
        }
        let mut use_ = WeaponUse::of_script(Some(if carried { FormId(0x843) } else { GUN }), None, TARGET, 1, false, false, true, true, None);
        (use_.source, use_.in_place) = (Source::Package(FormId(0x809)), true);
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.give_weapon_use(SHOOTER, use_);
        for _ in 0..20 {
            world.run_system_once(shoot).unwrap();
        }
        assert_eq!(world.resource::<Messages<ActorFire>>().is_empty(), carried, "carried: waits for its model; not carried: fires at once");
        for _ in 0..20 {
            world.run_system_once(shoot).unwrap();
        }
        assert_eq!(world.resource::<Messages<ActorFire>>().len(), 1);
    }
}

/// #2544, #8274: a script that asks a turret with no weapon model for a shot again and
/// again (ARCHIMEDES, every second) gets its shot at once: there is no model to wait for.
#[test]
fn a_scripts_use_by_an_actor_with_no_model_does_not_wait_for_one() {
    const CANNON: FormId = FormId(0x843);
    let mut world = fixture(b"STAT", None);
    world.resource_mut::<Combat>().forms.weapons.insert(CANNON, WeaponStats {
        anim_type: Some("Rifle - Ballistic (2 Hand)".into()), projectile: Some(FormId(0x850)), clip_size: 200, ammo_use: 1,
        attack_shots_per_sec: 1.0, attack_mult: 1.0, anim_mult: 1.0, ..Default::default()
    });
    {
        let mut sim = world.resource_mut::<SimState>();
        sim.world.add_item(SHOOTER, CANNON, 1).unwrap();
        sim.world.equip(SHOOTER, CANNON).unwrap();
    }
    for _ in 0..3 {
        let mut use_ = WeaponUse::of_script(Some(CANNON), None, TARGET, 1, false, false, true, true, None);
        use_.in_place = true;
        world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.give_weapon_use(SHOOTER, use_);
        for _ in 0..10 {
            world.run_system_once(shoot).unwrap();
        }
        assert_eq!(world.resource_mut::<Messages<ActorFire>>().drain().count(), 1, "one shot within its second");
    }
}
