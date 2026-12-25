//! #9836: a creature's own attack beside its flame, through the systems that share it:
//! `switch` chooses the arm, `npc_combat::fight` attacks with it. Made-up records, no
//! assets; the draw clips are taken as played. The same for a Melee Only creature whose
//! body gun is no flame (#9851).

use super::*;
use crate::attack_anims::{AttackTimes, Move, PlayAttack};
use crate::authored_test_records::*;
use crate::combat_tactics::Battle;
use crate::npc_combat::fight;
use bevy::ecs::system::RunSystemOnce;
use fnv_actor::weapon::WeaponAnim;
use fnv_combat::data::{AmmoStats, ProjectileStats, WeaponStats};
use fnv_game::combat_group::OutOfReach;
use fnv_game::detection::{Band, Detection};
use nvf_play::combat::{ActorFire, ActorStrike, Combat};
use nvf_play::player::Player;
use std::collections::HashMap;

const BEAST: FormId = FormId(0x801);
const BASE: u32 = 0x802;
const FLAME: FormId = FormId(0x803);
const BREATH: FormId = FormId(0x808);
const LIST: u32 = 0x804;
const CELL: u32 = 0x805;
const STYLE: u32 = 0x806;
const ROUNDS: FormId = FormId(0x807);
const NODE: &str = "ProjectileNode_Breath";
const FRAME: f32 = 0.1;

fn stance() -> Arc<Stance> {
    Arc::new(Stance {
        prefix: "2hl".into(),
        clips: BTreeMap::new(),
        weapon_only: BTreeMap::new(),
        facts: Default::default(),
        holster: String::new(),
        drawn: String::new(),
        weapon_node: 0,
        no_weapon_node: true,
        bones: HashMap::new(),
        weapon_rest: None,
        sneak_weapon_rest: None,
        grip: None,
        sneak_grip: None,
        holstered_off: Vec::new(),
        moves: Arc::default(),
        folder: String::new(),
        sneak: BTreeMap::new(),
        sneak_weapon_only: BTreeMap::new(),
        sneak_facts: Default::default(),
    })
}

