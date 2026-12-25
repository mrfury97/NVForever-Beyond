//! What `nvse_itr1` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::collections::HashMap;
use fnv_ui::TileId;
use std::collections::VecDeque;

/// What lasts across a load: the plugin keeps it "in static memory" until the game is
/// restarted [documented: SetFallDamageMult, SetNoWeaponSearch, SetPreventWeaponSwitch].
#[derive(Debug, Clone, Default)]
pub struct ItrKept {
    /// SetFallDamageMult's global multiplier (`None`: 1) and per-actor overrides.
    pub fall_global: Option<f64>,
    pub fall_actors: BTreeMap<FormId, f64>,
    pub no_weapon_search: BTreeSet<FormId>,
    pub prevent_weapon_switch: BTreeSet<FormId>,
}

#[derive(Debug, Clone, Default)]
pub struct KeyGesture {
    pub pressed_at: f64,
    pub down: bool,
    pub tap_pending: bool,
    pub next_hold_at: f64,
}

#[derive(Debug, Clone, Default)]
pub struct KeyGestures {
    pub now: f64,
    pub keys: BTreeMap<u16, KeyGesture>,
}

/// The dialogue camera's settings (SetDialogueCamera…). Read by the engine's dialogue
/// camera when it has one (ext-itr.md §3, follow-up).
#[derive(Debug, Clone, PartialEq)]
pub struct DialogueCamera {
    /// `None`: never set, the INI's `bDialogueCamera` [documented: SetDialogueCameraEnabled];
    /// NVForever reads no ITR INI, so off [decision].
    pub enabled: Option<bool>,
    /// 0 cycle, 1 fixed, 2 random, 3 manual [documented: SetDialogueCameraMode].
    pub mode: u8,
    pub fixed_angle: u8,
    /// The angle SetDialogueCameraAngle switched to, for the engine to take.
    pub angle: Option<u8>,
    /// Angles 0-11 allowed in the cycle and random choice [documented:
    /// SetDialogueCameraAngleEnabled]; all at the start [hypothesis].
    pub allowed: [bool; 12],
    /// Dolly speed (units a second), the most it moves, once a conversation.
    pub dolly: (f64, f64, bool),
    /// Shake amplitude; 3 by default [documented: SetDialogueCameraShake, "-1 to restore
    /// the default amplitude (3.0)"].
    pub shake: f64,
}

/// A watched tile trait (WatchTileValue): its id, the trait's path and the value last seen.
#[derive(Debug, Clone)]
pub struct TileWatch {
    pub id: u32,
    pub path: String,
    /// `None` while the trait is not there (its menu still is) [observed: itr probes].
    pub last: Option<TileValue>,
}

/// A trait's value as a watch compares it: a number, or text.
#[derive(Debug, Clone, PartialEq)]
pub enum TileValue {
    Num(f64),
    Str(String),
}

/// What the radio plays now, as far as the game knows: a station's line
/// (`Game::radio_line_begins`), or what the engine reports (`Game::set_radio_playing`).
#[derive(Debug, Clone, PartialEq)]
pub struct RadioPlaying {
    /// The song's sound form or the line's topic info.
    pub track: Option<FormId>,
    /// The file the engine plays ("" when not told).
    pub file: String,
    pub station: Option<FormId>,
}

