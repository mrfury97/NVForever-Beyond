//! Phase 2B engine subsystems in `nvf-play` (Code Mods 0.2):
//!
//! - **Dynamic namespaced input registry** ([`DynamicInputRegistry`]) sitting beside
//!   vanilla [`crate::bindings::Control`] — never steals vanilla binds, preserves user
//!   overrides across reload, snapshots once per frame in [`PlaySet::Input`], and emits
//!   clean release edges on pause/menu/focus loss or owner retirement.
//! - **Scoped layered camera modifiers** ([`CameraLayerState`]): orbit distance/pitch
//!   clamps & collision-aware local/world offsets folded in [`crate::control::place_camera`],
//!   plus a final cosmetic publication seam (roll/tilt, trauma shake, FOV offset/multiplier)
//!   running in [`PlaySet::Sync`] after `aim_zoom` and `dialogue_zoom` with an empty-layer
//!   fast path and pre-frame base restoration so vanilla camera/aim/FOV never drift.
//! - **Expanded gameplay hook capture queue** ([`Phase2bEventQueue`]) gated by a zero-overhead
//!   subscription bitmask across all 11 audited commit boundaries.
//! - **Deterministic spatial batch queries** ([`actors_in_radius`], [`refs_in_radius`],
//!   [`sample_terrain_height`], [`get_biome`]).

use crate::bindings::{Bindings, Control, ControlInput, InputDevice};
use crate::pad::{ActionPads, PadInput};
use crate::phys::PhysState;
use crate::player::{MoveIntent, Player};
use crate::sim::SimState;
use crate::{PlaySet, PlayState, PlayerCamera};
use bevy::input::gamepad::RawGamepadEvent;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowFocused};
use fnv_codemod::modifiers::{BlendMode, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
pub use fnv_codemod::phase2b::BodyVisibility;
use fnv_codemod::phase2b::{
    AxisKind, CameraLayerPatch, EventKindV02, EventV02, FalloffMode, GroundInfo as HostGroundInfo,
    LedgeHit as HostLedgeHit, PadSnapshot, Phase2bAction, Phase2bCommand, Phase2bHost, RayFilter,
    RayHit as HostRayHit, RaySegment, SweepHit as HostSweepHit, SwingMode, MAX_RAYCAST_BATCH,
};
use fnv_codemod::ScopeEvent;
use fnv_phys::{BlendOp, ModLayer, ModLayerKey, ScalarLayers};
use fnv_sim::FormId;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

// ---------------------------------------------------------------------------
// 1. Dynamic Namespaced Input Registry (`input-camera`)
// ---------------------------------------------------------------------------

/// Longest allowed action name in bytes.
pub const MAX_ACTION_NAME_BYTES: usize = 64;

/// Maximum queued input events retained per frame before dropping oldest.
pub const MAX_INPUT_EVENTS: usize = 256;

/// Continuous input axes exposed via `axis(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputAxis {
    MoveX,
    MoveY,
    LookX,
    LookY,
}

/// Edge transition kinds emitted into the `on_input` event queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputEdge {
    Pressed,
    Released,
}

/// Default or user-overridden physical binding for a dynamic mod action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DynamicBind {
    pub key: Option<KeyCode>,
    pub mouse: Option<MouseButton>,
    pub pad: Option<PadInput>,
    pub wheel: i8,
}

impl DynamicBind {
    pub const fn key(key: KeyCode) -> Self {
        Self { wheel: 0, key: Some(key), mouse: None, pad: None }
    }

    pub const fn mouse(mouse: MouseButton) -> Self {
        Self { wheel: 0, key: None, mouse: Some(mouse), pad: None }
    }

    pub const fn pad(pad: PadInput) -> Self {
        Self { wheel: 0, key: None, mouse: None, pad: Some(pad) }
    }

    pub const fn is_empty(&self) -> bool {
        self.key.is_none() && self.mouse.is_none() && self.pad.is_none() && self.wheel == 0
    }
}

/// Why registering a dynamic action failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRegError {
    EmptyOwner,
    InvalidName,
    EmptyBind,
}

/// Result metadata returned when registering a dynamic action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRegistration {
    pub namespaced_id: String,
    pub active_bind: DynamicBind,
    pub used_user_override: bool,
    /// Vanilla control that currently shares the active bind (reported, NEVER stolen).
    pub conflicts_with_vanilla: Option<Control>,
}

/// One queued dynamic action edge event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicInputEvent {
    pub owner: String,
    pub name: String,
    pub namespaced_id: String,
    pub edge: InputEdge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RegisteredAction {
    consumed: bool,
    owner: String,
    name: String,
    default_bind: DynamicBind,
    active_bind: DynamicBind,
    conflicts_with_vanilla: Option<Control>,
    pressed: bool,
    just_pressed: bool,
    just_released: bool,
}

/// Per-frame snapshot of movement & look axes (normalized/filtered once in `PlaySet::Input`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisSnapshot {
    pub move_x: f32,
    pub move_y: f32,
    pub look_x: f32,
    pub look_y: f32,
}

impl AxisSnapshot {
    pub fn get(&self, axis: InputAxis) -> f32 {
        match axis {
            InputAxis::MoveX => self.move_x,
            InputAxis::MoveY => self.move_y,
            InputAxis::LookX => self.look_x,
            InputAxis::LookY => self.look_y,
        }
    }
}

/// `put-weapon-away`: the weapon holstered as the Holster Weapon key does it (the
/// holster clip plays), the aim and a held trigger or Ready Item dropped.
pub fn put_weapon_away(c: &mut crate::control::PlayerControl) {
    if c.weapon_out {
        c.weapon_out = false;
        c.lowered = false;
        c.ready_held = None;
        c.trigger = false;
        c.drop_aim();
    }
}

/// The player's heading a mod holds (`player-facing`, 0.3): set by the frame's
/// `hold-facing` commands, applied once by [`apply_held_facing`] in the next frame's input
/// stage and taken, so a mod holds it only by renewing it every frame [design].
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct HeldFacing {
    /// Compass radians (0 north, pi/2 east), the latest command's.
    pub yaw: Option<f32>,
    /// The mod whose `hold-facing` set [`Self::yaw`]: only its own `release-facing` lets
    /// go, never another mod's.
    pub owner: Option<std::sync::Arc<str>>,
}

impl HeldFacing {
    /// A `hold-facing` (`Some` heading) or `release-facing` (`None`) from `owner`'s mod. A
    /// hold takes the frame's heading whoever held it before (the latest command wins); a
    /// release drops only the hold `owner`'s mod set.
    pub fn command(&mut self, owner: &OwnerScope, yaw: Option<f32>) {
        match yaw {
            Some(y) if y.is_finite() => {
                self.yaw = Some(y);
                self.owner = Some(owner.mod_id.clone());
            }
            Some(_) => {}
            None => {
                if self.owner.as_deref() == Some(&*owner.mod_id) {
                    self.yaw = None;
                    self.owner = None;
                }
            }
        }
    }
}

/// Turn the player to the held heading, after the look input and the detached camera and
/// before physics; the camera behind the player follows it. The hold is taken: no new
/// `hold-facing` by the next frame, and the look input turns the player again.
pub fn apply_held_facing(mut held: ResMut<HeldFacing>, mut player: ResMut<crate::player::Player>) {
    held.owner = None;
    if let Some(yaw) = held.yaw.take().filter(|y| y.is_finite()) {
        player.heading = yaw.rem_euclid(std::f32::consts::TAU);
    }
}

/// Owner-scoped dynamic action registry sitting beside vanilla [`crate::bindings::Bindings`].
#[derive(Resource, Debug, Default)]
pub struct DynamicInputRegistry {
    /// Active registrations keyed by `"{owner}:{name}"`.
    actions: BTreeMap<String, RegisteredAction>,
    /// Persisted user rebind overrides keyed by `"{owner}:{name}"` (survive mod reload).
    user_overrides: BTreeMap<String, DynamicBind>,
    /// Last per-frame axis snapshot.
    axes: AxisSnapshot,
    /// Edge transitions recorded on the latest frame snapshot.
    events: Vec<DynamicInputEvent>,
    /// Synthetic release events (e.g. from `retire_owner`) preserved across `snapshot_with`.
    synthetic_events: Vec<DynamicInputEvent>,
    /// Whether the primary window is currently focused (defaults to true for headless tests).
    window_focused: bool,
    /// Track whether focus was ever explicitly initialized.
    focus_initialized: bool,
    /// Last per-frame controller snapshot for `pad-input` (#8003).
    pad: PadSnapshot,
}

fn valid_action_segment(s: &str) -> bool {
    (1..=MAX_ACTION_NAME_BYTES).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn namespaced_action_key(owner: &str, name: &str) -> String {
    format!("{owner}:{name}")
}

/// Detect whether `bind` overlaps any existing vanilla [`Control`] binding without mutating `Bindings`.
pub fn vanilla_conflict(bindings: &Bindings, bind: DynamicBind) -> Option<Control> {
    for (c, _, _) in crate::bindings::GAME_CONTROLS {
        let vb = bindings.get(c);
        if bind.key.is_some() && vb.key == bind.key {
            return Some(c);
        }
        if bind.mouse.is_some() && vb.mouse == bind.mouse {
            return Some(c);
        }
        if bind.pad.is_some() && bindings.pad(c) == bind.pad {
            return Some(c);
        }
    }
    None
}

impl DynamicInputRegistry {
    pub fn new() -> Self {
        Self {
            window_focused: true,
            focus_initialized: true,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// Register (or refresh) a namespaced mod action without mutating vanilla [`Bindings`].
    /// Preserves any stored user override for `"{owner}:{name}"` across reloads.
    pub fn register_action(
        &mut self,
        owner: &str,
        name: &str,
        default_bind: DynamicBind,
        vanilla_bindings: &Bindings,
    ) -> Result<ActionRegistration, ActionRegError> {
        if owner.is_empty() {
            return Err(ActionRegError::EmptyOwner);
        }
        if !valid_action_segment(name) {
            return Err(ActionRegError::InvalidName);
        }
        if default_bind.is_empty() {
            return Err(ActionRegError::EmptyBind);
        }
        let key = namespaced_action_key(owner, name);
        let (active_bind, used_user_override) = match self.user_overrides.get(&key).copied() {
            Some(ov) if !ov.is_empty() => (ov, true),
            _ => (default_bind, false),
        };
        let conflict = vanilla_conflict(vanilla_bindings, active_bind);
        let entry = self.actions.entry(key.clone()).or_insert_with(|| RegisteredAction {
            consumed: false,
            owner: owner.to_string(),
            name: name.to_string(),
            default_bind,
            active_bind,
            conflicts_with_vanilla: conflict,
            pressed: false,
            just_pressed: false,
            just_released: false,
        });
        entry.default_bind = default_bind;
        entry.active_bind = active_bind;
        entry.conflicts_with_vanilla = conflict;
        Ok(ActionRegistration {
            namespaced_id: key,
            active_bind,
            used_user_override,
            conflicts_with_vanilla: conflict,
        })
    }

    /// Persist a user override for a namespaced action (e.g. from Settings UI).
    pub fn set_user_override(
        &mut self,
        owner: &str,
        name: &str,
        bind: DynamicBind,
        vanilla_bindings: &Bindings,
    ) -> bool {
        if owner.is_empty() || !valid_action_segment(name) || bind.is_empty() {
            return false;
        }
        let key = namespaced_action_key(owner, name);
        self.user_overrides.insert(key.clone(), bind);
        if let Some(action) = self.actions.get_mut(&key) {
            action.active_bind = bind;
            action.conflicts_with_vanilla = vanilla_conflict(vanilla_bindings, bind);
        }
        true
    }

    /// Remove a user override and revert the live action to its registered default bind.
    pub fn clear_user_override(&mut self, owner: &str, name: &str, vanilla_bindings: &Bindings) -> bool {
        let key = namespaced_action_key(owner, name);
        let removed = self.user_overrides.remove(&key).is_some();
        if let Some(action) = self.actions.get_mut(&key) {
            action.active_bind = action.default_bind;
            action.conflicts_with_vanilla = vanilla_conflict(vanilla_bindings, action.active_bind);
        }
        removed
    }

    /// Retire all active actions owned by `owner` (emitting synthetic `Released` events for
    /// any actions currently pressed, while keeping persisted `user_overrides` for reload).
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let mut removed = 0;
        let to_remove: Vec<String> = self
            .actions
            .iter()
            .filter(|(_, a)| a.owner == owner)
            .map(|(k, _)| k.clone())
            .collect();
        for key in to_remove {
            if let Some(action) = self.actions.remove(&key) {
                if action.pressed {
                    self.push_synthetic_event(DynamicInputEvent {
                        owner: action.owner,
                        name: action.name,
                        namespaced_id: key,
                        edge: InputEdge::Released,
                    });
                }
                removed += 1;
            }
        }
        removed
    }

    pub fn is_pressed(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.pressed)
    }

    pub fn just_pressed(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.just_pressed)
    }

    pub fn just_released(&self, owner: &str, name: &str) -> bool {
        self.actions
            .get(&namespaced_action_key(owner, name))
            .is_some_and(|a| a.just_released)
    }

    pub fn axis(&self, axis: InputAxis) -> f32 {
        self.axes.get(axis)
    }

    pub fn axes(&self) -> AxisSnapshot {
        self.axes
    }

    /// This frame's controller state for `pad-input` (#8003).
    pub fn pad(&self) -> &PadSnapshot {
        &self.pad
    }

    /// Store this frame's controller state; empty unless mod input is allowed and the
    /// window has focus, as for the axes.
    pub fn set_pad_snapshot(&mut self, allowed: bool, pad: PadSnapshot) {
        self.pad = if allowed && self.window_focused() { pad } else { PadSnapshot::default() };
    }

    pub fn drain_events(&mut self) -> Vec<DynamicInputEvent> {
        let mut out = std::mem::take(&mut self.synthetic_events);
        out.append(&mut self.events);
        out
    }

    pub fn peek_events(&self) -> &[DynamicInputEvent] {
        &self.events
    }

    /// Snapshot all currently registered action states `(pressed, just_pressed, just_released)`.
    pub fn snapshot_action_states(&self) -> BTreeMap<String, (bool, bool, bool)> {
        self.actions
            .iter()
            .map(|(k, a)| (k.clone(), (a.pressed, a.just_pressed, a.just_released)))
            .collect()
    }

    /// Unregister one specific action owned by `owner` (used on `mod_scope.release_handle`).
    pub fn unregister_action(&mut self, owner: &str, name: &str) -> bool {
        let key = namespaced_action_key(owner, name);
        let Some(action) = self.actions.remove(&key) else {
            return false;
        };
        if action.pressed {
            self.push_synthetic_event(DynamicInputEvent {
                owner: action.owner,
                name: action.name,
                namespaced_id: key,
                edge: InputEdge::Released,
            });
        }
        true
    }

    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.focus_initialized = true;
    }

    pub fn window_focused(&self) -> bool {
        if self.focus_initialized {
            self.window_focused
        } else {
            true
        }
    }

    fn push_event(&mut self, ev: DynamicInputEvent) {
        if self.events.len() >= MAX_INPUT_EVENTS {
            self.events.remove(0);
        }
        self.events.push(ev);
    }

    fn push_synthetic_event(&mut self, ev: DynamicInputEvent) {
        if self.synthetic_events.len() >= MAX_INPUT_EVENTS {
            self.synthetic_events.remove(0);
        }
        self.synthetic_events.push(ev);
    }

    /// Pure deterministic per-frame snapshot helper (used by the Bevy system and unit tests).
    pub fn snapshot_with(
        &mut self,
        allowed: bool,
        axes: AxisSnapshot,
        mut sample_bind: impl FnMut(DynamicBind) -> bool,
    ) {
        self.events.clear();
        let focused = self.window_focused();
        let active = allowed && focused;
        self.axes = if active { axes } else { AxisSnapshot::default() };

        let mut pending_events = Vec::new();
        for (key, action) in &mut self.actions {
            let now_pressed = active && sample_bind(action.active_bind);
            action.just_pressed = now_pressed && (!action.pressed || action.active_bind.wheel != 0);
            action.just_released = !now_pressed && action.pressed;
            action.pressed = now_pressed;
            if action.just_pressed {
                pending_events.push(DynamicInputEvent {
                    owner: action.owner.clone(),
                    name: action.name.clone(),
                    namespaced_id: key.clone(),
                    edge: InputEdge::Pressed,
                });
            } else if action.just_released {
                pending_events.push(DynamicInputEvent {
                    owner: action.owner.clone(),
                    name: action.name.clone(),
                    namespaced_id: key.clone(),
                    edge: InputEdge::Released,
                });
            }
        }
        for ev in pending_events {
            self.push_event(ev);
        }
    }
}

/// System running in `PlaySet::Input` after `mouse_look`: snapshots dynamic mod actions and axes once per frame.
#[allow(clippy::too_many_arguments)]
fn snapshot_dynamic_input(
    mut registry: ResMut<DynamicInputRegistry>,
    state: Res<State<PlayState>>,
    control_input: ControlInput,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    pads: ActionPads,
    motion: Res<AccumulatedMouseMotion>,
    intent: Res<MoveIntent>,
    bindings: Res<Bindings>,
    mut focus_events: MessageReader<WindowFocused>,
    windows: Query<&Window, With<PrimaryWindow>>,
    // Optional: an app without the gamepad plugin (tests, tools) has no such messages.
    scroll: Option<Res<bevy::input::mouse::AccumulatedMouseScroll>>,
    raw_pad: Option<MessageReader<RawGamepadEvent>>,
    mut raw_sticks: Local<RawStickState>,
) {
    if !registry.focus_initialized {
        let focused = windows.single().map_or(true, |w| w.focused);
        registry.set_window_focused(focused);
    }
    for ev in focus_events.read() {
        registry.set_window_focused(ev.focused);
    }
    let allowed = *state.get() == PlayState::Playing && !control_input.suppressed();
    let (look_x, look_y) = if bindings.device == InputDevice::Controller {
        let right = crate::pad::stick(&pads, false);
        (right.x, if bindings.invert_y { -right.y } else { right.y })
    } else {
        let sens = bindings.sensitivity().max(0.0);
        (
            motion.delta.x * sens,
            if bindings.invert_y { -motion.delta.y } else { motion.delta.y } * sens,
        )
    };
    // Read raw player movement axes directly from `ControlInput` so vehicle &
    // override-camera code mods still receive WASD / left-stick axes even while
    // `player::read_input` zeroes `MoveIntent` to hold the on-foot avatar still
    // [design, #6715].
    let (raw_x, raw_y) = {
        let digital_x = control_input.digital_movement_for_mods(crate::bindings::Control::SlideRight)
            as i32 as f32
            - control_input.digital_movement_for_mods(crate::bindings::Control::SlideLeft) as i32
                as f32;
        let digital_y = control_input.digital_movement_for_mods(crate::bindings::Control::Forward)
            as i32 as f32
            - control_input.digital_movement_for_mods(crate::bindings::Control::Back) as i32 as f32;
        if let Some(stick) = control_input.move_stick_for_mods().filter(|v| *v != Vec2::ZERO) {
            (stick.x, stick.y)
        } else {
            (digital_x, digital_y)
        }
    };
    let move_x = if raw_x != 0.0 { raw_x } else { intent.right };
    let move_y = if raw_y != 0.0 { raw_y } else { intent.forward };
    let axes = AxisSnapshot {
        move_x: move_x.clamp(-1.0, 1.0),
        move_y: move_y.clamp(-1.0, 1.0),
        look_x,
        look_y,
    };
    let is_pad = bindings.device == InputDevice::Controller;
    let allow_keys = !is_pad || crate::bindings::keys_with_pad();
    registry.snapshot_with(allowed, axes, |bind| {
        let km = allow_keys
            && (bind.key.is_some_and(|k| keys.pressed(k))
                || bind.mouse.is_some_and(|m| mouse.pressed(m))
                || scroll.as_ref().is_some_and(|s| s.delta.y * f32::from(bind.wheel) > 0.0));
        let pad_hit = is_pad
            && bind.pad.is_some_and(|p| match p {
                PadInput::Button(b) => pads.iter().any(|g| g.pressed(b)),
                PadInput::Stick(d) => pads
                    .iter()
                    .any(|g| d.amount(g.left_stick()) >= crate::pad::STICK_PRESS),
            });
        km || pad_hit
    });
    let samples = match raw_pad {
        Some(mut r) => raw_sticks.read(r.read()),
        None => Default::default(),
    };
    let pad = if is_pad {
        let trigger = |b: GamepadButton| {
            pads.iter().filter_map(|g| g.get(b)).fold(0.0_f32, f32::max).clamp(0.0, 1.0)
        };
        let left = crate::pad::stick(&pads, true);
        let right = crate::pad::stick(&pads, false);
        PadSnapshot {
            active: true,
            axes: [
                left.x,
                left.y,
                right.x,
                right.y,
                trigger(GamepadButton::LeftTrigger2),
                trigger(GamepadButton::RightTrigger2),
            ],
            left_samples: samples[0].clone(),
            right_samples: samples[1].clone(),
        }
    } else {
        PadSnapshot::default()
    };
    registry.set_pad_snapshot(allowed, pad);
}