/// The beast at the origin with its flame drawn, fighting the player.
fn fixture(melee_only: bool, projectile: &str) -> World {
    // CREA DATA: type, three skills, health, two unused bytes, damage, attributes.
    let data = [vec![0, 50, 50, 50], le16(500), le16(0), le16(20), vec![5; 7]].concat();
    let beast = record(b"CREA", 0, BASE, &[
        sub(b"EDID", z("TestBeast")),
        sub(b"LNAM", u32s(&[LIST])),
        // Aggression, confidence (Foolhardy: without it a coward, which only flees), the rest nought.
        sub(b"AIDT", [vec![2, 4], vec![0; 18]].concat()),
        sub(b"DATA", data),
        sub(b"RNAM", vec![200]),
        sub(b"ZNAM", u32s(&[STYLE])),
    ]);
    // CSTY CSSD: ten words before the restrictions, five after; it always takes cover.
    let one = 1.0f32.to_bits();
    let mut simple = [0u32; 16];
    simple[1] = 100.0f32.to_bits();
    (simple[8], simple[10], simple[11], simple[14], simple[15]) = (one, u32::from(melee_only), one, one, one);
    let style = record(b"CSTY", 0, STYLE, &[sub(b"EDID", z("TestStyle")), sub(b"CSSD", u32s(&simple))]);
    let placed = record(b"ACRE", 0, BEAST.0, &[sub(b"NAME", u32s(&[BASE])), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0, CELL, &[]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed))].concat();
    let raw = [
        tes4(),
        top(b"WEAP", &record(b"WEAP", 0, FLAME.0, &[sub(b"EDID", z("TestFlame"))])),
        top(b"AMMO", &record(b"AMMO", 0, ROUNDS.0, &[sub(b"EDID", z("TestRounds"))])),
        top(b"CREA", &beast),
        top(b"CSTY", &style),
        top(b"FLST", &record(b"FLST", 0, LIST, &[sub(b"EDID", z("TestBreaths")), sub(b"LNAM", u32s(&[FLAME.0]))])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ]
    .concat();
    let plugins = Box::leak(Box::new(vec![fnv_esm::Plugin::parse(&raw, "Authored.esm".into()).unwrap()]));
    let mut script = ScriptState::over_plugins(plugins);
    let g = &mut script.rt.as_mut().unwrap().game;
    let mut sim = SimState { forms: g.world.forms, refs: g.world.placed, world: fnv_sim::World::new(g.world.forms, g.world.placed, Default::default()) };
    // The rules run on the simulation's world, swapped in for the frame.
    sim.world.add_item(BEAST, FLAME, 1).unwrap();
    assert!(g.start_combat(BEAST, FormId::PLAYER_REF));
    let seen = Detection { value: 100.0, band: Band::Detected, seen: true, ..Default::default() };
    g.detection.pairs.insert((BEAST, FormId::PLAYER_REF), (seen, 0.0));
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()));
    let play = nvf_play::PlayData {
        lo, schema, index: Box::leak(Box::default()), world: 0, interior: Some(CELL), eye: [0.0; 3],
        heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false,
    };
    let style = world_style(&script);
    assert_eq!(style, u32::from(melee_only), "the authored combat style is read");
    let mut combat = Combat::over_plugins(play);
    combat.forms.weapons.insert(FLAME, WeaponStats {
        edid: Some("TestFlame".into()), embedded: true, embedded_node: Some(NODE.into()), projectile: Some(BREATH),
        automatic: true, fire_rate: 5.0, clip_size: 20, attack_mult: 1.0, anim_mult: 1.0, max_range: 900.0, ..Default::default()
    });
    combat.forms.projectiles.insert(BREATH, ProjectileStats { kind: Some(projectile.into()), ..Default::default() });
    let mut world = World::new();
    world.insert_resource(Time::<()>::default());
    world.insert_resource(script);
    world.insert_resource(sim);
    world.insert_resource(combat);
    world.init_resource::<Fighters>();
    world.init_resource::<Battle>();
    world.init_resource::<BodyStats>();
    world.init_resource::<AttackTimes>();
    world.init_resource::<nvf_play::combat::held_grenade_probe::Probe>();
    world.init_resource::<Messages<ActorFire>>();
    world.init_resource::<Messages<ActorStrike>>();
    world.init_resource::<Messages<PlayAttack>>();
    world.insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None });
    let skel = PreparedSkeleton {
        names: vec![Some("Bip01".into()), Some(NODE.into())],
        parents: vec![None, Some(0)],
        ..Default::default()
    };
    let rig = ActorRig { reference: BEAST.0, base: BASE, body: BASE, skeleton: String::new(), skel: Arc::new(skel), nodes: vec![], base_scale: 1.0 };
    let arm = |weapon, name: &str, stance, melee, max_range, dps| BodyArm {
        weapon, name: name.into(), stance, limb: None, blast: 0.0,
        rule: Arm { melee, min_range: 0.0, max_range, strike: 0.0, blast: 0.0, dps, usable: true },
    };
    let mut body = BodyArms {
        arms: vec![arm(Some(FLAME), "TestFlame", Some(stance()), false, 900.0, 30.0), arm(None, "its own attack", None, true, 0.0, 0.0)],
        current: None,
        since: None,
        own: Some(Arc::new(CreatureClips { clips: BTreeMap::new(), facts: Default::default() })),
    };
    let mut player = BlendPlayer::new(Vec::new(), Arc::new(Vec::new()));
    let e = world.spawn_empty().id();
    take_up(&mut world.commands(), e, &rig, &mut player, &mut body, Some(0), true);
    world.entity_mut(e).insert((rig, body, player, BodyMelee { own: true }, GlobalTransform::from(crate::world::game_to_bevy()), InheritedVisibility::VISIBLE));
    world.flush();
    world
}

fn world_style(script: &ScriptState) -> u32 {
    script.rt.as_ref().unwrap().game.combat_style(BEAST).map_or(0, |s| s.weapon_restrictions)
}

