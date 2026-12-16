use super::*;
use crate::bindings::{Bindings, Control, Input};
use crate::combat::{self, Combat, WeaponAnim};
use crate::inertia::MovementInertia;
use crate::pad::device::tests::{control_button, playing_app};
use crate::player::MoveIntent;
use crate::sim::test_world;
use crate::stance::StanceMotion;
use fnv_combat::data::{CombatForms, WeaponStats};
use fnv_sim::forms::{BaseData, ItemKind};

const PLAYER: FormId = FormId::PLAYER_REF;
const FIRST: FormId = FormId(0x100);
const SECOND: FormId = FormId(0x101);
const AID: FormId = FormId(0x102);

struct Scene {
    app: App,
    pad: Entity,
}

impl Scene {
    fn new(armed: bool, drawn: bool) -> Self {
        let (mut app, pad) = playing_app(InputDevice::KeyboardMouse);
        let forms = [
            (FIRST, ItemKind::Weapon),
            (SECOND, ItemKind::Weapon),
            (AID, ItemKind::Aid),
        ]
        .into_iter()
        .map(|(id, kind)| {
            let mut base = test_world::item_base(id.0);
            let BaseData::Item(item) = &mut base.data else {
                unreachable!()
            };
            item.kind = kind;
            item.health = (kind == ItemKind::Weapon).then_some(100);
            base
        })
        .collect();
        let mut sim = test_world::sim(forms, Vec::new());
        let mut hotkeys = Hotkeys::default();
        for (index, id) in [(0, FIRST), (2, SECOND), (7, AID)] {
            sim.world.add_item(PLAYER, id, 1).unwrap();
            hotkeys
                .assign(
                    index,
                    Slot::new(id.0, 0),
                    sim.forms.item(id).map(|i| i.kind),
                )
                .unwrap();
        }
        if armed {
            sim.world.equip(PLAYER, FIRST).unwrap();
        }
        app.insert_resource(sim)
            .insert_resource(hotkeys)
            .insert_resource(PlayerControl {
                weapon_out: drawn,
                ..default()
            })
            .insert_resource(WeaponAnim {
                ready: drawn,
                ..default()
            })
            .init_resource::<MovementInertia>()
            .init_resource::<StanceMotion>()
            .init_resource::<MoveIntent>()
            .init_resource::<crate::sprint::Sprint>()
            .init_resource::<crate::sprint::SprintTuning>()
            .init_resource::<WeaponWheel>()
            .init_resource::<WheelAid>()
            .init_resource::<WheelStats>()
            .add_message::<ItemUsed>()
            .add_message::<UiSound>()
            .add_message::<TouchHotkey>()
            .add_systems(Update, read.before(crate::control::read_controls))
            .add_systems(
                Update,
                crate::sprint::update.after(crate::control::read_controls),
            );
        app.update();
        Self { app, pad }
    }

    fn button(&mut self, control: Control, down: bool) {
        control_button(
            &mut self.app,
            self.pad,
            InputDevice::KeyboardMouse,
            control,
            down,
        );
    }

    fn tap(&mut self, control: Control) {
        self.button(control, true);
        self.app.update();
        self.button(control, false);
        self.app.update();
    }

    fn animation(&mut self, anim: WeaponAnim) {
        self.app.insert_resource(anim);
    }

    fn equipped(&self) -> Vec<FormId> {
        self.app
            .world()
            .resource::<SimState>()
            .world
            .equipment(PLAYER)
            .unwrap()
    }

    fn control(&self) -> &PlayerControl {
        self.app.world().resource::<PlayerControl>()
    }

    fn sprinting(&self) -> bool {
        self.app.world().resource::<StanceMotion>().sprinting
    }
}

