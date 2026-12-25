use super::*;
use bevy::ecs::system::SystemState;
use fnv_esm::raw::{write_subrecords, Subrecord};

const PISTOL: FormId = FormId(0x810);
const MARIA: FormId = FormId(0x811);
const KNIFE: FormId = FormId(0x812);
const CLUB: FormId = FormId(0x813);
const SHOTGUN: FormId = FormId(0x814);
const AMMO: FormId = FormId(0x815);
const SHELL: FormId = FormId(0x816);
const NPC: FormId = FormId(0x802);
const PROJECTILE: FormId = FormId(0x817);
const ARMOR: FormId = FormId(0x819);
const TARGET_FEET: [f32; 3] = [0.0, 256.0, 0.0];
const CELL: FormId = FormId(0x803);

fn sub(sig: [u8; 4], data: impl Into<Vec<u8>>) -> Subrecord {
    Subrecord {
        sig,
        data: data.into(),
        extended: false,
    }
}

fn record(sig: &[u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [
        &sig[..],
        &(body.len() as u32).to_le_bytes(),
        &[0; 4],
        &id.0.to_le_bytes(),
        &[0; 4],
        &15u16.to_le_bytes(),
        &[0; 2],
        &body,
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

fn weapon_fixture() -> fnv_esm::Plugin {
    let header = record(b"TES4", FormId(0), &[sub(*b"HEDR", [1.34f32.to_le_bytes(), [0; 4], 0x800u32.to_le_bytes()].concat())]);
    let actor = FormId(0x806);
    let npc = |id, name: &[u8]| record(b"NPC_", id, &[
        sub(*b"EDID", name), sub(*b"DATA", [100i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
    ]);
    let pos = TARGET_FEET.into_iter().chain([0.0; 3]).flat_map(f32::to_le_bytes).collect::<Vec<_>>();
    let placed = record(b"ACHR", NPC, &[
        sub(*b"EDID", b"FightRef\0"), sub(*b"NAME", actor.0.to_le_bytes()), sub(*b"DATA", pos),
    ]);
    let cell = record(b"CELL", CELL, &[sub(*b"EDID", b"FightCell\0"), sub(*b"DATA", [1])]);
    let cell = [cell, group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &placed))].concat();
    let weapon = |id, name: &[u8], animation: u32, ammo: Option<FormId>| {
        let data = [10i32.to_le_bytes().as_slice(), &100i32.to_le_bytes(), &1.0f32.to_le_bytes(), &[10, 0, 5]].concat();
        let mut dnam = animation.to_le_bytes().to_vec();
        dnam.resize(204, 0);
        dnam[4..8].copy_from_slice(&1.0f32.to_le_bytes());
        dnam[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        if ammo.is_some() {
            dnam[14] = 1;
            dnam[36..40].copy_from_slice(&PROJECTILE.0.to_le_bytes());
            dnam[42] = 1;
        }
        let mut fields = vec![sub(*b"EDID", name), sub(*b"DATA", data), sub(*b"DNAM", dnam)];
        fields.extend(ammo.map(|id| sub(*b"NAM0", id.0.to_le_bytes())));
        record(b"WEAP", id, &fields)
    };
    let ammo = |id, name: &[u8]| record(b"AMMO", id, &[sub(*b"EDID", name), sub(*b"DATA", [0; 13])]);
    let mut projectile = [0; 84];
    projectile[2..4].copy_from_slice(&1u16.to_le_bytes());
    projectile[8..12].copy_from_slice(&1000.0f32.to_le_bytes());
    projectile[12..16].copy_from_slice(&5000.0f32.to_le_bytes());
    let bytes = [
        header,
        group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE, b"Player\0"), npc(actor, b"TestNpc\0")].concat()),
        group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &cell))),
        group(*b"WEAP", 0, &[
            weapon(PISTOL, b"WeapNV9mmPistol\0", 3, Some(AMMO)),
            weapon(MARIA, b"WeapNV9mmPistolUnique\0", 3, Some(AMMO)),
            weapon(KNIFE, b"WeapKnifeCombat\0", 1, None),
            weapon(CLUB, b"WeapNVDriverUnique\0", 2, None),
            weapon(SHOTGUN, b"WeapNVRiotShotgun\0", 5, Some(SHELL)),
        ].concat()),
        group(*b"ARMO", 0, &record(b"ARMO", ARMOR, &[
            sub(*b"EDID", b"TestArmor\0"),
            sub(*b"BMDT", [4u32.to_le_bytes(), [0; 4]].concat()),
            sub(*b"DATA", [1u32.to_le_bytes(), 100u32.to_le_bytes(), 1.0f32.to_le_bytes()].concat()),
        ])),
        group(*b"PROJ", 0, &record(b"PROJ", PROJECTILE, &[sub(*b"DATA", projectile)])),
        group(*b"AMMO", 0, &[ammo(AMMO, b"Ammo9mm\0"), ammo(SHELL, b"Ammo12Ga\0")].concat()),
    ].concat();
    fnv_esm::Plugin::parse(&bytes, "PilotWeaponTest.esm".into()).unwrap()
}