/// `seconds` of the fight with the player `d` units away: (shots, own blows begun).
fn fought(world: &mut World, d: f32, seconds: f32) -> (usize, usize) {
    world.resource_mut::<Player>().feet = [0.0, d, 0.0];
    let (mut shots, mut blows) = (0, 0);
    for _ in 0..(seconds / FRAME) as usize {
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(FRAME));
        world.run_system_once(fight).unwrap();
        world.run_system_once(switch).unwrap();
        for mut hold in world.query::<&mut WeaponHold>().iter_mut(world) {
            hold.anim = WeaponAnim::new(true);
        }
        shots += world.resource_mut::<Messages<ActorFire>>().drain().count();
        world.resource_mut::<Messages<ActorStrike>>().clear();
        blows += world.resource_mut::<Messages<PlayAttack>>().drain().filter(|a| a.melee && a.weapon.is_none() && a.kind == Move::Attack).count();
    }
    (shots, blows)
}

fn current(world: &mut World) -> Option<usize> {
    world.query::<&BodyArms>().single(world).unwrap().current
}

/// Where the creature means to stop closing in.
fn stop(world: &World) -> f32 {
    world.resource::<ScriptState>().rt.as_ref().unwrap().game.awareness.engage[&BEAST].0
}

/// The player found out of its reach, or in it again (`fnv_ai::alert`'s work).
fn mark(world: &mut World, on: bool) {
    let mut script = world.resource_mut::<ScriptState>();
    let marks = &mut script.rt.as_mut().unwrap().game.awareness.tactics.out_of_reach;
    marks.clear();
    if on {
        marks.insert(BEAST, OutOfReach { target: FormId::PLAYER_REF, since: 0.0, probe_at: f64::MAX });
    }
}

/// Its body gun reaches only `reach` units.
fn shorten(world: &mut World, reach: f32) {
    world.resource_mut::<Combat>().forms.weapons.get_mut(&FLAME).unwrap().max_range = reach;
    world.query::<&mut BodyArms>().single_mut(world).unwrap().arms[0].rule.max_range = reach;
}

/// #9836: the original's Gojira, whose flame's Max Range is far above the distance shots are
/// started from, stopped short of the player and only flamed.
#[test]
fn a_long_flames_bearer_keeps_to_it() {
    let mut world = fixture(false, "Flame");
    shorten(&mut world, 5000.0);
    // Its projectile reaches less far: what it stands off by, not what the rule reads.
    world.resource_mut::<Combat>().forms.projectiles.get_mut(&BREATH).unwrap().range = 600.0;
    let (shots, blows) = fought(&mut world, 500.0, 4.0);
    assert!(shots > 0, "its flame at a distance");
    assert_eq!((blows, current(&mut world)), (0, Some(0)));
    let strike = world.resource::<Fighters>().own_strike(BEAST.0).unwrap();
    assert!(stop(&world) > strike, "it stands off, at {}", stop(&world));
    let (shots, blows) = fought(&mut world, strike - 10.0, 10.0);
    assert!(shots > 0);
    assert_eq!((blows, current(&mut world)), (0, Some(0)));
}

/// #9836: the original's fire gecko never breathed fire at a player it could reach.
#[test]
fn a_short_flame_is_only_for_a_target_out_of_reach() {
    let mut world = fixture(false, "Flame");
    shorten(&mut world, 600.0);
    // On its way in from beyond its flame's reach, and within it: no breath.
    assert_eq!(fought(&mut world, 1000.0, 3.0), (0, 0));
    let strike = world.resource::<Fighters>().own_strike(BEAST.0).unwrap();
    assert!(stop(&world) < strike, "it closes in, to {}", stop(&world));
    assert_eq!((fought(&mut world, 500.0, 5.0), current(&mut world)), ((0, 0), Some(1)));
    // Backing away a little, still none.
    assert_eq!((fought(&mut world, 690.0, 5.0), current(&mut world)), ((0, 0), Some(1)));
    let (shots, blows) = fought(&mut world, strike - 10.0, 10.0);
    assert_eq!(shots, 0);
    assert!(blows >= 2, "{blows}");
    // Out of its reach: the flame.
    mark(&mut world, true);
    let (shots, _) = fought(&mut world, 500.0, 6.0);
    assert!(shots > 0);
    assert_eq!(current(&mut world), Some(0));
    // Beyond its flame's reach there it hides, as a gunman does.
    fought(&mut world, 1000.0, 1.0);
    assert!(world.resource::<Fighters>().hides(BEAST.0));
}