/// The raw stick values as the pad events left them, carried from frame to frame, so
/// each axis change can be told as a whole (x, y) reading (`pad-input.stick-samples`,
/// #8003). The Windows backend reads the pad every 8 ms and Bevy passes each change as
/// its own event, so a frame holds every reading since the last (gilrs-core
/// `windows_wgi`, `EVENT_THREAD_SLEEP_TIME`) [documented: gilrs-core 0.6.8 source].
/// One reading is kept per axis change: a poll that moved both axes gives two, the
/// first with only x moved [design].
#[derive(Default)]
pub struct RawStickState {
    /// Left then right stick, (x, y), y up.
    sticks: [[f32; 2]; 2],
}

impl RawStickState {
    /// Apply a frame's raw pad events; the readings of each stick, oldest first, the
    /// newest [`fnv_codemod::phase2b::MAX_STICK_SAMPLES`] kept.
    pub fn read<'a>(
        &mut self,
        events: impl IntoIterator<Item = &'a RawGamepadEvent>,
    ) -> [Vec<[f32; 2]>; 2] {
        let mut out: [Vec<[f32; 2]>; 2] = Default::default();
        for event in events {
            let RawGamepadEvent::Axis(axis) = event else {
                continue;
            };
            let (stick, component) = match axis.axis {
                GamepadAxis::LeftStickX => (0, 0),
                GamepadAxis::LeftStickY => (0, 1),
                GamepadAxis::RightStickX => (1, 0),
                GamepadAxis::RightStickY => (1, 1),
                _ => continue,
            };
            let value = if axis.value.is_finite() { axis.value.clamp(-1.0, 1.0) } else { 0.0 };
            self.sticks[stick][component] = value;
            PadSnapshot::push_sample(&mut out[stick], self.sticks[stick]);
        }
        out
    }
}

// ---------------------------------------------------------------------------
// 2. Scoped Layered Camera Modifiers (`input-camera`)
// ---------------------------------------------------------------------------

/// Maximum cosmetic camera roll angle (radians; 45 degrees) [design].
pub const MAX_CAMERA_ROLL_RAD: f32 = std::f32::consts::FRAC_PI_4;
/// Maximum cosmetic FOV offset (degrees) [design].
pub const MAX_FOV_OFFSET_DEG: f32 = 45.0;
/// Min/max vertical FOV clamp after cosmetic folding (degrees) [design].
pub const MIN_EFFECTIVE_VFOV_DEG: f32 = 15.0;
pub const MAX_EFFECTIVE_VFOV_DEG: f32 = 135.0;
/// Maximum angular trauma shake amplitude (radians; ~2.5 degrees) [design].
pub const MAX_TRAUMA_TURN_RAD: f32 = 0.044;
/// Maximum queued camera trauma entries to bound memory while paused/loading [design].
pub const MAX_TRAUMA_ENTRIES: usize = 64;

/// Pose-solver camera override entry (folded inside `control::place_camera`).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPoseLayer {
    pub priority: i32,
    pub load_ordinal: u32,
    pub weight: f32,
    pub mode: BlendOp,
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    /// Local offset `[right, forward, up]` in game units (collision-swept in `place_camera`).
    pub local_offset: Option<[f32; 3]>,
    /// Optional world-space target override (game space, collision-swept).
    pub world_target: Option<[f32; 3]>,
    /// Optional full camera position takeover (game space) — photo mode, bullet-cam, CCTV.
    pub override_pos: Option<[f32; 3]>,
    /// Optional full camera look-at target (game space).
    pub look_at: Option<[f32; 3]>,
    /// Lock player locomotion input while this camera layer is active (weight > 0).
    pub lock_player_movement: bool,
    /// Opt-in player body visibility override while this layer is active (`A2` v0.3.1).
    pub body_visibility: BodyVisibility,
}

impl Default for CameraPoseLayer {
    fn default() -> Self {
        Self {
            priority: 0,
            load_ordinal: 0,
            weight: 1.0,
            mode: BlendOp::Override,
            orbit_distance: None,
            orbit_distance_min: None,
            orbit_distance_max: None,
            pitch_min_rad: None,
            pitch_max_rad: None,
            local_offset: None,
            world_target: None,
            override_pos: None,
            look_at: None,
            lock_player_movement: false,
            body_visibility: BodyVisibility::Inherit,
        }
    }
}

/// Resolved pose-solver camera overrides for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResolvedCameraPose {
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    pub local_offset: [f32; 3],
    pub world_target: Option<[f32; 3]>,
    pub override_pos: Option<[f32; 3]>,
    pub look_at: Option<[f32; 3]>,
    pub lock_player_movement: bool,
    pub body_visibility: BodyVisibility,
}

/// Owner-keyed trauma camera shake entry (`trauma` decays linearly by `decay_rate * dt`).
#[derive(Debug, Clone, PartialEq)]
pub struct TraumaShake {
    pub owner: String,
    pub trauma: f32,
    pub decay_rate: f32,
    pub max_roll_rad: f32,
}

/// Full specification for setting or updating one named camera modifier layer.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraLayerSpec {
    pub priority: i32,
    pub load_ordinal: u32,
    pub weight: f32,
    pub mode: BlendOp,
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    pub local_offset: Option<[f32; 3]>,
    pub world_target: Option<[f32; 3]>,
    /// Full world-space camera position takeover (game units).
    pub override_pos: Option<[f32; 3]>,
    /// Full world-space camera look-at point (game units).
    pub look_at: Option<[f32; 3]>,
    /// Lock player movement input while this layer is active.
    pub lock_player_movement: bool,
    /// Cosmetic camera roll/bank angle in radians.
    pub roll_rad: Option<f32>,
    /// Cosmetic vertical FOV additive offset in degrees.
    pub fov_offset_deg: Option<f32>,
    /// Cosmetic vertical FOV multiplier (`1.0` = neutral).
    pub fov_multiplier: Option<f32>,
    /// Opt-in player body visibility mask while this layer is active (`A2` v0.3.1).
    pub body_visibility: BodyVisibility,
}

impl Default for CameraLayerSpec {
    fn default() -> Self {
        Self {
            priority: 0,
            load_ordinal: 0,
            weight: 1.0,
            mode: BlendOp::Override,
            orbit_distance: None,
            orbit_distance_min: None,
            orbit_distance_max: None,
            pitch_min_rad: None,
            pitch_max_rad: None,
            local_offset: None,
            world_target: None,
            override_pos: None,
            look_at: None,
            lock_player_movement: false,
            roll_rad: None,
            fov_offset_deg: None,
            fov_multiplier: None,
            body_visibility: BodyVisibility::Inherit,
        }
    }
}

/// Scoped layered camera modifiers (`place_camera` pose overrides + cosmetic roll/FOV/trauma).
#[derive(Resource, Debug, Default)]
pub struct CameraLayerState {
    pose_layers: BTreeMap<ModLayerKey, CameraPoseLayer>,
    roll_rad: ScalarLayers,
    fov_offset_deg: ScalarLayers,
    fov_multiplier: ScalarLayers,
    trauma: Vec<TraumaShake>,
    /// Previously written cosmetic FOV and the base FOV underneath it so `AimZoom` &
    /// `DialogueZoom` never mistake cosmetic mod FOV for a permanent user FOV change.
    applied_fov: Option<f32>,
    underlying_fov: Option<f32>,
    /// Previously applied cosmetic rotation delta so non-placed frames never accumulate roll.
    applied_rot_delta: Option<Quat>,
}

impl CameraLayerState {
    pub fn is_empty(&self) -> bool {
        self.pose_layers.is_empty()
            && self.roll_rad.is_empty()
            && self.fov_offset_deg.is_empty()
            && self.fov_multiplier.is_empty()
            && self.trauma.is_empty()
    }

    pub fn has_pose_overrides(&self) -> bool {
        !self.pose_layers.is_empty()
    }

    /// True when any active camera layer (weight > 0) locks player locomotion input.
    pub fn locks_player_movement(&self) -> bool {
        self.pose_layers
            .values()
            .any(|l| l.lock_player_movement && l.weight > 0.0)
    }

    pub fn has_cosmetic_overrides(&self) -> bool {
        !self.roll_rad.is_empty()
            || !self.fov_offset_deg.is_empty()
            || !self.fov_multiplier.is_empty()
            || !self.trauma.is_empty()
    }

    /// Insert or replace a named camera layer owned by `owner`. Rejects non-finite values.
    pub fn set_layer(&mut self, owner: &str, name: &str, spec: CameraLayerSpec) -> bool {
        if owner.is_empty()
            || name.is_empty()
            || !spec.weight.is_finite()
            || !(0.0..=1.0).contains(&spec.weight)
        {
            return false;
        }
        let finite_opt = |o: Option<f32>| o.is_none_or(f32::is_finite);
        let finite_v3 = |o: Option<[f32; 3]>| o.is_none_or(|v| v.iter().all(|x| x.is_finite()));
        if !finite_opt(spec.orbit_distance)
            || !finite_opt(spec.orbit_distance_min)
            || !finite_opt(spec.orbit_distance_max)
            || !finite_opt(spec.pitch_min_rad)
            || !finite_opt(spec.pitch_max_rad)
            || !finite_v3(spec.local_offset)
            || !finite_v3(spec.world_target)
            || !finite_v3(spec.override_pos)
            || !finite_v3(spec.look_at)
            || !finite_opt(spec.roll_rad)
            || !finite_opt(spec.fov_offset_deg)
            || !finite_opt(spec.fov_multiplier)
        {
            return false;
        }
        let key = ModLayerKey::new(owner, name);
        let has_pose = spec.orbit_distance.is_some()
            || spec.orbit_distance_min.is_some()
            || spec.orbit_distance_max.is_some()
            || spec.pitch_min_rad.is_some()
            || spec.pitch_max_rad.is_some()
            || spec.local_offset.is_some()
            || spec.world_target.is_some()
            || spec.override_pos.is_some()
            || spec.look_at.is_some()
            || spec.lock_player_movement
            || spec.body_visibility != BodyVisibility::Inherit;
        if has_pose {
            self.pose_layers.insert(
                key.clone(),
                CameraPoseLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    orbit_distance: spec.orbit_distance,
                    orbit_distance_min: spec.orbit_distance_min,
                    orbit_distance_max: spec.orbit_distance_max,
                    pitch_min_rad: spec.pitch_min_rad,
                    pitch_max_rad: spec.pitch_max_rad,
                    local_offset: spec.local_offset,
                    world_target: spec.world_target,
                    override_pos: spec.override_pos,
                    look_at: spec.look_at,
                    lock_player_movement: spec.lock_player_movement,
                    body_visibility: spec.body_visibility,
                },
            );
        } else {
            self.pose_layers.remove(&key);
        }

        if let Some(roll) = spec.roll_rad {
            self.roll_rad.set(
                key.clone(),
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: roll,
                },
            );
        } else {
            self.roll_rad.clear_layer(owner, name);
        }

        if let Some(fov_off) = spec.fov_offset_deg {
            self.fov_offset_deg.set(
                key.clone(),
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: fov_off,
                },
            );
        } else {
            self.fov_offset_deg.clear_layer(owner, name);
        }

        if let Some(fov_mul) = spec.fov_multiplier {
            self.fov_multiplier.set(
                key,
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: fov_mul,
                },
            );
        } else {
            self.fov_multiplier.clear_layer(owner, name);
        }
        true
    }

    /// Add a decaying trauma camera shake impulse owned by `owner`.
    pub fn add_trauma(&mut self, owner: &str, trauma: f32, decay_rate: f32, max_roll_rad: f32) -> bool {
        if owner.is_empty()
            || !trauma.is_finite()
            || !decay_rate.is_finite()
            || !max_roll_rad.is_finite()
            || trauma <= 0.0
            || decay_rate <= 0.0
            || max_roll_rad < 0.0
        {
            return false;
        }
        let clamped = trauma.clamp(0.0, 1.0);
        let entry = TraumaShake {
            owner: owner.to_string(),
            trauma: clamped,
            decay_rate,
            max_roll_rad: max_roll_rad.min(MAX_CAMERA_ROLL_RAD),
        };
        if self.trauma.len() >= MAX_TRAUMA_ENTRIES {
            // Keep memory strictly bounded while paused/loading by replacing the
            // weakest remaining trauma entry (tie-break oldest) when full.
            if let Some((idx, _)) = self.trauma.iter().enumerate().min_by(|(ia, a), (ib, b)| {
                a.trauma.total_cmp(&b.trauma).then_with(|| ia.cmp(ib))
            }) {
                if clamped >= self.trauma[idx].trauma {
                    self.trauma[idx] = entry;
                }
            }
        } else {
            self.trauma.push(entry);
        }
        true
    }

    pub fn clear_layer(&mut self, owner: &str, name: &str) -> bool {
        let mut removed = false;
        removed |= self.pose_layers.remove(&ModLayerKey::new(owner, name)).is_some();
        removed |= self.roll_rad.clear_layer(owner, name);
        removed |= self.fov_offset_deg.clear_layer(owner, name);
        removed |= self.fov_multiplier.clear_layer(owner, name);
        removed
    }

    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before_pose = self.pose_layers.len();
        self.pose_layers.retain(|k, _| k.owner != owner);
        let mut removed = before_pose - self.pose_layers.len();
        removed += self.roll_rad.retire_owner(owner);
        removed += self.fov_offset_deg.retire_owner(owner);
        removed += self.fov_multiplier.retire_owner(owner);
        let before_trauma = self.trauma.len();
        self.trauma.retain(|t| t.owner != owner);
        removed += before_trauma - self.trauma.len();
        removed
    }

    /// Resolve pose-solver overrides deterministically in ascending `(priority, load_ordinal, owner, name)`.
    pub fn resolve_pose(&self, base_distance: f32) -> ResolvedCameraPose {
        if self.pose_layers.is_empty() {
            return ResolvedCameraPose::default();
        }
        let mut ordered: Vec<(&ModLayerKey, &CameraPoseLayer)> = self.pose_layers.iter().collect();
        ordered.sort_by(|(ka, la), (kb, lb)| {
            la.priority
                .cmp(&lb.priority)
                .then(la.load_ordinal.cmp(&lb.load_ordinal))
                .then_with(|| ka.owner.cmp(&kb.owner))
                .then_with(|| ka.name.cmp(&kb.name))
        });

        let mut out = ResolvedCameraPose::default();
        let mut dist_acc = f64::from(base_distance);
        let mut dist_touched = false;
        let mut offset = [0.0f64; 3];
        for (_, l) in ordered {
            let w = f64::from(l.weight);
            if let Some(d) = l.orbit_distance {
                let next = l.mode.apply(dist_acc, w, f64::from(d));
                if next.is_finite() {
                    dist_acc = next;
                    dist_touched = true;
                }
            }
            if let Some(dmin) = l.orbit_distance_min {
                out.orbit_distance_min = Some(out.orbit_distance_min.map_or(dmin, |prev| prev.max(dmin)));
            }
            if let Some(dmax) = l.orbit_distance_max {
                out.orbit_distance_max = Some(out.orbit_distance_max.map_or(dmax, |prev| prev.min(dmax)));
            }
            if let Some(pmin) = l.pitch_min_rad {
                out.pitch_min_rad = Some(out.pitch_min_rad.map_or(pmin, |prev| prev.max(pmin)));
            }
            if let Some(pmax) = l.pitch_max_rad {
                out.pitch_max_rad = Some(out.pitch_max_rad.map_or(pmax, |prev| prev.min(pmax)));
            }
            if let Some(off) = l.local_offset {
                for i in 0..3 {
                    let next = l.mode.apply(offset[i], w, f64::from(off[i]));
                    if next.is_finite() {
                        offset[i] = next;
                    }
                }
            }
            if let Some(wt) = l.world_target {
                if l.weight > 0.0 {
                    out.world_target = Some(match out.world_target {
                        Some(prev) => [
                            prev[0] + (wt[0] - prev[0]) * l.weight,
                            prev[1] + (wt[1] - prev[1]) * l.weight,
                            prev[2] + (wt[2] - prev[2]) * l.weight,
                        ],
                        None => wt,
                    });
                }
            }
            if let Some(op) = l.override_pos {
                if l.weight > 0.0 {
                    out.override_pos = Some(match out.override_pos {
                        Some(prev) => [
                            prev[0] + (op[0] - prev[0]) * l.weight,
                            prev[1] + (op[1] - prev[1]) * l.weight,
                            prev[2] + (op[2] - prev[2]) * l.weight,
                        ],
                        None => op,
                    });
                }
            }
            if let Some(la) = l.look_at {
                if l.weight > 0.0 {
                    out.look_at = Some(match out.look_at {
                        Some(prev) => [
                            prev[0] + (la[0] - prev[0]) * l.weight,
                            prev[1] + (la[1] - prev[1]) * l.weight,
                            prev[2] + (la[2] - prev[2]) * l.weight,
                        ],
                        None => la,
                    });
                }
            }
            if l.lock_player_movement && l.weight > 0.0 {
                out.lock_player_movement = true;
            }
            if l.weight > 0.0 && l.body_visibility != BodyVisibility::Inherit {
                out.body_visibility = l.body_visibility;
            }
        }
        if dist_touched {
            out.orbit_distance = Some(dist_acc as f32);
        }
        out.local_offset = [offset[0] as f32, offset[1] as f32, offset[2] as f32];
        out
    }

    /// Resolve effective opt-in player body visibility override across active camera layers.
    pub fn resolved_body_visibility(&self) -> BodyVisibility {
        if self.pose_layers.is_empty() {
            return BodyVisibility::Inherit;
        }
        let mut ordered: Vec<(&ModLayerKey, &CameraPoseLayer)> = self.pose_layers.iter().collect();
        ordered.sort_by(|(ka, la), (kb, lb)| {
            la.priority
                .cmp(&lb.priority)
                .then(la.load_ordinal.cmp(&lb.load_ordinal))
                .then_with(|| ka.owner.cmp(&kb.owner))
                .then_with(|| ka.name.cmp(&kb.name))
        });
        let mut out = BodyVisibility::Inherit;
        for (_, l) in ordered {
            if l.weight > 0.0 && l.body_visibility != BodyVisibility::Inherit {
                out = l.body_visibility;
            }
        }
        out
    }

    /// Clear all explicit body-visibility masks across active camera layers (on travel/exit).
    pub fn clear_body_visibility_overrides(&mut self) {
        self.pose_layers.retain(|_, layer| {
            layer.body_visibility = BodyVisibility::Inherit;
            layer.orbit_distance.is_some()
                || layer.orbit_distance_min.is_some()
                || layer.orbit_distance_max.is_some()
                || layer.pitch_min_rad.is_some()
                || layer.pitch_max_rad.is_some()
                || layer.local_offset.is_some()
                || layer.world_target.is_some()
                || layer.override_pos.is_some()
                || layer.look_at.is_some()
                || layer.lock_player_movement
        });
    }

    /// Fold cosmetic camera roll (radians).
    pub fn effective_roll_rad(&self) -> f32 {
        self.roll_rad.fold(0.0, -MAX_CAMERA_ROLL_RAD, MAX_CAMERA_ROLL_RAD)
    }

    /// Fold cosmetic FOV offset (degrees) and multiplier onto a base vertical FOV (radians).
    pub fn effective_fov_rad(&self, base_fov_rad: f32) -> f32 {
        if self.fov_offset_deg.is_empty() && self.fov_multiplier.is_empty() {
            return base_fov_rad;
        }
        let offset_deg = self
            .fov_offset_deg
            .fold(0.0, -MAX_FOV_OFFSET_DEG, MAX_FOV_OFFSET_DEG);
        let mult = self.fov_multiplier.fold(1.0, 0.25, 2.5);
        let base_deg = base_fov_rad.to_degrees();
        let final_deg = (base_deg * mult + offset_deg).clamp(MIN_EFFECTIVE_VFOV_DEG, MAX_EFFECTIVE_VFOV_DEG);
        final_deg.to_radians()
    }

    /// Advance trauma decay by `dt` seconds and compute deterministic `(yaw, pitch, roll)` shake radians.
    pub fn step_trauma(&mut self, dt: f32, elapsed_secs: f32) -> (f32, f32, f32) {
        if self.trauma.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let dt = dt.max(0.0);
        let mut total_sq = 0.0f32;
        let mut max_roll = 0.0f32;
        for t in &mut self.trauma {
            let sq = t.trauma * t.trauma;
            total_sq += sq;
            max_roll = max_roll.max(t.max_roll_rad * sq);
            t.trauma = (t.trauma - t.decay_rate * dt).max(0.0);
        }
        self.trauma.retain(|t| t.trauma > 1e-4);
        let amp = total_sq.clamp(0.0, 1.5);
        if amp <= 1e-5 {
            return (0.0, 0.0, 0.0);
        }
        let yaw = amp * MAX_TRAUMA_TURN_RAD * (std::f32::consts::TAU * 19.0 * elapsed_secs).sin();
        let pitch = amp * MAX_TRAUMA_TURN_RAD * (std::f32::consts::TAU * 23.0 * elapsed_secs + 1.1).sin();
        let roll = max_roll.min(MAX_CAMERA_ROLL_RAD) * (std::f32::consts::TAU * 13.0 * elapsed_secs + 2.3).sin();
        (yaw, pitch, roll)
    }

    /// Restore pre-cosmetic FOV and rotation in `PreUpdate` so vanilla systems (`aim_zoom`,
    /// `dialogue_zoom`, `place_camera`) always see the true unmodded camera baseline.
    pub fn restore_pre_cosmetic(&mut self, transform: &mut Transform, projection: &mut Projection) {
        if let Some(delta) = self.applied_rot_delta.take() {
            transform.rotation = (transform.rotation * delta.inverse()).normalize();
        }
        if let (Some(applied), Some(base)) = (self.applied_fov.take(), self.underlying_fov.take()) {
            if let Projection::Perspective(p) = projection {
                if (p.fov - applied).abs() < 1e-6 {
                    p.fov = base;
                }
            }
        }
    }

    /// Apply final cosmetic roll, trauma shake, and FOV at the end of `PlaySet::Sync`.
    pub fn apply_cosmetics(
        &mut self,
        dt: f32,
        elapsed_secs: f32,
        playing: bool,
        transform: &mut Transform,
        projection: &mut Projection,
    ) {
        if !playing || !self.has_cosmetic_overrides() {
            return;
        }
        let base_roll = self.effective_roll_rad();
        let (syaw, spitch, sroll) = self.step_trauma(dt, elapsed_secs);
        let total_roll = (base_roll + sroll).clamp(-MAX_CAMERA_ROLL_RAD, MAX_CAMERA_ROLL_RAD);
        if syaw.abs() > 1e-6 || spitch.abs() > 1e-6 || total_roll.abs() > 1e-6 {
            let delta = Quat::from_euler(EulerRot::YXZ, syaw, spitch, total_roll);
            transform.rotation = (transform.rotation * delta).normalize();
            self.applied_rot_delta = Some(delta);
        }
        if !self.fov_offset_deg.is_empty() || !self.fov_multiplier.is_empty() {
            if let Projection::Perspective(p) = projection {
                let base = p.fov;
                let target = self.effective_fov_rad(base);
                if (target - base).abs() > 1e-6 {
                    self.underlying_fov = Some(base);
                    self.applied_fov = Some(target);
                    p.fov = target;
                }
            }
        }
    }
}