fn with_fight(test: impl FnOnce(&mut Pilot, &mut Hands<'_, '_>)) {
    let plugins: &'static [_] = Box::leak(Box::new([weapon_fixture()]));
    let mut script = nvf_play::script::fixtures::over_plugins(plugins);
    let game = &mut script.rt.as_mut().unwrap().game;
    game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
    game.player_entered(Some(CELL));
    let mut world = crate::outfits::tests::empty_world_data();
    world.lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let space = Space::Interior(CELL.0);
    let mesh = fnv_nav::record::NavMeshRecord {
        form_id: 0x818,
        vertices: vec![[-512.0, -512.0, 0.0], [512.0, -512.0, 0.0], [0.0, 1024.0, 0.0]],
        triangles: vec![fnv_nav::record::Triangle { v: [0, 1, 2], edges: [-1; 3], flags: 0, cover: 0 }],
        ..Default::default()
    };
    let mut nav = crate::nav::NavState::without_graph();
    nav.graph = std::sync::Arc::new(fnv_nav::NavGraph::assemble(&[(&mesh, Some(CELL.0), Some(space))]));
    let mut index = fnv_world::WorldIndex::default();
    index.cells.insert(CELL.0, fnv_world::index::Cell { form_id: CELL.0, data_flags: 1, ..Default::default() });
    world.index = Box::leak(Box::new(index));
    let (forms, refs) = (game.world.forms, game.world.placed);
    let mut sim = SimState {
        forms,
        refs,
        world: fnv_sim::World::new(forms, refs, Default::default()),
    };
    std::mem::swap(&mut game.world, &mut sim.world);

    let mut app = App::new();
    app.add_message::<nvf_play::wait::OpenWait>()
        .add_message::<nvf_play::wait::WaitInput>()
        .add_message::<nvf_play::terminal::TerminalInput>()
        .add_message::<TravelRequest>()
        .add_message::<nvf_play::world_sounds::Activated>();
    let mut writers = SystemState::<(
        MessageWriter<nvf_play::wait::OpenWait>,
        MessageWriter<nvf_play::wait::WaitInput>,
        MessageWriter<nvf_play::terminal::TerminalInput>,
        MessageWriter<TravelRequest>,
        MessageWriter<nvf_play::world_sounds::Activated>,
    )>::new(app.world_mut());
    let (mut wait_open, mut wait_input, mut terminal_input, mut travel, mut activated) =
        writers.get_mut(app.world_mut()).unwrap();
    let mut hands = Hands {
        script: &mut script,
        sim: &mut sim,
        phys: &mut PhysState::default(),
        player: &mut Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 32.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        },
        intent: &mut MoveIntent::default(),
        control: &mut PlayerControl::default(),
        locks: &ControlLocks::default(),
        location: &Location {
            world: 0,
            interior: Some(CELL.0),
        },
        target: &Target::default(),
        nav: Some(&nav),
        world: &world,
        doors: &nvf_play::doors::Doors::default(),
        in_menu: false,
        wait_menu: &nvf_play::wait::WaitMenu::default(),
        wait_open: &mut wait_open,
        wait_input: &mut wait_input,
        terminal: &nvf_play::terminal::TerminalScreen::default(),
        terminal_input: &mut terminal_input,
        travel: &mut travel,
        activated: &mut activated,
        combat: None,
        object_hits: None,
        hud: None,
        next_state: None,
        dt: 1.0 / 60.0,
    };
    hands.phys.world.set_actor_volume(NPC.0, fnv_phys::HitVolume {
        feet: TARGET_FEET, radius: 12.0, height: 64.0, dead: false,
    });
    let mut pilot = Pilot::new(vec![], None, true);
    pilot.god = true;
    test(&mut pilot, &mut hands);
}