/// ITR's session state (cleared by a load: a new game state).
#[derive(Debug, Clone, Default)]
pub struct ItrState {
    pub kept: ItrKept,
    /// Weapon slot callbacks suppress nested delivery.
    pub dispatching_weapon_event: bool,
    /// DisableCrouching's actors.
    pub no_crouch: BTreeSet<FormId>,
    /// ForceCrouch's crouch (true) or stand (false), over DisableCrouching.
    pub crouch: BTreeMap<FormId, bool>,
    /// SetOnContactWatch's references.
    pub contact_watch: BTreeSet<FormId>,
    pub active_contacts: BTreeSet<crate::itr_contacts::Contact>,
    /// SetAlertNS's alerts: the game time it ends, `None` for no timer.
    pub alerts: BTreeMap<FormId, Option<f64>>,
    /// SetAimZoomFirstPersonOnly; `None` never set (the INI's value: off, NVForever reads
    /// no ITR INI [decision]).
    pub aim_zoom_first_person_only: Option<bool>,
    /// SetCameraAngle's override: X, Y, Z in degrees.
    pub camera_angle: Option<[f64; 3]>,
    pub dialogue_camera: DialogueCamera,
    /// DisableKeyEx's mask groups by key: a key stays disabled while one is left.
    pub key_masks: BTreeMap<u16, BTreeSet<i64>>,
    pub key_gestures: KeyGestures,
    /// SetEyeMesh's meshes by eyes form: left, right.
    pub eye_meshes: HashMap<FormId, (String, String)>,
    /// Last audible track sent to ITR listeners, independent of broadcast scripts.
    pub radio_track_event: Option<(FormId, FormId, String, bool)>,
    /// The injected radio queue (paths under Data\Sound\), at most 8, and its loop switch.
    pub radio_queue: VecDeque<String>,
    pub radio_loop: bool,
    /// PlayRadioFile's file, for the engine to start; ChangeRadioTrack's skips.
    pub radio_play_now: Option<String>,
    pub radio_skips: u32,
    pub radio_playing: Option<RadioPlaying>,
    pub casino_bans: Vec<FormId>,
    pub tile_watches: Vec<TileWatch>,
    pub next_watch: u32,
    /// SetUIAlphaMap's textures (as the script names them) and SetUITexOffset's offsets
    /// (wrapped into 0-1), by tile, for the engine's tile renderer (`nvf-play`'s
    /// `tiles::texmod`). Kept by the tile's id, not its path, so they follow the tile: one
    /// unloaded, or replaced by another of the same path, drops them
    /// ([`Game::itr_drop_gone_tile_textures`]) [design: #1833].
    pub alpha_maps: BTreeMap<TileId, String>,
    pub tex_offsets: BTreeMap<TileId, (f64, f64)>,
    /// Monotonic counter bumped when `alpha_maps` or `tex_offsets` changes so the tile
    /// HUD cache can stay active even when mods attach texture transforms [design].
    pub tile_tex_gen: u64,
    /// SetWeaponEmissiveColor's red, green, blue and multiplier while it holds.
    pub emissive: Option<[f64; 4]>,
    /// The corner messages queued since the last frame for `ITR:OnCornerMessage`'s
    /// handlers: (text, icon path, seconds); filled only while one listens
    /// (`Game::notify_corner_message`, `Game::corner_handlers_run`).
    pub corner_pending: Vec<(String, String, f64)>,
}

impl Game<'_> {
    /// The fall damage multiplier of an actor: its override, else the global one, 1 when
    /// neither was set [documented: GetFallDamageMult]. The engine's falls apply it.
    pub fn fall_damage_mult(&self, actor: FormId) -> f64 {
        let k = &self.other.itr.kept;
        k.fall_actors.get(&actor).copied().or(k.fall_global).unwrap_or(1.0)
    }

    /// Whether SetNoWeaponSearch switched off `actor`'s search for items in combat: it
    /// fetches no weapon or ammunition (`fnv_ai::rearm`) and uses no stimpak
    /// (`npc_stimpaks`) [documented: SetNoWeaponSearch, as #7379 reads the page;
    /// docs/spec-notes/ext-itr.md §2].
    pub fn no_weapon_search(&self, actor: FormId) -> bool {
        self.other.itr.kept.no_weapon_search.contains(&actor)
    }

    /// Whether SetPreventWeaponSwitch stopped the combat AI's own weapon choices for
    /// `actor`: no swap by combat style, by distance or into an empty hand, no body-weapon
    /// switch; EquipItem still works [documented: SetPreventWeaponSwitch, as #7379 reads
    /// the page; docs/spec-notes/ext-itr.md §2].
    pub fn prevent_weapon_switch(&self, actor: FormId) -> bool {
        self.other.itr.kept.prevent_weapon_switch.contains(&actor)
    }

    /// Crouching as ITR rules it: `Some(true/false)` ForceCrouch's word, `Some(false)`
    /// DisableCrouching, `None` the game's own rule ([`Game::sneaks`]).
    pub fn itr_crouch(&self, actor: FormId) -> Option<bool> {
        let s = &self.other.itr;
        s.crouch.get(&actor).copied().or_else(|| s.no_crouch.contains(&actor).then_some(false))
    }

    /// Whether SetAlertNS holds the actor alert.
    pub fn itr_alert(&self, actor: FormId) -> bool {
        self.other.itr.alerts.contains_key(&actor)
    }

    /// A station's line starts or ends (`crate::radio`): what GetPlayingRadioTrack reads
    /// while the engine has said nothing else.
    pub fn itr_radio_line(&mut self, station: FormId, info: FormId, begins: bool) {
        let s = &mut self.other.itr;
        if begins {
            s.radio_playing = Some(RadioPlaying { track: Some(info), file: String::new(), station: Some(station) });
        } else if s.radio_playing.as_ref().is_some_and(|p| p.track == Some(info)) {
            s.radio_playing = None;
        }
    }
}

impl Default for DialogueCamera {
    fn default() -> Self {
        DialogueCamera { enabled: None, mode: 0, fixed_angle: 0, angle: None, allowed: [true; 12], dolly: (0.0, 0.0, true), shake: 3.0 }
    }
}

impl From<&fnv_ui::Value> for TileValue {
    fn from(v: &fnv_ui::Value) -> TileValue {
        match v {
            fnv_ui::Value::Num(x) => TileValue::Num(*x),
            other => TileValue::Str(other.text()),
        }
    }
}

impl ItrState {
    pub fn tile_tex_revision(&self) -> u64 {
        self.tile_tex_gen
    }
}