#[test]
fn sprint_eases_out_for_a_hotkey_swap_and_resumes_with_the_key_held() {
    let mut scene = Scene::new(true, true);
    {
        let mut inertia = scene.app.world_mut().resource_mut::<MovementInertia>();
        inertia.advanced = true;
        inertia.sprint = true;
    }
    scene
        .app
        .world_mut()
        .resource_mut::<Bindings>()
        .rebind(Control::Sprint, Input::Key(KeyCode::KeyG));
    scene.app.world_mut().resource_mut::<MoveIntent>().forward = 1.0;
    scene.button(Control::Sprint, true);
    scene.app.update();
    assert!(scene.sprinting());

    scene.tap(Control::Hotkey3);
    assert!(scene.control().sprint_held);
    assert!(
        !scene.sprinting(),
        "sprint eases out while the previous weapon is being put away"
    );
    assert!(scene.app.world().resource::<StanceMotion>().sprint_share > 0.0);
    assert_eq!(scene.equipped(), [FIRST]);
    scene.animation(WeaponAnim {
        holstering: true,
        ..default()
    });
    scene.app.update();
    assert_eq!(scene.equipped(), [FIRST]);

    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(scene.control().weapon_out, "drawn before the swap, drawn after (#5297)");
    assert!(
        scene.sprinting(),
        "holding sprint still resumes it after the swap"
    );
}

#[test]
fn attack_on_the_hotkey_release_cannot_redraw_the_old_weapon() {
    let mut scene = Scene::new(true, true);
    scene.button(Control::Hotkey3, true);
    scene.app.update();
    scene.button(Control::Hotkey3, false);
    scene.button(Control::Use, true);
    scene.app.update();
    assert!(
        !scene.control().weapon_out,
        "attack must not undo the pending holster"
    );
    assert!(!scene.control().trigger);

    scene.animation(WeaponAnim {
        holstering: true,
        ..default()
    });
    scene.app.update();
    assert_eq!(scene.equipped(), [FIRST]);
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(
        !scene.control().trigger,
        "held attack must not fire the replacement"
    );
}

#[test]
fn held_aim_redraw_waits_for_the_selected_weapon() {
    let mut scene = Scene::new(true, true);
    scene.app.insert_resource(crate::tweaks::TweakSettings {
        aiming_draws_weapon: true,
        ..default()
    });
    scene.button(Control::Block, true);
    scene.tap(Control::Hotkey3);
    assert!(
        !scene.control().weapon_out,
        "held aim must not redraw the old weapon"
    );

    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(
        scene.control().weapon_out,
        "the existing aim tweak draws the newly equipped weapon"
    );
}

#[test]
fn an_existing_holster_finishes_while_consumables_and_ammo_swap_still_work() {
    let mut scene = Scene::new(true, false);
    scene.animation(WeaponAnim {
        holstering: true,
        ..default()
    });
    scene.tap(Control::Hotkey3);
    assert_eq!(
        scene.equipped(),
        [FIRST],
        "keep the old weapon model through its holster"
    );
    scene.tap(Control::Hotkey8);
    let used = scene.app.world().resource::<Messages<ItemUsed>>();
    assert_eq!(
        used.get_cursor()
            .read(used)
            .map(|m| m.item)
            .collect::<Vec<_>>(),
        [AID.0]
    );
    scene.tap(Control::AmmoSwap);
    assert!(scene.control().ammo_swap);
    assert_eq!(scene.equipped(), [FIRST]);

    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(!scene.control().weapon_out);
}

#[test]
fn a_reload_allows_the_swap_by_default_and_the_opt_in_tweak_refuses_it() {
    for block_hotkeys in [false, true] {
        let mut scene = Scene::new(true, true);
        let mut forms = CombatForms::default();
        for weapon in [FIRST, SECOND] {
            forms.weapons.insert(
                weapon,
                WeaponStats {
                    clip_size: 5,
                    health: 100,
                    ..default()
                },
            );
        }
        let mut combat = Combat::from_forms(forms);
        combat.begin_reload_for_swap_test(FIRST);
        scene
            .app
            .insert_resource(combat)
            .insert_resource(crate::tweaks::TweakSettings {
                no_hotkeys_while_reloading: block_hotkeys,
                ..default()
            })
            .add_systems(
                Update,
                combat::equip_sync.after(crate::control::read_controls),
            );
        assert!(scene.app.world().resource::<Combat>().player_reloading());

        scene.tap(Control::Hotkey3);
        assert_eq!(scene.control().weapon_out, block_hotkeys);
        assert_eq!(scene.equipped(), [FIRST]);
        scene.animation(WeaponAnim::default());
        scene.app.update();
        assert_eq!(
            scene.equipped(),
            [if block_hotkeys { FIRST } else { SECOND }]
        );
        let combat = scene.app.world().resource::<Combat>();
        assert_eq!(
            combat.player_weapon(),
            Some(if block_hotkeys { FIRST } else { SECOND })
        );
        assert_eq!(combat.player_reloading(), block_hotkeys);
    }
}