fn equip_walkthrough(pilot: &mut Pilot, hands: &mut Hands<'_, '_>, id: FormId, edid: &str) {
    hands.game(|g| g.world.add_item(FormId::PLAYER_REF, id, 1).unwrap());
    pilot.actions.push(Action::Call { line: format!("player.EquipItem {edid}"), label: None });
    assert_eq!(step(pilot, hands), Some(None));
    pilot.next(None);
    assert_eq!(pilot.walkthrough_weapon, Some(id));
}

fn start_kill(pilot: &mut Pilot, hands: &mut Hands<'_, '_>) {
    pilot.actions.push(Action::Kill { target: Some("FightRef".into()), actor: None, killer: None });
    assert_eq!(step(pilot, hands), None);
    assert!(matches!(pilot.phase, Phase::Fight(..)));
}

fn assert_equipped(hands: &mut Hands<'_, '_>, id: FormId) {
    assert_eq!(hands.game(|g| g.weapon_equipped(FormId::PLAYER_REF)), Some(Some(id)));
}

#[test]
fn kill_preserves_the_walkthrough_pistol_knife_and_club_at_its_first_frame() {
    for (id, name) in [(MARIA, "WeapNV9mmPistolUnique"), (KNIFE, "WeapKnifeCombat"), (CLUB, "WeapNVDriverUnique")] {
        with_fight(|pilot, hands| {
            equip_walkthrough(pilot, hands, id, name);
            start_kill(pilot, hands);
            assert_equipped(hands, id);
            let reach = usable_walkthrough_weapon(pilot, hands).unwrap();
            assert_eq!(matches!(reach, WalkthroughReach::Melee(_)), id != MARIA);
        });
    }
}

#[test]
fn kill_arms_an_unarmed_player_and_escalates_normally() {
    with_fight(|pilot, hands| {
        start_kill(pilot, hands);
        assert_equipped(hands, PISTOL);
        pilot.now = ARMS[1].0;
        assert_eq!(step(pilot, hands), None);
        assert_equipped(hands, SHOTGUN);
    });
}

#[test]
fn losing_a_walkthrough_pistol_starts_fallback_at_the_first_tier() {
    for god in [true, false] {
        with_fight(|pilot, hands| {
            pilot.god = god;
            hands.game(|g| g.world.add_item(FormId::PLAYER_REF, AMMO, 1).unwrap());
            equip_walkthrough(pilot, hands, MARIA, "WeapNV9mmPistolUnique");
            start_kill(pilot, hands);
            assert_equipped(hands, MARIA);
            hands.game(|g| {
                if god {
                    g.world.inventory_mut(FormId::PLAYER_REF).unwrap().map_equipped(MARIA, |extra| {
                        fnv_sim::inventory::Extra { condition: Some(0.0), ..extra }
                    });
                } else {
                    g.world.remove_item(FormId::PLAYER_REF, AMMO, 1).unwrap();
                }
            });
            pilot.now = ARMS[1].0 + 1.0;
            assert_eq!(step(pilot, hands), None);
            assert_equipped(hands, PISTOL);
            assert_eq!(pilot.walkthrough_weapon, None);
            if god {
                pilot.now += ARMS[1].0;
                assert_eq!(step(pilot, hands), None);
                assert_equipped(hands, SHOTGUN);
            }
        });
    }
}

fn attack_app(hands: &mut Hands<'_, '_>) -> App {
    let mut app = App::new();
    let (forms, refs) = (hands.sim.forms, hands.sim.refs);
    let world = std::mem::replace(&mut hands.sim.world, fnv_sim::World::new(forms, refs, Default::default()));
    app.insert_resource(SimState { forms, refs, world })
        .insert_resource(std::mem::take(hands.phys))
        .insert_resource(*hands.player)
        .insert_resource(*hands.control)
        .insert_resource(*hands.intent)
        .insert_resource(nvf_play::combat::WeaponAnim { ready: true, ..Default::default() });
    nvf_play::combat::install_player_attack_fixture(&mut app, hands.world.lo, hands.world.schema);
    app
}