fn restore_camera_cosmetics(
    mut state: ResMut<CameraLayerState>,
    mut cams: Query<(&mut Transform, &mut Projection), With<PlayerCamera>>,
) {
    if state.applied_fov.is_none() && state.applied_rot_delta.is_none() {
        return;
    }
    if let Ok((mut t, mut p)) = cams.single_mut() {
        state.restore_pre_cosmetic(&mut t, &mut p);
    }
}

fn apply_camera_cosmetics(
    time: Res<Time>,
    play_state: Res<State<PlayState>>,
    mut cam_layers: ResMut<CameraLayerState>,
    mut cams: Query<(&mut Transform, &mut Projection), With<PlayerCamera>>,
) {
    if !cam_layers.has_cosmetic_overrides() {
        return;
    }
    let playing = *play_state.get() == PlayState::Playing;
    if let Ok((mut t, mut p)) = cams.single_mut() {
        cam_layers.apply_cosmetics(time.delta_secs(), time.elapsed_secs(), playing, &mut t, &mut p);
    }
}

// ---------------------------------------------------------------------------
// 3. Expanded Gameplay Hook Capture Queue (`hooks` — 11 commit boundaries)
// ---------------------------------------------------------------------------

/// Maximum buffered Phase 2B hook events before dropping oldest.
pub const MAX_HOOK_EVENTS: usize = 4096;

/// One of the 11 Phase 2B gameplay hooks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Phase2bHook {
    WeaponFire = 1 << 0,
    ProjectileHit = 1 << 1,
    Jump = 1 << 2,
    Reload = 1 << 3,
    Footstep = 1 << 4,
    Craft = 1 << 5,
    Lockpick = 1 << 6,
    Hack = 1 << 7,
    CrosshairTarget = 1 << 8,
    WeatherTick = 1 << 9,
    MovementTick = 1 << 10,
}

/// Typed payload captured at each of the 11 audited commit boundaries.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase2bEvent {
    WeaponFire {
        shooter: FormId,
        weapon: FormId,
        projectile: FormId,
        mods: u32,
        origin: Option<[f32; 3]>,
        dir: Option<[f32; 3]>,
    },
    ProjectileHit {
        shooter: FormId,
        weapon: FormId,
        projectile: Option<FormId>,
        hit_actor: Option<FormId>,
        hit_object: Option<FormId>,
        point: [f32; 3],
        normal: [f32; 3],
        material: Option<u32>,
        melee_ray: bool,
    },
    Jump {
        actor: FormId,
        feet: [f32; 3],
    },
    Reload {
        actor: FormId,
        weapon: FormId,
        is_jam: bool,
    },
    Footstep {
        actor: FormId,
        feet: [f32; 3],
        left: bool,
        surface_material: Option<u32>,
        running: bool,
    },
    Craft {
        recipe: FormId,
        outputs: Vec<(FormId, u32)>,
        times: u32,
    },
    Lockpick {
        reference: FormId,
        owner: Option<FormId>,
        forced: bool,
        success: bool,
        pin_broke: bool,
    },
    Hack {
        reference: FormId,
        granted: bool,
        locked_out: bool,
        guesses: u32,
    },
    CrosshairTarget {
        previous: Option<FormId>,
        current: Option<FormId>,
    },
    WeatherTick {
        worldspace: u32,
        weather: u32,
        outgoing_weather: Option<u32>,
        fade: f32,
        game_hour: f32,
        quantized_step: u64,
    },
    MovementTick {
        actor: FormId,
        dt: f32,
        feet: [f32; 3],
        velocity: [f32; 3],
        grounded: bool,
        swimming: bool,
        sliding: bool,
        wall_normal: Option<[f32; 3]>,
    },
}

impl Phase2bEvent {
    pub fn hook(&self) -> Phase2bHook {
        match self {
            Self::WeaponFire { .. } => Phase2bHook::WeaponFire,
            Self::ProjectileHit { .. } => Phase2bHook::ProjectileHit,
            Self::Jump { .. } => Phase2bHook::Jump,
            Self::Reload { .. } => Phase2bHook::Reload,
            Self::Footstep { .. } => Phase2bHook::Footstep,
            Self::Craft { .. } => Phase2bHook::Craft,
            Self::Lockpick { .. } => Phase2bHook::Lockpick,
            Self::Hack { .. } => Phase2bHook::Hack,
            Self::CrosshairTarget { .. } => Phase2bHook::CrosshairTarget,
            Self::WeatherTick { .. } => Phase2bHook::WeatherTick,
            Self::MovementTick { .. } => Phase2bHook::MovementTick,
        }
    }
}

/// Deterministic bounded hook event queue with zero overhead when no mod subscribes.
#[derive(Resource, Debug, Default)]
pub struct Phase2bEventQueue {
    /// Owner -> subscribed hook bitmask.
    subscribers: BTreeMap<String, u16>,
    /// Union of all subscriber masks for O(1) gate checks at commit points.
    active_mask: u16,
    /// Queued events in deterministic capture order.
    events: VecDeque<Phase2bEvent>,
    /// Last quantized weather tick step emitted (prevents duplicate emission within one quantum).
    last_weather_quantum: Option<u64>,
    /// Last crosshair ref emitted (prevents per-frame duplicate emissions).
    last_crosshair: Option<FormId>,
    /// Count of dropped events if queue hit `MAX_HOOK_EVENTS`.
    pub dropped: u64,
}

impl Phase2bEventQueue {
    /// Subscribe `owner` to one hook.
    pub fn subscribe(&mut self, owner: &str, hook: Phase2bHook) {
        if owner.is_empty() {
            return;
        }
        let mask = self.subscribers.entry(owner.to_string()).or_insert(0);
        *mask |= hook as u16;
        self.recompute_mask();
    }

    /// Unsubscribe `owner` from one hook.
    pub fn unsubscribe(&mut self, owner: &str, hook: Phase2bHook) {
        if let Some(mask) = self.subscribers.get_mut(owner) {
            *mask &= !(hook as u16);
            if *mask == 0 {
                self.subscribers.remove(owner);
            }
            self.recompute_mask();
        }
    }

    /// Retire all hook subscriptions belonging to `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> bool {
        let removed = self.subscribers.remove(owner).is_some();
        if removed {
            self.recompute_mask();
        }
        removed
    }

    fn recompute_mask(&mut self) {
        self.active_mask = self.subscribers.values().copied().fold(0u16, |acc, m| acc | m);
    }

    /// O(1) fast-path check: true only when at least one mod subscribes to `hook`.
    #[inline]
    pub fn wants(&self, hook: Phase2bHook) -> bool {
        (self.active_mask & (hook as u16)) != 0
    }

    /// Owners subscribed to `hook` in deterministic sorted order.
    pub fn owners_for(&self, hook: Phase2bHook) -> Vec<&str> {
        let bit = hook as u16;
        self.subscribers
            .iter()
            .filter(|(_, m)| (**m & bit) != 0)
            .map(|(k, _)| k.as_str())
            .collect()
    }

    /// Push a captured event if any mod subscribes to its hook.
    pub fn push(&mut self, event: Phase2bEvent) {
        if !self.wants(event.hook()) {
            return;
        }
        if self.events.len() >= MAX_HOOK_EVENTS {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(event);
    }

    /// Record a crosshair target change only when `current != last_crosshair`.
    pub fn record_crosshair_change(&mut self, current: Option<FormId>) {
        if current == self.last_crosshair {
            return;
        }
        let previous = self.last_crosshair;
        self.last_crosshair = current;
        self.push(Phase2bEvent::CrosshairTarget { previous, current });
    }

    /// Record a weather tick only when the quantized game-clock step advances.
    pub fn record_weather_quantum(
        &mut self,
        worldspace: u32,
        weather: u32,
        outgoing_weather: Option<u32>,
        fade: f32,
        game_hour: f32,
        quantized_step: u64,
    ) {
        if !self.wants(Phase2bHook::WeatherTick) {
            return;
        }
        if self.last_weather_quantum == Some(quantized_step) {
            return;
        }
        self.last_weather_quantum = Some(quantized_step);
        self.push(Phase2bEvent::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        });
    }

    pub fn drain(&mut self) -> Vec<Phase2bEvent> {
        self.events.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// Drain `ShotFired` messages (player `combat.rs:4390` + NPC `combat.rs:6076`) into [`Phase2bEventQueue`].
fn observe_weapon_fire(
    mut fired: MessageReader<crate::combat::ShotFired>,
    mut queue: ResMut<Phase2bEventQueue>,
) {
    if !queue.wants(Phase2bHook::WeaponFire) {
        fired.clear();
        return;
    }
    for s in fired.read() {
        queue.push(Phase2bEvent::WeaponFire {
            shooter: s.shooter,
            weapon: s.weapon,
            projectile: s.projectile,
            mods: u32::from(s.mods),
            origin: s.at,
            dir: s.dir,
        });
    }
}

/// Drain reload events recorded in `fnv_game::Game::set_anim_state` into [`Phase2bEventQueue`].
fn drain_reload_hooks(
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut queue: ResMut<Phase2bEventQueue>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        return;
    };
    let events = rt.game.take_codemod_reload_events();
    if !queue.wants(Phase2bHook::Reload) {
        return;
    }
    for (actor, weapon, is_jam) in events {
        queue.push(Phase2bEvent::Reload { actor, weapon, is_jam });
    }
}

// ---------------------------------------------------------------------------
// 4. Fast Deterministic Spatial Batch Queries (`world-query`)
// ---------------------------------------------------------------------------

/// One reference returned by [`actors_in_radius`] or [`refs_in_radius`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialRefHit {
    pub form_id: FormId,
    pub base_id: Option<FormId>,
    pub form_type: Option<[u8; 4]>,
    pub pos: [f32; 3],
    pub distance: f32,
    pub is_actor: bool,
}

/// Candidate input for the pure deterministic spatial sorter/filter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialCandidate {
    pub form_id: FormId,
    pub base_id: Option<FormId>,
    pub form_type: Option<[u8; 4]>,
    pub pos: [f32; 3],
    pub is_actor: bool,
    pub enabled: bool,
}

/// Pure deterministic spatial query over a candidate list: dedupes by `FormId`, filters
/// disabled / non-finite / radius / optional `form_types`, sorts deterministically by
/// `(distance, FormId)`, and truncates to `max_count`.
pub fn filter_and_sort_spatial(
    candidates: impl IntoIterator<Item = SpatialCandidate>,
    origin: [f32; 3],
    radius: f32,
    actors_only: bool,
    form_types: Option<&[[u8; 4]]>,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    if !origin.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0.0 || max_count == 0 {
        return Vec::new();
    }
    let r2 = f64::from(radius) * f64::from(radius);
    let mut seen: BTreeSet<FormId> = BTreeSet::new();
    let mut hits: Vec<(f64, SpatialRefHit)> = Vec::new();

    for c in candidates {
        if !c.enabled || !c.pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        if actors_only && !c.is_actor {
            continue;
        }
        if let Some(allowed) = form_types {
            if !c.form_type.is_some_and(|ft| allowed.contains(&ft)) {
                continue;
            }
        }
        if !seen.insert(c.form_id) {
            continue;
        }
        let dx = f64::from(c.pos[0]) - f64::from(origin[0]);
        let dy = f64::from(c.pos[1]) - f64::from(origin[1]);
        let dz = f64::from(c.pos[2]) - f64::from(origin[2]);
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 <= r2 {
            hits.push((
                d2,
                SpatialRefHit {
                    form_id: c.form_id,
                    base_id: c.base_id,
                    form_type: c.form_type,
                    pos: c.pos,
                    distance: d2.sqrt() as f32,
                    is_actor: c.is_actor,
                },
            ));
        }
    }

    hits.sort_by(|(da, ha), (db, hb)| da.total_cmp(db).then(ha.form_id.cmp(&hb.form_id)));
    hits.truncate(max_count);
    hits.into_iter().map(|(_, h)| h).collect()
}

fn ref_live_pos(sim: &SimState, phys: &PhysState, player: Option<&Player>, id: FormId) -> Option<[f32; 3]> {
    if id == FormId::PLAYER_REF {
        return phys
            .player
            .as_ref()
            .map(|c| c.feet)
            .or_else(|| player.map(|p| p.feet));
    }
    if let Some(npc) = phys.npcs.get(&id.0) {
        return Some(npc.ch.feet);
    }
    if let Some(st) = sim.world.peek(id) {
        return Some(st.pos);
    }
    sim.refs.get(id).map(|p| p.pos)
}

fn collect_loaded_candidates(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
) -> Vec<SpatialCandidate> {
    let mut ids: BTreeSet<u32> = BTreeSet::new();
    ids.insert(FormId::PLAYER_REF.0);
    ids.extend(phys.npcs.keys().copied());
    ids.extend(phys.created.keys().copied());
    ids.extend(phys.ref_cell.keys().copied());

    let mut out = Vec::with_capacity(ids.len());
    for raw in ids {
        let id = FormId(raw);
        let enabled = id == FormId::PLAYER_REF || sim.present(raw);
        if !enabled {
            continue;
        }
        let Some(pos) = ref_live_pos(sim, phys, player, id) else {
            continue;
        };
        let base_id = if id == FormId::PLAYER_REF {
            Some(FormId(0x0000_0007))
        } else {
            sim.base_of(raw)
        };
        let form_type = if id == FormId::PLAYER_REF {
            Some(*b"NPC_")
        } else {
            base_id.and_then(|b| sim.forms.sig(b))
        };
        let is_actor = id == FormId::PLAYER_REF || sim.is_actor(raw);
        out.push(SpatialCandidate {
            form_id: id,
            base_id,
            form_type,
            pos,
            is_actor,
            enabled,
        });
    }
    out
}

/// Fast deterministic spatial query returning loaded actors within `radius` sorted by `(distance, FormId)`.
pub fn actors_in_radius(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
    origin: [f32; 3],
    radius: f32,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    let candidates = collect_loaded_candidates(sim, phys, player);
    filter_and_sort_spatial(candidates, origin, radius, true, None, max_count)
}

/// Fast deterministic spatial query returning loaded refs (placed, dynamic, moved, NPC, player)
/// within `radius` optionally filtered by 4-byte record signature, sorted by `(distance, FormId)`.
pub fn refs_in_radius(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
    origin: [f32; 3],
    radius: f32,
    form_types: Option<&[[u8; 4]]>,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    let candidates = collect_loaded_candidates(sim, phys, player);
    filter_and_sort_spatial(candidates, origin, radius, false, form_types, max_count)
}

/// Sample the prepared LAND terrain triangle surface height at world `(x, y)` via
/// `fnv_world::land_surface::Surface::height_at`. Returns `None` indoors or on unloaded cells.
pub fn sample_terrain_height(phys: &PhysState, x: f32, y: f32) -> Option<f32> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    phys.terrain_z(x, y)
}

/// Authored region/biome metadata resolved at `(worldspace, x, y)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiomeInfo {
    pub region_id: FormId,
    pub edid: Option<String>,
    pub map_name: Option<String>,
    pub priority: u8,
    pub is_border: bool,
}

/// Resolve the winning region/biome metadata at `(worldspace, pos)` using `fnv_world::sky::region_at`
/// paired with `fnv_game::data::RegionDef`.
pub fn get_biome(
    worldspace: u32,
    pos: [f32; 3],
    weather_regions: &[fnv_world::sky::RegionWeather],
    region_defs: Option<&HashMap<FormId, fnv_game::data::RegionDef>>,
    edid_of: Option<&HashMap<FormId, String>>,
) -> Option<BiomeInfo> {
    if !pos.iter().all(|v| v.is_finite()) {
        return None;
    }
    if let Some(rw) = fnv_world::sky::region_at(weather_regions, worldspace, pos[0], pos[1]) {
        let fid = FormId(rw.form_id);
        let def = region_defs.and_then(|m| m.get(&fid));
        return Some(BiomeInfo {
            region_id: fid,
            edid: edid_of.and_then(|m| m.get(&fid).cloned()),
            map_name: def.and_then(|d| d.map.as_ref().map(|(n, _)| n.clone())),
            priority: rw.priority,
            is_border: def.is_some_and(|d| d.border),
        });
    }
    // Fallback to map-named RegionDefs when no weather-overriding region covers the point.
    let defs = region_defs?;
    let ws = FormId(worldspace);
    let mut best: Option<(u8, FormId, &fnv_game::data::RegionDef)> = None;
    for (&fid, def) in defs {
        if def.world != Some(ws) || !def.contains(pos[0], pos[1]) {
            continue;
        }
        let prio = def.map.as_ref().map_or(0, |(_, p)| *p);
        let better = match best {
            None => true,
            Some((bp, bf, _)) => prio > bp || (prio == bp && fid < bf),
        };
        if better {
            best = Some((prio, fid, def));
        }
    }
    best.map(|(priority, region_id, def)| BiomeInfo {
        region_id,
        edid: edid_of.and_then(|m| m.get(&region_id).cloned()),
        map_name: def.map.as_ref().map(|(n, _)| n.clone()),
        priority,
        is_border: def.border,
    })
}

// ---------------------------------------------------------------------------
// 5. Layered Time-Scale (Bullet-Time / Time-Dilation / Freeze-Frame), Per-Frame
//    Vanilla Control Intercept (`consume_control`) & Safe Actor Ragdoll
// ---------------------------------------------------------------------------

/// Positive finite bounds for layered time-scale overrides [design].
pub const MIN_TIME_SCALE: f32 = 0.05;
pub const MAX_TIME_SCALE: f32 = 4.0;

/// Owner-keyed layered world & player time-scale modifiers (Code Mods 0.2 Phase 2B).
/// Empty-layer fast path preserves vanilla `sgtm` / Turbo / VATS untouched!
#[derive(Resource, Debug, Default, Clone)]
pub struct TimeScaleLayerState {
    ramps: BTreeMap<(String, String), (f32, f32, f32)>,
    pub world_scale: ScalarLayers,
    pub player_scale: ScalarLayers,
}

impl TimeScaleLayerState {
    pub fn is_empty(&self) -> bool {
        self.world_scale.is_empty() && self.player_scale.is_empty()
    }

    /// Set a layered world and/or player time-scale override (`0.05..=4.0`).
    /// Rejects non-finite values or values outside `(0.0, +inf)` (clamped to `[0.05, 4.0]` on fold).
    #[allow(clippy::too_many_arguments)]
    pub fn set_time_scale(
        &mut self,
        owner: &str,
        layer_name: &str,
        priority: i32,
        load_ordinal: u32,
        weight: f32,
        mode: BlendOp,
        world_scale: Option<f32>,
        player_scale: Option<f32>,
    ) -> bool {
        if owner.is_empty()
            || layer_name.is_empty()
            || !weight.is_finite()
            || !(0.0..=1.0).contains(&weight)
            || (world_scale.is_none() && player_scale.is_none())
        {
            return false;
        }
        let valid_scale = |o: Option<f32>| {
            o.is_none_or(|v| v.is_finite() && (mode == BlendOp::Add || v > 0.0))
        };
        if !valid_scale(world_scale) || !valid_scale(player_scale) {
            return false;
        }
        self.ramps.remove(&(owner.to_owned(), layer_name.to_owned()));
        let key = ModLayerKey::new(owner, layer_name);
        if let Some(ws) = world_scale {
            self.world_scale.set(
                key.clone(),
                ModLayer { priority, load_ordinal, weight, mode, value: ws },
            );
        } else {
            self.world_scale.clear_layer(owner, layer_name);
        }
        if let Some(ps) = player_scale {
            self.player_scale.set(
                key,
                ModLayer { priority, load_ordinal, weight, mode, value: ps },
            );
        } else {
            self.player_scale.clear_layer(owner, layer_name);
        }
        true
    }

