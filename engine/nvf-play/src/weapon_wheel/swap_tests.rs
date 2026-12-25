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

/// Drinking cancels a pending weapon swap before `SwapWait::step` runs, leaving the old
/// weapon equipped and `weapon_out` unchanged whether the holster is still running or
/// finishes on the same frame [design, #8933].
#[test]
fn drinking_cancels_pending_weapon_swap_without_equipping_or_drawing() {
    use crate::control::{FrozenState, IdleHold, Pov};

    for away_at_drink in [false, true] {
        let mut scene = Scene::new(true, true);
        // Start a real swap from drawn FIRST to SECOND (slot 3 / Hotkey3): FIRST is put
        // away (`weapon_out` becomes false) and the swap waits for the holster clip.
        scene.tap(Control::Hotkey3);
        assert!(scene.app.world().resource::<WeaponWheel>().swap_pending());
        assert_eq!(scene.equipped(), [FIRST]);
        assert!(!scene.control().weapon_out);

        // Drinking starts either mid-holster (`away == false`) or as the holster finishes
        // (`away == true`).
        scene.animation(if away_at_drink {
            WeaponAnim::default()
        } else {
            WeaponAnim {
                holstering: true,
                ..default()
            }
        });
        scene.app.insert_resource(IdleHold {
            added: None,
            frozen: Some(FrozenState {
                weapon_out: false,
                lowered: false,
                pov: Pov::First,
                sneak: false,
                intent_sneak: false,
            }),
            ..Default::default()
        });
        scene.app.update();
        // Tests `if drinking && wheel.swap_pending()` cancel guard before `SwapWait::step`:
        // - When `away_at_drink == false`, removing the guard leaves `swap_pending()` true.
        // - When `away_at_drink == true`, removing the guard lets `SwapWait::step` finish
        //   the swap at once, equipping SECOND and setting `weapon_out = true`.
        assert!(
            !scene.app.world().resource::<WeaponWheel>().swap_pending(),
            "pending swap must be cancelled when drinking begins (away_at_drink={away_at_drink})"
        );
        assert_eq!(
            scene.equipped(),
            [FIRST],
            "equipment stays FIRST when drinking begins (away_at_drink={away_at_drink})"
        );
        assert!(
            !scene.control().weapon_out,
            "weapon_out stays false when drinking begins (away_at_drink={away_at_drink})"
        );

        // Even once the holster clip finishes while still drinking, the cancelled swap
        // does not equip SECOND or redraw it (also fails without the cancel guard when
        // `away_at_drink == false`).
        scene.animation(WeaponAnim::default());
        scene.app.update();
        assert_eq!(
            scene.equipped(),
            [FIRST],
            "equipment stays FIRST once holster finishes while drinking (away_at_drink={away_at_drink})"
        );
        assert!(
            !scene.control().weapon_out,
            "weapon_out stays false once holster finishes while drinking (away_at_drink={away_at_drink})"
        );

        // After the drink ends, the cancelled swap still does not resume.
        *scene.app.world_mut().resource_mut::<IdleHold>() = IdleHold::default();
        scene.app.update();
        assert_eq!(scene.equipped(), [FIRST]);
        assert!(!scene.control().weapon_out);
    }
}

/// Starting a drink while the weapon wheel is open cancels it without choosing the
/// highlighted slot or starting a swap [design, #8933].
#[test]
fn drinking_closes_open_wheel_without_choosing_slot() {
    use crate::control::{FrozenState, IdleHold, Pov};

    let mut scene = Scene::new(true, true);
    // Hold Hotkey3 (SECOND) long enough (>= HOLD = 0.25 s; ManualDuration is 50 ms) to open the wheel.
    scene.button(Control::Hotkey3, true);
    for _ in 0..7 {
        scene.app.update();
    }
    assert!(scene.app.world().resource::<WeaponWheel>().is_open());

    // Drinking begins while Hotkey3 is still held.
    scene.app.insert_resource(IdleHold {
        added: None,
        frozen: Some(FrozenState {
            weapon_out: true,
            lowered: false,
            pov: Pov::First,
            sneak: false,
            intent_sneak: false,
        }),
        ..Default::default()
    });
    scene.app.update();
    // Tests `f.blocked` including `drinking`: without it, `stale.keep` drops `f.down[2]`
    // to false while `f.blocked` stays false, so `WeaponWheel::step` treats the hold as
    // released and emits `Outcome::Chose(2)` (starting a swap to SECOND, setting
    // `weapon_out = false`, `chosen = [2]`, `cancelled = 0`).
    assert!(
        !scene.app.world().resource::<WeaponWheel>().is_open(),
        "open wheel closes when drinking"
    );
    assert!(
        !scene.app.world().resource::<WeaponWheel>().swap_pending(),
        "cancelled wheel must not start a swap"
    );
    assert_eq!(scene.equipped(), [FIRST]);
    assert!(
        scene.control().weapon_out,
        "cancelled wheel must not holster the drawn weapon"
    );
    let stats = scene.app.world().resource::<WheelStats>();
    assert_eq!(stats.cancelled, 1, "wheel must close as cancelled");
    assert!(stats.chosen.is_empty(), "wheel must not choose the picked slot");

    scene.button(Control::Hotkey3, false);
    scene.app.update();
}