#[test]
fn reduced_melee_reach_walk_closes_before_a_real_hit() {
    use nvf_play::combat::CombatStats;

    with_fight(|pilot, hands| {
        let params = fnv_phys::CharacterParams { radius: 28.0, ..Default::default() };
        hands.phys.player = Some(hands.phys.world.add_character(0, params, hands.player.feet));
        equip_walkthrough(pilot, hands, KNIFE, "WeapKnifeCombat");
        let Some(WalkthroughReach::Melee(full_reach)) = usable_walkthrough_weapon(pilot, hands) else {
            panic!("fixture needs melee reach");
        };
        let multiplier = 0.4;
        hands.game(|g| g.tweaks.melee_reach_mult = multiplier);
        let Some(WalkthroughReach::Melee(reach)) = usable_walkthrough_weapon(pilot, hands) else {
            panic!("fixture needs reduced melee reach");
        };
        let expected = (full_reach - params.radius) * multiplier + params.radius;
        assert!((reach - expected).abs() < 0.001);
        start_kill(pilot, hands);
        for frame in 1..=120 {
            pilot.now = f64::from(frame) * f64::from(hands.dt);
            *hands.intent = MoveIntent::default();
            assert_eq!(step(pilot, hands), None);
            if hands.control.trigger { break; }
            let dir = hands.player.look_dir();
            let stride = hands.intent.forward * 200.0 * hands.dt;
            let [x, y, z] = hands.feet();
            let next = [x + dir[0] * stride, y + dir[1] * stride, z];
            hands.phys.world.place_character(hands.phys.player.as_mut().unwrap(), next);
            hands.player.feet = next;
        }
        assert!(hands.control.trigger);
        assert!(hdist(hands.feet(), TARGET_FEET) <= reach);

        let mut app = attack_app(hands);
        let mut script = nvf_play::script::fixtures::over_plugins(&[]);
        script.rt = hands.script.rt.take();
        app.insert_resource(script);
        attack_frame(&mut app);
        app.world_mut().resource_mut::<PlayerControl>().trigger = false;
        for _ in 0..120 {
            attack_frame(&mut app);
            if app.world().resource::<CombatStats>().melee_hits > 0 { break; }
        }
        assert_eq!(app.world().resource::<CombatStats>().melee_hits, 1);
    });
}

fn attack_frame(app: &mut App) {
    app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f64(1.0 / 60.0));
    app.update();
}

struct RestoreGod(bool);
impl Drop for RestoreGod {
    fn drop(&mut self) {
        nvf_play::combat::set_god_mode(self.0);
    }
}

#[test]
fn maria_equipped_without_ammo_in_god_mode_fires_its_own_round() {
    use nvf_play::combat::{Combat, CombatStats};
    with_fight(|pilot, hands| {
        equip_walkthrough(pilot, hands, MARIA, "WeapNV9mmPistolUnique");
        hands.game(|g| {
            let inv = g.world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap();
            assert_eq!((inv.count(AMMO), inv.equipped_magazine(MARIA).unwrap_or(0)), (0, 0));
        }).unwrap();
        start_kill(pilot, hands);
        assert_eq!(step(pilot, hands), None);
        assert!(hands.control.trigger);
        assert_equipped(hands, MARIA);
        let mut app = attack_app(hands);
        let _restore = RestoreGod(nvf_play::combat::god_mode());
        nvf_play::combat::set_god_mode(true);
        for _ in 0..120 {
            attack_frame(&mut app);
            if app.world().resource::<CombatStats>().shots > 0 { break }
        }
        let combat = app.world().resource::<Combat>();
        assert_eq!(combat.player_weapon(), Some(MARIA));
        assert!(combat.magazine_for_save().is_some_and(|(_, count)| count > 0));
        let stats = app.world().resource::<CombatStats>();
        assert_eq!((stats.shots, stats.projectiles), (1, 1));
        let inv = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap();
        assert_eq!(inv.count(AMMO), 0);
    });
}

#[test]
fn melee_walk_closes_distance_before_combat_starts_a_swing() {
    with_fight(|pilot, hands| {
        equip_walkthrough(pilot, hands, KNIFE, "WeapKnifeCombat");
        let Some(WalkthroughReach::Melee(reach)) = usable_walkthrough_weapon(pilot, hands) else { panic!("fixture needs melee reach") };
        let start = hands.feet();
        assert!(hdist(start, TARGET_FEET) > reach);
        start_kill(pilot, hands);
        for frame in 1..=120 {
            pilot.now = f64::from(frame) * f64::from(hands.dt);
            *hands.intent = MoveIntent::default();
            assert_eq!(step(pilot, hands), None);
            if hands.control.trigger { break }
            // Integrate Pilot's movement intent on the flat mesh without rendering.
            let dir = hands.player.look_dir();
            let stride = hands.intent.forward * 200.0 * hands.dt;
            let feet = hands.feet();
            hands.player.feet = [feet[0] + dir[0] * stride, feet[1] + dir[1] * stride, feet[2]];
        }
        assert!(hands.control.trigger);
        assert!(hdist(start, hands.feet()) > 0.0);
        assert!(hdist(hands.feet(), TARGET_FEET) <= reach);
        assert_equipped(hands, KNIFE);
        let pressed = *hands.control;
        pilot.now += 0.2;
        assert_eq!(step(pilot, hands), None);
        let released = *hands.control;
        assert!(!released.trigger);
        *hands.control = pressed;
        let mut app = attack_app(hands);
        attack_frame(&mut app);
        assert_eq!(app.world().resource::<nvf_play::combat::WeaponAnim>().attacks, 0);
        *app.world_mut().resource_mut::<PlayerControl>() = released;
        attack_frame(&mut app);
        assert_eq!(app.world().resource::<nvf_play::combat::WeaponAnim>().attacks, 1);
    });
}