#[test]
fn default_unarmed_equip_and_ready_item_cancellation_still_work() {
    let mut scene = Scene::new(false, false);
    scene.tap(Control::Hotkey1);
    assert_eq!(scene.equipped(), [FIRST]);
    assert!(!scene.control().weapon_out);
    assert!(!scene.sprinting());
    scene.tap(Control::ReadyItem);
    assert!(scene.control().weapon_out);

    scene.animation(WeaponAnim {
        drawing: true,
        ..default()
    });
    scene.tap(Control::Hotkey3);
    assert_eq!(scene.equipped(), [FIRST]);
    scene.button(Control::ReadyItem, true);
    scene.app.update();
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(
        scene.equipped(),
        [FIRST],
        "a deliberate Ready Item redraw cancels the swap"
    );
    assert!(scene.control().weapon_out);
}

#[test]
fn a_drawn_weapon_stays_drawn_across_a_hotkey_swap() {
    // #5297: no Ready Item needed after swapping from a drawn weapon.
    let mut scene = Scene::new(true, true);
    scene.tap(Control::Hotkey3);
    assert!(!scene.control().weapon_out, "the weapon in hand is put away first");
    scene.animation(WeaponAnim {
        holstering: true,
        ..default()
    });
    scene.app.update();
    assert_eq!(scene.equipped(), [FIRST]);
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(scene.control().weapon_out);
    assert!(!scene.app.world().resource::<WeaponWheel>().swap_pending());
}

#[test]
fn a_draw_that_is_not_the_players_does_not_drop_the_swap() {
    // #5419: a script's SetWeaponOut (a sprint or animation mod) during the holster used
    // to call the swap off; now the swap goes on and the new weapon comes out drawn.
    let mut scene = Scene::new(true, true);
    scene.tap(Control::Hotkey3);
    scene.app.world_mut().resource_mut::<PlayerControl>().weapon_out = true;
    scene.animation(WeaponAnim {
        holstering: true,
        ..default()
    });
    scene.app.update();
    assert!(!scene.control().weapon_out, "put away again");
    assert!(scene.app.world().resource::<WeaponWheel>().swap_pending());
    assert_eq!(scene.equipped(), [FIRST]);
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(scene.control().weapon_out);
}

#[test]
fn a_swap_asked_for_while_sprinting_and_attacking_is_kept_until_the_holster_ends() {
    // #5419: the press during sprint and a held attack is not dropped, however long the
    // clip in hand takes to end (up to the wait's limit), and pressing again does not
    // restart the wait.
    let mut scene = Scene::new(true, true);
    {
        let mut inertia = scene.app.world_mut().resource_mut::<MovementInertia>();
        inertia.advanced = true;
        inertia.sprint = true;
    }
    scene
        .app
        .world_mut()
        .resource_mut::<Bindings>()
        .rebind(Control::Sprint, Input::Key(KeyCode::KeyG));
    scene.app.world_mut().resource_mut::<MoveIntent>().forward = 1.0;
    scene.button(Control::Sprint, true);
    scene.button(Control::Use, true);
    scene.app.update();
    // The attack clip still has the weapon in hand.
    scene.tap(Control::Hotkey3);
    for _ in 0..5 {
        scene.app.update();
        scene.tap(Control::Hotkey3);
    }
    assert!(scene.app.world().resource::<WeaponWheel>().swap_pending());
    assert_eq!(scene.equipped(), [FIRST]);
    scene.button(Control::Use, false);
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [SECOND]);
    assert!(scene.control().weapon_out);
}

#[test]
fn picking_the_weapon_in_hand_while_a_swap_waits_calls_it_off() {
    let mut scene = Scene::new(true, true);
    scene.tap(Control::Hotkey3);
    assert!(scene.app.world().resource::<WeaponWheel>().swap_pending());
    scene.tap(Control::Hotkey1);
    assert!(!scene.app.world().resource::<WeaponWheel>().swap_pending());
    assert!(scene.control().weapon_out, "the weapon in hand comes back as it was");
    scene.animation(WeaponAnim::default());
    scene.app.update();
    assert_eq!(scene.equipped(), [FIRST]);
}