    fn advance_blends(&mut self, dt: f32) {
        for ((owner, name), (value, target, remaining)) in &mut self.ramps {
            let t = if *remaining > 0.0 { (dt / *remaining).clamp(0.0, 1.0) } else { 1.0 };
            *value += (*target - *value) * t;
            *remaining = (*remaining - dt).max(0.0);
            if *remaining == 0.0 && *target == 1.0 {
                self.world_scale.clear_layer(owner, name);
                self.player_scale.clear_layer(owner, name);
                continue;
            }
            let layer = ModLayer { priority: 0, load_ordinal: 0, weight: 1.0, mode: BlendOp::Multiply, value: *value };
            self.world_scale.set(ModLayerKey::new(owner, name), layer);
            self.player_scale.set(ModLayerKey::new(owner, name), layer);
        }
        self.ramps.retain(|_, (_, target, remaining)| *target != 1.0 || *remaining > 0.0);
    }

    pub fn effective_world_scale(&self) -> f32 {
        self.world_scale.fold(1.0, MIN_TIME_SCALE, MAX_TIME_SCALE)
    }

    pub fn effective_player_scale(&self) -> f32 {
        self.player_scale.fold(1.0, MIN_TIME_SCALE, MAX_TIME_SCALE)
    }

    /// Compensation multiplier applied to `PlayerTimeScale` so the player runs at
    /// `effective_player_scale` while the world virtual clock runs at `effective_world_scale`
    /// (e.g. time-dilation: world 0.15, player 0.85 -> compensation = 5.667x).
    pub fn player_compensation(&self) -> f32 {
        if self.is_empty() {
            return 1.0;
        }
        let ws = self.effective_world_scale();
        let ps = if self.player_scale.is_empty() {
            ws
        } else {
            self.effective_player_scale()
        };
        (ps / ws).clamp(MIN_TIME_SCALE / MAX_TIME_SCALE, MAX_TIME_SCALE / MIN_TIME_SCALE)
    }

    pub fn clear_layer(&mut self, owner: &str, layer_name: &str) -> bool {
        self.ramps.remove(&(owner.to_owned(), layer_name.to_owned()));
        let mut removed = false;
        removed |= self.world_scale.clear_layer(owner, layer_name);
        removed |= self.player_scale.clear_layer(owner, layer_name);
        removed
    }

    pub fn retire_owner(&mut self, owner: &str) -> usize {
        self.ramps.retain(|(o, _), _| o != owner);
        self.world_scale.retire_owner(owner) + self.player_scale.retire_owner(owner)
    }
}

/// Parse a user/mod-facing vanilla control name into [`Control`] for `consume_control`.
pub fn parse_control_name(name: &str) -> Option<Control> {
    let norm = name.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    Some(match norm.as_str() {
        "forward" => Control::Forward,
        "back" | "backward" => Control::Back,
        "left" | "slideleft" | "strafeleft" => Control::SlideLeft,
        "right" | "slideright" | "straferight" => Control::SlideRight,
        "attack" | "use" | "fire" => Control::Use,
        "activate" | "interact" => Control::Activate,
        "block" | "aim" | "ironsights" => Control::Block,
        "readyitem" | "reload" | "ready" => Control::ReadyItem,
        "sneak" | "crouch" | "crouchsneak" => Control::CrouchSneak,
        "run" | "walk" => Control::Run,
        "alwaysrun" => Control::AlwaysRun,
        "automove" => Control::AutoMove,
        "jump" => Control::Jump,
        "togglepov" | "pov" | "camera" => Control::TogglePov,
        "menumode" | "pipboy" => Control::MenuMode,
        "rest" | "wait" => Control::Rest,
        "vats" => Control::Vats,
        "hotkey1" => Control::Hotkey1,
        "ammoswap" | "hotkey2" => Control::AmmoSwap,
        "hotkey3" => Control::Hotkey3,
        "hotkey4" => Control::Hotkey4,
        "hotkey5" => Control::Hotkey5,
        "hotkey6" => Control::Hotkey6,
        "hotkey7" => Control::Hotkey7,
        "hotkey8" => Control::Hotkey8,
        "quicksave" => Control::QuickSave,
        "quickload" => Control::QuickLoad,
        "grab" => Control::Grab,
        "sprint" => Control::Sprint,
        "lowerweapon" => Control::LowerWeapon,
        "pipboyglance" => Control::PipBoyGlance,
        "photomode" => Control::PhotoMode,
        _ => return None,
    })
}

/// Per-frame vanilla control intercept state (`consume_control(owner, control_name)`).
/// Cleared automatically every frame in `PreUpdate` AND on owner retirement so no vanilla
/// control can ever remain permanently suppressed!
#[derive(Resource, Debug, Default, Clone)]
pub struct ControlConsumeState {
    wheel: [bool; 2],
    entries: Vec<(String, Control)>,
}

impl ControlConsumeState {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && !self.wheel.contains(&true)
    }

    pub fn wheel_consumed(&self, delta: f32) -> bool {
        delta != 0.0 && self.wheel[usize::from(delta > 0.0)]
    }

    /// Suppress a named vanilla [`Control`] for the current frame only.
    pub fn consume_control(&mut self, owner: &str, control_name: &str) -> bool {
        let Some(control) = parse_control_name(control_name) else {
            return false;
        };
        self.consume(owner, control)
    }

    /// Suppress `control` for the current frame only.
    pub fn consume(&mut self, owner: &str, control: Control) -> bool {
        if owner.is_empty() {
            return false;
        }
        if !self.entries.iter().any(|(o, c)| o == owner && *c == control) {
            self.entries.push((owner.to_string(), control));
        }
        true
    }

    #[inline]
    pub fn is_consumed(&self, control: Control) -> bool {
        self.entries.iter().any(|(_, c)| *c == control)
    }

    /// Clear all per-frame suppressions (runs automatically every `PreUpdate`).
    pub fn clear_frame(&mut self) {
        self.wheel = [false; 2];
        self.entries.clear();
    }

    /// Retire all suppressions owned by `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|(o, _)| o != owner);
        before - self.entries.len()
    }
}

fn publish_consumed(input: &DynamicInputRegistry, consumed: &mut ControlConsumeState) {
    for action in input.actions.values().filter(|a| a.consumed) {
        if action.active_bind.wheel != 0 {
            consumed.wheel[usize::from(action.active_bind.wheel > 0)] = true;
        }
        if let Some(c) = action.conflicts_with_vanilla {
            consumed.consume(&action.owner, c);
        }
    }

}

fn restore_consumed(input: Res<DynamicInputRegistry>, mut consumed: ResMut<ControlConsumeState>) {
    publish_consumed(&input, &mut consumed);
}

fn clear_consumed_controls(mut consumed: ResMut<ControlConsumeState>) {
    if !consumed.is_empty() {
        consumed.clear_frame();
    }
}

/// Why [`set_ragdoll`] refused a target reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RagdollError {
    InvalidOrUnloaded,
    NotAnActor,
    PlayerUnsupported,
    ActorDead,
    CannotKnockDown,
}

/// Safely toggle live actor ragdoll state via `fnv_game::unconscious` with strict guardrails
/// requiring a loaded live NPC body in [`PhysState::npcs`] and rejecting invalid, unloaded,
/// non-actor, player, or dead references.
pub fn set_ragdoll(
    sim: &SimState,
    phys: &PhysState,
    game: &mut fnv_game::Game<'_>,
    target_ref: FormId,
    enabled: bool,
) -> Result<bool, RagdollError> {
    if target_ref == FormId::PLAYER_REF {
        return Err(RagdollError::PlayerUnsupported);
    }
    if target_ref.0 == 0 || !sim.present(target_ref.0) || !phys.npcs.contains_key(&target_ref.0) {
        return Err(RagdollError::InvalidOrUnloaded);
    }
    if !sim.is_actor(target_ref.0) {
        return Err(RagdollError::NotAnActor);
    }
    if game.is_dead(target_ref) {
        return Err(RagdollError::ActorDead);
    }
    if enabled {
        if !game.can_knock_down(target_ref) {
            return Err(RagdollError::CannotKnockDown);
        }
        Ok(game.knock_down(target_ref, None, [0.0; 3]))
    } else if game.knockout(target_ref).is_some() {
        game.end_knockout(target_ref);
        Ok(true)
    } else {
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// 6. Plugin Registration & Unified Owner Retirement
// ---------------------------------------------------------------------------

/// Retire all Phase 2B state (dynamic input, control intercepts, camera layers/trauma,
/// time-scale layers, hook subscriptions, and physics modifiers/tethers/grabs) owned by `owner`.
#[allow(clippy::too_many_arguments)]
pub fn retire_owner_all(
    owner: &str,
    input: &mut DynamicInputRegistry,
    consumed: &mut ControlConsumeState,
    camera: &mut CameraLayerState,
    time_scale: &mut TimeScaleLayerState,
    hooks: &mut Phase2bEventQueue,
    phys: &mut PhysState,
) {
    input.retire_owner(owner);
    consumed.retire_owner(owner);
    camera.retire_owner(owner);
    time_scale.retire_owner(owner);
    hooks.retire_owner(owner);
    phys.codemod_retire_owner(owner);
}

pub struct CodemodPhase2bPlugin;

impl Plugin for CodemodPhase2bPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModHooks.configure(app);
        app.insert_resource(DynamicInputRegistry::new())
            .init_resource::<HeldFacing>()
            .add_systems(
                Update,
                apply_held_facing
                    .after(crate::control::detach_camera)
                    .before(PlaySet::Physics)
                    .run_if(resource_exists::<crate::player::Player>),
            )
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .add_systems(
                PreUpdate,
                restore_camera_cosmetics.run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(OnEnter(PlayState::Playing), restore_consumed)
            .add_systems(OnExit(PlayState::Playing), clear_consumed_controls)
            .add_systems(
                Update,
                (
                    snapshot_dynamic_input,
                    sync_phase2b_inputs_and_events,
                )
                    .chain()
                    .in_set(PlaySet::Input)
                    .after(crate::player::mouse_look)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (observe_weapon_fire, clear_consumed_controls)
                    .after(PlaySet::Activation)
                    .before(PlaySet::Scripts)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (drain_reload_hooks, drive_phase2b_play)
                    .chain()
                    .in_set(crate::ScriptStep::CodeModHooks)
                    .after(crate::script::run_scripts)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                (
                    clear_body_visibility_on_travel,
                    apply_camera_cosmetics,
                )
                    .chain()
                    .in_set(PlaySet::Sync)
                    .after(crate::aim_zoom::zoom)
                    .after(crate::dialogue_zoom::apply)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(OnExit(PlayState::Playing), clear_body_visibility_on_exit);
    }
}

fn clear_body_visibility_on_travel(
    travels: Option<MessageReader<crate::Travel>>,
    mut camera: ResMut<CameraLayerState>,
) {
    if travels.is_some_and(|mut r| r.read().count() > 0) {
        camera.clear_body_visibility_overrides();
    }
}

fn clear_body_visibility_on_exit(mut camera: ResMut<CameraLayerState>) {
    camera.clear_body_visibility_overrides();
}

// ---------------------------------------------------------------------------
// 7. Live Engine Bridge (`Phase2bHost` -> `nvf-play` + `nvforever`)
// ---------------------------------------------------------------------------

/// Stable owner key isolating each mod instance generation & session epoch.
pub fn owner_scope_key(owner: &OwnerScope) -> String {
    format!(
        "{}#{}#{:?}#{}",
        owner.mod_id, owner.generation.0, owner.tier, owner.session.0
    )
}

fn to_blend_op(mode: BlendMode) -> BlendOp {
    match mode {
        BlendMode::Add => BlendOp::Add,
        BlendMode::Multiply => BlendOp::Multiply,
        BlendMode::Override => BlendOp::Override,
    }
}

fn to_p2b_hook(kind: EventKindV02) -> Option<Phase2bHook> {
    Some(match kind {
        EventKindV02::WeaponFire => Phase2bHook::WeaponFire,
        EventKindV02::ProjectileHit => Phase2bHook::ProjectileHit,
        EventKindV02::Jump => Phase2bHook::Jump,
        EventKindV02::Reload => Phase2bHook::Reload,
        EventKindV02::Footstep => Phase2bHook::Footstep,
        EventKindV02::Craft => Phase2bHook::Craft,
        EventKindV02::Lockpick => Phase2bHook::Lockpick,
        EventKindV02::Hack => Phase2bHook::Hack,
        EventKindV02::CrosshairTarget => Phase2bHook::CrosshairTarget,
        EventKindV02::WeatherTick => Phase2bHook::WeatherTick,
        EventKindV02::MovementTick => Phase2bHook::MovementTick,
        EventKindV02::InputAction
        | EventKindV02::RadialSelect
        | EventKindV02::CustomActivate
        | EventKindV02::TerminalChoice
        | EventKindV02::EffectTick
        | EventKindV02::EffectEnd
        | EventKindV02::VehicleImpact
        | EventKindV02::VehicleAiArrived
        | EventKindV02::VehicleJointBroken => {
            return None;
        }
    })
}

fn to_event_v02(ev: Phase2bEvent) -> EventV02 {
    match ev {
        Phase2bEvent::WeaponFire {
            shooter,
            weapon,
            projectile,
            mods,
            origin,
            dir,
        } => EventV02::WeaponFire {
            shooter: shooter.0,
            weapon: weapon.0,
            projectile: projectile.0,
            mods,
            origin,
            dir,
        },
        Phase2bEvent::ProjectileHit {
            shooter,
            weapon,
            projectile,
            hit_actor,
            hit_object,
            point,
            normal,
            material,
            melee_ray,
        } => EventV02::ProjectileHit {
            shooter: shooter.0,
            weapon: weapon.0,
            projectile: projectile.map(|f| f.0),
            hit_actor: hit_actor.map(|f| f.0),
            hit_object: hit_object.map(|f| f.0),
            point,
            normal,
            material,
            melee_ray,
        },
        Phase2bEvent::Jump { actor, feet } => EventV02::Jump {
            actor: actor.0,
            feet,
        },
        Phase2bEvent::Reload {
            actor,
            weapon,
            is_jam,
        } => EventV02::Reload {
            actor: actor.0,
            weapon: weapon.0,
            is_jam,
        },
        Phase2bEvent::Footstep {
            actor,
            feet,
            left,
            surface_material,
            running,
        } => EventV02::Footstep {
            actor: actor.0,
            feet,
            left,
            surface_material,
            running,
        },
        Phase2bEvent::Craft {
            recipe,
            outputs,
            times,
        } => EventV02::Craft {
            recipe: recipe.0,
            outputs: outputs.into_iter().map(|(i, c)| (i.0, c)).collect(),
            times,
        },
        Phase2bEvent::Lockpick {
            reference,
            owner,
            forced,
            success,
            pin_broke,
        } => EventV02::Lockpick {
            target: reference.0,
            owner: owner.map(|f| f.0),
            forced,
            success,
            pin_broke,
        },
        Phase2bEvent::Hack {
            reference,
            granted,
            locked_out,
            guesses,
        } => EventV02::Hack {
            target: reference.0,
            granted,
            locked_out,
            guesses,
        },
        Phase2bEvent::CrosshairTarget { previous, current } => EventV02::CrosshairTarget {
            previous: previous.map(|f| f.0),
            current: current.map(|f| f.0),
        },
        Phase2bEvent::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        } => EventV02::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        },
        Phase2bEvent::MovementTick {
            actor,
            dt,
            feet,
            velocity,
            grounded,
            swimming,
            sliding,
            wall_normal,
        } => EventV02::MovementTick {
            actor: actor.0,
            dt,
            feet,
            velocity,
            grounded,
            swimming,
            sliding,
            wall_normal,
        },
    }
}

/// Parse a string key/mouse/gamepad bind token (e.g. `"KeyE"`, `"Space"`, `"MouseRight"`, `"PadLB"`)
/// into a [`DynamicBind`].
pub fn parse_dynamic_bind(raw: &str) -> Option<DynamicBind> {
    let norm = raw.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    if norm.is_empty() {
        return None;
    }
    let key = match norm.as_str() {
        "mousewheelup" => return Some(DynamicBind { wheel: 1, ..default() }),
        "mousewheeldown" => return Some(DynamicBind { wheel: -1, ..default() }),
        "arrowup" => Some(KeyCode::ArrowUp),
        "arrowdown" => Some(KeyCode::ArrowDown),
        "arrowleft" => Some(KeyCode::ArrowLeft),
        "arrowright" => Some(KeyCode::ArrowRight),
        "pageup" => Some(KeyCode::PageUp),
        "pagedown" => Some(KeyCode::PageDown),
        "a" | "keya" => Some(KeyCode::KeyA),
        "b" | "keyb" => Some(KeyCode::KeyB),
        "c" | "keyc" => Some(KeyCode::KeyC),
        "d" | "keyd" => Some(KeyCode::KeyD),
        "e" | "keye" => Some(KeyCode::KeyE),
        "f" | "keyf" => Some(KeyCode::KeyF),
        "g" | "keyg" => Some(KeyCode::KeyG),
        "h" | "keyh" => Some(KeyCode::KeyH),
        "i" | "keyi" => Some(KeyCode::KeyI),
        "j" | "keyj" => Some(KeyCode::KeyJ),
        "k" | "keyk" => Some(KeyCode::KeyK),
        "l" | "keyl" => Some(KeyCode::KeyL),
        "m" | "keym" => Some(KeyCode::KeyM),
        "n" | "keyn" => Some(KeyCode::KeyN),
        "o" | "keyo" => Some(KeyCode::KeyO),
        "p" | "keyp" => Some(KeyCode::KeyP),
        "q" | "keyq" => Some(KeyCode::KeyQ),
        "r" | "keyr" => Some(KeyCode::KeyR),
        "s" | "keys" => Some(KeyCode::KeyS),
        "t" | "keyt" => Some(KeyCode::KeyT),
        "u" | "keyu" => Some(KeyCode::KeyU),
        "v" | "keyv" => Some(KeyCode::KeyV),
        "w" | "keyw" => Some(KeyCode::KeyW),
        "x" | "keyx" => Some(KeyCode::KeyX),
        "y" | "keyy" => Some(KeyCode::KeyY),
        "z" | "keyz" => Some(KeyCode::KeyZ),
        "0" | "digit0" => Some(KeyCode::Digit0),
        "1" | "digit1" => Some(KeyCode::Digit1),
        "2" | "digit2" => Some(KeyCode::Digit2),
        "3" | "digit3" => Some(KeyCode::Digit3),
        "4" | "digit4" => Some(KeyCode::Digit4),
        "5" | "digit5" => Some(KeyCode::Digit5),
        "6" | "digit6" => Some(KeyCode::Digit6),
        "7" | "digit7" => Some(KeyCode::Digit7),
        "8" | "digit8" => Some(KeyCode::Digit8),
        "9" | "digit9" => Some(KeyCode::Digit9),
        "space" => Some(KeyCode::Space),
        "tab" => Some(KeyCode::Tab),
        "enter" | "return" => Some(KeyCode::Enter),
        "shiftleft" | "lshift" | "leftshift" => Some(KeyCode::ShiftLeft),
        "shiftright" | "rshift" | "rightshift" => Some(KeyCode::ShiftRight),
        "controlleft" | "lctrl" | "leftcontrol" | "ctrl" => Some(KeyCode::ControlLeft),
        "controlright" | "rctrl" | "rightcontrol" => Some(KeyCode::ControlRight),
        "altleft" | "lalt" | "leftalt" | "alt" => Some(KeyCode::AltLeft),
        "altright" | "ralt" | "rightalt" => Some(KeyCode::AltRight),
        "f1" => Some(KeyCode::F1),
        "f2" => Some(KeyCode::F2),
        "f3" => Some(KeyCode::F3),
        "f4" => Some(KeyCode::F4),
        "f5" => Some(KeyCode::F5),
        "f6" => Some(KeyCode::F6),
        "f7" => Some(KeyCode::F7),
        "f8" => Some(KeyCode::F8),
        "f9" => Some(KeyCode::F9),
        "f10" => Some(KeyCode::F10),
        "f11" => Some(KeyCode::F11),
        "f12" => Some(KeyCode::F12),
        _ => None,
    };
    if let Some(k) = key {
        return Some(DynamicBind::key(k));
    }
    let mouse = match norm.as_str() {
        "mouseleft" | "lmb" | "mouse0" => Some(MouseButton::Left),
        "mouseright" | "rmb" | "mouse1" => Some(MouseButton::Right),
        "mousemiddle" | "mmb" | "mouse2" => Some(MouseButton::Middle),
        "mouseback" | "mouse3" => Some(MouseButton::Back),
        "mouseforward" | "mouse4" => Some(MouseButton::Forward),
        _ => None,
    };
    if let Some(m) = mouse {
        return Some(DynamicBind::mouse(m));
    }
    let pad = match norm.as_str() {
        "padsouth" | "pada" => Some(PadInput::Button(GamepadButton::South)),
        "padeast" | "padb" => Some(PadInput::Button(GamepadButton::East)),
        "padwest" | "padx" => Some(PadInput::Button(GamepadButton::West)),
        "padnorth" | "pady" => Some(PadInput::Button(GamepadButton::North)),
        // Bevy's LeftTrigger/RightTrigger are the bumpers; the triggers are *2.
        "padlb" | "padlefttrigger" | "padl1" => Some(PadInput::Button(GamepadButton::LeftTrigger)),
        "padrb" | "padrighttrigger" | "padr1" => Some(PadInput::Button(GamepadButton::RightTrigger)),
        "padlt" | "padl2" | "padlefttrigger2" => Some(PadInput::Button(GamepadButton::LeftTrigger2)),
        "padrt" | "padr2" | "padrighttrigger2" => Some(PadInput::Button(GamepadButton::RightTrigger2)),
        "paddpadup" | "padup" => Some(PadInput::Button(GamepadButton::DPadUp)),
        "paddpaddown" | "paddown" => Some(PadInput::Button(GamepadButton::DPadDown)),
        "paddpadleft" | "padleft" => Some(PadInput::Button(GamepadButton::DPadLeft)),
        "paddpadright" | "padright" => Some(PadInput::Button(GamepadButton::DPadRight)),
        "padl3" | "padls" | "padleftthumb" => Some(PadInput::Button(GamepadButton::LeftThumb)),
        "padr3" | "padrs" | "padrightthumb" => Some(PadInput::Button(GamepadButton::RightThumb)),
        "padstart" | "padmenu" => Some(PadInput::Button(GamepadButton::Start)),
        "padback" | "padselect" | "padview" => Some(PadInput::Button(GamepadButton::Select)),
        _ => None,
    };
    pad.map(DynamicBind::pad)
}