/// A hotkey held while drinking stays stale after the drink ends—even if a fresh press is
/// reported on the same control before the held key is released—and works again once
/// released [design, #8933].
#[test]
fn hotkey_held_through_drink_stays_stale_until_released() {
    use crate::bindings::Binding;
    use crate::control::{FrozenState, IdleHold, Pov};
    use bevy::input::{mouse::MouseButtonInput, ButtonState};

    let mut scene = Scene::new(true, true);
    // Give Ammo Swap both its key and an unused mouse button so a fresh `just_pressed` can
    // be reported on the same control while the earlier held key stays down.
    let key = scene
        .app
        .world()
        .resource::<Bindings>()
        .get(Control::AmmoSwap)
        .key
        .unwrap();
    scene.app.world_mut().resource_mut::<Bindings>().set(
        Control::AmmoSwap,
        Binding {
            key: Some(key),
            mouse: Some(MouseButton::Back),
        },
    );

    // Hold Ammo Swap's key while drinking.
    scene.app.insert_resource(IdleHold {
        added: None,
        frozen: Some(FrozenState {
            weapon_out: true,
            lowered: false,
            pov: Pov::First,
            sneak: false,
            intent_sneak: false,
        }),
        ..Default::default()
    });
    scene.button(Control::AmmoSwap, true);
    scene.app.update();
    assert!(!scene.control().ammo_swap);
    assert_eq!(scene.app.world().resource::<WheelStats>().taps, 0);

    // Drinking ends while the key stays held; report a fresh press on the same control's
    // secondary binding while the earlier held key remains down.
    *scene.app.world_mut().resource_mut::<IdleHold>() = IdleHold::default();
    scene.app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Back,
        state: ButtonState::Pressed,
        window: Entity::PLACEHOLDER,
    });
    scene.app.update();
    // Tests `stale.keep(i, down, playing && !drinking)`: without `&& !drinking`, the key
    // held during the drink was never marked stale, so this fresh press starts `wheel.press`.
    assert!(
        scene.app.world().resource::<WeaponWheel>().press.is_none(),
        "fresh press while earlier held key stays stale must be ignored"
    );

    // Release both inputs: still no tap from the stale hold.
    scene.button(Control::AmmoSwap, false);
    scene.app.world_mut().write_message(MouseButtonInput {
        button: MouseButton::Back,
        state: ButtonState::Released,
        window: Entity::PLACEHOLDER,
    });
    scene.app.update();
    // Tests `stale.keep(i, down, playing && !drinking)`: without it, releasing the pending
    // press fires `Outcome::Tap(AMMO_SWAP)` (setting `ammo_swap = true` and `taps = 1`).
    assert!(
        !scene.control().ammo_swap,
        "releasing a hotkey held through a drink must not fire ammo swap"
    );
    assert_eq!(
        scene.app.world().resource::<WheelStats>().taps,
        0,
        "releasing a stale hotkey must not count as a tap"
    );

    // Once released, the stale hold clears and a fresh tap works normally.
    scene.tap(Control::AmmoSwap);
    assert!(
        scene.control().ammo_swap,
        "fresh tap after release must fire ammo swap"
    );
    assert_eq!(scene.app.world().resource::<WheelStats>().taps, 1);
}

/// While drinking with the weapon wheel closed, a touch hotkey is discarded and not
/// replayed after the drink ends, and a fresh touch hotkey works afterward [design, #8933].
#[test]
fn drinking_blocks_touch_hotkey_when_wheel_is_closed() {
    use crate::control::{FrozenState, IdleHold, Pov};
    use crate::hotkeys::AMMO_SWAP;

    let mut scene = Scene::new(true, true);
    assert!(
        !scene.app.world().resource::<WeaponWheel>().holds_input(),
        "wheel must start closed so `!wheel.holds_input()` does not mask `!f.blocked`"
    );

    scene.app.insert_resource(IdleHold {
        added: None,
        frozen: Some(FrozenState {
            weapon_out: true,
            lowered: false,
            pov: Pov::First,
            sneak: false,
            intent_sneak: false,
        }),
        ..Default::default()
    });
    scene.app.world_mut().write_message(TouchHotkey(AMMO_SWAP));
    scene.app.update();
    // Tests `f.blocked` including `drinking` on the closed-wheel touch gate (`!f.blocked`):
    // without `|| drinking`, `TouchHotkey(AMMO_SWAP)` is admitted and fires a tap immediately.
    assert!(
        !scene.control().ammo_swap,
        "touch hotkey must be blocked while drinking with wheel closed"
    );
    assert_eq!(
        scene.app.world().resource::<WheelStats>().taps,
        0,
        "blocked touch hotkey must not count as a tap"
    );

    // Ending the drink must not replay the discarded touch request.
    *scene.app.world_mut().resource_mut::<IdleHold>() = IdleHold::default();
    scene.app.update();
    assert!(!scene.control().ammo_swap, "discarded touch hotkey must not replay");
    assert_eq!(scene.app.world().resource::<WheelStats>().taps, 0);

    // A fresh touch hotkey works once drinking has ended.
    scene.app.world_mut().write_message(TouchHotkey(AMMO_SWAP));
    scene.app.update();
    assert!(
        scene.control().ammo_swap,
        "fresh touch hotkey must work after drinking ends"
    );
    assert_eq!(scene.app.world().resource::<WheelStats>().taps, 1);
}