#[test]
fn unequipping_the_walkthrough_weapon_between_fights_rearms_without_god_mode() {
    with_fight(|pilot, hands| {
        pilot.god = false;
        start_kill(pilot, hands);
        assert_equipped(hands, PISTOL);
        assert!(pilot.armed);
        assert_eq!(hands.game(|g| g.kill(NPC, Some(FormId::PLAYER_REF))), Some(true));
        assert_eq!(step(pilot, hands), Some(None));
        pilot.next(None);

        equip_walkthrough(pilot, hands, MARIA, "WeapNV9mmPistolUnique");
        pilot.actions.push(Action::Call { line: "player.UnequipItem WeapNV9mmPistolUnique".into(), label: None });
        assert_eq!(step(pilot, hands), Some(None));
        assert_eq!(hands.game(|g| g.weapon_equipped(FormId::PLAYER_REF)), Some(None));
        pilot.next(None);

        let pre_fight_condition = 0.375;
        hands.game(|g| {
            g.resurrect(NPC, false);
            let player = FormId::PLAYER_REF;
            g.world.add_item(player, ARMOR, 1).unwrap();
            g.world.equip(player, ARMOR).unwrap();
            let inv = g.world.inventory_mut(player).unwrap();
            assert!(inv.is_equipped(ARMOR));
            inv.map_equipped(ARMOR, |extra| fnv_sim::inventory::Extra { condition: Some(pre_fight_condition), ..extra });
            assert_eq!(inv.condition_in_use(ARMOR), Some(pre_fight_condition));
        }).unwrap();
        start_kill(pilot, hands);
        assert_equipped(hands, PISTOL);
        let inv = hands.sim.world.inventory_mut(FormId::PLAYER_REF).unwrap();
        assert!(inv.is_equipped(ARMOR));
        assert_eq!(inv.condition_in_use(ARMOR), Some(pre_fight_condition));
        assert!(hands.sim.world.item_count(FormId::PLAYER_REF, AMMO).unwrap() > 0);
        assert!(pilot.walkthrough_weapon.is_none());
        assert!(pilot.walkthrough_fallback_at.is_none());
    });
}

#[test]
fn a_wall_at_melee_arrival_uses_the_unreachable_fallback() {
    blocked_melee_arrival(fnv_phys::layers::STATIC);
}

#[test]
fn transparent_collision_blocks_a_melee_strike() {
    blocked_melee_arrival(fnv_phys::layers::TRANSPARENT);
}

fn blocked_melee_arrival(layer: u8) {
    use fnv_collide::{CollisionObject, Iso, Motion, Shape};

    with_fight(|pilot, hands| {
        equip_walkthrough(pilot, hands, KNIFE, "WeapKnifeCombat");
        hands.player.feet = [0.0, TARGET_FEET[1] - 20.0, 0.0];
        let wall = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [256.0, 2.0, 100.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        hands.phys.world.add_ref(&fnv_phys::RefPose {
            form_id: 0x820,
            position: [0.0, TARGET_FEET[1] - 10.0, 100.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        }, &[wall]);
        pilot.actions.push(Action::Kill { target: Some("FightRef".into()), actor: None, killer: None });
        assert_eq!(step(pilot, hands), Some(None));
        assert!(!hands.control.trigger);
        assert!(pilot.findings.iter().any(|finding| finding["kind"] == "target_unreachable"
            && finding["text"].as_str().is_some_and(|text| text.contains("clear melee strike"))));
        assert_eq!(hands.game(|g| g.is_dead(NPC)), Some(true));
    });
}