/// Thread-local live physics & spatial query handler lent during `run_scripts`
/// (same pattern as `fnv_game::ray::with_caster`).
pub trait LivePhase2bQueries {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]>;
    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Option<HostSweepHit>;
    fn find_ledge(
        &self,
        origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Option<HostLedgeHit>;
    fn ground_info(&self, r: u32) -> Option<HostGroundInfo>;
    fn actors_in_radius(&self, pos: [f32; 3], radius: f32, max_count: u32) -> Vec<u32>;
    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Vec<u32>;
    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32>;
    fn get_biome(&self, pos: [f32; 3]) -> Option<String>;
    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit>;
    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let _ = filter;
        rays.iter()
            .take(MAX_RAYCAST_BATCH)
            .map(|r| self.raycast(r.from, r.to))
            .collect()
    }
    fn estimate_radial_count(&self, origin: [f32; 3], radius: f32, affect_actors: bool) -> u32;
}

thread_local! {
    static LIVE_P2B_QUERIES: Cell<Option<*const (dyn LivePhase2bQueries + 'static)>> = const { Cell::new(None) };
}

/// Lend a live [`LivePhase2bQueries`] implementation on the current thread for the duration of `f`.
pub fn with_live_phase2b_queries<R>(
    queries: &dyn LivePhase2bQueries,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<*const (dyn LivePhase2bQueries + 'static)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIVE_P2B_QUERIES.with(|c| c.set(self.0));
        }
    }
    // SAFETY: pointer is cleared on return or unwind by `Restore`.
    let ptr = unsafe {
        std::mem::transmute::<*const dyn LivePhase2bQueries, *const (dyn LivePhase2bQueries + 'static)>(
            queries as *const dyn LivePhase2bQueries,
        )
    };
    let _restore = Restore(LIVE_P2B_QUERIES.with(|c| c.replace(Some(ptr))));
    f()
}

/// Whether spatial queries are lent on this thread now (#7915's tests).
#[cfg(test)]
pub(crate) fn live_phase2b_queries_lent() -> bool {
    LIVE_P2B_QUERIES.with(|c| c.get().is_some())
}

fn with_lent_queries<R>(f: impl FnOnce(&dyn LivePhase2bQueries) -> R) -> Option<R> {
    LIVE_P2B_QUERIES.with(|c| {
        c.get().map(|ptr| {
            // SAFETY: set by `with_live_phase2b_queries` for the duration of this call.
            f(unsafe { &*ptr })
        })
    })
}

/// Live query implementation backed by a `RefCell<&mut PhysState>` and pre-collected
/// spatial candidates + `RegionDef` map (zero double-borrow with `with_world`).
pub struct ScriptTickPhase2bQueries<'a> {
    phys: &'a std::cell::RefCell<&'a mut PhysState>,
    candidates: &'a [SpatialCandidate],
    worldspace: u32,
    regions: Option<&'a HashMap<FormId, fnv_game::data::RegionDef>>,
}

impl<'a> ScriptTickPhase2bQueries<'a> {
    pub fn new(
        phys: &'a std::cell::RefCell<&'a mut PhysState>,
        candidates: &'a [SpatialCandidate],
        worldspace: u32,
        regions: Option<&'a HashMap<FormId, fnv_game::data::RegionDef>>,
    ) -> Self {
        Self {
            phys,
            candidates,
            worldspace,
            regions,
        }
    }
}

/// Map Code Mods `0.3.1` [`RayFilter`] onto an `fnv_phys::world::Filter`.
///
/// `RayFilter::Sound` reuses [`crate::occlusion::sound_filter`] directly so acoustic
/// raycasts share the exact same walls/doors/glass/terrain mask as built-in occlusion.
pub fn phys_filter_for_ray_filter(filter: RayFilter) -> fnv_phys::world::Filter {
    match filter {
        RayFilter::Sound => crate::occlusion::sound_filter(),
        RayFilter::Sight => fnv_phys::world::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        },
        RayFilter::StaticOnly => fnv_phys::world::Filter {
            no_actors: true,
            no_dynamic: true,
            exclude_layers: fnv_phys::layers::melee_ignores(),
            ..Default::default()
        },
    }
}

fn cast_ray_batch_on_phys(
    phys: &mut PhysState,
    rays: &[RaySegment],
    filter: RayFilter,
) -> Vec<Option<HostRayHit>> {
    let phys_filter = phys_filter_for_ray_filter(filter);
    let mut out = Vec::with_capacity(rays.len().min(MAX_RAYCAST_BATCH));
    for r in rays.iter().take(MAX_RAYCAST_BATCH) {
        let d = [r.to[0] - r.from[0], r.to[1] - r.from[1], r.to[2] - r.from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !len.is_finite() || len <= 1e-4 {
            out.push(None);
            continue;
        }
        let dir = [d[0] / len, d[1] / len, d[2] / len];
        let hit = phys.ray(r.from, dir, len, phys_filter.clone()).map(|h| HostRayHit {
            point: h.point,
            normal: h.normal,
            distance: h.distance,
            hit_ref: phys_owner_ref(h.owner),
            material: h.material.map(|m| format!("{m}")),
        });
        out.push(hit);
    }
    out
}

/// Minimal live query lender used during `AudioDecideSet` so `spatial-query.raycast-batch`
/// works cleanly during `on-audio-tick` and `on-sounds-start`.
pub struct AudioDecidePhase2bQueries<'a> {
    phys: &'a std::cell::RefCell<&'a mut PhysState>,
}

impl<'a> AudioDecidePhase2bQueries<'a> {
    pub fn new(phys: &'a std::cell::RefCell<&'a mut PhysState>) -> Self {
        Self { phys }
    }
}

impl LivePhase2bQueries for AudioDecidePhase2bQueries<'_> {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]> {
        self.phys.borrow().codemod_get_velocity(r)
    }

    fn sweep_capsule(
        &self,
        _from: [f32; 3],
        _to: [f32; 3],
        _radius: f32,
        _height: f32,
    ) -> Option<HostSweepHit> {
        None
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        _forward: [f32; 3],
        _max_height: f32,
        _max_reach: f32,
    ) -> Option<HostLedgeHit> {
        None
    }

    fn ground_info(&self, r: u32) -> Option<HostGroundInfo> {
        let phys = self.phys.borrow();
        let g = phys.codemod_ground_info(r)?;
        Some(HostGroundInfo {
            grounded: g.grounded,
            slope_angle_deg: g.slope_angle_deg,
            ground_distance: g.ground_distance.unwrap_or(0.0),
            surface_material: g.surface_material.map(|m| format!("{m}")),
            wall_contact_normal: g.wall_contact_normal,
        })
    }

    fn actors_in_radius(&self, _pos: [f32; 3], _radius: f32, _max_count: u32) -> Vec<u32> {
        Vec::new()
    }

    fn refs_in_radius(
        &self,
        _pos: [f32; 3],
        _radius: f32,
        _form_types: &[[u8; 4]],
        _max_count: u32,
    ) -> Vec<u32> {
        Vec::new()
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        sample_terrain_height(&self.phys.borrow(), x, y)
    }

    fn get_biome(&self, _pos: [f32; 3]) -> Option<String> {
        None
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, &[RaySegment { from, to }], RayFilter::Sight)
            .into_iter()
            .next()
            .flatten()
    }

    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, rays, filter)
    }

    fn estimate_radial_count(&self, _origin: [f32; 3], _radius: f32, _affect_actors: bool) -> u32 {
        0
    }
}

fn phys_owner_ref(owner: fnv_phys::world::Owner) -> Option<u32> {
    match owner {
        fnv_phys::world::Owner::Ref { form_id, .. }
        | fnv_phys::world::Owner::Actor { form_id, .. } => Some(form_id),
        fnv_phys::world::Owner::Character { id } => Some(id),
        fnv_phys::world::Owner::Terrain { .. } => None,
    }
}

impl LivePhase2bQueries for ScriptTickPhase2bQueries<'_> {
    fn get_velocity(&self, r: u32) -> Option<[f32; 3]> {
        self.phys.borrow().codemod_get_velocity(r)
    }

    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Option<HostSweepHit> {
        let mut phys = self.phys.borrow_mut();
        let hit = phys.codemod_sweep_capsule(from, to, radius, height, Some(FormId::PLAYER_REF.0))?;
        Some(HostSweepHit {
            point: hit.point,
            normal: hit.normal,
            distance: hit.distance,
            hit_ref: phys_owner_ref(hit.owner),
            material: hit.material.map(|m| format!("{m}")),
        })
    }

    fn find_ledge(
        &self,
        _origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Option<HostLedgeHit> {
        let mut phys = self.phys.borrow_mut();
        let hit = phys.codemod_find_ledge(
            FormId::PLAYER_REF.0,
            [forward[0], forward[1]],
            max_height,
            max_reach,
        )?;
        Some(HostLedgeHit {
            target_point: hit.target_point,
            surface_normal: hit.surface_normal,
            ledge_height: hit.ledge_height,
        })
    }

    fn ground_info(&self, r: u32) -> Option<HostGroundInfo> {
        let phys = self.phys.borrow();
        let g = phys.codemod_ground_info(r)?;
        Some(HostGroundInfo {
            grounded: g.grounded,
            slope_angle_deg: g.slope_angle_deg,
            ground_distance: g.ground_distance.unwrap_or(0.0),
            surface_material: g.surface_material.map(|m| format!("{m}")),
            wall_contact_normal: g.wall_contact_normal,
        })
    }

    fn actors_in_radius(&self, pos: [f32; 3], radius: f32, max_count: u32) -> Vec<u32> {
        filter_and_sort_spatial(
            self.candidates.iter().copied(),
            pos,
            radius,
            true,
            None,
            max_count as usize,
        )
        .into_iter()
        .map(|h| h.form_id.0)
        .collect()
    }

    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Vec<u32> {
        let filter = (!form_types.is_empty()).then_some(form_types);
        filter_and_sort_spatial(
            self.candidates.iter().copied(),
            pos,
            radius,
            false,
            filter,
            max_count as usize,
        )
        .into_iter()
        .map(|h| h.form_id.0)
        .collect()
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        sample_terrain_height(&self.phys.borrow(), x, y)
    }

    fn get_biome(&self, pos: [f32; 3]) -> Option<String> {
        let info = get_biome(self.worldspace, pos, &[], self.regions, None)?;
        info.map_name
            .or(info.edid)
            .or_else(|| Some(format!("{:#010X}", info.region_id.0)))
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Option<HostRayHit> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, &[RaySegment { from, to }], RayFilter::Sight)
            .into_iter()
            .next()
            .flatten()
    }

    fn raycast_batch(&self, rays: &[RaySegment], filter: RayFilter) -> Vec<Option<HostRayHit>> {
        let mut phys = self.phys.borrow_mut();
        cast_ray_batch_on_phys(&mut phys, rays, filter)
    }

    fn estimate_radial_count(&self, origin: [f32; 3], radius: f32, affect_actors: bool) -> u32 {
        filter_and_sort_spatial(
            self.candidates.iter().copied(),
            origin,
            radius,
            affect_actors,
            None,
            256,
        )
        .len() as u32
    }
}

/// Collect loaded spatial candidates before entering `with_world` in `run_scripts`.
pub fn collect_spatial_candidates(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
) -> Vec<SpatialCandidate> {
    collect_loaded_candidates(sim, phys, player)
}

#[derive(Default)]
struct Phase2bBridgeQueues {
    play_actions: Vec<Phase2bAction>,
    anim_actions: Vec<Phase2bAction>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    pending_events: Vec<EventV02>,
}

#[derive(Default)]
struct InputSnapshotMirror {
    actions: BTreeMap<String, (bool, bool, bool)>,
    axes: AxisSnapshot,
    pad: PadSnapshot,
}

/// Maximum number of navmesh waypoints returned by `spatial-query.find-navmesh-path`.
pub const MAX_NAVMESH_WAYPOINTS: usize = 256;

/// Thread-safe live navmesh pathfinder callback registered by `nvforever` (`nav.rs`).
pub type NavPathProvider =
    Arc<dyn Fn([f32; 3], [f32; 3]) -> Result<Vec<[f32; 3]>, String> + Send + Sync>;

/// Thread-safe terrain sculpt evaluator wired from `Phase3bBridge`.
pub type TerrainSculptProvider = Arc<dyn Fn(f32, f32, f32) -> f32 + Send + Sync>;

/// Shared lock-free-snapshot + queued-command bridge connecting `fnv_codemod::Host`
/// to `nvf-play` (physics, input, camera, time-scale, events) and `nvforever` (animations).
#[derive(Resource, Clone, Default)]
pub struct Phase2bBridge {
    queues: Arc<Mutex<Phase2bBridgeQueues>>,
    input: Arc<RwLock<InputSnapshotMirror>>,
    nav_provider: Arc<RwLock<Option<NavPathProvider>>>,
    terrain_sculpt_provider: Arc<RwLock<Option<TerrainSculptProvider>>>,
    phase3g: Arc<RwLock<Option<crate::codemod_p3g::Phase3gBridge>>>,
}

impl Phase2bBridge {
    /// Register or clear the live navmesh pathfinder provider (wired by `nvforever::nav`).
    pub fn set_nav_path_provider(&self, provider: Option<NavPathProvider>) {
        *self
            .nav_provider
            .write()
            .unwrap_or_else(PoisonError::into_inner) = provider;
    }

    /// Register or clear the live Phase 3B terrain sculpt evaluator (`world-builder`).
    pub fn set_terrain_sculpt_provider(&self, provider: Option<TerrainSculptProvider>) {
        *self
            .terrain_sculpt_provider
            .write()
            .unwrap_or_else(PoisonError::into_inner) = provider;
    }

    /// Attach the Pillar 7 (`3G`) DevTools bridge to record raycasts for debug gizmos.
    pub fn set_phase3g_bridge(&self, bridge: crate::codemod_p3g::Phase3gBridge) {
        *self
            .phase3g
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(bridge);
    }

    pub fn drain_play(&self) -> Vec<Phase2bAction> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .play_actions,
        )
    }

    pub fn drain_anim(&self) -> Vec<Phase2bAction> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .anim_actions,
        )
    }

    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn push_events(&self, events: impl IntoIterator<Item = EventV02>) {
        self.queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_events
            .extend(events);
    }

    pub fn publish_input_snapshot(
        &self,
        actions: BTreeMap<String, (bool, bool, bool)>,
        axes: AxisSnapshot,
        pad: PadSnapshot,
    ) {
        let mut guard = self.input.write().unwrap_or_else(PoisonError::into_inner);
        guard.actions = actions;
        guard.axes = axes;
        guard.pad = pad;
    }
}

impl Phase2bHost for Phase2bBridge {
    fn get_velocity(&self, target: u32) -> Result<[f32; 3], String> {
        Ok(with_lent_queries(|q| q.get_velocity(target))
            .flatten()
            .unwrap_or([0.0; 3]))
    }

    fn sweep_capsule(
        &self,
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        height: f32,
    ) -> Result<Option<HostSweepHit>, String> {
        Ok(with_lent_queries(|q| q.sweep_capsule(from, to, radius, height)).flatten())
    }

    fn find_ledge(
        &self,
        origin: [f32; 3],
        forward: [f32; 3],
        max_height: f32,
        max_reach: f32,
    ) -> Result<Option<HostLedgeHit>, String> {
        Ok(with_lent_queries(|q| q.find_ledge(origin, forward, max_height, max_reach)).flatten())
    }

    fn ground_info(&self, target: u32) -> Result<HostGroundInfo, String> {
        Ok(with_lent_queries(|q| q.ground_info(target))
            .flatten()
            .unwrap_or_default())
    }

    fn estimate_radial_impulse_count(
        &self,
        origin: [f32; 3],
        radius: f32,
        affect_actors: bool,
    ) -> u32 {
        with_lent_queries(|q| q.estimate_radial_count(origin, radius, affect_actors)).unwrap_or(0)
    }

    fn is_action_pressed(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.0)
    }

    fn just_pressed(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.1)
    }

    fn just_released(&self, owner: &OwnerScope, name: &str) -> bool {
        let key = namespaced_action_key(&owner.mod_id, name);
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .get(&key)
            .is_some_and(|s| s.2)
    }

    fn axis(&self, kind: AxisKind) -> f32 {
        let axes = self
            .input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .axes;
        match kind {
            AxisKind::MoveX => axes.move_x,
            AxisKind::MoveY => axes.move_y,
            AxisKind::LookX => axes.look_x,
            AxisKind::LookY => axes.look_y,
        }
    }

    fn pad_snapshot(&self) -> PadSnapshot {
        self.input
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .pad
            .clone()
    }

    fn actors_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(with_lent_queries(|q| q.actors_in_radius(pos, radius, max_count)).unwrap_or_default())
    }

    fn refs_in_radius(
        &self,
        pos: [f32; 3],
        radius: f32,
        form_types: &[[u8; 4]],
        max_count: u32,
    ) -> Result<Vec<u32>, String> {
        Ok(
            with_lent_queries(|q| q.refs_in_radius(pos, radius, form_types, max_count))
                .unwrap_or_default(),
        )
    }

    fn sample_terrain_height(&self, x: f32, y: f32) -> Option<f32> {
        let base_z = with_lent_queries(|q| q.sample_terrain_height(x, y)).flatten()?;
        let provider = self
            .terrain_sculpt_provider
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Some(match provider {
            Some(f) => f(x, y, base_z),
            None => base_z,
        })
    }

    fn get_biome(&self, pos: [f32; 3]) -> Option<String> {
        with_lent_queries(|q| q.get_biome(pos)).flatten()
    }

    fn raycast(&self, from: [f32; 3], to: [f32; 3]) -> Result<Option<HostRayHit>, String> {
        let hit = with_lent_queries(|q| q.raycast(from, to)).flatten();
        if let Some(p3g) = self
            .phase3g
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let dx = to[0] - from[0];
            let dy = to[1] - from[1];
            let dz = to[2] - from[2];
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            let dir = if len > 1e-6 {
                [dx / len, dy / len, dz / len]
            } else {
                [0.0, 1.0, 0.0]
            };
            p3g.record_raycast_now(from, dir, len, hit.as_ref().map(|h| h.point));
        }
        Ok(hit)
    }

    fn raycast_batch(
        &self,
        rays: &[RaySegment],
        filter: RayFilter,
    ) -> Result<Vec<Option<HostRayHit>>, String> {
        let hits = with_lent_queries(|q| q.raycast_batch(rays, filter))
            .unwrap_or_else(|| vec![None; rays.len().min(MAX_RAYCAST_BATCH)]);
        if let Some(p3g) = self
            .phase3g
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            for (r, hit) in rays.iter().zip(hits.iter()) {
                let dx = r.to[0] - r.from[0];
                let dy = r.to[1] - r.from[1];
                let dz = r.to[2] - r.from[2];
                let len = (dx * dx + dy * dy + dz * dz).sqrt();
                let dir = if len > 1e-6 {
                    [dx / len, dy / len, dz / len]
                } else {
                    [0.0, 1.0, 0.0]
                };
                p3g.record_raycast_now(r.from, dir, len, hit.as_ref().map(|h| h.point));
            }
        }
        Ok(hits)
    }

    fn find_navmesh_path(
        &self,
        from: [f32; 3],
        to: [f32; 3],
    ) -> Result<Vec<[f32; 3]>, String> {
        if !from.iter().all(|v| v.is_finite()) || !to.iter().all(|v| v.is_finite()) {
            return Err("non-finite navmesh path coordinates".to_string());
        }
        let provider = self
            .nav_provider
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(provider) = provider else {
            return Ok(Vec::new());
        };
        let mut points = provider(from, to)?;
        points.retain(|pt| pt.iter().all(|v| v.is_finite()));
        points.truncate(MAX_NAVMESH_WAYPOINTS);
        Ok(points)
    }

    fn apply_action(&self, action: Phase2bAction) {
        let mut q = self.queues.lock().unwrap_or_else(PoisonError::into_inner);
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::PlayAnim { .. }
                | Phase2bCommand::StopAnim { .. }
                | Phase2bCommand::AttachPropToBone { .. } => {
                    q.anim_actions.push(Phase2bAction::Command(cmd));
                }
                other => {
                    q.play_actions.push(Phase2bAction::Command(other));
                }
            },
            Phase2bAction::Scope(event) => {
                q.play_actions.push(Phase2bAction::Scope(event.clone()));
                q.anim_actions.push(Phase2bAction::Scope(event));
            }
        }
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_events(&self) -> Vec<EventV02> {
        std::mem::take(
            &mut self
                .queues
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending_events,
        )
    }
}