/// #9851: a Melee Only creature took its gun up at a distance and then had only fists.
#[test]
fn a_melee_only_creature_fires_from_afar_as_it_closes_in_then_strikes() {
    let mut world = fixture(true, "Missile");
    let (shots, blows) = fought(&mut world, 900.0, 4.0);
    assert!(shots > 0, "it fires from afar");
    assert!(!world.resource::<Fighters>().uses_cover(BEAST.0), "it keeps coming, whatever its Take Cover Chance");
    assert_eq!((blows, current(&mut world)), (0, Some(0)));
    let strike = world.resource::<Fighters>().own_strike(BEAST.0).unwrap();
    assert!(stop(&world) < strike, "it closes in all the time, to {}", stop(&world));
    // Nearer: no more shots; it changes over once the last one is over, still out of reach.
    assert_eq!((fought(&mut world, 600.0, 1.0), current(&mut world)), ((0, 0), Some(0)));
    assert_eq!((fought(&mut world, 600.0, 4.0), current(&mut world)), ((0, 0), Some(1)));
    assert!(stop(&world) < strike);
    let (shots, blows) = fought(&mut world, strike - 10.0, 10.0);
    assert_eq!((shots, current(&mut world)), (0, Some(1)));
    assert!(blows >= 2, "its own attack, not fists: {blows}");

    // A fight begun near: its own attack at once, no shot.
    let mut world = fixture(true, "Missile");
    assert_eq!((fought(&mut world, 600.0, 4.0), current(&mut world)), ((0, 0), Some(1)));
    // The player found out of its reach: the gun again, from where it stands.
    mark(&mut world, true);
    // It hides from it at no moment, its own attack still in hand or not.
    for _ in 0..30 {
        fought(&mut world, 600.0, FRAME * 1.5);
        assert!(!world.resource::<Fighters>().hides(BEAST.0), "with {:?} in use", current(&mut world));
    }
    let (shots, blows) = fought(&mut world, 600.0, 6.0);
    assert!(shots > 0);
    assert_eq!((blows, current(&mut world)), (0, Some(0)));
    // Down again: its own attack.
    mark(&mut world, false);
    fought(&mut world, 600.0, 4.0);
    assert_eq!((fought(&mut world, 600.0, 3.0), current(&mut world)), ((0, 0), Some(1)));

    // The same creature with no restriction stands off with a gun that is no flame.
    let mut world = fixture(false, "Missile");
    fought(&mut world, 900.0, 1.0);
    assert!(stop(&world) > strike, "{}", stop(&world));
    assert!(world.resource::<Fighters>().uses_cover(BEAST.0));
}

/// #9851: the melee roboscorpion's case. Only Melee Only creatures lose their gun so.
#[test]
fn a_melee_only_creature_without_rounds_fires_no_gun() {
    let needs_rounds = |world: &mut World| {
        let forms = &mut world.resource_mut::<Combat>().forms;
        forms.ammo.insert(ROUNDS, AmmoStats::default());
        forms.weapons.get_mut(&FLAME).unwrap().ammo = Some(ROUNDS);
    };
    let mut world = fixture(true, "Missile");
    needs_rounds(&mut world);
    assert_eq!((fought(&mut world, 900.0, 4.0), current(&mut world)), ((0, 0), Some(1)));
    // Given some, it fires; they are not used up.
    world.resource_mut::<SimState>().world.add_item(BEAST, ROUNDS, 1).unwrap();
    let (shots, _) = fought(&mut world, 900.0, 6.0);
    assert!(shots > 1, "{shots}");
    assert_eq!(world.resource::<SimState>().world.peek(BEAST).unwrap().inventory.as_ref().unwrap().count(ROUNDS), 1);

    let mut world = fixture(false, "Missile");
    needs_rounds(&mut world);
    let (shots, _) = fought(&mut world, 900.0, 4.0);
    assert!(shots > 0);
}