/// Live handle-to-engine tracking for `nvf-play` Phase 2B commands.
#[derive(Resource, Default)]
pub struct Phase2bPlayRuntime {
    tethers: BTreeMap<(OwnerScope, HandleToken), (u32, f32, f32, fnv_phys::TetherMode)>,
    grabs: BTreeMap<(OwnerScope, HandleToken), u64>,
    actions: BTreeMap<(OwnerScope, HandleToken), String>,
}

fn sync_phase2b_inputs_and_events(
    bridge: Res<Phase2bBridge>,
    mut input: ResMut<DynamicInputRegistry>,
    mut hooks: ResMut<Phase2bEventQueue>,
    mut phys: Option<ResMut<PhysState>>,
    mut footstep_tracking_enabled: Local<bool>,
) {
    bridge.publish_input_snapshot(input.snapshot_action_states(), input.axes(), input.pad().clone());
    let mut out_events = Vec::new();
    for ev in input.drain_events() {
        out_events.push(EventV02::InputAction {
            owner_mod_id: Some(ev.owner),
            name: ev.name,
            pressed: ev.edge == InputEdge::Pressed,
        });
    }
    for ev in hooks.drain() {
        out_events.push(to_event_v02(ev));
    }
    if !out_events.is_empty() {
        bridge.push_events(out_events);
    }
    // Stage 1 polish: only touch NPC `track_ground_info` while `Footstep` is subscribed
    // or once on transition back to unsubscribed, avoiding per-frame NPC scans when unused.
    let wants_footstep = hooks.wants(Phase2bHook::Footstep);
    if wants_footstep || *footstep_tracking_enabled {
        if let Some(phys) = phys.as_deref_mut() {
            for npc in phys.npcs.values_mut() {
                npc.ch.set_track_ground_info(wants_footstep);
            }
        }
        *footstep_tracking_enabled = wants_footstep;
    }
}

fn to_camera_spec(
    load_ordinal: u32,
    spec: &fnv_codemod::phase2a::LayerMeta,
    patch: &CameraLayerPatch,
) -> CameraLayerSpec {
    CameraLayerSpec {
        priority: spec.priority,
        load_ordinal,
        weight: spec.weight,
        mode: to_blend_op(spec.mode),
        orbit_distance: patch.orbit_distance,
        orbit_distance_min: None,
        orbit_distance_max: None,
        pitch_min_rad: patch.pitch_min_deg.map(f32::to_radians),
        pitch_max_rad: patch.pitch_max_deg.map(f32::to_radians),
        local_offset: patch.local_offset,
        world_target: patch.world_target,
        override_pos: patch.override_pos,
        look_at: patch.look_at,
        lock_player_movement: patch.lock_player_movement.unwrap_or(false),
        roll_rad: patch.roll_deg.map(f32::to_radians),
        fov_offset_deg: patch.fov_offset,
        fov_multiplier: patch.fov_multiplier,
        body_visibility: patch.body_visibility,
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_phase2b_play(
    shake: Option<Res<crate::shake::ShakeScale>>,
    clock: Option<Res<Time<Real>>>,
    bridge: Res<Phase2bBridge>,
    mut runtime: ResMut<Phase2bPlayRuntime>,
    mut input: ResMut<DynamicInputRegistry>,
    mut consumed: ResMut<ControlConsumeState>,
    mut camera: ResMut<CameraLayerState>,
    mut time_scale: ResMut<TimeScaleLayerState>,
    mut hooks: ResMut<Phase2bEventQueue>,
    mut phys: Option<ResMut<PhysState>>,
    sim: Option<Res<SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    bindings: Option<Res<Bindings>>,
    mut facing: Option<ResMut<HeldFacing>>,
    mut control: Option<ResMut<crate::control::PlayerControl>>,
) {
    let actions = bridge.drain_play();
    for action in actions {
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::HoldFacing { owner, yaw } => {
                    if let Some(f) = facing.as_deref_mut() {
                        f.command(&owner, yaw);
                    }
                }
                Phase2bCommand::PutWeaponAway { .. } => {
                    if let Some(c) = control.as_deref_mut() {
                        put_weapon_away(c);
                    }
                }
                Phase2bCommand::SetVelocity {
                    target, velocity, ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_set_velocity(target, velocity);
                    }
                }
                Phase2bCommand::AddImpulse {
                    target, impulse, ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_add_impulse(target, impulse);
                    }
                }
                Phase2bCommand::SetGravityScale {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_gravity_scale(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetAirControl {
                    owner,
                    load_ordinal,
                    spec,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_air_control(
                            &okey,
                            spec.name.as_str(),
                            FormId::PLAYER_REF.0,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetSpeedMultiplier {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_speed_multiplier(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetFrictionScale {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    scale,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_friction_scale(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            scale,
                        );
                    }
                }
                Phase2bCommand::SetAirDrag {
                    owner,
                    load_ordinal,
                    spec,
                    target,
                    drag,
                    glide_lift,
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        p.codemod_set_air_drag(
                            &okey,
                            spec.name.as_str(),
                            target,
                            spec.priority,
                            load_ordinal,
                            spec.weight,
                            to_blend_op(spec.mode),
                            drag,
                            glide_lift,
                        );
                    }
                }
                Phase2bCommand::SetTimeScale {
                    owner,
                    load_ordinal,
                    spec,
                    world_scale,
                    player_scale,
                } => {
                    let okey = owner_scope_key(&owner);
                    time_scale.set_time_scale(
                        &okey,
                        spec.name.as_str(),
                        spec.priority,
                        load_ordinal,
                        spec.weight,
                        to_blend_op(spec.mode),
                        Some(world_scale),
                        Some(player_scale),
                    );
                }
                Phase2bCommand::AttachTether {
                    owner,
                    token,
                    target,
                    anchor_pos,
                    rest_length,
                    stiffness,
                    damping,
                    mode,
                } => {
                    let attached = if let Some(p) = phys.as_deref_mut() {
                        let okey = owner_scope_key(&owner);
                        let pmode = match mode {
                            SwingMode::Spring => fnv_phys::TetherMode::Spring,
                            SwingMode::Pendulum => fnv_phys::TetherMode::Pendulum,
                        };
                        p.codemod_attach_tether(
                            &okey,
                            target,
                            anchor_pos,
                            rest_length,
                            stiffness,
                            damping,
                            pmode,
                        )
                        .is_ok()
                        .then_some(pmode)
                    } else {
                        None
                    };
                    if let Some(pmode) = attached {
                        runtime
                            .tethers
                            .insert((owner, token), (target, stiffness, damping, pmode));
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::UpdateTether {
                    owner,
                    token,
                    anchor_pos,
                    rest_length,
                } => {
                    if let (Some(p), Some(&(target, stiffness, damping, pmode))) =
                        (phys.as_deref_mut(), runtime.tethers.get(&(owner.clone(), token)))
                    {
                        let okey = owner_scope_key(&owner);
                        let _ = p.codemod_update_tether(
                            &okey,
                            target,
                            anchor_pos,
                            rest_length,
                            stiffness,
                            damping,
                            pmode,
                        );
                    }
                }
                Phase2bCommand::DetachTether { owner, token } => {
                    if let Some((target, _, _, _)) = runtime.tethers.remove(&(owner.clone(), token))
                    {
                        if let Some(p) = phys.as_deref_mut() {
                            let okey = owner_scope_key(&owner);
                            p.codemod_detach_tether(&okey, target);
                        }
                    }
                }
                Phase2bCommand::ApplyRadialImpulse {
                    origin,
                    radius,
                    force,
                    falloff,
                    upward_lift,
                    affect_actors,
                    ..
                } => {
                    if let Some(p) = phys.as_deref_mut() {
                        let f = match falloff {
                            FalloffMode::Linear => fnv_phys::RadialFalloff::Linear,
                            FalloffMode::Quadratic => fnv_phys::RadialFalloff::Quadratic,
                        };
                        p.codemod_apply_radial_impulse(
                            origin,
                            radius,
                            force,
                            f,
                            upward_lift,
                            affect_actors,
                        );
                    }
                }
                Phase2bCommand::SetRagdoll {
                    target, enabled, ..
                } => {
                    if let (Some(p), Some(s), Some(rt)) = (
                        phys.as_deref(),
                        sim.as_deref(),
                        script.as_deref_mut().and_then(|st| st.rt.as_mut()),
                    ) {
                        let _ = p.codemod_set_ragdoll(s, &mut rt.game, FormId(target), enabled);
                    }
                }
                Phase2bCommand::GrabRef {
                    owner,
                    token,
                    target,
                    hold_point,
                    stiffness,
                    damping,
                } => {
                    let grabbed = phys.as_deref_mut().and_then(|p| {
                        let okey = owner_scope_key(&owner);
                        p.codemod_grab_ref(&okey, target, hold_point, stiffness, damping)
                            .ok()
                    });
                    if let Some(gh) = grabbed {
                        runtime.grabs.insert((owner, token), gh);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::UpdateGrab {
                    owner,
                    token,
                    hold_point,
                } => {
                    if let (Some(p), Some(&gh)) =
                        (phys.as_deref_mut(), runtime.grabs.get(&(owner.clone(), token)))
                    {
                        let okey = owner_scope_key(&owner);
                        let _ = p.codemod_update_grab(&okey, gh, hold_point);
                    }
                }
                Phase2bCommand::ReleaseGrab {
                    owner,
                    token,
                    throw_impulse,
                } => {
                    if let Some(gh) = runtime.grabs.remove(&(owner.clone(), token)) {
                        if let Some(p) = phys.as_deref_mut() {
                            let okey = owner_scope_key(&owner);
                            p.codemod_release_grab(&okey, gh, throw_impulse);
                        }
                    }
                }
                Phase2bCommand::RegisterAction {
                    owner,
                    token,
                    name,
                    default_bind,
                } => {
                    let registered = matches!(
                        (parse_dynamic_bind(&default_bind), bindings.as_deref()),
                        (Some(bind), Some(vanilla))
                            if input
                                .register_action(&owner.mod_id, &name, bind, vanilla)
                                .is_ok()
                    );
                    if registered {
                        runtime.actions.insert((owner, token), name);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::ConsumeAction { owner, name, consumed } => {
                    if runtime.actions.iter().any(|((o, _), n)| *o == owner && *n == name) {
                        if let Some(action) = input.actions.get_mut(&namespaced_action_key(&owner.mod_id, &name)) {
                            action.consumed = consumed;
                        }
                    }
                }
                Phase2bCommand::CameraTrauma { owner, intensity, duration } => {
                    let amount = intensity * shake.as_deref().map_or(1.0, |s| s.0.clamp(0.0, 1.0));
                    camera.add_trauma(&owner_scope_key(&owner), amount, amount / duration, MAX_CAMERA_ROLL_RAD * 0.25);
                }
                Phase2bCommand::BlendTimeScale { owner, key, scale, duration } => {
                    let ramp = time_scale.ramps.entry((owner_scope_key(&owner), key)).or_insert((1.0, 1.0, 0.0));
                    if ramp.1 != scale || duration == 0.0 {
                        ramp.1 = scale;
                        ramp.2 = duration;
                    }
                }
                Phase2bCommand::ConsumeControl {
                    owner,
                    control_name,
                } => {
                    let okey = owner_scope_key(&owner);
                    consumed.consume_control(&okey, &control_name);
                }
                Phase2bCommand::SetCameraLayer {
                    owner,
                    load_ordinal,
                    spec,
                    patch,
                } => {
                    let okey = owner_scope_key(&owner);
                    camera.set_layer(&okey, spec.name.as_str(), to_camera_spec(load_ordinal, &spec, &patch));
                    if let Some(trauma) = patch.trauma_shake {
                        if trauma > 0.0 {
                            camera.add_trauma(&okey, trauma, 1.5, MAX_CAMERA_ROLL_RAD * 0.25);
                        }
                    }
                }
                Phase2bCommand::ClearCameraLayer { owner, name } => {
                    let okey = owner_scope_key(&owner);
                    camera.clear_layer(&okey, name.as_str());
                }
                Phase2bCommand::SubscribeEventV02 { owner, kind } => {
                    if let Some(hook) = to_p2b_hook(kind) {
                        let okey = owner_scope_key(&owner);
                        hooks.subscribe(&okey, hook);
                    }
                }
                Phase2bCommand::UnsubscribeEventV02 { owner, kind } => {
                    if let Some(hook) = to_p2b_hook(kind) {
                        let okey = owner_scope_key(&owner);
                        hooks.unsubscribe(&okey, hook);
                    }
                }
                Phase2bCommand::PlayAnim { .. }
                | Phase2bCommand::StopAnim { .. }
                | Phase2bCommand::AttachPropToBone { .. } => {}
            },
            Phase2bAction::Scope(event) => match event {
                ScopeEvent::LayersCleared { owner, name, .. } => {
                    let okey = owner_scope_key(&owner);
                    let lname = name.as_str();
                    camera.clear_layer(&okey, lname);
                    time_scale.clear_layer(&okey, lname);
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_clear_layer(&okey, lname);
                    }
                }
                ScopeEvent::HandlesReleased { owner, released } => {
                    let okey = owner_scope_key(&owner);
                    for (token, res) in released {
                        match res.kind {
                            HandleKind::Tether => {
                                if let Some((target, _, _, _)) =
                                    runtime.tethers.remove(&(owner.clone(), token))
                                {
                                    if let Some(p) = phys.as_deref_mut() {
                                        p.codemod_detach_tether(&okey, target);
                                    }
                                }
                                if let Some(gh) = runtime.grabs.remove(&(owner.clone(), token)) {
                                    if let Some(p) = phys.as_deref_mut() {
                                        p.codemod_release_grab(&okey, gh, None);
                                    }
                                }
                            }
                            HandleKind::InputBinding => {
                                if let Some(name) = runtime.actions.remove(&(owner.clone(), token))
                                {
                                    let still_owned_by_other_tier = runtime
                                        .actions
                                        .iter()
                                        .any(|((o, _), n)| o.mod_id == owner.mod_id && n == &name);
                                    if !still_owned_by_other_tier {
                                        input.unregister_action(&owner.mod_id, &name);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let okey = owner_scope_key(&owner);
                    runtime.tethers.retain(|(o, _), _| o != &owner);
                    runtime.grabs.retain(|(o, _), _| o != &owner);
                    let mut removed_actions = Vec::new();
                    runtime.actions.retain(|(o, _), name| {
                        if o == &owner {
                            removed_actions.push(name.clone());
                            false
                        } else {
                            true
                        }
                    });
                    for name in removed_actions {
                        let still_owned_by_other_tier = runtime
                            .actions
                            .iter()
                            .any(|((o, _), n)| o.mod_id == owner.mod_id && n == &name);
                        if !still_owned_by_other_tier {
                            input.unregister_action(&owner.mod_id, &name);
                        }
                    }
                    consumed.retire_owner(&okey);
                    camera.retire_owner(&okey);
                    time_scale.retire_owner(&okey);
                    hooks.retire_owner(&okey);
                    if let Some(p) = phys.as_deref_mut() {
                        p.codemod_retire_owner(&okey);
                    }
                }
            },
        }
    }

    time_scale.advance_blends(clock.map_or(0.0, |t| t.delta_secs()));
    publish_consumed(&input, &mut consumed);

    // Per-frame liveness sweep: reclaim spring-damped grab handles dropped by cell unload
    // or physics cleanup so `OwnedHandleRegistry` quota slots never leak.
    if !runtime.grabs.is_empty() {
        let mut dropped = Vec::new();
        runtime.grabs.retain(|(owner, token), &mut gh| {
            let alive = phys.as_deref().is_some_and(|p| p.codemod_has_grab(gh));
            if !alive {
                dropped.push((owner.clone(), *token));
            }
            alive
        });
        for (owner, token) in dropped {
            bridge.report_finished_handle(owner, token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_world::sky::RegionWeather;

    #[test]
    fn dynamic_input_registration_edges_focus_loss_and_owner_cleanup() {
        let vanilla = Bindings::game_defaults();
        let mut reg = DynamicInputRegistry::new();

        // Register a bind that overlaps vanilla Jump (Space) -> reported, vanilla untouched!
        let jump_key = vanilla.get(Control::Jump).key.expect("vanilla jump has key");
        let r = reg
            .register_action("web_mod", "shoot_web", DynamicBind::key(jump_key), &vanilla)
            .expect("register succeeds");
        assert_eq!(r.conflicts_with_vanilla, Some(Control::Jump));
        assert_eq!(vanilla.get(Control::Jump).key, Some(jump_key), "vanilla binding must never be stolen");

        // Press -> hold -> focus loss -> synthetic release!
        reg.snapshot_with(true, AxisSnapshot { move_x: 0.5, move_y: 1.0, look_x: 2.0, look_y: -1.0 }, |b| {
            b.key == Some(jump_key)
        });
        assert!(reg.is_pressed("web_mod", "shoot_web"));
        assert!(reg.just_pressed("web_mod", "shoot_web"));
        assert!(!reg.just_released("web_mod", "shoot_web"));
        assert_eq!(reg.axis(InputAxis::MoveY), 1.0);
        assert_eq!(reg.peek_events().len(), 1);
        assert_eq!(reg.peek_events()[0].edge, InputEdge::Pressed);

        // Next frame still held -> no duplicate just_pressed event.
        reg.snapshot_with(true, AxisSnapshot::default(), |b| b.key == Some(jump_key));
        assert!(reg.is_pressed("web_mod", "shoot_web"));
        assert!(!reg.just_pressed("web_mod", "shoot_web"));
        assert!(reg.peek_events().is_empty());

        // Focus loss releases held actions and zeros axes cleanly.
        reg.set_window_focused(false);
        reg.snapshot_with(true, AxisSnapshot { move_x: 1.0, move_y: 1.0, look_x: 3.0, look_y: 3.0 }, |b| {
            b.key == Some(jump_key)
        });
        assert!(!reg.is_pressed("web_mod", "shoot_web"));
        assert!(reg.just_released("web_mod", "shoot_web"));
        assert_eq!(reg.axis(InputAxis::MoveX), 0.0);
        assert_eq!(reg.peek_events().len(), 1);
        assert_eq!(reg.peek_events()[0].edge, InputEdge::Released);

        // User override survives mod retirement & reload!
        reg.set_window_focused(true);
        assert!(reg.set_user_override("web_mod", "shoot_web", DynamicBind::key(KeyCode::KeyG), &vanilla));
        assert_eq!(reg.retire_owner("web_mod"), 1);
        assert!(reg.is_empty());
        let reloaded = reg
            .register_action("web_mod", "shoot_web", DynamicBind::key(jump_key), &vanilla)
            .unwrap();
        assert!(reloaded.used_user_override);
        assert_eq!(reloaded.active_bind, DynamicBind::key(KeyCode::KeyG));
    }

    #[test]
    fn camera_layers_fold_deterministically_and_restore_base_fov() {
        let mut cam = CameraLayerState::default();
        assert!(cam.is_empty());

        let base_fov = 75.0f32.to_radians();
        let mut t = Transform::from_rotation(Quat::IDENTITY);
        let mut p = Projection::Perspective(PerspectiveProjection { fov: base_fov, ..default() });

        // Empty-layer fast path makes zero writes.
        cam.apply_cosmetics(1.0 / 60.0, 1.0, true, &mut t, &mut p);
        assert_eq!(t.rotation, Quat::IDENTITY);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert_eq!(pp.fov, base_fov);

        // Add banking roll + FOV boost + orbit clamp + trauma shake.
        assert!(cam.set_layer(
            "web_mod",
            "swing_cam",
            CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                mode: BlendOp::Add,
                orbit_distance: Some(40.0),
                orbit_distance_max: Some(260.0),
                local_offset: Some([12.0, 0.0, 8.0]),
                roll_rad: Some(0.15),
                fov_offset_deg: Some(15.0),
                ..Default::default()
            }
        ));
        assert!(cam.add_trauma("web_mod", 0.5, 2.0, 0.05));

        let pose = cam.resolve_pose(170.0);
        assert_eq!(pose.orbit_distance, Some(210.0));
        assert_eq!(pose.orbit_distance_max, Some(260.0));
        assert_eq!(pose.local_offset, [12.0, 0.0, 8.0]);

        cam.apply_cosmetics(1.0 / 60.0, 0.37, true, &mut t, &mut p);
        assert_ne!(t.rotation, Quat::IDENTITY);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert!((pp.fov.to_degrees() - 90.0).abs() < 1e-3, "expected 75 + 15 = 90 deg, got {}", pp.fov.to_degrees());

        // Pre-update restore brings back exact vanilla FOV and rotation!
        cam.restore_pre_cosmetic(&mut t, &mut p);
        assert!((t.rotation.angle_between(Quat::IDENTITY)) < 1e-5);
        let Projection::Perspective(pp) = &p else { panic!() };
        assert!((pp.fov - base_fov).abs() < 1e-6);

        // Owner retirement clears everything cleanly.
        assert!(cam.retire_owner("web_mod") >= 2);
        assert!(cam.is_empty());
    }

    #[test]
    fn hook_event_queue_gates_zero_overhead_when_unsubscribed_and_dedupes_crosshair_weather() {
        let mut q = Phase2bEventQueue::default();
        assert!(!q.wants(Phase2bHook::Jump));
        q.push(Phase2bEvent::Jump { actor: FormId::PLAYER_REF, feet: [0.0; 3] });
        assert!(q.is_empty(), "unsubscribed hook must not queue events");

        q.subscribe("mod_a", Phase2bHook::Jump);
        q.subscribe("mod_a", Phase2bHook::CrosshairTarget);
        q.subscribe("mod_a", Phase2bHook::WeatherTick);
        assert!(q.wants(Phase2bHook::Jump));

        q.push(Phase2bEvent::Jump { actor: FormId::PLAYER_REF, feet: [1.0, 2.0, 3.0] });
        q.record_crosshair_change(Some(FormId(0x1234)));
        q.record_crosshair_change(Some(FormId(0x1234))); // duplicate suppressed
        q.record_crosshair_change(None);
        q.record_weather_quantum(0x3C, 0x100, None, 0.0, 12.0, 42);
        q.record_weather_quantum(0x3C, 0x100, None, 0.0, 12.0, 42); // duplicate quantum suppressed

        let drained = q.drain();
        assert_eq!(drained.len(), 4);
        assert!(matches!(drained[0], Phase2bEvent::Jump { .. }));
        assert!(matches!(drained[1], Phase2bEvent::CrosshairTarget { previous: None, current: Some(FormId(0x1234)) }));
        assert!(matches!(drained[2], Phase2bEvent::CrosshairTarget { previous: Some(FormId(0x1234)), current: None }));
        assert!(matches!(drained[3], Phase2bEvent::WeatherTick { quantized_step: 42, .. }));

        assert!(q.retire_owner("mod_a"));
        assert!(!q.wants(Phase2bHook::Jump));
    }

    #[test]
    fn spatial_batch_query_dedupes_filters_and_sorts_deterministically_by_distance_then_form_id() {
        let candidates = vec![
            SpatialCandidate { form_id: FormId(30), base_id: Some(FormId(1)), form_type: Some(*b"NPC_"), pos: [100.0, 0.0, 0.0], is_actor: true, enabled: true },
            SpatialCandidate { form_id: FormId(10), base_id: Some(FormId(1)), form_type: Some(*b"NPC_"), pos: [100.0, 0.0, 0.0], is_actor: true, enabled: true },
            SpatialCandidate { form_id: FormId(10), base_id: Some(FormId(1)), form_type: Some(*b"NPC_"), pos: [100.0, 0.0, 0.0], is_actor: true, enabled: true }, // dup
            SpatialCandidate { form_id: FormId(20), base_id: Some(FormId(2)), form_type: Some(*b"STAT"), pos: [50.0, 0.0, 0.0], is_actor: false, enabled: true },
            SpatialCandidate { form_id: FormId(40), base_id: Some(FormId(1)), form_type: Some(*b"NPC_"), pos: [10.0, 0.0, 0.0], is_actor: true, enabled: false }, // disabled
            SpatialCandidate { form_id: FormId(50), base_id: Some(FormId(1)), form_type: Some(*b"NPC_"), pos: [500.0, 0.0, 0.0], is_actor: true, enabled: true }, // out of radius
        ];

        // Actors only: FormId(10) before FormId(30) on tied distance 100.
        let actors = filter_and_sort_spatial(candidates.clone(), [0.0; 3], 200.0, true, None, 10);
        assert_eq!(actors.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(10), FormId(30)]);

        // All refs with max_count = 2: STAT(20) at d=50, then NPC(10) at d=100.
        let refs = filter_and_sort_spatial(candidates.clone(), [0.0; 3], 200.0, false, None, 2);
        assert_eq!(refs.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(20), FormId(10)]);

        // Filtered by form_type = STAT.
        let stats = filter_and_sort_spatial(candidates, [0.0; 3], 200.0, false, Some(&[*b"STAT"]), 10);
        assert_eq!(stats.iter().map(|h| h.form_id).collect::<Vec<_>>(), vec![FormId(20)]);
    }

    #[test]
    fn get_biome_resolves_region_at_with_region_def_metadata() {
        let rw = RegionWeather {
            form_id: 0x000A_0001,
            edid: Some("WeatherGoodsprings".to_string()),
            world: Some(0x3C),
            priority: 50,
            flags: fnv_world::sky::REGION_WEATHER_OVERRIDE,
            areas: vec![vec![[-100.0, -100.0], [100.0, -100.0], [100.0, 100.0], [-100.0, 100.0]]],
            weathers: vec![],
        };
        let mut defs = HashMap::new();
        defs.insert(
            FormId(0x000A_0001),
            fnv_game::data::RegionDef {
                world: Some(FormId(0x3C)),
                areas: vec![vec![[-100.0, -100.0], [100.0, -100.0], [100.0, 100.0], [-100.0, 100.0]]],
                weathers: None,
                map: Some(("Goodsprings Valley".to_string(), 50)),
                border: false,
            },
        );
        let mut edids = HashMap::new();
        edids.insert(FormId(0x000A_0001), "WeatherGoodsprings".to_string());

        let biome = get_biome(0x3C, [10.0, 20.0, 0.0], &[rw], Some(&defs), Some(&edids)).expect("inside region");
        assert_eq!(biome.region_id, FormId(0x000A_0001));
        assert_eq!(biome.edid.as_deref(), Some("WeatherGoodsprings"));
        assert_eq!(biome.map_name.as_deref(), Some("Goodsprings Valley"));
        assert_eq!(biome.priority, 50);
        assert!(!biome.is_border);
    }

    #[test]
    fn phys_state_codemod_bridge_and_retire_owner_all_clean_up_completely() {
        let mut phys = PhysState::default();
        let floor = fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Static,
            layer: 1,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: fnv_collide::Shape::Box { half_extents: [500.0, 500.0, 50.0] }.into(),
            shell: 0.0,
            material: Some(12),
            wind: false,
        };
        phys.world.add_ref(
            &fnv_phys::RefPose {
                form_id: 500,
                position: [0.0, 0.0, -50.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[floor],
        );
        phys.player = Some(phys.world.add_character(0, fnv_phys::CharacterParams::default(), [0.0, 0.0, 2.0]));

        assert!(phys.codemod_set_velocity(FormId::PLAYER_REF.0, [100.0, 0.0, 200.0]));
        assert_eq!(phys.codemod_get_velocity(FormId::PLAYER_REF.0), Some([100.0, 0.0, 200.0]));
        assert!(phys.codemod_add_impulse(FormId::PLAYER_REF.0, [0.0, 50.0, 0.0]));
        assert_eq!(phys.codemod_get_velocity(FormId::PLAYER_REF.0), Some([100.0, 50.0, 200.0]));
        assert!(phys.codemod_set_gravity_scale("web_mod", "g", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Override, 0.5));
        assert!(phys.codemod_set_air_control("web_mod", "air", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Override, 2.0));
        assert!(phys.codemod_set_speed_multiplier("web_mod", "spd", FormId::PLAYER_REF.0, 0, 0, 1.0, BlendOp::Multiply, 1.5));
        assert!(phys
            .codemod_attach_tether("web_mod", FormId::PLAYER_REF.0, [0.0, 0.0, 500.0], 200.0, 10.0, 2.0, fnv_phys::TetherMode::Pendulum)
            .is_ok());
        assert!(phys.codemod_tether_state(FormId::PLAYER_REF.0).is_some());

        let mut input = DynamicInputRegistry::new();
        let vanilla = Bindings::game_defaults();
        input
            .register_action("web_mod", "swing", DynamicBind::key(KeyCode::KeyF), &vanilla)
            .unwrap();
        let mut cam = CameraLayerState::default();
        cam.set_layer("web_mod", "tilt", CameraLayerSpec { roll_rad: Some(0.1), ..Default::default() });
        let mut hooks = Phase2bEventQueue::default();
        hooks.subscribe("web_mod", Phase2bHook::MovementTick);
        let mut consumed = ControlConsumeState::default();
        consumed.consume_control("web_mod", "Jump");
        let mut ts = TimeScaleLayerState::default();
        ts.set_time_scale("web_mod", "sandy", 10, 0, 1.0, BlendOp::Override, Some(0.15), Some(0.85));

        retire_owner_all("web_mod", &mut input, &mut consumed, &mut cam, &mut ts, &mut hooks, &mut phys);

        assert!(input.is_empty());
        assert!(consumed.is_empty());
        assert!(cam.is_empty());
        assert!(ts.is_empty());
        assert!(!hooks.wants(Phase2bHook::MovementTick));
        assert!(phys.codemod_tether_state(FormId::PLAYER_REF.0).is_none());
        assert!(phys.player.as_ref().unwrap().modifiers.is_empty());
    }

    #[test]
    fn wheel_pulses_repeat_and_blended_time_retires() {
        let mut registry = DynamicInputRegistry::default();
        for key in ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "PageUp", "PageDown"] {
            assert!(parse_dynamic_bind(key).unwrap().key.is_some());
        }
        assert_eq!(parse_dynamic_bind("MouseWheelDown").unwrap().wheel, -1);
        let up = parse_dynamic_bind("MouseWheelUp").unwrap();
        registry.register_action("demo", "zoom", up, &Bindings::default()).unwrap();
        for _ in 0..2 {
            registry.snapshot_with(true, AxisSnapshot::default(), |b| b.wheel > 0);
            assert!(registry.just_pressed("demo", "zoom"));
        }
        let mut scale = TimeScaleLayerState::default();
        scale.ramps.insert(("demo".into(), "slow".into()), (1.0, 0.5, 1.0));
        scale.advance_blends(0.5);
        assert_eq!(scale.effective_world_scale(), 0.75);
        scale.advance_blends(0.5);
        assert_eq!(scale.effective_player_scale(), 0.5);
        scale.retire_owner("demo");
        scale.advance_blends(1.0);
        assert_eq!(scale.effective_world_scale(), 1.0);
    }

    #[test]
    fn layered_time_scale_supports_dilation_bullet_time_clamping_and_auto_revert() {
        let mut ts = TimeScaleLayerState::default();
        assert!(ts.is_empty());
        assert_eq!(ts.effective_world_scale(), 1.0);
        assert_eq!(ts.effective_player_scale(), 1.0);
        assert_eq!(ts.player_compensation(), 1.0);

        // Reject invalid inputs.
        assert!(!ts.set_time_scale("", "a", 0, 0, 1.0, BlendOp::Override, Some(0.5), None));
        assert!(!ts.set_time_scale("m", "a", 0, 0, 1.0, BlendOp::Override, Some(f32::NAN), None));
        assert!(!ts.set_time_scale("m", "a", 0, 0, 1.0, BlendOp::Override, Some(0.0), None));

        // Time-dilation: world at 0.15, player at 0.85 -> compensation ~5.667x.
        assert!(ts.set_time_scale("sandy", "cyber", 10, 1, 1.0, BlendOp::Override, Some(0.15), Some(0.85)));
        assert!((ts.effective_world_scale() - 0.15).abs() < 1e-5);
        assert!((ts.effective_player_scale() - 0.85).abs() < 1e-5);
        assert!((ts.player_compensation() - (0.85 / 0.15)).abs() < 1e-3);

        // Extreme values clamp safely into [0.05, 4.0].
        assert!(ts.set_time_scale("freeze_mod", "freeze", 20, 2, 1.0, BlendOp::Override, Some(0.001), Some(99.0)));
        assert_eq!(ts.effective_world_scale(), MIN_TIME_SCALE);
        assert_eq!(ts.effective_player_scale(), MAX_TIME_SCALE);

        // Retire freeze_mod -> reverts cleanly to slowmo; retire slowmo -> vanilla 1.0x!
        assert_eq!(ts.retire_owner("freeze_mod"), 2);
        assert!((ts.effective_world_scale() - 0.15).abs() < 1e-5);
        assert_eq!(ts.retire_owner("sandy"), 2);
        assert!(ts.is_empty());
        assert_eq!(ts.effective_world_scale(), 1.0);
        assert_eq!(ts.player_compensation(), 1.0);
    }

    #[test]
    fn consume_control_intercepts_for_one_frame_and_clears_on_frame_or_retire() {
        let mut c = ControlConsumeState::default();
        assert_eq!(parse_control_name("Jump"), Some(Control::Jump));
        assert_eq!(parse_control_name("Sneak"), Some(Control::CrouchSneak));
        assert_eq!(parse_control_name("TogglePOV"), Some(Control::TogglePov));
        assert_eq!(parse_control_name("Attack"), Some(Control::Use));
        assert_eq!(parse_control_name("NonExistentBind"), None);

        assert!(c.consume_control("dodge_mod", "Jump"));
        assert!(c.consume_control("parry_mod", "Block"));
        assert!(c.is_consumed(Control::Jump));
        assert!(c.is_consumed(Control::Block));
        assert!(!c.is_consumed(Control::Activate));

        // Owner retirement clears only that owner's suppressions.
        assert_eq!(c.retire_owner("dodge_mod"), 1);
        assert!(!c.is_consumed(Control::Jump));
        assert!(c.is_consumed(Control::Block));

        // Automatic per-frame clear prevents any control from ever staying stuck.
        c.clear_frame();
        assert!(c.is_empty());
        assert!(!c.is_consumed(Control::Block));
    }

    #[test]
    fn camera_full_pose_takeover_and_movement_lock_revert_cleanly() {
        let mut cam = CameraLayerState::default();
        assert!(!cam.locks_player_movement());

        assert!(cam.set_layer(
            "bullet_cam",
            "shot_follow",
            CameraLayerSpec {
                priority: 50,
                weight: 1.0,
                mode: BlendOp::Override,
                override_pos: Some([100.0, 200.0, 300.0]),
                look_at: Some([400.0, 200.0, 280.0]),
                lock_player_movement: true,
                ..Default::default()
            }
        ));
        assert!(cam.locks_player_movement());
        let pose = cam.resolve_pose(170.0);
        assert_eq!(pose.override_pos, Some([100.0, 200.0, 300.0]));
        assert_eq!(pose.look_at, Some([400.0, 200.0, 280.0]));
        assert!(pose.lock_player_movement);

        assert!(cam.clear_layer("bullet_cam", "shot_follow"));
        assert!(!cam.locks_player_movement());
        assert!(cam.is_empty());
    }

    #[test]
    fn a_consumed_movement_key_stops_walking_but_not_the_mods_own_axis() {
        #[derive(Resource, Default)]
        struct Seen(Vec<(bool, bool)>);

        fn read(input: ControlInput, mut seen: ResMut<Seen>) {
            seen.0.push((input.pressed(Control::Forward), input.digital_movement_for_mods(Control::Forward)));
        }

        fn consume(mut consumed: ResMut<ControlConsumeState>) {
            assert!(consumed.consume_control("skate", "Forward"));
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .configure_sets(
                Update,
                (PlaySet::Input, PlaySet::Physics, PlaySet::Activation, PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync).chain(),
            )
            .init_resource::<Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MoveIntent>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<Seen>()
            .add_message::<WindowFocused>()
            .add_message::<crate::combat::ShotFired>()
            .add_plugins(CodemodPhase2bPlugin)
            .add_systems(Update, read.in_set(PlaySet::Input))
            .add_systems(Update, consume.in_set(PlaySet::Scripts));
        let forward = app.world().resource::<Bindings>().get(Control::Forward).key.expect("vanilla Forward key");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(forward);
        app.update();
        app.update();
        app.update();
        // Frame 1 before any consumption; frames 2-3 consumed: the game's walking
        // sees nothing, the mod's axis still sees the key.
        assert_eq!(app.world().resource::<Seen>().0, vec![(true, true), (false, true), (false, true)]);
    }

    #[test]
    fn consume_control_schedule_survives_scripts_to_next_frame_input_and_clears_after() {
        #[derive(Resource, Default)]
        struct TestHarness {
            frame: u32,
            jump_seen_in_input: Vec<bool>,
        }

        fn mock_vanilla_input(
            input: ControlInput,
            mut intent: ResMut<MoveIntent>,
            mut harness: ResMut<TestHarness>,
        ) {
            intent.jump = input.pressed(Control::Jump);
            harness.jump_seen_in_input.push(intent.jump);
        }

        fn mock_codemod_scripts(
            mut consumed: ResMut<ControlConsumeState>,
            mut harness: ResMut<TestHarness>,
        ) {
            harness.frame += 1;
            // Frame 1: suppress Jump for Frame 2's Input; Frame 2: do NOT re-assert;
            // Frame 4: assert again before leaving PlayState::Playing.
            if harness.frame == 1 || harness.frame == 4 {
                assert!(consumed.consume_control("dodge_mod", "Jump"));
            }
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .configure_sets(
                Update,
                (PlaySet::Input, PlaySet::Physics, PlaySet::Activation, PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync).chain(),
            )
            .init_resource::<Bindings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MoveIntent>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<TestHarness>()
            .add_message::<WindowFocused>()
            .add_message::<crate::combat::ShotFired>()
            .add_plugins(CodemodPhase2bPlugin)
            .add_systems(Update, mock_vanilla_input.in_set(PlaySet::Input))
            .add_systems(Update, mock_codemod_scripts.in_set(PlaySet::Scripts));

        // Hold vanilla Space (Jump) throughout all frames.
        let jump_key = app.world().resource::<Bindings>().get(Control::Jump).key.expect("vanilla Jump key");
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(jump_key);

        // Frame 1: Jump not yet consumed during Input -> true; Scripts consumes Jump for Frame 2.
        app.update();
        // Frame 2: Input sees Jump suppressed -> false; clear_consumed_controls clears before Scripts(2).
        app.update();
        // Frame 3: Input sees Jump restored -> true!
        app.update();
        assert_eq!(
            app.world().resource::<TestHarness>().jump_seen_in_input,
            vec![true, false, true],
            "consume_control in Scripts(N) must suppress Input(N+1) and clear cleanly for Input(N+2)"
        );

        // Frame 4: Scripts asserts consume_control, then transition out of Playing -> OnExit clears it
        // BEFORE Frame 5's Input runs (so Frame 5 sees Jump = true, proving OnExit fired!).
        app.update();
        assert!(app.world().resource::<ControlConsumeState>().is_consumed(Control::Jump));
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Menu);
        app.update();
        assert!(
            app.world().resource::<ControlConsumeState>().is_empty(),
            "leaving PlayState::Playing must clear any active control suppressions"
        );
        assert_eq!(
            app.world().resource::<TestHarness>().jump_seen_in_input,
            vec![true, false, true, true, true],
            "OnExit(PlayState::Playing) must clear suppressions before next Update"
        );
    }

    #[test]
    fn set_ragdoll_rejects_player_zero_and_unloaded_actor_refs() {
        let lo = fnv_esm::LoadOrder::new(&[]).unwrap();
        let sim = SimState::new_with_mod_roots(
            &lo,
            &fnv_esm::Schema::default(),
            &fnv_world::WorldIndex::default(),
            &[],
        );
        let phys = PhysState::default();
        let mut script = crate::script::ScriptState::over_plugins(&[]);
        let game = &mut script.rt.as_mut().unwrap().game;

        // Player ref and zero FormID are rejected immediately.
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, FormId::PLAYER_REF, true),
            Err(RagdollError::PlayerUnsupported)
        );
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, FormId(0), true),
            Err(RagdollError::InvalidOrUnloaded)
        );

        // Unknown / unloaded actor ref: `sim.present()` returns true by default, but `phys.npcs`
        // has no loaded actor body -> MUST return `InvalidOrUnloaded`!
        let unloaded = FormId(0x0001_2345);
        assert!(sim.present(unloaded.0));
        assert_eq!(
            phys.codemod_set_ragdoll(&sim, game, unloaded, true),
            Err(RagdollError::InvalidOrUnloaded)
        );
    }

    #[test]
    fn bridge_find_navmesh_path_uses_live_provider_clamps_and_handles_unloaded() {
        let bridge = Phase2bBridge::default();
        assert_eq!(
            bridge.find_navmesh_path([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]),
            Ok(Vec::new()),
            "unloaded nav provider must cleanly return empty path"
        );
        assert!(
            bridge
                .find_navmesh_path([f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0])
                .is_err(),
            "non-finite coordinates must be rejected"
        );

        bridge.set_nav_path_provider(Some(Arc::new(|from, to| {
            let mut pts = vec![from, [50.0, 10.0, 0.0], to];
            for i in 0..(MAX_NAVMESH_WAYPOINTS + 20) {
                pts.push([i as f32, 0.0, 0.0]);
            }
            Ok(pts)
        })));
        let pts = bridge
            .find_navmesh_path([0.0, 0.0, 0.0], [100.0, 20.0, 5.0])
            .expect("wired provider must return path");
        assert_eq!(pts.len(), MAX_NAVMESH_WAYPOINTS);
        assert_eq!(pts[0], [0.0, 0.0, 0.0]);
        assert_eq!(pts[1], [50.0, 10.0, 0.0]);
        assert_eq!(pts[2], [100.0, 20.0, 5.0]);

        bridge.set_nav_path_provider(None);
        assert_eq!(
            bridge.find_navmesh_path([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]),
            Ok(Vec::new())
        );
    }

    #[test]
    fn owner_retired_is_tier_safe_and_failed_or_dropped_handles_reclaim() {
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        use fnv_codemod::owned_handles::HandleToken;
        use fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand, SwingMode};
        use fnv_codemod::{RetireReason, ScopeEvent};

        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(Bindings::game_defaults())
            .insert_resource(PhysState::default())
            .add_systems(Update, drive_phase2b_play);

        let gameplay = OwnerScope::new(
            SessionEpoch(1),
            "dual_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let visual = gameplay.with_tier(TierKind::Visual);
        let tok_gp = HandleToken::new(1).unwrap();
        let tok_vis = HandleToken::new(2).unwrap();
        let tok_bad_tether = HandleToken::new(3).unwrap();
        let tok_bad_grab = HandleToken::new(4).unwrap();
        let tok_bad_bind = HandleToken::new(5).unwrap();

        {
            let bridge = app.world().resource::<Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: gameplay.clone(),
                token: tok_gp,
                name: "shoot_web".to_string(),
                default_bind: "KeyG".to_string(),
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: visual.clone(),
                token: tok_vis,
                name: "toggle_visor".to_string(),
                default_bind: "KeyH".to_string(),
            }));
            // Unloaded targets / invalid bind must report finished handles immediately.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::AttachTether {
                owner: gameplay.clone(),
                token: tok_bad_tether,
                target: 0x0009_9999,
                anchor_pos: [0.0, 0.0, 500.0],
                rest_length: 200.0,
                stiffness: 10.0,
                damping: 1.0,
                mode: SwingMode::Pendulum,
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::GrabRef {
                owner: gameplay.clone(),
                token: tok_bad_grab,
                target: 0x0008_8888,
                hold_point: [0.0, 0.0, 100.0],
                stiffness: 10.0,
                damping: 1.0,
            }));
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::RegisterAction {
                owner: gameplay.clone(),
                token: tok_bad_bind,
                name: "bad_action".to_string(),
                default_bind: "NotAKey:ZZZ".to_string(),
            }));
        }

        app.update();
        let finished = app.world().resource::<Phase2bBridge>().drain_finished_handles();
        assert_eq!(
            finished,
            vec![
                (gameplay.clone(), tok_bad_tether),
                (gameplay.clone(), tok_bad_grab),
                (gameplay.clone(), tok_bad_bind),
            ],
            "failed async AttachTether/GrabRef/RegisterAction must reclaim handles"
        );
        {
            let reg = app.world().resource::<DynamicInputRegistry>();
            assert!(reg.snapshot_action_states().contains_key("dual_mod:shoot_web"));
            assert!(reg.snapshot_action_states().contains_key("dual_mod:toggle_visor"));
        }

        // Retiring Visual tier must remove ONLY `toggle_visor` and keep `shoot_web` alive!
        app.world().resource::<Phase2bBridge>().apply_action(Phase2bAction::Scope(
            ScopeEvent::OwnerRetired {
                owner: visual.clone(),
                reason: RetireReason::VisualFault,
                targets: Vec::new(),
                released: Vec::new(),
            },
        ));
        app.update();
        {
            let reg = app.world().resource::<DynamicInputRegistry>();
            assert!(
                reg.snapshot_action_states().contains_key("dual_mod:shoot_web"),
                "retiring Visual tier must preserve Gameplay tier's dynamic input actions"
            );
            assert!(
                !reg.snapshot_action_states().contains_key("dual_mod:toggle_visor"),
                "retiring Visual tier must remove Visual tier's own actions"
            );
        }

        // Seed a stale grab in `runtime.grabs` that is no longer present in `PhysWorld`;
        // on the next frame with `actions.is_empty()`, the liveness sweep must reclaim it!
        let tok_dropped_grab = HandleToken::new(9).unwrap();
        app.world_mut()
            .resource_mut::<Phase2bPlayRuntime>()
            .grabs
            .insert((gameplay.clone(), tok_dropped_grab), 4242);
        app.update();
        let swept = app.world().resource::<Phase2bBridge>().drain_finished_handles();
        assert_eq!(
            swept,
            vec![(gameplay, tok_dropped_grab)],
            "per-frame liveness sweep must reclaim dropped grabs even when actions queue is empty"
        );
        assert!(app.world().resource::<Phase2bPlayRuntime>().grabs.is_empty());
    }

    #[test]
    fn clear_layer_restores_rigid_ref_gravity_scale_and_clears_map() {
        use fnv_codemod::modifiers::{
            InstanceGeneration, LayerName, OwnerScope, SessionEpoch, TierKind,
        };
        use fnv_codemod::phase2b::Phase2bAction;
        use fnv_codemod::ScopeEvent;

        let mut phys = PhysState::default();
        let prop_ref = 0x0005_5555u32;
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "grav_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let okey = owner_scope_key(&owner);

        // Add two stacked gravity layers for a rigid-body prop (not player/NPC -> goes into ref_gravity_layers).
        phys.codemod_set_gravity_scale(
            &okey,
            "base_low_g",
            prop_ref,
            10,
            0,
            1.0,
            fnv_phys::BlendOp::Multiply,
            0.5,
        );
        phys.codemod_set_gravity_scale(
            &okey,
            "zero_g",
            prop_ref,
            20,
            1,
            1.0,
            fnv_phys::BlendOp::Override,
            0.0,
        );
        assert_eq!(phys.codemod_clear_layer(&okey, "zero_g"), 1);

        // Clearing the final layer via `ScopeEvent::LayersCleared` in `drive_phase2b_play`
        // must remove the ref from `ref_gravity_layers` and restore gravity to 1.0.
        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(phys)
            .add_systems(Update, drive_phase2b_play);

        app.world().resource::<Phase2bBridge>().apply_action(Phase2bAction::Scope(
            ScopeEvent::LayersCleared {
                owner,
                name: LayerName::new("base_low_g").unwrap(),
                targets: Vec::new(),
            },
        ));
        app.update();
        assert_eq!(
            app.world_mut()
                .resource_mut::<PhysState>()
                .codemod_clear_layer(&okey, "base_low_g"),
            0,
            "ScopeEvent::LayersCleared must clear ref_gravity_layers entries"
        );
    }

    #[test]
    fn camera_trauma_queue_is_bounded_when_not_stepped() {
        let mut cam = CameraLayerState::default();
        for i in 0..200u32 {
            let intensity = 0.1 + ((i % 5) as f32) * 0.1;
            assert!(cam.add_trauma("mod_a", intensity, 1.0, 0.1));
        }
        assert_eq!(
            cam.trauma.len(),
            MAX_TRAUMA_ENTRIES,
            "trauma queue must stay capped at MAX_TRAUMA_ENTRIES while not stepping"
        );
        // Stronger impulse replaces a weaker entry without growing past the cap.
        assert!(cam.add_trauma("mod_b", 1.0, 1.0, 0.2));
        assert_eq!(cam.trauma.len(), MAX_TRAUMA_ENTRIES);
        assert!(
            cam.trauma.iter().any(|t| t.owner == "mod_b" && (t.trauma - 1.0).abs() < 1e-6),
            "stronger trauma impulse must replace a weaker entry when full"
        );
    }

    #[test]
    fn release_grab_before_handles_released_applies_throw_impulse() {
        use fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use fnv_codemod::owned_handles::{HandleKind, HandleToken, OwnedResource};
        use fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand, Phase2bHost};
        use fnv_codemod::ScopeEvent;

        let mut phys = PhysState::default();
        let prop_ref = 0x0007_7777u32;
        let pose = fnv_phys::RefPose {
            form_id: prop_ref,
            position: [0.0, 0.0, 200.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };
        let shape = fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Dynamic,
            layer: 4,
            mass: 5.0,
            friction: 0.5,
            restitution: 0.1,
            shape: fnv_collide::Shape::Box {
                half_extents: [10.0, 10.0, 10.0],
            }
            .into(),
            shell: 0.0,
            material: Some(7),
            wind: false,
        };
        phys.world.add_ref(&pose, &[shape]);

        let mut app = App::new();
        app.init_resource::<Phase2bBridge>()
            .init_resource::<Phase2bPlayRuntime>()
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ControlConsumeState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<TimeScaleLayerState>()
            .init_resource::<Phase2bEventQueue>()
            .insert_resource(phys)
            .add_systems(Update, drive_phase2b_play);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "grab_mod",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let tok = HandleToken::new(42).unwrap();

        app.world()
            .resource::<Phase2bBridge>()
            .apply_action(Phase2bAction::Command(Phase2bCommand::GrabRef {
                owner: owner.clone(),
                token: tok,
                target: prop_ref,
                hold_point: [0.0, 0.0, 200.0],
                stiffness: 12.0,
                damping: 10.0,
            }));
        app.update();
        assert_eq!(app.world().resource::<Phase2bPlayRuntime>().grabs.len(), 1);

        // Drain ReleaseGrab followed immediately by HandlesReleased in the same tick.
        {
            let bridge = app.world().resource::<Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::ReleaseGrab {
                owner: owner.clone(),
                token: tok,
                throw_impulse: Some([0.0, 600.0, 150.0]),
            }));
            bridge.apply_action(Phase2bAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(tok, OwnedResource::new(HandleKind::Tether, 1))],
            }));
        }
        app.update();

        assert!(app.world().resource::<Phase2bPlayRuntime>().grabs.is_empty());
        let vel = app
            .world()
            .resource::<PhysState>()
            .world
            .ref_velocity(prop_ref)
            .expect("dynamic prop velocity");
        assert!(
            vel[1] > 500.0 && vel[2] > 100.0,
            "ReleaseGrab before HandlesReleased must apply throw_impulse, got {vel:?}"
        );
    }

    #[test]
    fn snapshot_dynamic_input_delivers_wasd_axes_even_when_move_intent_is_zeroed() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(PlayState::Playing)
            .init_resource::<DynamicInputRegistry>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .insert_resource(MoveIntent::default())
            .init_resource::<Bindings>()
            .init_resource::<ControlConsumeState>()
            .add_message::<WindowFocused>()
            .add_systems(Update, snapshot_dynamic_input);

        // Press Forward (W) and SlideRight (D) while `MoveIntent` stays zeroed
        // (as happens while seated in a vehicle or under an override camera).
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyW);
            keys.press(KeyCode::KeyD);
        }
        app.update();

        let reg = app.world().resource::<DynamicInputRegistry>();
        assert!(
            (reg.axis(InputAxis::MoveY) - 1.0).abs() < 1e-4,
            "expected move-y == 1.0 while holding W with zeroed MoveIntent, got {}",
            reg.axis(InputAxis::MoveY)
        );
        assert!(
            (reg.axis(InputAxis::MoveX) - 1.0).abs() < 1e-4,
            "expected move-x == 1.0 while holding D with zeroed MoveIntent, got {}",
            reg.axis(InputAxis::MoveX)
        );
    }

    #[test]
    fn camera_body_visibility_resolves_by_priority_weight_and_resets_on_clear_and_travel() {
        let mut cam = CameraLayerState::default();
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);

        // Weight 0 layer never hides the player body.
        assert!(cam.set_layer(
            "mod_a",
            "zero_w",
            CameraLayerSpec {
                priority: 100,
                weight: 0.0,
                body_visibility: BodyVisibility::HideAll,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);

        assert!(cam.set_layer(
            "mod_a",
            "cutscene_third",
            CameraLayerSpec {
                priority: 10,
                weight: 1.0,
                body_visibility: BodyVisibility::HideThirdPerson,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        // Higher priority explicit layer overrides lower priority; `Inherit` leaves higher/lower explicit active.
        assert!(cam.set_layer(
            "mod_b",
            "shake_only",
            CameraLayerSpec {
                priority: 50,
                weight: 1.0,
                fov_offset_deg: Some(5.0),
                body_visibility: BodyVisibility::Inherit,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        assert!(cam.set_layer(
            "mod_b",
            "cinematic",
            CameraLayerSpec {
                priority: 20,
                weight: 1.0,
                body_visibility: BodyVisibility::HideAll,
                ..default()
            },
        ));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideAll);

        assert!(cam.clear_layer("mod_b", "cinematic"));
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::HideThirdPerson);

        cam.clear_body_visibility_overrides();
        assert_eq!(cam.resolved_body_visibility(), BodyVisibility::Inherit);
        assert!(
            cam.pose_layers.is_empty(),
            "body-only pose layers must be removed cleanly on travel/exit clear"
        );
    }

    #[test]
    fn ray_filter_sight_matches_single_raycast_and_skips_actor_zone() {
        let expected_filter = fnv_phys::world::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        };
        assert_eq!(
            phys_filter_for_ray_filter(RayFilter::Sight),
            expected_filter,
            "RayFilter::Sight must stay pinned to object_ignores().union(actor_volumes()) (#8071)"
        );

        let slab = |layer: u8| fnv_collide::CollisionObject {
            node: None,
            node_block: 0,
            node_transform: fnv_collide::Iso::IDENTITY,
            body_transform: fnv_collide::Iso::IDENTITY,
            motion: fnv_collide::Motion::Static,
            layer,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: fnv_collide::Shape::Box {
                half_extents: [10.0, 200.0, 100.0],
            }
            .into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        let at = |form_id: u32, x: f32| fnv_phys::RefPose {
            form_id,
            position: [x, 0.0, 100.0],
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        };

        let mut phys = PhysState::default();
        // Actor Zone slab at x = 110 in front of a Static wall at x = 310, plus an actor volume at x = 200.
        phys.world
            .add_ref(&at(1, 110.0), &[slab(fnv_phys::layers::ACTOR_ZONE)]);
        phys.world
            .add_ref(&at(2, 310.0), &[slab(fnv_phys::layers::STATIC)]);
        phys.world.set_actor_volume(
            3,
            fnv_phys::HitVolume {
                feet: [200.0, 0.0, 0.0],
                radius: 20.0,
                height: 150.0,
                dead: false,
            },
        );
        phys.world.update_queries();

        let from = [0.0, 0.0, 100.0];
        let to = [500.0, 0.0, 100.0];
        let expected_hit = phys
            .ray(from, [1.0, 0.0, 0.0], 500.0, expected_filter)
            .expect("expected static wall behind Actor Zone");

        let phys_cell = std::cell::RefCell::new(&mut phys);
        let queries = ScriptTickPhase2bQueries::new(&phys_cell, &[], 0, None);
        let single_hit = queries
            .raycast(from, to)
            .expect("single-ray raycast should pass Actor Zone and hit Static wall");
        let batch_hits = queries.raycast_batch(&[RaySegment { from, to }], RayFilter::Sight);
        let batch_hit = batch_hits[0]
            .as_ref()
            .expect("RayFilter::Sight should pass Actor Zone and hit Static wall");

        assert_eq!(single_hit.hit_ref, Some(2));
        assert_eq!(batch_hit.hit_ref, single_hit.hit_ref);
        assert_eq!(batch_hit.distance, single_hit.distance);
        assert!((single_hit.distance - expected_hit.distance).abs() < 1e-4);
    }

    #[test]
    fn pad_bind_names_cover_triggers_dpad_stick_clicks_and_menu_buttons() {
        use GamepadButton as B;
        let pad = |name: &str| parse_dynamic_bind(name).and_then(|b| b.pad);
        for (names, button) in [
            (&["PadLB", "PadL1"][..], B::LeftTrigger),
            (&["PadRB", "PadR1"][..], B::RightTrigger),
            (&["PadLT", "PadL2", "pad-left-trigger-2"][..], B::LeftTrigger2),
            (&["PadRT", "PadR2"][..], B::RightTrigger2),
            (&["PadDpadUp", "PadUp"][..], B::DPadUp),
            (&["PadDpadDown", "pad_down"][..], B::DPadDown),
            (&["PadDpadLeft", "PadLeft"][..], B::DPadLeft),
            (&["PadDpadRight", "PadRight"][..], B::DPadRight),
            (&["PadL3", "PadLeftThumb", "PadLS"][..], B::LeftThumb),
            (&["PadR3", "PadRightThumb", "PadRS"][..], B::RightThumb),
            (&["PadStart", "PadMenu"][..], B::Start),
            (&["PadBack", "PadSelect", "PadView"][..], B::Select),
        ] {
            for name in names {
                assert_eq!(pad(name), Some(PadInput::Button(button)), "{name}");
            }
        }
        assert_eq!(parse_dynamic_bind("PadDpadSideways"), None);
    }

    #[test]
    fn raw_stick_readings_are_whole_readings_in_order_and_carry_over_frames() {
        use bevy::input::gamepad::RawGamepadAxisChangedEvent;
        let pad = Entity::from_raw_u32(7).unwrap();
        let axis = |a, v| RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, a, v));
        let mut state = RawStickState::default();
        // A flick out and back between two frames: every reading is kept.
        let frame = [
            axis(GamepadAxis::RightStickY, -0.9),
            axis(GamepadAxis::RightStickY, -1.0),
            axis(GamepadAxis::RightStickX, 0.2),
            axis(GamepadAxis::RightStickY, 0.0),
            axis(GamepadAxis::LeftStickX, 2.0),
            axis(GamepadAxis::LeftZ, 0.5),
        ];
        let [left, right] = state.read(frame.iter());
        assert_eq!(right, vec![[0.0, -0.9], [0.0, -1.0], [0.2, -1.0], [0.2, 0.0]]);
        assert_eq!(left, vec![[1.0, 0.0]], "clamped to -1..1; other axes ignored");
        // The next frame starts from where the last left each stick.
        let [left, right] = state.read([axis(GamepadAxis::LeftStickY, 0.5)].iter());
        assert_eq!(left, vec![[1.0, 0.5]]);
        assert!(right.is_empty(), "a stick that did not move gives no readings");
        // A long frame keeps only the newest readings.
        let many: Vec<_> = (0..40).map(|i| axis(GamepadAxis::LeftStickX, i as f32 / 100.0)).collect();
        let [left, _] = state.read(many.iter());
        assert_eq!(left.len(), fnv_codemod::phase2b::MAX_STICK_SAMPLES);
        assert_eq!(left.last(), Some(&[0.39, 0.5]));
        assert_eq!(left[0], [0.08, 0.5]);
    }

    #[test]
    fn the_pad_snapshot_is_empty_unless_mod_input_is_allowed_and_focused() {
        let pad = PadSnapshot {
            active: true,
            axes: [0.1, 0.2, 0.3, 0.4, 0.5, 1.0],
            left_samples: vec![[0.1, 0.2]],
            right_samples: vec![[0.3, 0.4]],
        };
        let mut reg = DynamicInputRegistry::new();
        reg.set_pad_snapshot(true, pad.clone());
        assert_eq!(reg.pad(), &pad);
        reg.set_pad_snapshot(false, pad.clone());
        assert_eq!(reg.pad(), &PadSnapshot::default(), "a menu or suppressed input");
        reg.set_window_focused(false);
        reg.set_pad_snapshot(true, pad.clone());
        assert_eq!(reg.pad(), &PadSnapshot::default(), "an unfocused window");

        let bridge = Phase2bBridge::default();
        reg.set_window_focused(true);
        reg.set_pad_snapshot(true, pad.clone());
        bridge.publish_input_snapshot(reg.snapshot_action_states(), reg.axes(), reg.pad().clone());
        assert_eq!(bridge.pad_snapshot(), pad, "the host reads what the frame published");
    }

    #[test]
    fn putting_the_weapon_away_holsters_and_drops_the_aim_once_out() {
        let mut c = crate::control::PlayerControl { weapon_out: true, aiming: true, trigger: true, ready_held: Some(0.2), ..Default::default() };
        put_weapon_away(&mut c);
        assert!(!c.weapon_out && !c.aiming && !c.trigger && c.ready_held.is_none());
        // Away already: nothing changes (no held aim or trigger dropped).
        let mut c = crate::control::PlayerControl { aiming: true, ..Default::default() };
        put_weapon_away(&mut c);
        assert!(c.aiming);
    }

    #[test]
    fn a_held_facing_turns_the_player_once_and_lapses_unless_renewed() {
        let mut app = App::new();
        app.insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 100.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<HeldFacing>()
            .add_systems(Update, apply_held_facing);
        app.world_mut().resource_mut::<HeldFacing>().yaw = Some(1.25 + std::f32::consts::TAU);
        app.update();
        let heading = app.world().resource::<Player>().heading;
        assert!((heading - 1.25).abs() < 1e-5, "{heading}");
        assert_eq!(app.world().resource::<HeldFacing>().yaw, None, "taken: a mod renews it every frame");
        // Not renewed: the look input owns the heading again.
        app.world_mut().resource_mut::<Player>().heading = 0.5;
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 0.5);
        // A non-finite heading never reaches the player.
        app.world_mut().resource_mut::<HeldFacing>().yaw = Some(f32::NAN);
        app.update();
        assert_eq!(app.world().resource::<Player>().heading, 0.5);
    }

    #[test]
    fn a_mods_release_facing_drops_only_its_own_hold() {
        let owner = |id: &str| OwnerScope::new(fnv_codemod::modifiers::SessionEpoch(1), id, fnv_codemod::modifiers::InstanceGeneration(1), fnv_codemod::modifiers::TierKind::Gameplay);
        let (a, b) = (owner("mod.a"), owner("mod.b"));
        let mut held = HeldFacing::default();
        held.command(&a, Some(1.0));
        // Another mod's release leaves mod A's hold.
        held.command(&b, None);
        assert_eq!(held.yaw, Some(1.0));
        // Its own release lets go.
        held.command(&a, None);
        assert_eq!(held, HeldFacing::default());
        // The latest hold wins, and then belongs to its mod: A's release no longer drops it.
        held.command(&a, Some(1.0));
        held.command(&b, Some(2.0));
        held.command(&a, None);
        assert_eq!(held.yaw, Some(2.0));
        // A non-finite heading changes nothing.
        held.command(&a, Some(f32::NAN));
        assert_eq!((held.yaw, held.owner.as_deref()), (Some(2.0), Some("mod.b")));
        held.command(&b, None);
        assert_eq!(held.yaw, None);
    }
}
