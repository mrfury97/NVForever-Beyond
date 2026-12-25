//! The game's controls and their default keys and mouse buttons (docs/design/
//! player-body.md §1.2). Every control of the game's `[Controls]` INI section is here,
//! bound as the game binds it by default; systems ask for a control
//! ([`ControlInput::pressed`]) instead of a key.
//!
//! The defaults are the owner's `FalloutPrefs.ini` `[Controls]` values [observed
//! 2026-10-09; hypothesis: they are the game's defaults, nothing in them is rebound].
//! Each value is four bytes `00 KK MM JJ` [observed: the layout fits every line]:
//! a DirectInput keyboard scan code `KK` [documented: Microsoft DirectInput `DIK_*`
//! keyboard constants], a mouse button `MM` (0 left, 1 right, 2 middle; `FF` none —
//! `Use` = 0 attacks, `Block` = 1 aims, by their names) and a controller button `JJ`
//! (`crate::pad::game_pad`). NVForever never reads the game's INIs at run time
//! (docs/design/install-layout.md); the values are built in.
//!
//! **The player's own keys** are kept in `[Controls]` of the home's `NVForever.ini`
//! (beside `[Settings]`, `crate::settings::SettingsFile`), one line per control by its
//! game INI name, the key and mouse button by name: `Forward=W`, `Block=Left Alt, Right
//! Mouse`, `Use=Left Mouse`, `Auto Move=None` ([`KEY_NAMES`], [`MOUSE_NAMES`]), and
//! `Always Run By Default`, `Invert Y` (1/0), `Mouse Sensitivity`, `Mouse Vertical
//! Sensitivity` (#2201) and `Aim Sensitivity` (the look while aiming, owner 2026-11-15;
//! both read as 1 when missing). Each start reads
//! them ([`apply_stored`], `PostStartup`); a line missing from an INI that exists is
//! written with the control's key then, so the file always lists every control to edit.
//! A value that does not parse is skipped with a warning (the default stays). The pause
//! menu's Controls page (`crate::pause`) rebinds a control ([`rebind`]): the new key or
//! button is taken from any other control that had it, which gets the old one instead
//! (a swap, so no control is left without its input by accident), and the section is
//! written again. Esc and the console's key (`` ` ``) cannot be bound [design: they
//! open the pause menu and the console].
//!
//! **Sprint** (NVForever's own, NVF Features › Advanced Movement; `crate::stance`) has no key
//! until the player binds one, and acts only while its switch is on: off, its Controls row is
//! greyed and cannot be rebound. Run keeps Left Shift whatever Sprint's state; a Sprint key
//! the player sets is handled as any other binding (a swap with the control that had it)
//! [design, #3000: the maintainer's decision on #3002].
//!
//! **Vanity Camera** (NVForever's own, Gameplay › Camera › Vanity camera on a key;
//! `crate::vanity`) acts on a double tap of its key, Z by default: the game's Grab key, which
//! it shares [design, #6536: the owner's choice of key]. Its key is Grab's until the player
//! binds it elsewhere: rebinding Grab takes it along while they share one; binding it
//! elsewhere leaves the key to Grab, and the control that had the new key is left with none
//! (a shared key is no key to hand on, as the controller's split holds' built-in place); the
//! two never swap with each other, and an INI from before it gives it Grab's key. While it
//! works (its switch on, playing in third person) [`KeyTaps`] reads its key: a second press
//! within [`crate::control::DOUBLE_TAP`] of the first is the double tap, and Grab on the same
//! key acts on a hold of it from then on; a single tap does neither. Otherwise Grab acts at
//! once as before. Off, its row is greyed and cannot be rebound, as Sprint's.
//!
//! **The controller** (`crate::pad`, docs/design/controller.md): `Input Device` in
//! `[Controls]` (`Keyboard and Mouse` or `Controller`, [`InputDevice`]) says which works
//! the controls; the controller's buttons are kept in `[Controller]`, one line per
//! control by the same names (`Activate=A`, `Forward=Left Stick Up`, `Hotkey5=None`),
//! with `Look Speed Horizontal`, `Look Speed Vertical`, the stick's own `Stick Sensitivity`,
//! `Stick Vertical Sensitivity` and `Aim Sensitivity`, and `Rumble` (1/0, the pad
//! shakes, `crate::rumble`; the game's `bGamePadRumble=1` [observed 2026-10-16, the
//! owner's `FalloutPrefs.ini`]). Their defaults are the game's
//! (the `JJ` bytes and its `fXenonHorizLookSpeed`, `fXenonVertLookSpeed`); the D-pad,
//! which the game's values leave free, takes Hotkeys 1 to 4 [design: the console
//! version's quick keys are on the D-pad, documented in its published control lists].
//! A control rebound on the Controls tab with Controller chosen takes a controller
//! button, swapping as keys do; Start cannot be bound (the pause menu).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use crate::pad::binding::PadBinding;
use crate::pad::resolver::VirtualButton;
use crate::pad::PadInput;
use fnv_install::{guard_write, ini_get, ini_set};
use std::path::Path;

/// The game's controls, in the INI's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Forward,
    Back,
    SlideLeft,
    SlideRight,
    /// Attack.
    Use,
    Activate,
    /// Aim down the sights (guns) or block (melee and fists).
    Block,
    /// Draw the weapon, reload it, or (held) holster it.
    ReadyItem,
    CrouchSneak,
    /// Walk while Always Run is on (run while it is off).
    Run,
    AlwaysRun,
    AutoMove,
    Jump,
    /// First / third person; held with the mouse moving, circle the camera.
    TogglePov,
    /// The Pip-Boy.
    MenuMode,
    /// Wait.
    Rest,
    Vats,
    Hotkey1,
    /// The INI names the second hotkey `Ammo Swap`.
    AmmoSwap,
    Hotkey3,
    Hotkey4,
    Hotkey5,
    Hotkey6,
    Hotkey7,
    Hotkey8,
    QuickSave,
    QuickLoad,
    Grab,
    /// Lower or raise the drawn weapon by hand (NVForever's own; not in the game's INI).
    LowerWeapon,
    /// Raise the Pip-Boy for a glance while walking on (NVForever's own;
    /// `crate::pipboy::glance`).
    PipBoyGlance,
    /// Run faster for AP while held (NVForever's own; acts only with NVF Features ›
    /// Advanced Movement › Sprint on, `crate::stance`).
    Sprint,
    /// Open or close photo mode (NVForever's own; not in the game's INI, `crate::photo_mode`).
    PhotoMode,
    /// The Pip-Boy glance's previous and next tab (NVForever's own; they act only while the
    /// glance is up and are Q and E there, [`Control::in_glance`]).
    GlancePagePrev,
    GlancePageNext,
    /// Start or end the vanity camera on a double tap of its key (NVForever's own; acts only
    /// with Gameplay › Camera › Vanity camera on a key on, `crate::vanity`; [`KeyTaps`]).
    VanityCamera,
    // The Tweaks tab's keys (`crate::tweaks`, docs/design/tweaks.md): none bound unless
    // the player binds them.
    /// Holster the weapon at once (Stewie's Tweaks iHolsterWeaponKey).
    HolsterWeapon,
    /// The Pip-Boy light on or off (iTogglePipboyLightKey).
    ToggleLight,
    /// The crosshair shown or hidden (iToggleCrosshairKey).
    ToggleCrosshair,
    /// The sneak label shown or hidden (iToggleSneakIndicatorKey).
    ToggleSneakLabel,
    /// Every menu and the HUD hidden or shown, as ToggleMenus (iToggleMenusKey).
    ToggleMenus,
    /// Back to the main menu at once (iExitToMainMenuKey).
    ExitToMainMenu,
    /// Quit at once (iExitGameKey).
    ExitGame,
    /// No collision while held (iDisableCollisionKey).
    NoCollision,
    /// The Pip-Boy opened on a page (iPipboyStatsKey, iPipboyItemsKey, iPipboyDataKey).
    PipBoyStats,
    PipBoyItems,
    PipBoyData,
    /// The Pip-Boy opened on a DATA tab (iOpenLocalMapKey, iOpenMapKey, iOpenQuestsKey,
    /// iOpenRadioKey).
    OpenLocalMap,
    OpenWorldMap,
    OpenQuests,
    OpenRadio,
    /// True iron sights on or off (iToggleTrueIronSightsKey).
    ToggleIronSights,
    /// The weapon in hand dropped (iDropEquippedWeaponKey).
    DropWeapon,
    /// The Radio volume a tenth up or down (iRadioVolumeUpKey, iRadioVolumeDownKey).
    RadioVolumeUp,
    RadioVolumeDown,
    /// The weapon equipped before the one now (iEquipLastWeaponKey).
    LastWeapon,
    /// Smoothed looking on or off (iToggleSmoothCameraKey).
    SmoothCamera,
    /// Activate again and again while held (iRepeatActivateKey).
    RepeatActivate,
    /// The iron sights on the weapon's second sighting node or back (iToggleSightingNodeHotkey).
    ToggleSightingNode,
    /// The custom map marker where the player stands (iPlaceMapMarkerAtPlayerPosKey).
    PlaceMarkerHere,
    /// Hide the chosen parts of the HUD or show them again (iHideHUDKey).
    HideHud,
    /// End the Pip-Boy radio's song or talk now (iSkipRadioSongKey).
    SkipRadioSong,
    // The controller's split holds (docs/design/controller.md §2a, [`SPLITS`]): built into
    // their original control until the player binds them elsewhere; controller only.
    /// Circle the camera round the player while held (built into Toggle POV's hold).
    OrbitCamera,
    /// Open the weapon wheel while held (built into a hotkey's hold).
    WeaponWheel,
    /// Pick up and carry what is under the crosshair while held (built into Activate's hold).
    ActivateGrab,
    /// Co-op: mark the point under the crosshair for every player (`crate::world_marks`),
    /// NVForever's own, unbound until the player binds it [design].
    Ping,
    /// Open the emote wheel (`crate::emotes`), NVForever's own, unbound until the player
    /// binds it [design].
    Emote,
    /// Co-op voice chat: talk while held, in Push to Talk mode (`crate::coop_voice`), NVForever's
    /// own, bound to B by default: V, the natural key, is the original's VATS key and a binding
    /// never shares its key, and B is free in the original's key layout [design].
    VoicePushToTalk,
    /// Co-op: open the chat line (`crate::coop_chat`), NVForever's own; Y until the player
    /// rebinds it [design: free in the game's own default keys].
    Chat,
    /// Toggle the active visual preset on/off (A/B comparison against Default;
    /// `nvforever::tone_presets`), unbound until the player binds it [design].
    ToggleVisualPreset,
    /// Open and close the visual preset editor (`nvforever::preset_editor`), unbound until
    /// the player binds it [design].
    VisualPresetEditor,
    /// Open and close the console (the original's ` key; Stewie's Tweaks iConsoleKey), a
    /// binding like any other [design: owner 2026-11-16: "make the console hotkey and
    /// screenshot hotkey a normal rebindable key"].
    Console,
    /// Save a picture of the screen (NVForever's F12; Stewie's Tweaks iScreenshotKey).
    Screenshot,
    // The co-op invitation's own controls ([`MODE_CONTROLS`], [`mode_group`]): read only while
    // a question is up, unbound until the player binds them [design]. Everything else a pool,
    // darts or fillet screen reads is an existing control ([`Control::GameConfirm`] and the
    // others below).
    /// A co-op question's yes: an invitation, shared progress, the story wait's teleport,
    /// a match lobby's invitation.
    Accept,
    /// A co-op question's no.
    Decline,
}

/// `[Controls]` of the owner's `FalloutPrefs.ini`: (control, INI name, value)
/// [observed 2026-10-09], then NVForever's own controls (after [`GAME_INI_CONTROLS`],
/// coded the same way): Lower Weapon on H [design: the owner 2026-10-27, moved off Ready
/// Item tapped twice so a reload is not held back waiting for a second tap]; Pip-Boy
/// Glance unbound until the player binds it, so a single player game keeps the original's
/// keys [design]; Sprint unbound,
/// with no controller button either, until the player binds it [design, #3000: the
/// maintainer's decision on #3002]; Photo Mode unbound, no key and no controller button,
/// until the player binds it under Controls, Actions (the pause menu's Photo Mode entry
/// opens it meanwhile) [design, #3634: the maintainer's decision]; Vanity Camera on Z, Grab's
/// key, with no controller button (module notes) [design, #6536: the owner's choice of key];
/// co-op Chat on Y, free in the original's key layout, rebindable [design, #8124].
pub const GAME_CONTROLS: [(Control, &str, u32); 74] = [

    (Control::Forward, "Forward", 0x0011FF13),
    (Control::Back, "Back", 0x001FFF14),
    (Control::SlideLeft, "Slide Left", 0x001EFF17),
    (Control::SlideRight, "Slide Right", 0x0020FF16),
    (Control::Use, "Use", 0x00FF0011),
    (Control::Activate, "Activate", 0x0012FF0A),
    (Control::Block, "Block", 0x00380110),
    (Control::ReadyItem, "Ready Item", 0x0013FF0C),
    (Control::CrouchSneak, "Crouch/Sneak", 0x001DFF08),
    (Control::Run, "Run", 0x002AFFFF),
    (Control::AlwaysRun, "Always Run", 0x003AFFFF),
    (Control::AutoMove, "Auto Move", 0x0010FFFF),
    (Control::Jump, "Jump", 0x0039FF0D),
    (Control::TogglePov, "Toggle POV", 0x0021020F),
    (Control::MenuMode, "Menu Mode", 0x000FFF0B),
    (Control::Rest, "Rest", 0x0014FF07),
    (Control::Vats, "Vats", 0x002FFF0E),
    (Control::Hotkey1, "Hotkey1", 0x0002FFFF),
    (Control::AmmoSwap, "Ammo Swap", 0x0003FF01),
    (Control::Hotkey3, "Hotkey3", 0x0004FFFF),
    (Control::Hotkey4, "Hotkey4", 0x0005FFFF),
    (Control::Hotkey5, "Hotkey5", 0x0006FFFF),
    (Control::Hotkey6, "Hotkey6", 0x0007FFFF),
    (Control::Hotkey7, "Hotkey7", 0x0008FFFF),
    (Control::Hotkey8, "Hotkey8", 0x0009FFFF),
    (Control::QuickSave, "QuickSave", 0x003FFFFF),
    (Control::QuickLoad, "QuickLoad", 0x0043FFFF),
    (Control::Grab, "Grab", 0x002CFF09),
    (Control::LowerWeapon, "Lower Weapon", 0x0023FFFF),
    (Control::PipBoyGlance, "Pip-Boy Glance", 0xFFFFFFFF),
    (Control::Sprint, "Sprint", 0xFFFFFFFF),
    (Control::PhotoMode, "Photo Mode", 0xFFFFFFFF),
    // Q and E, in the glance's input mode only (`Control::in_glance`).
    (Control::GlancePagePrev, "Glance Previous Page", 0x0010FFFF),
    (Control::GlancePageNext, "Glance Next Page", 0x0012FFFF),
    // Z, Grab's, read only as a double tap (module notes).
    (Control::VanityCamera, "Vanity Camera", 0x002CFFFF),
    (Control::HolsterWeapon, "Holster Weapon", 0xFFFFFFFF),
    (Control::ToggleLight, "Toggle Light", 0xFFFFFFFF),
    (Control::ToggleCrosshair, "Toggle Crosshair", 0xFFFFFFFF),
    (Control::ToggleSneakLabel, "Toggle Sneak Label", 0xFFFFFFFF),
    (Control::ToggleMenus, "Toggle Menus", 0xFFFFFFFF),
    (Control::ExitToMainMenu, "Exit to Main Menu", 0xFFFFFFFF),
    (Control::ExitGame, "Exit Game", 0xFFFFFFFF),
    (Control::NoCollision, "No Collision", 0xFFFFFFFF),
    (Control::PipBoyStats, "Pip-Boy Stats", 0xFFFFFFFF),
    (Control::PipBoyItems, "Pip-Boy Items", 0xFFFFFFFF),
    (Control::PipBoyData, "Pip-Boy Data", 0xFFFFFFFF),
    (Control::OpenLocalMap, "Local Map", 0xFFFFFFFF),
    (Control::OpenWorldMap, "World Map", 0xFFFFFFFF),
    (Control::OpenQuests, "Quests", 0xFFFFFFFF),
    (Control::OpenRadio, "Radio", 0xFFFFFFFF),
    (Control::ToggleIronSights, "Toggle Iron Sights", 0xFFFFFFFF),
    (Control::DropWeapon, "Drop Weapon", 0xFFFFFFFF),
    (Control::RadioVolumeUp, "Radio Volume Up", 0xFFFFFFFF),
    (Control::RadioVolumeDown, "Radio Volume Down", 0xFFFFFFFF),
    (Control::LastWeapon, "Last Weapon", 0xFFFFFFFF),
    (Control::SmoothCamera, "Smooth Camera", 0xFFFFFFFF),
    (Control::RepeatActivate, "Repeat Activate", 0xFFFFFFFF),
    (Control::ToggleSightingNode, "Toggle Sighting Node", 0xFFFFFFFF),
    (Control::PlaceMarkerHere, "Place Marker Here", 0xFFFFFFFF),
    (Control::HideHud, "Hide HUD", 0xFFFFFFFF),
    (Control::SkipRadioSong, "Skip Radio Song", 0xFFFFFFFF),
    // The controller's split holds ([`SPLITS`], [`PAD_ONLY`]): no key, never in [Controls].
    (Control::OrbitCamera, "Orbit Camera", 0xFFFFFFFF),
    (Control::WeaponWheel, "Weapon Wheel", 0xFFFFFFFF),
    (Control::ActivateGrab, "Activate Grab", 0xFFFFFFFF),
    (Control::Ping, "Ping", 0xFFFFFFFF),
    (Control::Emote, "Emote", 0xFFFFFFFF),
    (Control::VoicePushToTalk, "Voice: Push to Talk", 0x0030FFFF),
    (Control::Chat, "Chat", 0x0015FFFF),
    (Control::ToggleVisualPreset, "Toggle Visual Preset", 0xFFFFFFFF),
    (Control::VisualPresetEditor, "Visual Preset Editor", 0xFFFFFFFF),
    // Bound by default, as before they were bindings (the keys as the INI codes them).
    (Control::Console, "Console", 0x0029FFFF),
    (Control::Screenshot, "Screenshot", 0x0058FFFF),
    // The invitation's two controls ([`MODE_CONTROLS`]): unbound, no controller button, until
    // the player binds them (NVForever's own, as the Ping and Emote rows).
    (Control::Accept, "Accept", 0xFFFFFFFF),
    (Control::Decline, "Decline", 0xFFFFFFFF),
];

/// How many of [`GAME_CONTROLS`] at its end are a screen's own ([`mode_group`]).
pub const MODE_CONTROLS: usize = 2;

/// The screens with controls of their own: the co-op question only. A key or button is swapped
/// only between its two controls, and never warned of against the play controls: those are
/// held while the question is up [design].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeGroup {
    /// A co-op question (Accept, Decline).
    Ask,
}

/// The screen `c` is a control of, or `None` for a play control.
pub fn mode_group(c: Control) -> Option<ModeGroup> {
    matches!(c, Control::Accept | Control::Decline).then_some(ModeGroup::Ask)
}

/// What a pool, darts or fillet screen reads, by the existing control that works it
/// [design: the screens follow the player's own binds, keyboard and controller, and add no
/// control of theirs]: confirm the Activate, back the Menu control, the numbered choices the
/// hotkeys 1 to 5, the bet and the race's keys the slide and walk controls, the throw and
/// the shot the Use (fire) control, which also aims with the mouse or the right stick.
#[allow(non_upper_case_globals)]
impl Control {
    pub const GameConfirm: Control = Control::Activate;
    pub const GameLeave: Control = Control::MenuMode;
    pub const GameChoice1: Control = Control::Hotkey1;
    pub const GameChoice2: Control = Control::AmmoSwap;
    pub const GameChoice3: Control = Control::Hotkey3;
    pub const GameChoice4: Control = Control::Hotkey4;
    pub const GameChoice5: Control = Control::Hotkey5;
    pub const BetLess: Control = Control::SlideLeft;
    pub const BetMore: Control = Control::SlideRight;
    pub const Rematch: Control = Control::ReadyItem;
    pub const GameThrow: Control = Control::Use;
    pub const StakeMatch: Control = Control::Hotkey1;
    pub const StakeRaise: Control = Control::AmmoSwap;
    pub const StakeAccept: Control = Control::Activate;
    pub const StakeDecline: Control = Control::MenuMode;
    pub const RaceUp: Control = Control::Forward;
    pub const RaceLeft: Control = Control::SlideLeft;
    pub const RaceDown: Control = Control::Back;
    pub const RaceRight: Control = Control::SlideRight;
}

/// The controls the screens read, for their hints ([`mode_key`]).
pub const SCREEN_CONTROLS: [Control; 17] = [
    Control::Accept,
    Control::Decline,
    Control::Activate,
    Control::MenuMode,
    Control::Hotkey1,
    Control::AmmoSwap,
    Control::Hotkey3,
    Control::Hotkey4,
    Control::Hotkey5,
    Control::SlideLeft,
    Control::SlideRight,
    Control::ReadyItem,
    Control::Use,
    Control::Forward,
    Control::Back,
    Control::Jump,
    Control::Grab,
];

/// Where the Tweaks tab's keys start in [`GAME_CONTROLS`]: none is bound unless the
/// player binds it (`crate::tweaks`), but Push to Talk ([`Control::VoicePushToTalk`],
/// bound to B by default, left unbound when an INI without its line already uses B) and,
/// at the end, the console's and the screenshot's ([`BOUND_EXTRA_CONTROLS`]), bound by
/// default.
pub const TWEAK_CONTROLS: usize = 35;

/// The controls at the very end of [`GAME_CONTROLS`] that are bound by default as before
/// they were bindings: the console and the screenshot ([`Control::Console`],
/// [`Control::Screenshot`]). Push to Talk, also bound by default, sits before them and is
/// not counted here (it is new, with its own rule on load).
pub const BOUND_EXTRA_CONTROLS: usize = 2;

/// How many of [`GAME_CONTROLS`] are the game's own (the extender's control codes 0–27).
pub const GAME_INI_CONTROLS: usize = 28;

/// The rest of the owner's `[Controls]`: `bAlwaysRunByDefault=1`, `bInvertYValues=0`,
/// `fMouseSensitivity=0.0020` [observed 2026-10-09].
pub const ALWAYS_RUN_BY_DEFAULT: bool = true;
pub const INVERT_Y: bool = false;
/// Radians of view turn per mouse count [hypothesis: the unit of `fMouseSensitivity`].
pub const MOUSE_SENSITIVITY: f32 = 0.0020;
/// The owner's `fXenonHorizLookSpeed=1500`, `fXenonVertLookSpeed=1200` [observed
/// 2026-10-16, `[Controls]` of `FalloutPrefs.ini`]. Read as milliradians a second with
/// the right stick pushed fully [hypothesis: the unit is not known; 1.5 rad/s turns
/// about 86° a second].
pub const LOOK_SPEED_HORIZONTAL: f32 = 1500.0;
pub const LOOK_SPEED_VERTICAL: f32 = 1200.0;
/// The owner's `bGamePadRumble=1` [observed 2026-10-16, `[Controls]` of
/// `FalloutPrefs.ini`].
pub const RUMBLE: bool = true;

/// Which device works the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputDevice {
    #[default]
    KeyboardMouse,
    Controller,
}

impl InputDevice {
    pub fn name(self) -> &'static str {
        match self {
            InputDevice::KeyboardMouse => "Keyboard and Mouse",
            InputDevice::Controller => "Controller",
        }
    }

    pub fn parse(s: &str) -> Option<InputDevice> {
        [InputDevice::KeyboardMouse, InputDevice::Controller].into_iter().find(|d| d.name().eq_ignore_ascii_case(s.trim()))
    }

    pub fn other(self) -> InputDevice {
        match self {
            InputDevice::KeyboardMouse => InputDevice::Controller,
            InputDevice::Controller => InputDevice::KeyboardMouse,
        }
    }
}

/// The D-pad's controls where the game's values give none (module notes) [design].
pub const DPAD_HOTKEYS: [(Control, GamepadButton); 4] = [
    (Control::Hotkey1, GamepadButton::DPadUp),
    (Control::AmmoSwap, GamepadButton::DPadRight),
    (Control::Hotkey3, GamepadButton::DPadDown),
    (Control::Hotkey4, GamepadButton::DPadLeft),
];

/// The key of a DirectInput keyboard scan code [documented: Microsoft `DIK_*` values].
/// The controller's split holds [design: a built-in hold, such as holding the Pip-Boy
/// button for the light, becomes a control of its own that can be bound elsewhere; for the
/// controller only]: (the split control, its original
/// control's name, the original control). Until the player gives the split control a
/// controller binding of its own its binding is [`PadBinding::BuiltIn`]: the original
/// control's own hold, as before (holding Menu Mode switches the light, Ready Item
/// holsters, Activate grabs, Toggle POV circles the camera, a hotkey opens the wheel).
/// Once bound elsewhere the original control's hold is off with the controller
/// ([`Bindings::split_moved`]) and the split control acts on its own binding. The keyboard
/// keeps every built-in hold.
pub const SPLITS: [(Control, &str, Option<Control>); 5] = [
    (Control::ToggleLight, "Menu Mode", Some(Control::MenuMode)),
    (Control::HolsterWeapon, "Ready Item", Some(Control::ReadyItem)),
    (Control::ActivateGrab, "Activate", Some(Control::Activate)),
    (Control::OrbitCamera, "Toggle POV", Some(Control::TogglePov)),
    (Control::WeaponWheel, "Hotkeys", None),
];

/// The split controls with no key of their own: controller rows only, never written to
/// `[Controls]` (the keyboard keeps the built-in holds).
pub const PAD_ONLY: [Control; 3] = [Control::OrbitCamera, Control::WeaponWheel, Control::ActivateGrab];

/// The split controls, whose controller row stands beside its original control on the
/// Controls tab (`controls:padbind:` in the layout table) rather than with the Tweaks
/// keys [design: a split control is found where its original is].
pub fn pad_placed(c: Control) -> bool {
    SPLITS.iter().any(|(k, _, _)| *k == c)
}

/// A split control's original control, by name and control ([`SPLITS`]).
pub fn split_origin(c: Control) -> Option<(&'static str, Option<Control>)> {
    SPLITS.iter().find(|(k, _, _)| *k == c).map(|(_, n, o)| (*n, *o))
}

pub fn dik_key(code: u8) -> Option<KeyCode> {
    use KeyCode::*;
    Some(match code {
        0x01 => Escape,
        0x02 => Digit1,
        0x03 => Digit2,
        0x04 => Digit3,
        0x05 => Digit4,
        0x06 => Digit5,
        0x07 => Digit6,
        0x08 => Digit7,
        0x09 => Digit8,
        0x0A => Digit9,
        0x0B => Digit0,
        0x0C => Minus,
        0x0D => Equal,
        0x0E => Backspace,
        0x0F => Tab,
        0x10 => KeyQ,
        0x11 => KeyW,
        0x12 => KeyE,
        0x13 => KeyR,
        0x14 => KeyT,
        0x15 => KeyY,
        0x16 => KeyU,
        0x17 => KeyI,
        0x18 => KeyO,
        0x19 => KeyP,
        0x1A => BracketLeft,
        0x1B => BracketRight,
        0x1C => Enter,
        0x1D => ControlLeft,
        0x1E => KeyA,
        0x1F => KeyS,
        0x20 => KeyD,
        0x21 => KeyF,
        0x22 => KeyG,
        0x23 => KeyH,
        0x24 => KeyJ,
        0x25 => KeyK,
        0x26 => KeyL,
        0x27 => Semicolon,
        0x28 => Quote,
        0x29 => Backquote,
        0x2A => ShiftLeft,
        0x2B => Backslash,
        0x2C => KeyZ,
        0x2D => KeyX,
        0x2E => KeyC,
        0x2F => KeyV,
        0x30 => KeyB,
        0x31 => KeyN,
        0x32 => KeyM,
        0x33 => Comma,
        0x34 => Period,
        0x35 => Slash,
        0x36 => ShiftRight,
        0x37 => NumpadMultiply,
        0x38 => AltLeft,
        0x39 => Space,
        0x3A => CapsLock,
        0x3B => F1,
        0x3C => F2,
        0x3D => F3,
        0x3E => F4,
        0x3F => F5,
        0x40 => F6,
        0x41 => F7,
        0x42 => F8,
        0x43 => F9,
        0x44 => F10,
        0x47 => Numpad7,
        0x48 => Numpad8,
        0x49 => Numpad9,
        0x4A => NumpadSubtract,
        0x4B => Numpad4,
        0x4C => Numpad5,
        0x4D => Numpad6,
        0x4E => NumpadAdd,
        0x4F => Numpad1,
        0x50 => Numpad2,
        0x51 => Numpad3,
        0x52 => Numpad0,
        0x53 => NumpadDecimal,
        0x57 => F11,
        0x58 => F12,
        0x9C => NumpadEnter,
        0x9D => ControlRight,
        0xB5 => NumpadDivide,
        0xB8 => AltRight,
        0xC7 => Home,
        0xC8 => ArrowUp,
        0xC9 => PageUp,
        0xCB => ArrowLeft,
        0xCD => ArrowRight,
        0xCF => End,
        0xD0 => ArrowDown,
        0xD1 => PageDown,
        0xD2 => Insert,
        0xD3 => Delete,
        _ => return None,
    })
}

/// The mouse button of an INI mouse byte (0 left, 1 right, 2 middle, 3–7 extra; `FF` none).
pub fn ini_mouse(code: u8) -> Option<MouseButton> {
    Some(match code {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        5..=7 => MouseButton::Other(u16::from(code)),
        _ => return None,
    })
}

/// A control's key and mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Binding {
    pub key: Option<KeyCode>,
    pub mouse: Option<MouseButton>,
}

impl Binding {
    /// From an INI value `00 KK MM JJ`.
    pub fn from_ini(v: u32) -> Binding {
        Binding { key: dik_key((v >> 16) as u8), mouse: ini_mouse((v >> 8) as u8) }
    }

    /// This binding with `input` as its key or mouse button.
    pub fn with(self, input: Input) -> Binding {
        match input {
            Input::Key(key) => Binding { key: Some(key), ..self },
            Input::Mouse(m) => Binding { mouse: Some(m), ..self },
        }
    }
}

/// The bindings in use.
#[derive(Resource, Debug, Clone)]
pub struct Bindings {
    map: Vec<(Control, Binding)>,
    pad: Vec<(Control, Option<PadBinding>)>,
    /// The Controls tab's Hold time, Double-tap window and Combo window, seconds
    /// (`crate::pad::resolver`).
    pub hold_time: f32,
    pub double_tap: f32,
    pub combo_window: f32,
    pub always_run_by_default: bool,
    pub invert_y: bool,
    pub mouse_sensitivity: f32,
    pub device: InputDevice,
    /// Switch the saved device on use [design, #2200; `crate::pad`].
    pub automatic_input_switching: bool,
    /// Right-stick look speeds (see [`LOOK_SPEED_HORIZONTAL`]).
    pub look_speed: [f32; 2],
    /// The controller rumbles (`crate::rumble`).
    pub rumble: bool,
    /// The Controls tab's Stick Sensitivity: the right stick's look speeds times this.
    pub stick_sensitivity: f32,
    /// A key may serve two controls (the Duplicate Binds tweak, set by `crate::tweaks`):
    /// rebinding does not swap.
    pub allow_duplicates: bool,
    /// The Controls tab's Vertical Sensitivity of keyboard and mouse and of the controller
    /// ([`device_slot`]): the vertical look's speed as a multiple of the horizontal's, 1 as
    /// the game has it (the mouse's one value for both axes, the stick's own vertical look
    /// speed) [design: #2201; the original has no such setting].
    pub vertical: [f32; 2],
    /// The Controls tab's Aim Sensitivity of keyboard and mouse and of the controller
    /// ([`device_slot`]): the look's speed while the player aims down the sights or through
    /// a scope, as a multiple of the unzoomed look's; 1 leaves the look as it is unzoomed
    /// (`crate::player::aim_scale`) [design: owner 2026-11-15].
    pub aim: [f32; 2],
    /// The Controls tab's Pixel Velocity Match of keyboard and mouse and of the controller
    /// ([`device_slot`]): when on, scales the look while aiming by Monitor Distance 0%
    /// (`crate::aim_zoom::AimZoom::pixel_velocity_scale`) and disables Aim Sensitivity.
    pub aim_pixel_velocity: [bool; 2],
}

/// The place of `device` in [`Bindings::vertical`] and [`Bindings::aim`].
pub fn device_slot(device: InputDevice) -> usize {
    match device {
        InputDevice::KeyboardMouse => 0,
        InputDevice::Controller => 1,
    }
}

impl Default for Bindings {
    fn default() -> Self {
        Bindings::game_defaults()
    }
}

impl Bindings {
    /// The look sensitivity of the device in use as a multiple of the game's (the Controls
    /// tab's Mouse Sensitivity or Stick Sensitivity; 1 is the game's).
    pub fn sensitivity(&self) -> f32 {
        match self.device {
            InputDevice::KeyboardMouse => self.mouse_sensitivity / MOUSE_SENSITIVITY,
            InputDevice::Controller => self.stick_sensitivity,
        }
    }

    /// The Vertical Sensitivity of the device in use ([`Bindings::vertical`]).
    pub fn vertical_sensitivity(&self) -> f32 {
        self.vertical[device_slot(self.device)]
    }

    /// The Aim Sensitivity of the device in use ([`Bindings::aim`]).
    pub fn aim_sensitivity(&self) -> f32 {
        self.aim[device_slot(self.device)]
    }

    /// Whether Pixel Velocity Match is on for the device in use ([`Bindings::aim_pixel_velocity`]).
    pub fn aim_pixel_velocity(&self) -> bool {
        self.aim_pixel_velocity[device_slot(self.device)]
    }

    pub fn game_defaults() -> Bindings {
        Self::game_defaults_for_platform(cfg!(target_os = "android"))
    }

    pub fn game_defaults_for_platform(android: bool) -> Bindings {
        let look_sens = if android { 1.25 } else { 1.0 };
        Bindings {
            map: GAME_CONTROLS.iter().map(|&(c, _, v)| (c, Binding::from_ini(v))).collect(),
            pad: game_pad_defaults(),
            hold_time: crate::pad::resolver::HOLD_TIME,
            double_tap: crate::pad::resolver::DOUBLE_TAP_WINDOW,
            combo_window: crate::pad::resolver::COMBO_WINDOW,
            always_run_by_default: ALWAYS_RUN_BY_DEFAULT,
            invert_y: INVERT_Y,
            mouse_sensitivity: MOUSE_SENSITIVITY * look_sens,
            device: InputDevice::KeyboardMouse,
            automatic_input_switching: AUTOMATIC_INPUT_SWITCHING,
            look_speed: [LOOK_SPEED_HORIZONTAL, LOOK_SPEED_VERTICAL],
            rumble: RUMBLE,
            stick_sensitivity: 1.0,
            allow_duplicates: false,
            vertical: [look_sens, look_sens],
            aim: [1.0, 1.0],
            aim_pixel_velocity: [false, false],
        }
    }

    /// The control's controller input: the button its binding is worked by (a combo's
    /// button, `crate::pad::binding::PadBinding::main`); a split control still built in
    /// ([`SPLITS`]), its original control's.
    pub fn pad(&self, c: Control) -> Option<PadInput> {
        match self.pad_binding(c)? {
            PadBinding::BuiltIn => split_origin(c).and_then(|(_, o)| o).and_then(|o| self.pad(o)),
            b => b.main(),
        }
    }

    /// The control's controller binding (docs/design/controller.md §2a).
    pub fn pad_binding(&self, c: Control) -> Option<PadBinding> {
        self.pad.iter().find(|(k, _)| *k == c).and_then(|(_, p)| *p)
    }

    /// Every control's controller binding there is, in the INI's order.
    pub fn pad_bindings(&self) -> Vec<(Control, PadBinding)> {
        GAME_CONTROLS.iter().filter_map(|&(c, _, _)| self.pad_binding(c).map(|b| (c, b))).collect()
    }

    /// The Hold time, Double-tap window and Combo window in use.
    pub fn timing(&self) -> crate::pad::resolver::Timing {
        crate::pad::resolver::Timing { hold: self.hold_time, double: self.double_tap, combo: self.combo_window }
    }

    /// The split control `c` ([`SPLITS`]) has a controller binding of its own and the
    /// controller works the controls: its original control's built-in hold is off.
    pub fn split_moved(&self, c: Control) -> bool {
        self.device == InputDevice::Controller && self.pad_binding(c) != Some(PadBinding::BuiltIn)
    }

    pub fn set_pad(&mut self, c: Control, p: Option<PadInput>) {
        self.set_pad_binding(c, p.map(PadBinding::Press));
    }

    pub fn set_pad_binding(&mut self, c: Control, p: Option<PadBinding>) {
        match self.pad.iter_mut().find(|(k, _)| *k == c) {
            Some((_, x)) => *x = p,
            None => self.pad.push((c, p)),
        }
    }

    /// Bind controller input `p` to `c` as a press ([`Bindings::rebind_pad_binding`]).
    pub fn rebind_pad(&mut self, c: Control, p: PadInput) -> Vec<Control> {
        self.rebind_pad_binding(c, PadBinding::Press(p))
    }

    /// Bind `p` to `c`; a control that had the same binding gets `c`'s old one (a swap),
    /// unless the Duplicate Binds tweak is on. The controls that gave it up. Bindings that
    /// only overlap (a hold and a press of one button) are kept and warned of
    /// ([`overlaps`]) [design: every duplicate or overlapping binding is warned of, none
    /// refused]. Only a split control takes
    /// [`PadBinding::BuiltIn`].
    pub fn rebind_pad_binding(&mut self, c: Control, p: PadBinding) -> Vec<Control> {
        if p == PadBinding::BuiltIn && split_origin(c).is_none() {
            return Vec::new();
        }
        let old = self.pad_binding(c);
        let mut swapped = Vec::new();
        let swaps = !self.allow_duplicates && p != PadBinding::BuiltIn;
        for (k, x) in self.pad.iter_mut().filter(|(k, x)| *k != c && *x == Some(p) && (if c.in_glance() || k.in_glance() { c.in_glance() && k.in_glance() } else { swaps })) {
            // A split control's built-in place is no binding to hand on to another control.
            *x = match old {
                Some(PadBinding::BuiltIn) => None,
                o => o,
            };

            swapped.push(*k);
        }
        self.set_pad_binding(c, Some(p));
        swapped
    }

    /// The control's controller binding as the INI writes it (`A`, `Hold X`, `LB + A`,
    /// `With Menu Mode`, `None`).
    pub fn pad_text_of(&self, c: Control) -> String {
        match self.pad_binding(c) {
            None => "None".into(),
            Some(b) => b.ini_text(split_origin(c).map_or("", |(n, _)| n)),
        }
    }

    /// The control's controller binding as the page shows it, in the button style's names:
    /// `A`, `Hold X`, `L1 + Cross`; a split control still built in, its original control's
    /// hold (`Hold B (Menu Mode)`, `Hold a hotkey`).
    pub fn pad_shown_of(&self, c: Control) -> String {
        let l = crate::pad::pad_labels();
        match self.pad_binding(c) {
            None => "None".into(),
            Some(PadBinding::BuiltIn) => match split_origin(c) {
                Some((name, Some(o))) => match self.pad_binding(o) {
                    Some(PadBinding::Press(p)) => format!("Hold {} ({name})", crate::pad::pad_label(p, l)),
                    _ => format!("With {name}"),
                },
                _ => "Hold a hotkey".into(),
            },
            Some(b) => b.shown(l).unwrap_or_default(),
        }
    }

    /// What a prompt names for the control on the device in use: `E)`, `A)`, the key and
    /// ")" as the original writes its hints [observed: screen-strings-observed.md, "Take
    /// All A)" and "Exit E)" in the container menu, `o40d_menus.007.container`]; with a
    /// controller the original shows the button's picture, NVForever its letter [design].
    pub fn prompt(&self, c: Control) -> String {
        let b = self.get(c);
        let name = match self.device {
            InputDevice::Controller => self.pad_binding(c).map(|_| self.pad_shown_of(c)),
            InputDevice::KeyboardMouse => b.key.and_then(key_name).map(String::from).or_else(|| b.mouse.map(mouse_name)),
        };
        format!("{})", name.unwrap_or_else(|| "?".into()))
    }

    /// What the Controls tab shows for the control on the device in use.
    pub fn text_on(&self, c: Control) -> String {
        match self.device {
            InputDevice::KeyboardMouse => self.get(c).text(),
            // The button style's names (#1452); the INI keeps the Xbox ones ([`pad_text`]).
            InputDevice::Controller => self.pad_shown_of(c),
        }
    }

    pub fn get(&self, c: Control) -> Binding {
        self.map.iter().find(|(k, _)| *k == c).map_or_else(Binding::default, |(_, b)| *b)
    }

    /// The control's name in the game's INI.
    pub fn name(c: Control) -> &'static str {
        GAME_CONTROLS.iter().find(|(k, _, _)| *k == c).map_or("?", |(_, n, _)| n)
    }

    /// The control of an INI name (without case).
    pub fn by_name(name: &str) -> Option<Control> {
        GAME_CONTROLS.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(name.trim())).map(|(c, _, _)| *c)
    }

    pub fn set(&mut self, c: Control, b: Binding) {
        match self.map.iter_mut().find(|(k, _)| *k == c) {
            Some((_, x)) => *x = b,
            None => self.map.push((c, b)),
        }
    }

    /// Bind `input` to `c`; any other control that had it gets `c`'s old input of that
    /// kind instead (a swap). Vanity Camera and Grab share an input (module notes): they never
    /// swap with each other, rebinding Grab takes Vanity Camera along while they share that
    /// kind, and Vanity Camera leaving Grab's input hands none on. The other controls changed.
    pub fn rebind(&mut self, c: Control, input: Input) -> Vec<Control> {
        let old = self.get(c);
        let partner = pair_of(c);
        let shared = partner.is_some_and(|p| shares(old, self.get(p), input));
        let along = (shared && c == Control::Grab && old.with(input) != old).then_some(Control::VanityCamera);
        let handed = if shared && c == Control::VanityCamera { Binding::default() } else { old };
        let mut swapped = Vec::new();
        // The player's tweak lets two controls share an input [design: docs/design/tweaks.md].
        let swaps = !self.allow_duplicates;
        // A glance control and a game control may share an input: the glance's mode holds the
        // game's controls while it is up. Two glance controls may not.
        for (k, b) in self.map.iter_mut().filter(|(k, _)| *k != c && Some(*k) != partner && (if c.in_glance() || k.in_glance() { c.in_glance() && k.in_glance() } else { swaps })) {
            match input {
                Input::Key(key) if b.key == Some(key) => b.key = handed.key,
                Input::Mouse(m) if b.mouse == Some(m) => b.mouse = handed.mouse,
                _ => continue,
            }
            swapped.push(*k);
        }
        self.set(c, old.with(input));
        if let Some(v) = along {
            self.set(v, self.get(v).with(input));
            swapped.push(v);
        }
        swapped
    }

    /// Every control's binding, in the INI's order.
    pub fn all(&self) -> impl Iterator<Item = (Control, Binding)> + '_ {
        GAME_CONTROLS.iter().map(|&(c, _, _)| (c, self.get(c)))
    }
}

/// The control that may share `c`'s input (module notes): Vanity Camera's is Grab's.
fn pair_of(c: Control) -> Option<Control> {
    match c {
        Control::Grab => Some(Control::VanityCamera),
        Control::VanityCamera => Some(Control::Grab),
        _ => None,
    }
}

/// Whether `a` and `b` have the same input of `input`'s kind (a key, or a mouse button).
fn shares(a: Binding, b: Binding, input: Input) -> bool {
    match input {
        Input::Key(_) => a.key.is_some() && a.key == b.key,
        Input::Mouse(_) => a.mouse.is_some() && a.mouse == b.mouse,
    }
}

/// The game's controller buttons (`JJ`), then the D-pad's hotkeys where it gave none.
fn game_pad_defaults() -> Vec<(Control, Option<PadBinding>)> {
    let mut v: Vec<(Control, Option<PadBinding>)> = GAME_CONTROLS.iter().map(|&(c, _, x)| (c, crate::pad::game_pad(x as u8).map(PadBinding::Press))).collect();
    for (c, b) in DPAD_HOTKEYS {
        if let Some((_, x @ None)) = v.iter_mut().find(|(k, _)| *k == c) {
            *x = Some(PadBinding::Press(PadInput::Button(b)));
        }
    }
    // The split holds stay where the game has them until the player moves them.
    for (c, _, _) in SPLITS {
        if let Some((_, x)) = v.iter_mut().find(|(k, _)| *k == c) {
            *x = Some(PadBinding::BuiltIn);
        }
    }
    v
}

/// A controller input as the INI writes it; `None` for none.
pub fn pad_text(p: Option<PadInput>) -> String {
    p.map_or_else(|| "None".into(), |p| crate::pad::pad_name(p).to_string())
}

/// The control's name on the Controls page [design: what it does in NVForever, not the
/// original menu's wording].
pub fn label(c: Control) -> &'static str {
    use Control::*;
    match c {
        Forward => "Forward",
        Back => "Back",
        SlideLeft => "Strafe Left",
        SlideRight => "Strafe Right",
        Use => "Attack",
        Activate => "Activate",
        Block => "Aim / Block",
        ReadyItem => "Ready / Reload",
        CrouchSneak => "Sneak",
        Run => "Run / Walk",
        AlwaysRun => "Always Run",
        AutoMove => "Auto Move",
        Jump => "Jump",
        TogglePov => "Toggle View",
        MenuMode => "Pip-Boy",
        Rest => "Wait",
        Vats => "V.A.T.S.",
        Hotkey1 => "Hotkey 1",
        AmmoSwap => "Ammo Swap",
        Hotkey3 => "Hotkey 3",
        Hotkey4 => "Hotkey 4",
        Hotkey5 => "Hotkey 5",
        Hotkey6 => "Hotkey 6",
        Hotkey7 => "Hotkey 7",
        Hotkey8 => "Hotkey 8",
        QuickSave => "Quick Save",
        QuickLoad => "Quick Load",
        Grab => "Grab",
        LowerWeapon => "Lower Weapon",
        PipBoyGlance => "Pip-Boy Glance",
        Sprint => "Sprint",
        PhotoMode => "Photo Mode",
        GlancePagePrev => "Glance: Previous Page",
        GlancePageNext => "Glance: Next Page",
        VanityCamera => "Vanity Camera",
        HolsterWeapon => "Holster Weapon",
        ToggleLight => "Pip-Boy Light",
        ToggleCrosshair => "Show/Hide Crosshair",
        ToggleSneakLabel => "Show/Hide Sneak Label",
        ToggleMenus => "Show/Hide HUD",
        ExitToMainMenu => "Main Menu",
        ExitGame => "Quit Game",
        NoCollision => "No Collision (held)",
        PipBoyStats => "Pip-Boy: Stats",
        PipBoyItems => "Pip-Boy: Items",
        PipBoyData => "Pip-Boy: Data",
        OpenLocalMap => "Pip-Boy: Local Map",
        OpenWorldMap => "Pip-Boy: World Map",
        OpenQuests => "Pip-Boy: Quests",
        OpenRadio => "Pip-Boy: Radio",
        ToggleIronSights => "True Iron Sights",
        DropWeapon => "Drop Weapon",
        RadioVolumeUp => "Radio Volume Up",
        RadioVolumeDown => "Radio Volume Down",
        LastWeapon => "Last Weapon",
        SmoothCamera => "Smooth Camera",
        RepeatActivate => "Repeat Activate",
        ToggleSightingNode => "Second Iron Sights",
        PlaceMarkerHere => "Place Marker Here",
        HideHud => "Hide HUD",
        SkipRadioSong => "Skip Radio Song",
        OrbitCamera => "Orbit Camera",
        WeaponWheel => "Weapon Wheel",
        ActivateGrab => "Grab (Hold)",
        Ping => "Ping",
        Emote => "Emote",
        VoicePushToTalk => "Voice: Push to Talk",
        Chat => "Chat",
        ToggleVisualPreset => "Toggle Visual Preset",
        VisualPresetEditor => "Visual Preset Editor",
        Console => "Console",
        Screenshot => "Screenshot",
        Accept => "Accept",
        Decline => "Decline",
    }
}

impl Control {
    /// Whether the control belongs to the Pip-Boy glance's input mode (`crate::pipboy::glance`):
    /// it acts only while the glance is up, and while the glance is up the game's other
    /// controls do not ([`ControlHold`]). So its key may also be a game control's key, which
    /// is then idle while the glance is up; but two glance controls never share one.
    pub fn in_glance(self) -> bool {
        matches!(self, Control::GlancePagePrev | Control::GlancePageNext)
    }
}

/// A key or a mouse button, as the Controls page takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Key(KeyCode),
    Mouse(MouseButton),
}

/// The keys a control can be bound to and their names in the INI and on the Controls
/// page [design]. Punctuation is named in words, so a value's comma only ever parts the
/// key from the mouse button.
pub const KEY_NAMES: &[(KeyCode, &str)] = {
    use KeyCode::*;
    &[
        (KeyA, "A"), (KeyB, "B"), (KeyC, "C"), (KeyD, "D"), (KeyE, "E"), (KeyF, "F"), (KeyG, "G"),
        (KeyH, "H"), (KeyI, "I"), (KeyJ, "J"), (KeyK, "K"), (KeyL, "L"), (KeyM, "M"), (KeyN, "N"),
        (KeyO, "O"), (KeyP, "P"), (KeyQ, "Q"), (KeyR, "R"), (KeyS, "S"), (KeyT, "T"), (KeyU, "U"),
        (KeyV, "V"), (KeyW, "W"), (KeyX, "X"), (KeyY, "Y"), (KeyZ, "Z"),
        (Digit1, "1"), (Digit2, "2"), (Digit3, "3"), (Digit4, "4"), (Digit5, "5"),
        (Digit6, "6"), (Digit7, "7"), (Digit8, "8"), (Digit9, "9"), (Digit0, "0"),
        (F1, "F1"), (F2, "F2"), (F3, "F3"), (F4, "F4"), (F5, "F5"), (F6, "F6"),
        (F7, "F7"), (F8, "F8"), (F9, "F9"), (F10, "F10"), (F11, "F11"), (F12, "F12"),
        // The console's key, a binding now (`Control::Console`).
        (Backquote, "`"),
        (Space, "Space"), (Tab, "Tab"), (Enter, "Enter"), (Backspace, "Backspace"), (CapsLock, "Caps Lock"),
        (ShiftLeft, "Left Shift"), (ShiftRight, "Right Shift"), (ControlLeft, "Left Ctrl"), (ControlRight, "Right Ctrl"),
        (AltLeft, "Left Alt"), (AltRight, "Right Alt"),
        (ArrowUp, "Up"), (ArrowDown, "Down"), (ArrowLeft, "Left"), (ArrowRight, "Right"),
        (Insert, "Insert"), (Delete, "Delete"), (Home, "Home"), (End, "End"), (PageUp, "Page Up"), (PageDown, "Page Down"),
        (Minus, "Minus"), (Equal, "Equals"), (BracketLeft, "Left Bracket"), (BracketRight, "Right Bracket"),
        (Semicolon, "Semicolon"), (Quote, "Apostrophe"), (Backslash, "Backslash"), (Comma, "Comma"), (Period, "Period"), (Slash, "Slash"),
        (Numpad0, "Num 0"), (Numpad1, "Num 1"), (Numpad2, "Num 2"), (Numpad3, "Num 3"), (Numpad4, "Num 4"),
        (Numpad5, "Num 5"), (Numpad6, "Num 6"), (Numpad7, "Num 7"), (Numpad8, "Num 8"), (Numpad9, "Num 9"),
        (NumpadMultiply, "Num *"), (NumpadAdd, "Num +"), (NumpadSubtract, "Num -"), (NumpadDivide, "Num /"),
        (NumpadDecimal, "Num ."), (NumpadEnter, "Num Enter"),
    ]
};

/// The mouse buttons' names (the INI's 0, 1, 2, 3, 4; more as `Mouse 6`…).
pub const MOUSE_NAMES: [(MouseButton, &str); 5] = [
    (MouseButton::Left, "Left Mouse"),
    (MouseButton::Right, "Right Mouse"),
    (MouseButton::Middle, "Middle Mouse"),
    (MouseButton::Back, "Mouse 4"),
    (MouseButton::Forward, "Mouse 5"),
];

/// Keys no control may take: Esc (the pause menu). The console's key is a binding of its own
/// now ([`Control::Console`]).
pub const RESERVED_KEYS: [KeyCode; 1] = [KeyCode::Escape];

/// Whether `c`'s key or mouse button was pressed this frame, by `bindings` (none: never);
/// for the controls read outside the game's own control handling (the console, the
/// screenshot).
pub fn binding_just_pressed(bindings: Option<&Bindings>, c: Control, keys: impl Fn(KeyCode) -> bool, mouse: impl Fn(MouseButton) -> bool) -> bool {
    bindings.is_some_and(|b| {
        let x = b.get(c);
        x.key.is_some_and(&keys) || x.mouse.is_some_and(&mouse)
    })
}

pub fn key_name(k: KeyCode) -> Option<&'static str> {
    KEY_NAMES.iter().find(|(c, _)| *c == k).map(|(_, n)| *n)
}

pub fn mouse_name(m: MouseButton) -> String {
    match MOUSE_NAMES.iter().find(|(b, _)| *b == m) {
        Some((_, n)) => n.to_string(),
        None => match m {
            MouseButton::Other(n) => format!("Mouse {}", n + 1),
            _ => "Mouse ?".into(),
        },
    }
}

/// The input of a name (without case).
pub fn parse_input(name: &str) -> Option<Input> {
    let name = name.trim();
    if let Some((k, _)) = KEY_NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) {
        return Some(Input::Key(*k));
    }
    if let Some((m, _)) = MOUSE_NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) {
        return Some(Input::Mouse(*m));
    }
    let n: u16 = name.get(..6).filter(|p| p.eq_ignore_ascii_case("mouse ")).and_then(|_| name[6..].trim().parse().ok())?;
    (6..=16).contains(&n).then_some(Input::Mouse(MouseButton::Other(n - 1)))
}

impl Binding {
    /// As the INI and the Controls page write it: `W`, `Left Alt, Right Mouse`, `None`.
    pub fn text(&self) -> String {
        let parts: Vec<String> = self.key.and_then(key_name).map(String::from).into_iter().chain(self.mouse.map(mouse_name)).collect();
        if parts.is_empty() {
            "None".into()
        } else {
            parts.join(", ")
        }
    }

    /// From [`Binding::text`]: at most one key and one mouse button; `None` or nothing
    /// for neither.
    pub fn parse(text: &str) -> Result<Binding, String> {
        let mut b = Binding::default();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("none")) {
            match parse_input(part) {
                Some(Input::Key(k)) if RESERVED_KEYS.contains(&k) => return Err(format!("{part:?} is kept for the menus")),
                Some(Input::Key(_)) if b.key.is_some() => return Err(format!("{part:?}: one key only")),
                Some(Input::Mouse(_)) if b.mouse.is_some() => return Err(format!("{part:?}: one mouse button only")),
                Some(Input::Key(k)) => b.key = Some(k),
                Some(Input::Mouse(m)) => b.mouse = Some(m),
                None => return Err(format!("{part:?} is not a key or mouse button name")),
            }
        }
        Ok(b)
    }
}

/// The INI section the controls are kept in.
pub const SECTION: &str = "Controls";
const ALWAYS_RUN_KEY: &str = "Always Run By Default";
const INVERT_Y_KEY: &str = "Invert Y";
const SENSITIVITY_KEY: &str = "Mouse Sensitivity";
const DEVICE_KEY: &str = "Input Device";
/// Default policy, with a Controls opt-out [design, #2200].
pub const AUTOMATIC_INPUT_SWITCHING: bool = true;
pub const AUTOMATIC_INPUT_KEY: &str = "Automatic Input Switching";
/// The INI section the controller's buttons are kept in.
pub const PAD_SECTION: &str = "Controller";
const LOOK_KEYS: [&str; 2] = ["Look Speed Horizontal", "Look Speed Vertical"];
pub const RUMBLE_KEY: &str = "Rumble";
/// `[Controller]`'s mark of an INI written with the binding kinds ([`read_controls`]).
const KINDS_KEY: &str = "Binding Kinds";
/// `[Controller]`'s Hold time, Double-tap window and Combo window, seconds.
pub const HOLD_KEY: &str = "Hold Time";
pub const DOUBLE_KEY: &str = "Double Tap Window";
pub const COMBO_KEY: &str = "Combo Window";
/// The longest Hold time, Double-tap window or Combo window a hand-edited INI may give,
/// seconds.
const TIMING_MOST: f32 = 5.0;
const STICK_SENSITIVITY_KEY: &str = "Stick Sensitivity";
/// Where each device's Vertical Sensitivity is kept ([`Bindings::vertical`]): a multiple,
/// two decimals.
const VERTICAL_KEYS: [(&str, &str); 2] = [(SECTION, "Mouse Vertical Sensitivity"), (PAD_SECTION, "Stick Vertical Sensitivity")];
/// Where each device's Aim Sensitivity is kept ([`Bindings::aim`]): a multiple, two
/// decimals, under the same name in each device's section.
const AIM_KEYS: [(&str, &str); 2] = [(SECTION, "Mouse Aim Sensitivity"), (PAD_SECTION, "Stick Aim Sensitivity")];
/// Where each device's Pixel Velocity Match toggle is kept ([`Bindings::aim_pixel_velocity`]):
/// `1` or `0` in each device's section.
const AIM_PIXEL_VELOCITY_KEYS: [(&str, &str); 2] = [(SECTION, "Mouse Aim Pixel Velocity Match"), (PAD_SECTION, "Stick Aim Pixel Velocity Match")];

fn bit(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        "0"
    }
}

/// The INI's `Mouse Sensitivity`: four decimals as before (`0.0020`), more where the low
/// end of the slider needs them (6% is `0.00012`), trailing zeros past the fourth dropped.
fn mouse_sensitivity_text(s: f32) -> String {
    let mut t = format!("{s:.6}");
    while t.ends_with('0') && t.split_once('.').is_some_and(|(_, f)| f.len() > 4) {
        t.pop();
    }
    t
}

/// `text` (an INI, or empty) with every control in `[Controls]`.
pub fn with_controls(text: &str, b: &Bindings) -> String {
    let mut t = b.all().filter(|(c, _)| !PAD_ONLY.contains(c)).fold(text.to_string(), |t, (c, x)| ini_set(&t, SECTION, Bindings::name(c), &x.text()));
    t = ini_set(&t, SECTION, ALWAYS_RUN_KEY, bit(b.always_run_by_default));
    t = ini_set(&t, SECTION, INVERT_Y_KEY, bit(b.invert_y));
    t = ini_set(&t, SECTION, SENSITIVITY_KEY, &mouse_sensitivity_text(b.mouse_sensitivity));
    t = ini_set(&t, SECTION, DEVICE_KEY, b.device.name());
    t = ini_set(&t, SECTION, AUTOMATIC_INPUT_KEY, bit(b.automatic_input_switching));
    t = ini_set(&t, PAD_SECTION, KINDS_KEY, "1");
    t = b.all().fold(t, |t, (c, _)| ini_set(&t, PAD_SECTION, Bindings::name(c), &b.pad_text_of(c)));
    t = ini_set(&t, PAD_SECTION, HOLD_KEY, &format!("{:.2}", b.hold_time));
    t = ini_set(&t, PAD_SECTION, DOUBLE_KEY, &format!("{:.2}", b.double_tap));
    t = ini_set(&t, PAD_SECTION, COMBO_KEY, &format!("{:.3}", b.combo_window));
    for (k, v) in LOOK_KEYS.iter().zip(b.look_speed) {
        t = ini_set(&t, PAD_SECTION, k, &format!("{v:.0}"));
    }
    t = ini_set(&t, PAD_SECTION, STICK_SENSITIVITY_KEY, &format!("{:.2}", b.stick_sensitivity));
    for ((section, k), v) in VERTICAL_KEYS.iter().zip(b.vertical).chain(AIM_KEYS.iter().zip(b.aim)) {
        t = ini_set(&t, section, k, &format!("{v:.2}"));
    }
    for ((section, k), on) in AIM_PIXEL_VELOCITY_KEYS.iter().zip(b.aim_pixel_velocity) {
        t = ini_set(&t, section, k, bit(on));
    }
    ini_set(&t, PAD_SECTION, RUMBLE_KEY, bit(b.rumble))
}

/// What `[Controls]` of `text` changes in `b`: the lines found, and what changed
/// (`Jump Space -> J`); values that do not parse go to `bad`.
pub fn read_controls(text: &str, b: &mut Bindings, bad: &mut Vec<String>) -> (usize, Vec<String>) {
    let (mut found, mut changed) = (0, Vec::new());
    for (c, name, _) in GAME_CONTROLS {
        // The controller's split holds have no key ([`PAD_ONLY`]).
        if PAD_ONLY.contains(&c) {
            continue;
        }
        let Some(v) = ini_get(text, SECTION, name) else { continue };
        found += 1;
        match Binding::parse(&v) {
            Ok(x) if x != b.get(c) => {
                changed.push(format!("{name} {} -> {}", b.get(c).text(), x.text()));
                b.set(c, x);
            }
            Ok(_) => {}
            Err(e) => bad.push(format!("{name}={v} ({e})")),
        }
    }
    // An INI written before Vanity Camera has no line for it: it takes Grab's key and button
    // as read, so it shares no other control's (module notes) [design, #6536].
    let vanity = Bindings::name(Control::VanityCamera);
    if ini_get(text, SECTION, Bindings::name(Control::Grab)).is_some() && ini_get(text, SECTION, vanity).is_none() {
        let (grab, was) = (b.get(Control::Grab), b.get(Control::VanityCamera));
        if grab != was {
            changed.push(format!("{vanity} {} -> {} (Grab's)", was.text(), grab.text()));
            b.set(Control::VanityCamera, grab);
        }
    }
    // An INI from before the voice chat has no Push to Talk line, so the control keeps its
    // default key (B). If a control of that INI already holds the key, Push to Talk stays
    // unbound: the chat's microphone must never open on a key the player uses for
    // something else (the lines above are applied without a swap). The co-op Chat (Y) is
    // kept the same way, so its line never opens on a key the player gave to another control.
    for control in [Control::VoicePushToTalk, Control::Chat] {
        if ini_get(text, SECTION, Bindings::name(control)).is_some() {
            continue;
        }
        if let Some(key) = b.get(control).key {
            if b.map.iter().any(|(k, x)| *k != control && x.key == Some(key)) {
                let mut x = b.get(control);
                x.key = None;
                b.set(control, x);
            }
        }
    }
    let switch = |section: &str, key: &str, at: &mut bool, found: &mut usize, changed: &mut Vec<String>, bad: &mut Vec<String>| {
        let Some(v) = ini_get(text, section, key) else { return };
        *found += 1;
        let shown = if section == SECTION { key.to_string() } else { format!("[{section}] {key}") };
        match v.trim() {
            "1" | "0" => {
                let on = v.trim() == "1";
                if on != *at {
                    changed.push(format!("{shown} {}", bit(on)));
                    *at = on;
                }
            }
            _ => bad.push(format!("{shown}={v} (not 1 or 0)")),
        }
    };
    switch(SECTION, ALWAYS_RUN_KEY, &mut b.always_run_by_default, &mut found, &mut changed, bad);
    switch(SECTION, INVERT_Y_KEY, &mut b.invert_y, &mut found, &mut changed, bad);
    switch(SECTION, AUTOMATIC_INPUT_KEY, &mut b.automatic_input_switching, &mut found, &mut changed, bad);
    if let Some(v) = ini_get(text, SECTION, SENSITIVITY_KEY) {
        found += 1;
        match v.trim().parse::<f32>() {
            Ok(s) if s.is_finite() && s > 0.0 => {
                // Below the slider's least (a hand edit) it is brought up to it, not refused.
                let s = clamp_to_least(s, SENSITIVITY_LEAST * MOUSE_SENSITIVITY);
                if (s - b.mouse_sensitivity).abs() > 1e-7 {
                    changed.push(format!("{SENSITIVITY_KEY} {s}"));
                    b.mouse_sensitivity = s;
                }
            }
            _ => bad.push(format!("{SENSITIVITY_KEY}={v} (not a number above 0)")),
        }
    }
    if let Some(v) = ini_get(text, SECTION, DEVICE_KEY) {
        found += 1;
        match InputDevice::parse(&v) {
            Some(d) if d != b.device => {
                changed.push(format!("{DEVICE_KEY} {}", d.name()));
                b.device = d;
            }
            Some(_) => {}
            None => bad.push(format!("{DEVICE_KEY}={v} (not \"Keyboard and Mouse\" or \"Controller\")")),
        }
    }
    // An INI written before the binding kinds has no `Binding Kinds` line: there the split
    // holds' `None` (Toggle Light, Holster Weapon, unbound then) is their built-in place, so
    // holding Menu Mode still switches the light [design, §2a].
    let kinds = ini_get(text, PAD_SECTION, KINDS_KEY);
    if kinds.is_some() {
        found += 1;
    }
    for (c, name, _) in GAME_CONTROLS {
        let Some(v) = ini_get(text, PAD_SECTION, name) else { continue };
        found += 1;
        let p = match v.trim() {
            n if n.is_empty() || n.eq_ignore_ascii_case("none") => Ok(if kinds.is_none() && split_origin(c).is_some() { Some(PadBinding::BuiltIn) } else { None }),
            n => match PadBinding::parse(n) {
                Ok(PadBinding::BuiltIn) if split_origin(c).is_none() => Err(format!("{n:?}: only a split hold is built in")),
                Ok(p) => Ok(Some(p)),
                Err(e) => Err(e),
            },
        };
        match p {
            Ok(p) if p != b.pad_binding(c) => {
                let before = b.pad_text_of(c);
                b.set_pad_binding(c, p);
                changed.push(format!("[{PAD_SECTION}] {name} {before} -> {}", b.pad_text_of(c)));
            }
            Ok(_) => {}
            Err(e) => bad.push(format!("[{PAD_SECTION}] {name}={v} ({e})")),
        }
    }
    for (k, at, choices) in [(HOLD_KEY, &mut b.hold_time, &crate::pad::resolver::HOLD_TIMES), (DOUBLE_KEY, &mut b.double_tap, &crate::pad::resolver::DOUBLE_TAP_WINDOWS), (COMBO_KEY, &mut b.combo_window, &crate::pad::resolver::COMBO_WINDOWS)] {
        let Some(v) = ini_get(text, PAD_SECTION, k) else { continue };
        found += 1;
        match v.trim().parse::<f32>() {
            // A hand-edited time between the choices is kept as it is.
            Ok(s) if s.is_finite() && s > 0.0 && s <= TIMING_MOST => {
                if (s - *at).abs() > 1e-4 {
                    changed.push(format!("[{PAD_SECTION}] {k} {s}"));
                    *at = s;
                }
            }
            _ => bad.push(format!("[{PAD_SECTION}] {k}={v} (not seconds above 0, at most {TIMING_MOST}; the row's are {choices:?})")),
        }
    }
    for (i, k) in LOOK_KEYS.iter().enumerate() {
        let Some(v) = ini_get(text, PAD_SECTION, k) else { continue };
        found += 1;
        match v.trim().parse::<f32>() {
            Ok(s) if s.is_finite() && s > 0.0 => {
                if (s - b.look_speed[i]).abs() > 1e-3 {
                    changed.push(format!("{k} {s}"));
                    b.look_speed[i] = s;
                }
            }
            _ => bad.push(format!("[{PAD_SECTION}] {k}={v} (not a number above 0)")),
        }
    }
    if let Some(v) = ini_get(text, PAD_SECTION, STICK_SENSITIVITY_KEY) {
        found += 1;
        match v.trim().parse::<f32>() {
            Ok(m) if m.is_finite() && m > 0.0 => {
                let m = clamp_to_least(m, SENSITIVITY_LEAST);
                if (m - b.stick_sensitivity).abs() > 1e-4 {
                    changed.push(format!("[{PAD_SECTION}] {STICK_SENSITIVITY_KEY} {m}"));
                    b.stick_sensitivity = m;
                }
            }
            _ => bad.push(format!("[{PAD_SECTION}] {STICK_SENSITIVITY_KEY}={v} (not a number above 0)")),
        }
    }
    // Each device's Vertical Sensitivity and Aim Sensitivity: multiples on the sliders' floor.
    for (keys, values) in [(&VERTICAL_KEYS, &mut b.vertical), (&AIM_KEYS, &mut b.aim)] {
        for (i, (section, k)) in keys.iter().enumerate() {
            let Some(v) = ini_get(text, section, k) else { continue };
            found += 1;
            let name = if *section == PAD_SECTION { format!("[{PAD_SECTION}] {k}") } else { k.to_string() };
            match v.trim().parse::<f32>() {
                Ok(m) if m.is_finite() && m > 0.0 => {
                    let m = clamp_to_least(m, SENSITIVITY_LEAST);
                    if (m - values[i]).abs() > 1e-4 {
                        changed.push(format!("{name} {m}"));
                        values[i] = m;
                    }
                }
                _ => bad.push(format!("{name}={v} (not a number above 0)")),
            }
        }
    }
    for (i, (section, k)) in AIM_PIXEL_VELOCITY_KEYS.iter().enumerate() {
        switch(section, k, &mut b.aim_pixel_velocity[i], &mut found, &mut changed, bad);
    }
    switch(PAD_SECTION, RUMBLE_KEY, &mut b.rumble, &mut found, &mut changed, bad);
    (found, changed)
}

/// The number of `[Controls]` and `[Controller]` lines a full INI has: each control's key
/// (not the controller's split holds, [`PAD_ONLY`]) and button, the switches, the look
/// settings, and `Binding Kinds`, `Hold Time`, `Double Tap Window`, `Combo Window`.
const LINES: usize = 2 * GAME_CONTROLS.len() - PAD_ONLY.len() + 5 + LOOK_KEYS.len() + 2 + VERTICAL_KEYS.len() + AIM_KEYS.len() + AIM_PIXEL_VELOCITY_KEYS.len() + 4;

/// Read the player's keys from the INI (module notes) and fill in the lines it lacks.
pub fn apply_stored(world: &mut World) {
    let Some(path) = world.get_resource::<crate::settings::SettingsFile>().and_then(|f| f.0.clone()) else { return };
    if !world.contains_resource::<Bindings>() {
        return;
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            warn!("controls: {} not read: {e}", path.display());
            return;
        }
    };
    let mut bad = Vec::new();
    let (found, changed) = read_controls(&text, &mut world.resource_mut::<Bindings>(), &mut bad);
    let always_run = world.resource::<Bindings>().always_run_by_default;
    if let Some(mut c) = world.get_resource_mut::<crate::control::PlayerControl>() {
        c.always_run = always_run;
    }
    for b in &bad {
        warn!("controls: {b} in {}; the default kept", path.display());
    }
    let what = if changed.is_empty() { String::new() } else { format!(": {}", changed.join(", ")) };
    info!("controls: {found} of {LINES} line(s) read from {}, {} changed{what}; input device {}", path.display(), changed.len(), world.resource::<Bindings>().device.name());
    // The controller bindings read that overlap: warned of, kept [design].
    for o in overlaps(world.resource::<Bindings>()) {
        warn!("controls: warning: {}", o.text);
    }
    if found < LINES {
        store(world);
        info!("controls: the {} missing line(s) written to [{SECTION}] and [{PAD_SECTION}]", LINES - found);
    }
}

/// Whether `c`'s row is greyed now (`crate::stance::binding_greyed`): it is not rebound or
/// cleared, and the log says why.
fn greyed(world: &World, c: Control) -> bool {
    match crate::stance::binding_greyed(world, c) {
        Some(why) => {
            info!("controls: {} not changed: greyed ({why})", Bindings::name(c));
            true
        }
        None => false,
    }
}

/// Bind `input` to `c` (the Controls page), log it and keep it in the INI.
pub fn rebind(world: &mut World, c: Control, input: Input) {
    if greyed(world, c) {
        return;
    }
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let before = b.get(c).text();
    let swapped = b.rebind(c, input);
    let after = b.get(c).text();
    let gave: Vec<String> = swapped.iter().map(|&o| format!("{} now {}", Bindings::name(o), b.get(o).text())).collect();
    let gave = if gave.is_empty() { String::new() } else { format!(" ({})", gave.join(", ")) };
    info!("controls: {} bound to {after} (was {before}){gave}", Bindings::name(c));
    cancel_input_holds(world);
    store(world);
}

/// Bind controller input `p` to `c` (the Controls page with Controller chosen).
pub fn rebind_pad(world: &mut World, c: Control, p: PadInput) {
    rebind_pad_binding(world, c, PadBinding::Press(p));
}

/// Bind controller binding `p` to `c` (the Controls page's capture, `crate::pad::capture`),
/// log it with the overlaps it makes, and keep it in the INI.
pub fn rebind_pad_binding(world: &mut World, c: Control, p: PadBinding) {
    if greyed(world, c) {
        return;
    }
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    if p == PadBinding::BuiltIn && split_origin(c).is_none() {
        info!("controls: {} not changed: only a split hold is built in", Bindings::name(c));
        return;
    }
    let before = b.pad_text_of(c);
    let swapped = b.rebind_pad_binding(c, p);
    let gave: Vec<String> = swapped.iter().map(|&o| format!("{} now {}", Bindings::name(o), b.pad_text_of(o))).collect();
    let gave = if gave.is_empty() { String::new() } else { format!(" ({})", gave.join(", ")) };
    info!("controls: {} bound to controller {} (was {before}){gave}", Bindings::name(c), b.pad_text_of(c));
    for o in overlaps(&b).iter().filter(|o| o.controls.contains(&c)) {
        warn!("controls: warning: {}", o.text);
    }
    cancel_input_holds(world);
    store(world);
}

/// Which of the Controls tab's timings [`set_timing`] sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimingRow {
    Hold,
    Double,
    Combo,
}

impl TimingRow {
    /// Its `[Controller]` key.
    pub fn key(self) -> &'static str {
        match self {
            TimingRow::Hold => HOLD_KEY,
            TimingRow::Double => DOUBLE_KEY,
            TimingRow::Combo => COMBO_KEY,
        }
    }

    /// Its row's choices, seconds.
    pub fn choices(self) -> &'static [f32] {
        match self {
            TimingRow::Hold => &crate::pad::resolver::HOLD_TIMES,
            TimingRow::Double => &crate::pad::resolver::DOUBLE_TAP_WINDOWS,
            TimingRow::Combo => &crate::pad::resolver::COMBO_WINDOWS,
        }
    }
}

/// Set the Controls tab's Hold time, Double-tap window or Combo window, seconds, and keep
/// it.
pub fn set_timing(world: &mut World, row: TimingRow, secs: f32) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    match row {
        TimingRow::Hold => b.hold_time = secs,
        TimingRow::Double => b.double_tap = secs,
        TimingRow::Combo => b.combo_window = secs,
    }
    // Two decimals, as before, but the Combo window's three (0.075).
    if row == TimingRow::Combo {
        info!("controls: {} {secs:.3} s", row.key());
    } else {
        info!("controls: {} {secs:.2} s", row.key());
    }
    store(world);
}

/// An overlap of controller bindings: the controls it touches and what the rows say
/// [design: every duplicate or overlapping binding is warned of, none refused]. `strong`: a control loses what it does (a held control left a
/// one-frame press).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    pub controls: Vec<Control>,
    pub text: String,
    pub strong: bool,
}

/// Every overlap among the controller bindings `b` (docs/design/controller.md §2a's
/// table). A split hold still built in counts as a hold of its original control's button.
pub fn overlaps(b: &Bindings) -> Vec<Overlap> {
    let n = |x: GamepadButton| crate::pad::pad_label(PadInput::Button(x), crate::pad::pad_labels()).to_string();
    let binds = b.pad_bindings();
    let mut out: Vec<Overlap> = Vec::new();
    let mut push = |controls: Vec<Control>, text: String, strong: bool| {
        if !out.iter().any(|o| o.text == text) {
            out.push(Overlap { controls, text, strong });
        }
    };
    // The built-in holds, by the button they hold: (split control, original control, button).
    let built: Vec<(Control, Control, GamepadButton)> = binds
        .iter()
        .filter(|(_, x)| *x == PadBinding::BuiltIn)
        .filter_map(|(s, _)| {
            let o = split_origin(*s)?.1?;
            match b.pad_binding(o)? {
                PadBinding::Press(PadInput::Button(x)) => Some((*s, o, x)),
                _ => None,
            }
        })
        .collect();
    for (s, o, x) in &built {
        for (c, y) in binds.iter().filter(|(c, _)| c != s && c != o) {
            if y.buttons().contains(x) {
                push(vec![*s, *o, *c], format!("{} is also {}; holding it is {} ({}).", n(*x), label(*c), label(*s), label(*o)), false);
            }
        }
    }
    let real: Vec<(Control, PadBinding)> = binds.into_iter().filter(|(_, x)| *x != PadBinding::BuiltIn).collect();
    for (i, &(a, x)) in real.iter().enumerate() {
        for &(c, y) in &real[i + 1..] {
            for ((p, u), (q, v)) in [((a, x), (c, y)), ((c, y), (a, x))] {
                if let Some((text, strong)) = overlap_text(p, u, q, v, &n) {
                    push(vec![p, q], text, strong);
                    break;
                }
            }
        }
    }
    out
}

/// What the rows say of bindings `x` of `a` and `y` of `c` overlapping, the first taken as
/// the one the case is about (the press, the hold, the combo); `None` when they do not.
fn overlap_text(a: Control, x: PadBinding, c: Control, y: PadBinding, n: &impl Fn(GamepadButton) -> String) -> Option<(String, bool)> {
    use crate::pad::resolver::held_nature;
    let combo = |m: GamepadButton, k: GamepadButton| format!("{} + {}", n(m), n(k));
    Some(match (x, y) {
        (x, y) if x == y => (format!("{} is also bound to {}: both act.", label(a), label(c)), false),
        (PadBinding::Press(PadInput::Button(p)), PadBinding::Hold(q) | PadBinding::Double(q)) if p == q => {
            let kind = if matches!(y, PadBinding::Hold(_)) { "Hold" } else { "Double-tap" };
            if held_nature(a) {
                (format!("{} can't be held on {}: {kind} {} is {}.", label(a), n(p), n(p), label(c)), true)
            } else {
                (format!("{} acts as {} when let go: {kind} {} is {}.", n(p), label(a), n(p), label(c)), false)
            }
        }
        (PadBinding::Hold(p), PadBinding::Double(q)) if p == q => (format!("{}: hold for {}, double-tap for {}.", n(p), label(a), label(c)), false),
        (PadBinding::Combo { modifier: m, button: k }, y) => {
            let this = combo(m, k);
            match y {
                PadBinding::Press(PadInput::Button(p)) if p == m && held_nature(c) => (format!("{} works {} once held past the Combo window ({this} is {}).", n(m), label(c), label(a)), false),
                PadBinding::Press(PadInput::Button(p)) if p == m => (format!("{} alone acts as {} when let go ({this} is {}).", n(m), label(c), label(a)), false),
                PadBinding::Hold(p) if p == m => (format!("Holding {} too long acts as {} instead of {this} ({}).", n(m), label(c), label(a)), false),
                PadBinding::Double(p) if p == m => (format!("{}: double-tap for {}, or hold it for {this} ({}).", n(m), label(c), label(a)), false),
                PadBinding::Combo { modifier: m2, button: k2 } if m2 == k && k2 == m => (format!("{this} and {} are both bound ({} and {}).", combo(m2, k2), label(a), label(c)), false),
                PadBinding::Press(PadInput::Button(p)) | PadBinding::Hold(p) | PadBinding::Double(p) if p == k => (format!("{} does not act as {} while {} is held ({this} is {}).", n(k), label(c), n(m), label(a)), false),
                PadBinding::Combo { modifier: m2, button: k2 } if m2 == k || k2 == m => (format!("{this} and {} share a button ({} and {}).", combo(m2, k2), label(a), label(c)), false),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Control `c`'s controller row's note while it overlaps another binding: the overlap that
/// matters most (a held control losing its hold first) and how many more there are, short
/// enough for the note's three lines; the log lists them all (`controls: warning: …`).
pub fn overlap_note(b: &Bindings, c: Control) -> Option<String> {
    let mut found: Vec<Overlap> = overlaps(b).into_iter().filter(|o| o.controls.contains(&c)).collect();
    found.sort_by_key(|o| !o.strong);
    let first = found.first()?;
    Some(match found.len() - 1 {
        0 => format!("Warning: {}", first.text),
        n => format!("Warning: {} ({n} more overlap{} with this binding.)", first.text, if n == 1 { "" } else { "s" }),
    })
}

/// Switch the device that works the controls (the Controls tab's first row).
pub fn set_device(world: &mut World, d: InputDevice) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let changed = b.device != d;
    b.device = d;
    // Cancel pending release actions before readers can interpret the device change
    // as a completed tap/selection. Hardware releases remain visible [design, #2200].
    if changed { cancel_input_holds(world); }
    if changed {
        // Pending holds, double taps and combos ([`crate::pad::resolver`]).
        if let Some(mut r) = world.get_resource_mut::<crate::pad::resolver::PadResolver>() {
            r.clear();
        }
    }
    info!("controls: input device {}", d.name());
    store(world);
}

/// Cancel release-triggered actions after a device is lost or input is invalidated.
/// Input backends use this without changing the player's saved device choice.
pub fn cancel_input_holds(world: &mut World) {
    crate::controller_aim::cancel(world);
    if let Some(mut control) = world.get_resource_mut::<crate::control::PlayerControl>() {
        control.cancel_input_holds();
    }
    if let Some(mut grab) = world.get_resource_mut::<crate::grab::GrabState>() {
        // The grab key's key-up may never come either: what is held is let go (#6943).
        grab.let_go();
    }
    if let Some(mut wheel) = world.get_resource_mut::<crate::weapon_wheel::WeaponWheel>() {
        wheel.cancel_input_hold();
    }
    let mut pointers = world.query::<&mut crate::ui_pointer::PointerState>();
    for mut pointer in pointers.iter_mut(world) {
        if *pointer == crate::ui_pointer::PointerState::Pressed {
            *pointer = crate::ui_pointer::PointerState::None;
        }
    }
}

/// Set the Controls opt-out, saved with the device [design, #2200].
pub fn set_automatic_input_switching(world: &mut World, on: bool) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    b.automatic_input_switching = on;
    info!("controls: automatic input switching {}", if on { "on" } else { "off" });
    store(world);
}

/// Turn the controller's rumble on or off (the Controls tab's Rumble row).
pub fn set_rumble(world: &mut World, on: bool) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    b.rumble = on;
    info!("controls: controller rumble {}", if on { "on" } else { "off" });
    store(world);
}

/// Turn the vertical look's inversion on or off (the Controls tab's Invert Y row).
pub fn set_invert_y(world: &mut World, on: bool) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    b.invert_y = on;
    info!("controls: invert Y {}", if on { "on" } else { "off" });
    store(world);
}

/// The Controls tab's Mouse Sensitivity and Stick Sensitivity sliders, as multiples of the
/// game's (`fMouseSensitivity`, the right stick's look speeds): from a twentieth to three
/// times [design: owner 2026-11-03, #1451: NVForever's own range, not the original
/// slider's, to be tuned by playing; the mouse and the stick set apart. #1632: the least
/// lowered from 25% to 5%, as 25% still turned a full circle in about 20 cm at 1600 dpi;
/// 5% is about 100 cm, 100% about 5 cm, 300% about 1.7 cm, reading `fMouseSensitivity` as
/// radians a count (hypothesis, see [`MOUSE_SENSITIVITY`])].
pub const SENSITIVITY_LEAST: f32 = 0.05;
pub const SENSITIVITY_MOST: f32 = 3.0;

/// The sliders' steps in percent [design, #1632]: about a tenth apart (a step changes the
/// turn by about the same share anywhere on the slider), whole percents at the bottom, and
/// the round values the slider had before (50%, 100%, 150%, ...) kept.
pub const SENSITIVITY_STEPS: [u16; 44] = [
    5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 25, 28, 32, 36, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100, 110, 120, 130,
    140, 150, 165, 180, 200, 225, 250, 275, 300,
];

/// `v` raised to `least` when below it (a value read from the INI under the slider's least
/// is clamped, not refused); a hair under is left as it is (an INI's rounding).
fn clamp_to_least(v: f32, least: f32) -> f32 {
    if v < least * (1.0 - 1e-4) {
        least
    } else {
        v
    }
}

/// A sensitivity multiple as the Controls tab shows it: a percentage of the game's.
pub fn sensitivity_text(m: f32) -> String {
    format!("{:.0}%", m * 100.0)
}

/// The index of the step of [`SENSITIVITY_STEPS`] nearest multiple `m` (on the
/// logarithmic scale the meter uses).
fn nearest_step(m: f32) -> usize {
    let at = m.max(SENSITIVITY_LEAST / 2.0).ln();
    let off = |p: u16| (f32::from(p) / 100.0).ln() - at;
    (0..SENSITIVITY_STEPS.len()).min_by(|&a, &b| off(SENSITIVITY_STEPS[a]).abs().total_cmp(&off(SENSITIVITY_STEPS[b]).abs())).unwrap_or(0)
}

/// The sensitivity `steps` of [`SENSITIVITY_STEPS`] from multiple `m` (from the step
/// nearest it), on the steps and in the sliders' range.
pub fn step_sensitivity(m: f32, steps: i32) -> f32 {
    let last = SENSITIVITY_STEPS.len() as i32 - 1;
    let at = (nearest_step(m) as i32 + steps).clamp(0, last);
    f32::from(SENSITIVITY_STEPS[at as usize]) / 100.0
}

/// Multiple `m` as a part of the slider's meter (0 at the least, 1 at the most), on a
/// logarithmic scale so the slow end, where a few percent matter, has room [design,
/// #1632].
pub fn sensitivity_part(m: f32) -> f32 {
    ((m.max(f32::MIN_POSITIVE) / SENSITIVITY_LEAST).ln() / (SENSITIVITY_MOST / SENSITIVITY_LEAST).ln()).clamp(0.0, 1.0)
}

/// The multiple at part `p` of the slider's meter, on the steps.
pub fn sensitivity_at_part(p: f32) -> f32 {
    step_sensitivity(SENSITIVITY_LEAST * (SENSITIVITY_MOST / SENSITIVITY_LEAST).powf(p.clamp(0.0, 1.0)), 0)
}

/// Set the look sensitivity of the device in use to multiple `m` of the game's (the
/// Controls tab's Mouse Sensitivity or Stick Sensitivity); acts at once.
pub fn set_sensitivity(world: &mut World, m: f32) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    if (b.sensitivity() - m).abs() <= 1e-4 {
        return;
    }
    if b.device == InputDevice::Controller {
        b.stick_sensitivity = m;
        info!("controls: stick sensitivity {}", sensitivity_text(m));
    } else {
        b.mouse_sensitivity = m * MOUSE_SENSITIVITY;
        info!("controls: mouse sensitivity {} ({:.4})", sensitivity_text(m), b.mouse_sensitivity);
    }
    store(world);
}

/// Set the Vertical Sensitivity of the device in use to multiple `m` of its horizontal
/// look (the Controls tab's Vertical Sensitivity, on the steps of the sensitivity sliders);
/// acts at once.
pub fn set_vertical(world: &mut World, m: f32) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let i = device_slot(b.device);
    if (b.vertical[i] - m).abs() <= 1e-4 {
        return;
    }
    b.vertical[i] = m;
    info!("controls: {} vertical sensitivity {}", if i == 1 { "stick" } else { "mouse" }, sensitivity_text(m));
    store(world);
}

/// Set the Aim Sensitivity of the device in use to multiple `m` of its unzoomed look (the
/// Controls tab's Aim Sensitivity, on the steps of the sensitivity sliders); acts at once.
pub fn set_aim_sensitivity(world: &mut World, m: f32) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let i = device_slot(b.device);
    if (b.aim[i] - m).abs() <= 1e-4 {
        return;
    }
    b.aim[i] = m;
    info!("controls: {} aim sensitivity {}", if i == 1 { "stick" } else { "mouse" }, sensitivity_text(m));
    store(world);
}

/// Set Pixel Velocity Match for the device in use (`on` = scale ADS sensitivity by Monitor
/// Distance 0% instead of Aim Sensitivity); acts at once.
pub fn set_aim_pixel_velocity(world: &mut World, on: bool) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let i = device_slot(b.device);
    if b.aim_pixel_velocity[i] == on {
        return;
    }
    b.aim_pixel_velocity[i] = on;
    info!("controls: {} aim pixel velocity match {}", if i == 1 { "stick" } else { "mouse" }, if on { "on" } else { "off" });
    store(world);
}

/// Clear `c` (the Controls page's Delete): its key and its mouse button, or with
/// Controller chosen its controller button. A mouse button has no other way off a control
/// but onto another one (#9763).
pub fn clear_binding(world: &mut World, c: Control) {
    if greyed(world, c) {
        return;
    }
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    if b.device == InputDevice::Controller {
        b.set_pad_binding(c, None);
        info!("controls: {} controller button cleared", Bindings::name(c));
        store(world);
        return;
    }
    let was = b.get(c).text();
    b.set(c, Binding::default());
    info!("controls: {} cleared (was {was})", Bindings::name(c));
    cancel_input_holds(world);
    store(world);
}

/// Every control back to the game's default keys, or with Controller chosen its
/// controller buttons (the Controls page's Defaults); the look settings are kept.
pub fn reset(world: &mut World) {
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let d = Bindings::game_defaults();
    if b.device == InputDevice::Controller {
        b.pad = d.pad;
        (b.hold_time, b.double_tap, b.combo_window) = (d.hold_time, d.double_tap, d.combo_window);
        info!("controls: every control back to the game's controller buttons");
    } else {
        b.map = d.map;
        info!("controls: every control back to the game's keys");
    }
    store(world);
}

/// The Controls tab's rows away from the game's defaults ([`Bindings::game_defaults`]),
/// of both devices, in the order of `crate::settings_view::ControlRow::all`: the Changed
/// list's Controls rows [design: #1953 point 6]. A control's key and mouse button and its
/// controller button are each their own row; the sensitivities are compared as the sliders
/// show them (to a ten-thousandth of the game's).
pub fn changed_controls(b: &Bindings) -> Vec<crate::settings_view::ControlRow> {
    use crate::settings_view::ControlRow as R;
    let d = Bindings::game_defaults();
    let same = |row: R| match row {
        R::Device => b.device == d.device,
        R::AutomaticInput => b.automatic_input_switching == d.automatic_input_switching,
        R::Binding(c, InputDevice::KeyboardMouse) => b.get(c) == d.get(c),
        R::Binding(c, InputDevice::Controller) => b.pad_binding(c) == d.pad_binding(c),
        R::HoldTime => (b.hold_time - d.hold_time).abs() <= 1e-4,
        R::DoubleTap => (b.double_tap - d.double_tap).abs() <= 1e-4,
        R::ComboWindow => (b.combo_window - d.combo_window).abs() <= 1e-4,
        R::Invert => b.invert_y == d.invert_y,
        R::Sensitivity(InputDevice::KeyboardMouse) => ((b.mouse_sensitivity - d.mouse_sensitivity) / MOUSE_SENSITIVITY).abs() <= 1e-4,
        R::Sensitivity(InputDevice::Controller) => (b.stick_sensitivity - d.stick_sensitivity).abs() <= 1e-4,
        R::Vertical(dev) => (b.vertical[device_slot(dev)] - d.vertical[device_slot(dev)]).abs() <= 1e-4,
        R::AimPixelVelocity(dev) => b.aim_pixel_velocity[device_slot(dev)] == d.aim_pixel_velocity[device_slot(dev)],
        R::AimSensitivity(dev) => (b.aim[device_slot(dev)] - d.aim[device_slot(dev)]).abs() <= 1e-4,
        R::Rumble => b.rumble == d.rumble,
    };
    R::all().into_iter().filter(|r| !same(*r)).collect()
}

/// Put exactly `rows` of the Controls tab back as the game has them by default (the
/// Changed list's Defaults), each set directly, with no swap: a control's key goes back
/// without moving another control's, every other row is left as it is [design: #1953].
/// Logged and kept in the INI once.
pub fn restore_rows(world: &mut World, rows: &[crate::settings_view::ControlRow]) {
    use crate::settings_view::ControlRow as R;
    if rows.is_empty() {
        return;
    }
    let Some(mut b) = world.get_resource_mut::<Bindings>() else { return };
    let d = Bindings::game_defaults();
    for row in rows {
        match *row {
            R::Device => b.device = d.device,
            R::AutomaticInput => b.automatic_input_switching = d.automatic_input_switching,
            R::Binding(c, InputDevice::KeyboardMouse) => b.set(c, d.get(c)),
            R::Binding(c, InputDevice::Controller) => b.set_pad_binding(c, d.pad_binding(c)),
            R::HoldTime => b.hold_time = d.hold_time,
            R::DoubleTap => b.double_tap = d.double_tap,
            R::ComboWindow => b.combo_window = d.combo_window,
            R::Invert => b.invert_y = d.invert_y,
            R::Sensitivity(InputDevice::KeyboardMouse) => b.mouse_sensitivity = d.mouse_sensitivity,
            R::Sensitivity(InputDevice::Controller) => b.stick_sensitivity = d.stick_sensitivity,
            R::Vertical(dev) => b.vertical[device_slot(dev)] = d.vertical[device_slot(dev)],
            R::AimPixelVelocity(dev) => b.aim_pixel_velocity[device_slot(dev)] = d.aim_pixel_velocity[device_slot(dev)],
            R::AimSensitivity(dev) => b.aim[device_slot(dev)] = d.aim[device_slot(dev)],
            R::Rumble => b.rumble = d.rumble,
        }
    }
    let names: Vec<String> = rows.iter().map(|r| r.name()).collect();
    info!("controls: {} back to the game's", names.join(", "));
    store(world);
}

/// Write `[Controls]` to the INI, keeping its other lines.
fn store(world: &World) {
    let Some(path) = world.get_resource::<crate::settings::SettingsFile>().and_then(|f| f.0.clone()) else { return };
    let Some(b) = world.get_resource::<Bindings>() else { return };
    if let Err(e) = write(&path, b) {
        warn!("controls: not saved: {e}");
    }
}

fn write(path: &Path, b: &Bindings) -> Result<(), String> {
    guard_write(path, None).map_err(|e| e.to_string())?;
    let old = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, with_controls(&old, b)).map_err(|e| format!("{}: {e}", path.display()))
}

/// A text field has the keyboard this frame (the settings page's search while it is open,
/// `crate::pause`): no control reads as pressed or released, so a letter typed there
/// moves, fires or saves nothing [design: #1953]. Set each frame in `PreUpdate`, before
/// the game's input, and still on the frame the field closes.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardCapture(pub bool);

/// A floating engine overlay (such as the shader overlay) owns pointer and keyboard focus
/// while keeping the 3D world running live: gameplay controls read as released/suppressed and
/// the cursor stays free without pausing the game.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayCapture(pub bool);

/// The vanity camera's double tap on the keyboard (module notes; `crate::vanity`), worked out
/// each frame from Vanity Camera's key and mouse button as the controller's binding kinds are
/// (`crate::pad::resolver`) [design, #6536]. While armed (`crate::vanity::Vanity::armed`, the
/// keyboard working the controls), a second press within [`crate::control::DOUBLE_TAP`] of the
/// first is the double tap ([`KeyTaps::double`], down while that press is held), and the first
/// press held that long is a hold ([`KeyTaps::held`], Grab's press where it shares the input,
/// [`ControlInput`]); a single tap is neither. Not armed, neither.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct KeyTaps {
    phase: TapPhase,
    /// Armed this frame.
    pub armed: bool,
    pub double: VirtualButton,
    pub held: VirtualButton,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum TapPhase {
    #[default]
    Idle,
    /// Down, the first press; seconds since it.
    First(f32),
    /// Held past the window, or since before the arming.
    Held,
    /// Up after a first press; seconds since that press.
    Wait(f32),
    /// Down again within the window: the double tap, until it comes up.
    Second,
}

impl KeyTaps {
    /// One frame of `dt` seconds: whether the double tap may act (`armed`), whether the input
    /// is down and went down this frame, and the window, seconds.
    pub fn step(&mut self, armed: bool, pressed: bool, just_pressed: bool, window: f32, dt: f32) {
        use TapPhase::*;
        let phase = match self.phase {
            _ if !armed => Idle,
            Idle if just_pressed => First(0.0),
            Idle if pressed => Held,
            Idle => Idle,
            First(t) if !pressed => Wait(t + dt),
            First(t) if t + dt >= window => Held,
            First(t) => First(t + dt),
            Held if pressed => Held,
            Held => Idle,
            Wait(t) if just_pressed && t + dt <= window => Second,
            Wait(_) if just_pressed => First(0.0),
            Wait(t) if t + dt > window => Idle,
            Wait(t) => Wait(t + dt),
            Second if pressed => Second,
            Second => Idle,
        };
        // A press held from before the arming is a hold already: no fresh press of it.
        let quiet = self.phase == Idle && phase == Held;
        self.double = VirtualButton { pressed: phase == Second, before: self.double.pressed };
        self.held = VirtualButton { pressed: phase == Held, before: self.held.pressed || quiet };
        (self.phase, self.armed) = (phase, armed);
    }
}

/// Step [`KeyTaps`] from Vanity Camera's key and mouse button (`PreUpdate`, after the switching
/// filter, before every reader; `crate::pad::PadPlugin`). With a controller working the
/// controls it is armed only under the Keyboard and Mouse With a Controller tweak, reading the
/// presses as [`ControlInput`] then does.
pub(crate) fn step_key_taps(bindings: Option<Res<Bindings>>, keys: crate::pad::ActionButtons<KeyCode>, mouse: crate::pad::ActionButtons<MouseButton>, vanity: Option<Res<crate::vanity::Vanity>>, time: Res<Time<Real>>, mut taps: ResMut<KeyTaps>) {
    let Some(b) = bindings else { return };
    let v = b.get(Control::VanityCamera);
    let physical = b.device == InputDevice::Controller;
    let pressed = v.key.is_some_and(|k| if physical { keys.physical_pressed(k) } else { keys.pressed(k) }) || v.mouse.is_some_and(|m| if physical { mouse.physical_pressed(m) } else { mouse.pressed(m) });
    let just = v.key.is_some_and(|k| if physical { keys.physical_just_pressed(k) } else { keys.just_pressed(k) }) || v.mouse.is_some_and(|m| if physical { mouse.physical_just_pressed(m) } else { mouse.just_pressed(m) });
    let armed = vanity.is_some_and(|v| v.armed) && (!physical || keys_with_pad());
    taps.step(armed, pressed, just, crate::control::DOUBLE_TAP, time.delta_secs());
}

/// Presses follow [`InputDevice`]; releases query both devices [design, #2200].
/// While the console's free camera flies (`crate::free_cam`) its
/// keys are the camera's: no control reads as pressed; while a text field has the keys
/// ([`KeyboardCapture`]) none reads as pressed or released.
#[derive(SystemParam)]
pub struct ControlInput<'w, 's> {
    pub keys: crate::pad::ActionButtons<'w, KeyCode>,
    pub mouse: crate::pad::ActionButtons<'w, MouseButton>,
    pub bindings: Res<'w, Bindings>,
    pub free_cam: Option<Res<'w, crate::free_cam::FreeCam>>,
    pub pads: crate::pad::ActionPads<'w, 's>,
    pub sticks: Option<Res<'w, crate::pad::StickButtons>>,
    /// The binding kinds worked out this frame (`crate::pad::resolver`).
    pub resolver: Option<Res<'w, crate::pad::resolver::PadResolver>>,
    /// Keys and buttons scripts disabled (DisableKey, DisableControl; task D6).
    pub blocked: Option<Res<'w, crate::script_input::ScriptBlocked>>,
    /// A playing kill camera holds the gameplay controls (`crate::kill_cam`).
    pub kill_cam: Option<Res<'w, crate::kill_cam::KillCam>>,
    /// The Pip-Boy glance's hold on the controls ([`ControlHold`]).
    pub hold: Option<Res<'w, ControlHold>>,
    /// A text field has the keyboard ([`KeyboardCapture`]).
    pub capture: Option<Res<'w, KeyboardCapture>>,
    /// A floating engine overlay holds pointer and keyboard focus ([`OverlayCapture`]).
    pub overlay: Option<Res<'w, OverlayCapture>>,
    pub platform_capture: Option<Res<'w, crate::pad::PlatformInputGate>>,
    pub touch_movement: Option<Res<'w, crate::touch_movement::TouchMovementInput>>,
    pub touch_switch: Option<Res<'w, crate::pad::TouchDeviceSwitch>>,
    /// Photo mode has the keys (`crate::photo_mode`).
    pub photo: Option<Res<'w, crate::photo_mode::PhotoMode>>,
    /// A live tool has the screen (`crate::live_tool`).
    pub live_tool: Option<Res<'w, crate::live_tool::LiveTool>>,
    /// A screen in the world has its controls' keys and buttons ([`AskHold`]), paired with
    /// Code Mods 0.2 per-frame vanilla control intercepts ([`ControlConsumeState`]).
    pub ask: (Option<Res<'w, AskHold>>, Option<Res<'w, crate::codemod_p2b::ControlConsumeState>>),
    /// The vanity camera's double tap on the keyboard ([`KeyTaps`]).
    pub taps: Option<Res<'w, KeyTaps>>,
    /// The controller's classic V.A.T.S. screen holds its own buttons
    /// (`crate::vats_mode::ScreenButtons`, #9251).
    pub screen: Option<Res<'w, crate::vats_mode::ScreenButtons>>,
}

/// A screen in the world (a co-op question: an invitation, shared progress, the story
/// wait's teleport, a match lobby's invitation; the drinking contest) takes its own
/// controls' keys and buttons from the play controls (A is Activate's, B the Pip-Boy's by
/// default): while it is up, and after it goes until they are let go [design
/// 2026-11-22: "A / B while asked"].
///
/// The screens write what they take into [`AskTake`]; [`ControlInput`] reads [`AskHold`],
/// which [`settle_ask_hold`] works out from it at the start of the next frame (a system
/// may then read the controls and take a screen's at once).
#[derive(Resource, Default, Debug)]
pub struct AskHold {
    held: Vec<Control>,
}

/// The screens' controls taken this frame, for [`AskHold`] next frame.
#[derive(Resource, Default, Debug)]
pub struct AskTake {
    asked: Vec<Control>,
}

impl AskTake {
    /// A question is up this frame: Accept and Decline (each screen that asks says so every
    /// frame).
    pub fn ask(&mut self) {
        self.take(&[Control::Accept, Control::Decline]);
    }

    /// A screen up this frame reads controls `cs`.
    pub fn take(&mut self, cs: &[Control]) {
        for c in cs {
            if !self.asked.contains(c) {
                self.asked.push(*c);
            }
        }
    }
}

impl AskHold {

    /// Some screen's inputs are held from the play controls now.
    pub fn held(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether play control `c` is held back: it shares a key, a mouse button or a
    /// controller button with a screen's control taken now.
    pub fn holds(&self, b: &Bindings, c: Control) -> bool {
        if self.held.is_empty() || mode_group(c).is_some() {
            return false;
        }
        let mine = b.get(c);
        let button = |x: Control| match b.pad(x) {
            Some(PadInput::Button(p)) => Some(p),
            _ => None,
        };
        let own = button(c);
        self.held.iter().any(|&a| {
            let x = b.get(a);
            (x.key.is_some() && x.key == mine.key) || (x.mouse.is_some() && x.mouse == mine.mouse) || (own.is_some() && button(a) == own)
        })
    }
}

/// Works out [`AskHold`] for this frame from last frame's screens: what they took, and
/// what is still held down of what they took before.
pub(crate) fn settle_ask_hold(mut a: ResMut<AskHold>, mut t: ResMut<AskTake>, mode: ModeInput) {
    let a = &mut *a;
    let mut held = std::mem::take(&mut t.asked);
    for c in std::mem::take(&mut a.held) {
        if !held.contains(&c) && mode.pressed(c) {
            held.push(c);
        }
    }
    a.held = held;
}

/// What the Pip-Boy glance holds back from the game's controls (`crate::pipboy::glance`):
/// while it is up on a controller, the buttons the wrist inventory takes (the D-pad, X and
/// Y).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlHold {
    pub glance_pad: bool,
    /// The glance is up: its input mode holds every control but walking and the few that
    /// leave the game ([`ControlHold::glance_keeps`]).
    pub glance: bool,
    /// Real-time V.A.T.S. is on (`crate::vats_mode`'s `realtime`): B on a controller leaves
    /// it, so the controls bound to B are held back meanwhile ([`on_button`]) [design: the
    /// fork owner 2026-12-11, "B just leaves VATS"].
    pub pad_back: bool,
}

/// Whether a controller binding acts on `button`: pressed, held, tapped twice, or as a
/// combo's second button.
pub fn on_button(binding: Option<PadBinding>, button: GamepadButton) -> bool {
    match binding {
        Some(PadBinding::Press(PadInput::Button(b)) | PadBinding::Hold(b) | PadBinding::Double(b)) => b == button,
        Some(PadBinding::Combo { button: b, .. }) => b == button,
        _ => false,
    }
}

impl ControlHold {
    /// Whether `c` is held back now; `controller` says a controller works the controls.
    pub fn holds(&self, c: Control, controller: bool) -> bool {
        use Control::*;
        (self.glance_pad && controller && matches!(c, Hotkey1 | AmmoSwap | Hotkey3 | Hotkey4 | ReadyItem | Jump))
            || (self.glance && !Self::glance_keeps(c))
    }

    /// What the glance's input mode leaves to the game: walking (the mouse is free for the pages), the glance
    /// key itself, the Pip-Boy (which takes the arm over), and the keys that leave the game
    /// or save a picture [design]. The glance's own controls are read only by the glance.
    pub fn glance_keeps(c: Control) -> bool {
        use Control::*;
        c.in_glance() || matches!(c, Forward | Back | SlideLeft | SlideRight | Run | AlwaysRun | CrouchSneak | Sprint | Jump | PipBoyGlance | MenuMode | Console | Screenshot | ExitToMainMenu | ExitGame | QuickSave | QuickLoad | ToggleMenus | HideHud | ToggleVisualPreset)
    }
}

/// The player's Keyboard and Mouse With a Controller tweak: with the controller as the
/// input device, the play controls' keys and mouse buttons (and the mouse's look) work
/// too; menus keep the device's [design: docs/design/tweaks.md]. Set by `crate::tweaks`.
static KEYS_WITH_PAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_keys_with_pad(on: bool) {
    KEYS_WITH_PAD.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn keys_with_pad() -> bool {
    KEYS_WITH_PAD.load(std::sync::atomic::Ordering::Relaxed)
}

/// A screen's own controls read ([`mode_group`]): its key or mouse button and its
/// controller button, both whatever the device in use, as the screen reads them itself
/// (it holds the play controls meanwhile); a stick direction counts while pushed.
#[derive(SystemParam)]
pub struct ModeInput<'w, 's> {
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    mouse: Option<Res<'w, ButtonInput<MouseButton>>>,
    pub bindings: Option<Res<'w, Bindings>>,
    pub pads: crate::pad::ActionPads<'w, 's>,
    pub sticks: Option<Res<'w, crate::pad::StickButtons>>,
}

/// The game's bindings, for a screen read where no [`Bindings`] is in the world (tests).
static DEFAULT_BINDINGS: std::sync::LazyLock<Bindings> = std::sync::LazyLock::new(Bindings::game_defaults);

impl ModeInput<'_, '_> {
    fn of(&self, c: Control) -> (Binding, Option<PadInput>) {
        let b = self.bindings.as_deref().unwrap_or(&DEFAULT_BINDINGS);
        (b.get(c), b.pad(c))
    }

    fn ask(&self, c: Control, ask: Ask) -> bool {
        let (b, p) = self.of(c);
        let key = b.key.zip(self.keys.as_deref()).is_some_and(|(k, keys)| match ask {
            Ask::Pressed => keys.pressed(k),
            Ask::JustPressed => keys.just_pressed(k),
            Ask::JustReleased => keys.just_released(k),
        });
        let mouse = b.mouse.zip(self.mouse.as_deref()).is_some_and(|(m, mouse)| match ask {
            Ask::Pressed => mouse.pressed(m),
            Ask::JustPressed => mouse.just_pressed(m),
            Ask::JustReleased => mouse.just_released(m),
        });
        let pad = match p {
            Some(PadInput::Button(x)) => self.pads.iter().any(|g| match ask {
                Ask::Pressed => g.pressed(x),
                Ask::JustPressed => g.just_pressed(x),
                Ask::JustReleased => g.just_released(x),
            }),
            Some(PadInput::Stick(d)) => self.sticks.as_ref().is_some_and(|s| match ask {
                Ask::Pressed => s.pressed(d),
                Ask::JustPressed => s.just_pressed(d),
                Ask::JustReleased => s.just_released(d),
            }),
            None => false,
        };
        key || mouse || pad
    }

    pub fn pressed(&self, c: Control) -> bool {
        self.ask(c, Ask::Pressed)
    }

    pub fn just_pressed(&self, c: Control) -> bool {
        self.ask(c, Ask::JustPressed)
    }

    pub fn just_released(&self, c: Control) -> bool {
        self.ask(c, Ask::JustReleased)
    }

    /// The first of `cs` gone down this frame.
    pub fn first_just_pressed(&self, cs: &[Control]) -> Option<usize> {
        cs.iter().position(|c| self.just_pressed(*c))
    }

    /// A key gone down this frame, bound or not (Esc, which no control takes; a screen's
    /// second key for a control, as Enter beside Space).
    pub fn key_just_pressed(&self, k: KeyCode) -> bool {
        self.keys.as_deref().is_some_and(|keys| keys.just_pressed(k))
    }

    /// A key held, bound or not (Shift, which turns Tab back).
    pub fn key_pressed(&self, k: KeyCode) -> bool {
        self.keys.as_deref().is_some_and(|keys| keys.pressed(k))
    }

    /// A controller works the controls.
    pub fn controller(&self) -> bool {
        self.bindings.as_deref().is_some_and(|b| b.device == InputDevice::Controller)
    }
}

/// Minigame menus' numbered choices, in order.
pub const GAME_CHOICES: [Control; 5] = [Control::GameChoice1, Control::GameChoice2, Control::GameChoice3, Control::GameChoice4, Control::GameChoice5];

/// What a screen's hint names for its control `c` on the device in use (`Tab`, `B`), as
/// [`publish_mode_names`] last saw the bindings; the game's key before then.
pub fn mode_key(c: Control) -> String {
    let names = MODE_NAMES.read().unwrap_or_else(|e| e.into_inner());
    match names.iter().find(|(k, _)| *k == c) {
        Some((_, n)) => n.clone(),
        None => shown_name(&DEFAULT_BINDINGS, c),
    }
}

fn shown_name(b: &Bindings, c: Control) -> String {
    match (b.device, b.pad(c)) {
        (InputDevice::Controller, Some(p)) => crate::pad::pad_shown(p).to_string(),
        _ => {
            let x = b.get(c);
            x.key.and_then(key_name).map(String::from).or_else(|| x.mouse.map(mouse_name)).unwrap_or_else(|| "?".into())
        }
    }
}

static MODE_NAMES: std::sync::RwLock<Vec<(Control, String)>> = std::sync::RwLock::new(Vec::new());

/// The screens' hints name the controller's buttons ([`publish_mode_names`]).
static MODE_PAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A screen's hint for control `c`: `Tab) Leave`, `B) Leave`.
pub fn hint(c: Control, label: &str) -> String {
    format!("{}) {label}", mode_key(c))
}

/// How a minigame's aim and throw are worked, for its help line: the mouse and Minigame
/// Throw's key, or the right stick and its button.
pub fn aim_hint(throw: &str) -> String {
    if MODE_PAD.load(std::sync::atomic::Ordering::Relaxed) {
        format!("Aim with the right stick, hold {} to {throw}", mode_key(Control::GameThrow))
    } else {
        format!("Aim with the mouse, hold {} to {throw}", mode_key(Control::GameThrow))
    }
}

/// Keeps [`mode_key`]'s names up to date with the bindings (the screens draw their hints
/// from plain text).
pub(crate) fn publish_mode_names(bindings: Option<Res<Bindings>>, mut last: Local<Option<(InputDevice, crate::pad::Labels)>>) {
    let Some(b) = bindings else { return };
    let now = (b.device, crate::pad::pad_labels());
    if !b.is_changed() && *last == Some(now) {
        return;
    }
    *last = Some(now);
    let names: Vec<(Control, String)> = SCREEN_CONTROLS.iter().map(|c| (*c, shown_name(&b, *c))).collect();
    *MODE_NAMES.write().unwrap_or_else(|e| e.into_inner()) = names;
    MODE_PAD.store(b.device == InputDevice::Controller, std::sync::atomic::Ordering::Relaxed);
}

/// How a controller input is asked about.
#[derive(Clone, Copy)]
enum Ask {
    Pressed,
    JustPressed,
    JustReleased,
}

/// The controller buttons control `c`'s binding uses; a split control still on its
/// built-in hold ([`SPLITS`]) uses its original control's.
pub(crate) fn pad_buttons_of(b: &Bindings, c: Control) -> (Control, Vec<GamepadButton>) {
    let own = match b.pad_binding(c) {
        Some(PadBinding::BuiltIn) => SPLITS.iter().find(|(s, _, _)| *s == c).and_then(|(_, _, o)| *o).unwrap_or(c),
        _ => c,
    };
    let buttons = match b.pad_binding(own) {
        Some(PadBinding::Press(PadInput::Button(x)) | PadBinding::Hold(x) | PadBinding::Double(x)) => vec![x],
        Some(PadBinding::Combo { modifier, button }) => vec![modifier, button],
        _ => Vec::new(),
    };
    (own, buttons)
}

/// Scripts closed control `c` on the controller: DisableControl of it (of its original
/// control, for a split on its built-in hold), or DisableButton of a button its binding
/// uses [documented: DisableControl, "with JIP they also cover a controller";
/// DisableButton; docs/spec-notes/ext-input.md §3, §3a; #8723]. DisableKey names a
/// keyboard scancode and is left to the keyboard [hypothesis: the pages say nothing of a
/// controller for it; docs/handoff/observer-checks/8723-disabled-activate-on-a-controller.md].
pub(crate) fn script_closes_pad(b: &Bindings, blocked: &crate::script_input::ScriptBlocked, c: Control) -> bool {
    let (own, buttons) = pad_buttons_of(b, c);
    blocked.controls.contains(&c) || blocked.controls.contains(&own) || buttons.into_iter().any(|x| blocked.pad_button(x))
}

/// Existing controller held-state rule, also used by script control events. No
/// gameplay/script blocking is applied here (control-input-events.md).
/// [`pad_binding_held`] for control `c`, its binding's kind worked out
/// (`crate::pad::resolver`): the script control events see a combo's control, not the
/// button it used up.
pub(crate) fn pad_control_held(b: &Bindings, c: Control, resolver: Option<&crate::pad::resolver::PadResolver>, pads: &crate::pad::ActionPads, sticks: Option<&crate::pad::StickButtons>) -> bool {
    if let Some(v) = resolver.and_then(|r| r.get(c)) {
        return v.pressed;
    }
    match b.pad_binding(c) {
        Some(PadBinding::Press(p)) => pad_binding_held(Some(p), pads, sticks),
        _ => false,
    }
}

pub(crate) fn pad_binding_held(binding: Option<PadInput>, pads: &crate::pad::ActionPads, sticks: Option<&crate::pad::StickButtons>) -> bool {
    match binding {
        Some(PadInput::Button(b)) => pads.iter().any(|g| g.pressed(b)),
        Some(PadInput::Stick(d)) => sticks.is_some_and(|s| s.pressed(d) && pads.iter().any(|g| d.amount(g.left_stick()) >= crate::pad::STICK_PRESS)),
        None => false,
    }
}

impl ControlInput<'_, '_> {
    /// The free camera, photo mode, a live tool or a text field has the keys.
    pub fn suppressed(&self) -> bool {
        self.free_cam.as_ref().is_some_and(|f| f.active) || self.photo.as_ref().is_some_and(|p| p.on) || self.live_tool_holds() || self.captured()
    }

    /// A live tool has the screen, or closed this frame (`crate::live_tool`).
    pub fn live_tool_holds(&self) -> bool {
        self.live_tool.as_ref().is_some_and(|t| t.holds())
    }

    /// The one control the free camera leaves to the player: the Pip-Boy glance (G by the player's binding), so the
    /// glance can be raised while the camera watches from outside. Its menu stops the camera flying
    /// (`crate::free_cam::fly`: no other menu open), so the player then walks with W, A, S and D while the
    /// camera stays where it was put, and G puts it down and the camera flies on [design, #5023].
    /// Photo mode, a live tool and a text field keep every key.
    pub fn free_cam_passes(&self, c: Control) -> bool {
        c == Control::PipBoyGlance && self.free_cam.as_ref().is_some_and(|f| f.active) && !self.photo.as_ref().is_some_and(|p| p.on) && !self.live_tool_holds() && !self.captured()
    }

    /// A text field or floating engine overlay holds input focus ([`KeyboardCapture`], [`OverlayCapture`]).
    pub fn captured(&self) -> bool {
        self.capture.as_ref().is_some_and(|c| c.0)
            || self.overlay.as_ref().is_some_and(|o| o.0)
            || self.platform_capture.as_ref().is_some_and(|p| !p.allows_actions())
    }

    /// A playing kill camera holds `c`: every control but those that open a menu or
    /// save, so the game can still be paused or left (`crate::kill_cam`, module notes).
    pub fn held(&self, c: Control) -> bool {
        self.held_by_game(c) || self.ask.1.as_ref().is_some_and(|m| m.is_consumed(c))
    }

    /// [`Self::held`] but for a code mod's consumption: what holds `c` from everyone,
    /// the mod that consumed it included.
    pub(crate) fn wheel_consumed(&self, delta: f32) -> bool {
        self.ask.1.as_ref().is_some_and(|m| m.wheel_consumed(delta))
    }

    fn held_by_game(&self, c: Control) -> bool {
        (self.kill_cam.as_ref().is_some_and(|k| k.active())
            && !matches!(c, Control::MenuMode | Control::Rest | Control::QuickSave | Control::QuickLoad)
            // The player's tweak leaves walking and running (docs/design/tweaks.md).
            && !(crate::kill_cam::move_during() && matches!(c, Control::Forward | Control::Back | Control::SlideLeft | Control::SlideRight | Control::Run | Control::AlwaysRun | Control::AutoMove)))
            // The glance's own buttons on a controller ([`ControlHold`]).
            || self.hold.as_ref().is_some_and(|h| h.holds(c, self.controller()))
            || self.hold.as_ref().is_some_and(|h| h.pad_back && self.controller() && on_button(self.bindings.pad_binding(c), GamepadButton::East))
            || self.ask.0.as_ref().is_some_and(|a| a.holds(&self.bindings, c))
            // The controller's classic V.A.T.S. screen's own buttons (#9251).
            || self.screen.as_ref().is_some_and(|s| s.holds(&self.bindings, c))
    }

    /// A controller works the controls.
    pub fn controller(&self) -> bool {
        self.bindings.device == InputDevice::Controller
    }

    /// A platform-owned action may act through its current keyboard/mouse binding.
    /// It still obeys device selection, capture and script-disabled inputs.
    pub fn virtual_action_allowed(&self, control: Control) -> bool {
        if self.controller() || self.suppressed() || self.held(control) {
            return false;
        }
        let binding = self.bindings.get(control);
        // Touch uses the primary key when present, otherwise its mouse binding.
        // A disabled primary must not be bypassed via an unused secondary binding.
        if let Some(key) = binding.key { self.open_key(key) }
        else { binding.mouse.is_some_and(|button| self.open_button(button)) }
    }

    /// Derived physical stick edges with the switching crossing filtered [design, #2200].
    pub fn stick_buttons(&self) -> Option<crate::pad::StickButtons> {
        self.sticks.as_ref().map(|s| self.pads.filter_sticks(s))
    }

    /// Scripts closed `c` on the controller ([`script_closes_pad`]), or closed the press
    /// its button is still in ([`crate::script_input::ScriptBlocked::pad_latched`]). Only
    /// the press: a release still reaches the controls, as a disabled key's does.
    fn pad_script_closed(&self, c: Control) -> bool {
        self.blocked.as_deref().is_some_and(|b| b.pad_latched.contains(&c) || script_closes_pad(&self.bindings, b, c))
    }

    fn pad_is(&self, c: Control, ask: Ask) -> bool {
        if !matches!(ask, Ask::JustReleased) && self.pad_script_closed(c) {
            return false;
        }
        // A hold, a double tap, a combo, or a press sharing its button: as worked out.
        if let Some(v) = self.resolver.as_ref().and_then(|r| r.get(c)) {
            return match ask {
                Ask::Pressed => v.pressed,
                Ask::JustPressed => v.just_pressed(),
                Ask::JustReleased => v.just_released(),
            };
        }
        let Some(PadBinding::Press(p)) = self.bindings.pad_binding(c) else { return false };
        if matches!(ask, Ask::Pressed) {
            return pad_binding_held(Some(p), &self.pads, self.sticks.as_deref());
        }
        match Some(p) {
            Some(PadInput::Button(b)) => self.pads.iter().any(|g| match ask {
                Ask::Pressed => g.pressed(b),
                Ask::JustPressed => g.just_pressed(b),
                Ask::JustReleased => g.just_released(b),
            }),
            Some(PadInput::Stick(d)) => self.sticks.as_ref().is_some_and(|s| match ask {
                Ask::Pressed => s.pressed(d) && self.pads.iter().any(|g| d.amount(g.left_stick()) >= crate::pad::STICK_PRESS),
                Ask::JustPressed => s.just_pressed(d) && self.pads.iter().any(|g| d.amount(g.left_stick()) >= crate::pad::STICK_PRESS),
                Ask::JustReleased => s.just_released(d),
            }),
            None => false,
        }
    }

    /// Controller gesture ownership excludes physical keyboard/mouse contributions
    /// admitted by Keys With Pad. It retains the same device/action/capture gates.
    pub(crate) fn pad_pressed(&self, c:Control)->bool {
        self.controller() && !self.suppressed() && !self.held(c) && self.pad_is(c,Ask::Pressed)
    }
    pub(crate) fn pad_just_pressed(&self, c:Control)->bool {
        self.controller() && !self.suppressed() && !self.held(c) && self.pad_is(c,Ask::JustPressed)
    }

    /// The left stick (x right, y forward) when the controller works the controls and
    /// the movement controls are on the stick.
    pub fn move_stick(&self) -> Option<Vec2> {
        let on_stick = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight].iter().all(|&c| matches!(self.bindings.pad(c), Some(PadInput::Stick(_))));
        (self.controller() && on_stick && !self.suppressed() && !self.held(Control::Forward)).then(|| crate::pad::stick(&self.pads, true))
    }

    /// A movement key or button as a code mod's own move axes read it: a control a mod
    /// consumed is kept from the game's walking, not from the mod (#8116).
    pub fn digital_movement_for_mods(&self, c: Control) -> bool {
        if !matches!(c, Control::Forward | Control::Back | Control::SlideLeft | Control::SlideRight)
            || self.suppressed()
            || self.held_by_game(c)
        {
            return false;
        }
        if self.controller() {
            return self.pad_is(c, Ask::Pressed) || (keys_with_pad() && self.keys_pressed(c));
        }
        self.keys_pressed(c)
    }

    /// [`Self::move_stick`] as a code mod's own move axes read it (#8116).
    pub fn move_stick_for_mods(&self) -> Option<Vec2> {
        let on_stick = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight].iter().all(|&c| matches!(self.bindings.pad(c), Some(PadInput::Stick(_))));
        (self.controller() && on_stick && !self.suppressed() && !self.held_by_game(Control::Forward)).then(|| crate::pad::stick(&self.pads, true))
    }

    /// Digital movement for player arbitration: analog must not quantize itself.
    pub fn digital_movement_pressed(&self, c: Control) -> bool {
        matches!(c, Control::Forward | Control::Back | Control::SlideLeft | Control::SlideRight) && self.button_pressed(c)
    }

    pub fn touch_movement_pressed(&self, c: Control) -> bool { self.touch_direction(c, Ask::Pressed) }

    fn touch_direction(&self, c: Control, ask: Ask) -> bool {
        if !matches!(c, Control::Forward | Control::Back | Control::SlideLeft | Control::SlideRight) { return false; }
        let amount = |v: Vec2| match c {
            Control::Forward => v.y, Control::Back => -v.y,
            Control::SlideRight => v.x, Control::SlideLeft => -v.x, _ => 0.0,
        };
        let Some(sample) = self.touch_movement.as_deref() else { return false };
        let current = amount(sample.admitted(self, self.touch_switch.as_deref())) > 0.0001;
        let previous = crate::touch_movement::TouchMovementInput { axes: sample.previous_axes, ..default() };
        let previous = amount(previous.admitted(self, self.touch_switch.as_deref())) > 0.0001;
        match ask { Ask::Pressed => current, Ask::JustPressed => current && !previous, Ask::JustReleased => previous && !current }
    }

    pub fn pressed(&self, c: Control) -> bool { self.button_pressed(c) || self.touch_direction(c, Ask::Pressed) }

    fn button_pressed(&self, c: Control) -> bool {
        if self.suppressed() || self.held(c) {
            return false;
        }
        if self.controller() {
            return self.pad_is(c, Ask::Pressed) || (keys_with_pad() && self.keys_pressed(c));
        }
        self.keys_pressed(c)
    }

    fn keys_pressed(&self, c: Control) -> bool {
        if self.controller() { return self.physical_pressed(c); }
        let b = self.bindings.get(c);
        b.key.is_some_and(|k| self.open_key(k) && self.tapped(c, true).map_or_else(|| self.keys.pressed(k), |v| v.pressed))
            || b.mouse.is_some_and(|m| self.open_button(m) && self.tapped(c, false).map_or_else(|| self.mouse.pressed(m), |v| v.pressed))
    }

    /// [`KeyTaps`]' say on `c`'s key (`key`) or mouse button: Vanity Camera's always (its input
    /// acts only on its double tap), Grab's where it shares Vanity Camera's while armed (a hold
    /// of it); `None`: the key or button as it is.
    fn tapped(&self, c: Control, key: bool) -> Option<VirtualButton> {
        let t = self.taps.as_deref();
        match c {
            Control::VanityCamera => Some(t.map_or_else(VirtualButton::default, |t| t.double)),
            Control::Grab => {
                let t = t.filter(|t| t.armed)?;
                let (g, v) = (self.bindings.get(Control::Grab), self.bindings.get(Control::VanityCamera));
                let same = if key { g.key.is_some() && g.key == v.key } else { g.mouse.is_some() && g.mouse == v.mouse };
                same.then_some(t.held)
            }
            _ => None,
        }
    }

    /// Only existing raw keyboard/mouse provenance, never a pad or virtual touch.
    /// Callers choose device eligibility; script, platform and capture gates remain.
    pub fn physical_pressed(&self, c:Control)->bool { self.physical_is(c,Ask::Pressed) }
    pub fn physical_just_pressed(&self, c:Control)->bool { self.physical_is(c,Ask::JustPressed) }
    pub fn physical_just_released(&self, c:Control)->bool {
        self.physical_is(c,Ask::JustReleased) && !self.physical_pressed(c)
    }
    pub fn physical_mouse_pressed(&self, mouse:MouseButton)->bool {
        !self.suppressed() && self.open_button(mouse) && self.mouse.physical_pressed(mouse)
    }
    fn physical_is(&self,c:Control,ask:Ask)->bool {
        if self.suppressed() || self.held(c) {return false;}
        let b=self.bindings.get(c);
        b.key.is_some_and(|k|self.open_key(k) && match (self.tapped(c, true), ask) {
            (Some(v), ask)=>virtual_is(v, ask),
            (None, Ask::Pressed)=>self.keys.physical_pressed(k),
            (None, Ask::JustPressed)=>self.keys.physical_just_pressed(k),
            (None, Ask::JustReleased)=>self.keys.physical_just_released(k),
        }) || b.mouse.is_some_and(|m|self.open_button(m) && match (self.tapped(c, false), ask) {
            (Some(v), ask)=>virtual_is(v, ask),
            (None, Ask::Pressed)=>self.mouse.physical_pressed(m),
            (None, Ask::JustPressed)=>self.mouse.physical_just_pressed(m),
            (None, Ask::JustReleased)=>self.mouse.physical_just_released(m),
        })
    }

    fn open_key(&self, k: KeyCode) -> bool {
        !self.blocked.as_ref().is_some_and(|b| b.keys.contains(&k))
    }

    fn open_button(&self, m: MouseButton) -> bool {
        !self.blocked.as_ref().is_some_and(|b| b.mouse.contains(&m))
    }

    pub fn just_pressed(&self, c: Control) -> bool {
        if (self.suppressed() && !self.free_cam_passes(c)) || self.held(c) {
            return false;
        }
        let b = self.bindings.get(c);
        let keys = || {
            b.key.is_some_and(|k| self.open_key(k) && self.tapped(c, true).map_or_else(|| self.keys.just_pressed(k), VirtualButton::just_pressed))
                || b.mouse.is_some_and(|m| self.open_button(m) && self.tapped(c, false).map_or_else(|| self.mouse.just_pressed(m), VirtualButton::just_pressed))
        };
        if self.controller() {
            return self.pad_is(c, Ask::JustPressed) || (keys_with_pad() && self.physical_just_pressed(c));
        }
        keys() || self.touch_direction(c, Ask::JustPressed)
    }

    /// Released this frame, and neither of its inputs is still down.
    pub fn just_released(&self, c: Control) -> bool {
        if self.held(c) || self.captured() {
            return false;
        }
        let b = self.bindings.get(c);
        let released = self.touch_direction(c, Ask::JustReleased)
            || self.pad_is(c, Ask::JustReleased)
            || b.key.is_some_and(|k| self.tapped(c, true).map_or_else(|| self.keys.just_released(k), VirtualButton::just_released))
            || b.mouse.is_some_and(|m| self.tapped(c, false).map_or_else(|| self.mouse.just_released(m), VirtualButton::just_released));
        released && !self.pressed(c)
    }
}

/// A worked-out button ([`KeyTaps`]) asked about as a key is.
fn virtual_is(v: VirtualButton, ask: Ask) -> bool {
    match ask {
        Ask::Pressed => v.pressed,
        Ask::JustPressed => v.just_pressed(),
        Ask::JustReleased => v.just_released(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dik_page_navigation_keys() {
        assert_eq!(super::dik_key(0xC9), Some(bevy::prelude::KeyCode::PageUp));
        assert_eq!(super::dik_key(0xD1), Some(bevy::prelude::KeyCode::PageDown));
    }

    use super::*;

    /// The launcher warns about the developer's refresh key by this table (#8186).
    #[test]
    fn the_shared_default_keys_are_the_games() {
        let games: Vec<(&str, &str)> = GAME_CONTROLS
            .iter()
            .filter(|(c, _, _)| !PAD_ONLY.contains(c))
            .map(|&(_, name, v)| (name, Binding::from_ini(v).key.and_then(key_name).unwrap_or("")))
            .collect();
        assert_eq!(nvf_settings_layout::codemod_dev::DEFAULT_CONTROL_KEYS, games);
        for name in nvf_settings_layout::codemod_dev::KEY_NAMES {
            assert!(matches!(parse_input(name), Some(Input::Key(_))), "{name}");
        }
    }

    #[test]
    fn the_games_buttons_overlap_nowhere_and_each_overlap_is_told() {
        use GamepadButton::*;
        let b = Bindings::game_defaults();
        assert_eq!(overlaps(&b), Vec::new(), "the defaults warn of nothing");
        // A press sharing its button with a double tap: Ready Item needs its hold.
        let mut b = Bindings::game_defaults();
        b.rebind_pad_binding(Control::HolsterWeapon, PadBinding::Double(West));
        let o = overlaps(&b);
        assert!(o.iter().any(|o| o.strong && o.controls.contains(&Control::ReadyItem) && o.controls.contains(&Control::HolsterWeapon)), "{o:?}");
        // A combo on Activate's button (LB + A).
        let mut b = Bindings::game_defaults();
        b.rebind_pad_binding(Control::ToggleLight, PadBinding::Combo { modifier: LeftTrigger, button: South });
        let o = overlaps(&b);
        assert!(o.iter().any(|o| o.text.contains("does not act as") && o.controls.contains(&Control::Activate)), "{o:?}");
        // The same binding twice with the Duplicate Binds tweak: both act; without it, a swap.
        let mut b = Bindings::game_defaults();
        b.allow_duplicates = true;
        b.rebind_pad_binding(Control::Rest, PadBinding::Hold(North));
        b.rebind_pad_binding(Control::Vats, PadBinding::Hold(North));
        assert!(overlaps(&b).iter().any(|o| o.text.contains("both act")));
        let mut b = Bindings::game_defaults();
        b.rebind_pad_binding(Control::Rest, PadBinding::Hold(North));
        assert_eq!(b.rebind_pad_binding(Control::Vats, PadBinding::Hold(North)), vec![Control::Rest]);
    }

    #[test]
    fn a_rows_warning_fits_the_note_and_puts_a_lost_hold_first() {
        use GamepadButton::*;
        let mut b = Bindings::game_defaults();
        // Toggle Light on LB + A: LB is Toggle POV's (and Orbit Camera's built-in hold), A is
        // Activate's: several overlaps on one row.
        b.rebind_pad_binding(Control::ToggleLight, PadBinding::Combo { modifier: LeftTrigger, button: South });
        b.rebind_pad_binding(Control::HolsterWeapon, PadBinding::Double(West));
        for c in [Control::ToggleLight, Control::HolsterWeapon, Control::ReadyItem, Control::Activate] {
            let note = overlap_note(&b, c).unwrap_or_else(|| panic!("{c:?} overlaps"));
            assert!(note.starts_with("Warning: ") && note.chars().count() <= 200, "{c:?}: {note}");
        }
        assert!(overlap_note(&b, Control::HolsterWeapon).unwrap().contains("can't be held"), "the lost hold is told first");
        assert_eq!(overlap_note(&b, Control::Jump), None);
    }

    #[test]
    fn pipboy_hold() {
        let none = ControlHold::default();
        assert!(!none.holds(Control::Forward, false) && !none.holds(Control::Hotkey1, true));
        let pad = ControlHold { glance_pad: true, ..default() };
        assert!(pad.holds(Control::Hotkey1, true) && pad.holds(Control::Jump, true));
        assert!(!pad.holds(Control::Hotkey1, false), "the keyboard keeps its hotkeys");
        assert!(!pad.holds(Control::Forward, true), "the glance walks on");
    }

    #[test]
    fn real_time_vats_holds_back_what_is_bound_to_b() {
        use GamepadButton::{East, North, South};
        assert!(on_button(Some(PadBinding::Press(PadInput::Button(East))), East));
        assert!(on_button(Some(PadBinding::Hold(East)), East));
        assert!(on_button(Some(PadBinding::Double(East)), East));
        assert!(on_button(Some(PadBinding::Combo { modifier: North, button: East }), East));
        assert!(!on_button(Some(PadBinding::Combo { modifier: East, button: South }), East), "B only held as a modifier");
        assert!(!on_button(Some(PadBinding::Press(PadInput::Button(South))), East));
        assert!(!on_button(Some(PadBinding::BuiltIn), East));
        assert!(!on_button(None, East));
    }

    #[test]
    fn automatic_input_switching_round_trips_and_legacy_devices_keep_their_meaning() {
        for device in [InputDevice::KeyboardMouse, InputDevice::Controller] {
            let mut b = Bindings::default();
            let mut bad = Vec::new();
            read_controls(&format!("[Controls]\nInput Device={}\n", device.name()), &mut b, &mut bad);
            assert_eq!(b.device, device);
            assert!(b.automatic_input_switching);
            b.automatic_input_switching = false;
            let text = with_controls("", &b);
            let mut back = Bindings::default();
            assert_eq!(read_controls(&text, &mut back, &mut bad).0, LINES);
            assert_eq!(back.device, device);
            assert!(!back.automatic_input_switching);
            assert!(bad.is_empty());
            read_controls("[Controls]\nAutomatic Input Switching=bad\n", &mut back, &mut bad);
            assert!(!back.automatic_input_switching);
            assert_eq!(bad.len(), 1);
        }
        use crate::settings_view::ControlRow;
        let mut app = App::new();
        app.init_resource::<Bindings>();
        set_automatic_input_switching(app.world_mut(), false);
        assert_eq!(changed_controls(app.world().resource::<Bindings>()), [ControlRow::AutomaticInput]);
        restore_rows(app.world_mut(), &[ControlRow::AutomaticInput]);
        assert!(changed_controls(app.world().resource::<Bindings>()).is_empty());
    }

    #[test]
    fn the_sensitivity_steps_within_its_range() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert_eq!(sensitivity_text(1.0), "100%");
        assert!(near(step_sensitivity(1.0, 1), 1.1));
        assert!(near(step_sensitivity(1.0, -2), 0.9));
        assert!(near(step_sensitivity(1.0, -100), 0.05), "not under a twentieth");
        assert!(near(step_sensitivity(1.0, 100), 3.0), "not past three times");
        assert!(near(step_sensitivity(0.05, 1), 0.06), "whole percents at the bottom");
        // A value from the INI off the steps is brought onto them.
        assert!(near(step_sensitivity(1.03, 0), 1.0) && near(step_sensitivity(1.063, 0), 1.1), "the nearest on the log scale");
        assert!(near(step_sensitivity(0.0001, 0), 0.05) && near(step_sensitivity(9.0, -1), 2.75));
        assert!(near(sensitivity_part(0.05), 0.0) && near(sensitivity_part(3.0), 1.0));
        assert!(near(sensitivity_part(0.01), 0.0) && near(sensitivity_part(0.0), 0.0));
        assert!(near(sensitivity_at_part(sensitivity_part(1.5)), 1.5));
        assert!(near(sensitivity_at_part(2.0), 3.0), "a drag past the meter's end stops at the most");
        assert!(near(sensitivity_at_part(-1.0), 0.05));
        // The values the slider had before are still steps (the smoke scenarios use them).
        for p in [25, 50, 100, 150, 200, 300] {
            assert!(SENSITIVITY_STEPS.contains(&p), "{p}");
        }
        // The mouse's and the stick's are kept apart.
        let mut b = Bindings::game_defaults();
        b.mouse_sensitivity = 0.003;
        assert!(near(b.sensitivity(), 1.5));
        b.device = InputDevice::Controller;
        assert!(near(b.sensitivity(), 1.0));
        let mut bad = vec![];
        let mut back = Bindings::game_defaults();
        let (_, changed) = read_controls(&ini_set(&with_controls("", &b), PAD_SECTION, STICK_SENSITIVITY_KEY, "2.00"), &mut back, &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
        assert!(near(back.stick_sensitivity, 2.0) && near(back.mouse_sensitivity, 0.003), "{changed:?}");
    }

    /// #2201: each device's Vertical Sensitivity is kept in the INI and read back apart; an
    /// INI written before it (no such lines) reads as 1, the look as before.
    #[test]
    fn the_vertical_sensitivities_are_kept_apart_and_missing_lines_read_as_one() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let mut b = Bindings::game_defaults();
        assert_eq!(b.vertical, [1.0, 1.0]);
        b.vertical = [0.8, 1.2];
        assert!(near(b.vertical_sensitivity(), 0.8));
        b.device = InputDevice::Controller;
        assert!(near(b.vertical_sensitivity(), 1.2));
        let text = with_controls("", &b);
        assert!(text.contains("Mouse Vertical Sensitivity=0.80") && text.contains("Stick Vertical Sensitivity=1.20"), "{text}");
        let (mut back, mut bad) = (Bindings::game_defaults(), vec![]);
        let (found, changed) = read_controls(&text, &mut back, &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(found, LINES);
        assert!(near(back.vertical[0], 0.8) && near(back.vertical[1], 1.2), "{changed:?}");
        assert!(changed.contains(&"Mouse Vertical Sensitivity 0.8".to_string()) && changed.contains(&"[Controller] Stick Vertical Sensitivity 1.2".to_string()), "{changed:?}");
        // Without the lines: 1 each, and two lines fewer found (written at the start).
        let old: String = text.lines().filter(|l| !l.contains("Vertical Sensitivity")).map(|l| format!("{l}\n")).collect();
        let mut back = Bindings::game_defaults();
        let (found, _) = read_controls(&old, &mut back, &mut bad);
        assert_eq!((found, back.vertical), (LINES - 2, [1.0, 1.0]));
        // Below the slider's least: clamped; not a number: refused.
        let low = ini_set(&ini_set(&text, SECTION, "Mouse Vertical Sensitivity", "0.01"), PAD_SECTION, "Stick Vertical Sensitivity", "x");
        let mut back = Bindings::game_defaults();
        read_controls(&low, &mut back, &mut bad);
        assert!(near(back.vertical[0], SENSITIVITY_LEAST) && near(back.vertical[1], 1.0));
        assert_eq!(bad, ["[Controller] Stick Vertical Sensitivity=x (not a number above 0)"]);
        // Away from the default: in the Changed list, and its Defaults puts it back.
        use crate::settings_view::ControlRow as R;
        let mut b = Bindings::game_defaults();
        b.vertical[1] = 0.5;
        assert_eq!(changed_controls(&b), [R::Vertical(InputDevice::Controller)]);
        let mut app = App::new();
        app.insert_resource(b);
        restore_rows(app.world_mut(), &[R::Vertical(InputDevice::Controller)]);
        assert_eq!(app.world().resource::<Bindings>().vertical, [1.0, 1.0]);
    }

    /// Each device's Aim Sensitivity (owner 2026-11-15) is kept under "Mouse Aim Sensitivity" or "Stick Aim
    /// Sensitivity" in its own section and read back apart; an INI written before it reads as 1, the look
    /// while aiming as before; the setter, the Changed list and its Defaults act on the
    /// device's own.
    #[test]
    fn the_aim_sensitivities_are_kept_apart_and_missing_lines_read_as_one() {
        use crate::settings_view::ControlRow as R;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let mut b = Bindings::game_defaults();
        assert_eq!(b.aim, [1.0, 1.0]);
        b.aim = [0.6, 1.5];
        assert!(near(b.aim_sensitivity(), 0.6));
        b.device = InputDevice::Controller;
        assert!(near(b.aim_sensitivity(), 1.5));
        let text = with_controls("", &b);
        assert_eq!(ini_get(&text, SECTION, "Mouse Aim Sensitivity").as_deref(), Some("0.60"), "{text}");
        assert_eq!(ini_get(&text, PAD_SECTION, "Stick Aim Sensitivity").as_deref(), Some("1.50"), "{text}");
        let (mut back, mut bad) = (Bindings::game_defaults(), vec![]);
        let (found, changed) = read_controls(&text, &mut back, &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(found, LINES);
        assert!(near(back.aim[0], 0.6) && near(back.aim[1], 1.5), "{changed:?}");
        assert!(changed.contains(&"Mouse Aim Sensitivity 0.6".to_string()) && changed.contains(&"[Controller] Stick Aim Sensitivity 1.5".to_string()), "{changed:?}");
        assert_eq!(back.vertical, [1.0, 1.0], "the vertical sensitivities untouched");
        // Without the lines: 1 each, and two lines fewer found (written at the start).
        let old: String = text.lines().filter(|l| !l.contains("Aim Sensitivity")).map(|l| format!("{l}\n")).collect();
        let mut back = Bindings::game_defaults();
        let (found, _) = read_controls(&old, &mut back, &mut bad);
        assert_eq!((found, back.aim), (LINES - 2, [1.0, 1.0]));
        // Below the slider's least: clamped; not a number: refused.
        let low = ini_set(&ini_set(&text, SECTION, "Mouse Aim Sensitivity", "0.01"), PAD_SECTION, "Stick Aim Sensitivity", "x");
        let mut back = Bindings::game_defaults();
        read_controls(&low, &mut back, &mut bad);
        assert!(near(back.aim[0], SENSITIVITY_LEAST) && near(back.aim[1], 1.0));
        assert_eq!(bad, ["[Controller] Stick Aim Sensitivity=x (not a number above 0)"]);
        // The setter sets the device in use's alone.
        let mut app = App::new();
        app.insert_resource(Bindings::game_defaults());
        set_aim_sensitivity(app.world_mut(), 0.5);
        app.world_mut().resource_mut::<Bindings>().device = InputDevice::Controller;
        set_aim_sensitivity(app.world_mut(), 2.0);
        assert_eq!(app.world().resource::<Bindings>().aim, [0.5, 2.0]);
        // Away from the default: in the Changed list, and its Defaults puts it back.
        assert_eq!(changed_controls(app.world().resource::<Bindings>()), [R::Device, R::AimSensitivity(InputDevice::KeyboardMouse), R::AimSensitivity(InputDevice::Controller)]);
        restore_rows(app.world_mut(), &[R::AimSensitivity(InputDevice::Controller)]);
        assert_eq!(app.world().resource::<Bindings>().aim, [0.5, 1.0]);
    }

    #[test]
    fn pixel_velocity_match_toggles_are_kept_apart_and_round_trip() {
        use crate::settings_view::ControlRow as R;
        let mut b = Bindings::game_defaults();
        assert_eq!(b.aim_pixel_velocity, [false, false]);
        assert!(!b.aim_pixel_velocity());
        b.aim_pixel_velocity = [true, false];
        assert!(b.aim_pixel_velocity());
        b.device = InputDevice::Controller;
        assert!(!b.aim_pixel_velocity());

        let text = with_controls("", &b);
        assert_eq!(ini_get(&text, SECTION, "Mouse Aim Pixel Velocity Match").as_deref(), Some("1"), "{text}");
        assert_eq!(ini_get(&text, PAD_SECTION, "Stick Aim Pixel Velocity Match").as_deref(), Some("0"), "{text}");

        let (mut back, mut bad) = (Bindings::game_defaults(), vec![]);
        let (found, changed) = read_controls(&text, &mut back, &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(found, LINES);
        assert_eq!(back.aim_pixel_velocity, [true, false]);
        assert!(changed.contains(&"Mouse Aim Pixel Velocity Match 1".to_string()), "{changed:?}");

        // Missing lines read as false.
        let old: String = text.lines().filter(|l| !l.contains("Pixel Velocity Match")).map(|l| format!("{l}\n")).collect();
        let mut back = Bindings::game_defaults();
        let (found, _) = read_controls(&old, &mut back, &mut bad);
        assert_eq!((found, back.aim_pixel_velocity), (LINES - 2, [false, false]));

        // Non-0/1 values are refused.
        let invalid = ini_set(&text, PAD_SECTION, "Stick Aim Pixel Velocity Match", "yes");
        let mut back = Bindings::game_defaults();
        read_controls(&invalid, &mut back, &mut bad);
        assert_eq!(bad, ["[Controller] Stick Aim Pixel Velocity Match=yes (not 1 or 0)"]);

        // Setter, changed_controls, and restore_rows act per device.
        let mut app = App::new();
        app.insert_resource(Bindings::game_defaults());
        set_aim_pixel_velocity(app.world_mut(), true);
        app.world_mut().resource_mut::<Bindings>().device = InputDevice::Controller;
        set_aim_pixel_velocity(app.world_mut(), true);
        assert_eq!(app.world().resource::<Bindings>().aim_pixel_velocity, [true, true]);
        assert_eq!(
            changed_controls(app.world().resource::<Bindings>()),
            [R::Device, R::AimPixelVelocity(InputDevice::KeyboardMouse), R::AimPixelVelocity(InputDevice::Controller)]
        );
        restore_rows(app.world_mut(), &[R::AimPixelVelocity(InputDevice::Controller)]);
        assert_eq!(app.world().resource::<Bindings>().aim_pixel_velocity, [true, false]);
    }

    /// #1632: centimetres of mouse travel for a full turn at 1600 dpi, reading the
    /// sensitivity as radians a count (see `MOUSE_SENSITIVITY` above).
    fn cm_per_turn_at_1600_dpi(m: f32) -> f32 {
        std::f32::consts::TAU / (m * MOUSE_SENSITIVITY) / 1600.0 * 2.54
    }

    #[test]
    fn the_slowest_mouse_sensitivity_suits_a_1600_dpi_mouse() {
        assert!(cm_per_turn_at_1600_dpi(SENSITIVITY_LEAST) >= 60.0, "{}", cm_per_turn_at_1600_dpi(SENSITIVITY_LEAST));
        let default = cm_per_turn_at_1600_dpi(1.0);
        assert!((4.9..5.1).contains(&default), "the default is unchanged: {default}");
        assert!(cm_per_turn_at_1600_dpi(SENSITIVITY_MOST) < 2.0);
        // The steps rise, stay in the range, and no step changes the turn by more than a
        // fifth (finer than the old 25% -> 30% at the bottom).
        assert_eq!(f32::from(SENSITIVITY_STEPS[0]) / 100.0, SENSITIVITY_LEAST);
        assert_eq!(f32::from(SENSITIVITY_STEPS[SENSITIVITY_STEPS.len() - 1]) / 100.0, SENSITIVITY_MOST);
        for w in SENSITIVITY_STEPS.windows(2) {
            assert!(w[0] < w[1] && f32::from(w[1]) / f32::from(w[0]) <= 1.2 + 1e-6, "{w:?}");
        }
        // Each step walks to the next and back.
        for (i, &p) in SENSITIVITY_STEPS.iter().enumerate() {
            let m = f32::from(p) / 100.0;
            assert_eq!(nearest_step(m), i, "{p}");
            assert!((sensitivity_at_part(sensitivity_part(m)) - m).abs() < 1e-5, "{p}");
        }
        // The meter is logarithmic: the slow end has room, 100% sits about three quarters in.
        let at_default = sensitivity_part(1.0);
        assert!((0.7..0.76).contains(&at_default), "{at_default}");
    }

    #[test]
    fn a_saved_sensitivity_below_the_least_is_clamped_not_refused() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-7;
        let text = with_controls("", &Bindings::game_defaults());
        // Old INIs: 25% (the old least) keeps loading as it was.
        let mut b = Bindings::game_defaults();
        let mut bad = vec![];
        read_controls(&ini_set(&text, SECTION, SENSITIVITY_KEY, "0.0005"), &mut b, &mut bad);
        assert!(bad.is_empty() && near(b.mouse_sensitivity, 0.0005), "{bad:?}");
        // Under the new least: brought up to it.
        let low = ini_set(&ini_set(&text, SECTION, SENSITIVITY_KEY, "0.00001"), PAD_SECTION, STICK_SENSITIVITY_KEY, "0.01");
        let mut b = Bindings::game_defaults();
        read_controls(&low, &mut b, &mut bad);
        assert!(bad.is_empty(), "{bad:?}");
        assert!(near(b.mouse_sensitivity, SENSITIVITY_LEAST * MOUSE_SENSITIVITY), "{}", b.mouse_sensitivity);
        assert!((b.stick_sensitivity - SENSITIVITY_LEAST).abs() < 1e-6);
        // Zero is still refused (not a number above 0).
        let mut b = Bindings::game_defaults();
        read_controls(&ini_set(&text, SECTION, SENSITIVITY_KEY, "0"), &mut b, &mut bad);
        assert_eq!(bad.len(), 1);
        // The low end is written with the decimals it needs and read back.
        assert_eq!(mouse_sensitivity_text(0.002), "0.0020");
        assert_eq!(mouse_sensitivity_text(0.06 * MOUSE_SENSITIVITY), "0.00012");
        let mut slow = Bindings::game_defaults();
        slow.mouse_sensitivity = 0.07 * MOUSE_SENSITIVITY;
        let mut back = Bindings::game_defaults();
        read_controls(&with_controls("", &slow), &mut back, &mut bad);
        assert!((back.sensitivity() - 0.07).abs() < 1e-4, "{}", back.sensitivity());
    }

    #[test]
    fn ini_values_decode() {
        let b = Bindings::game_defaults();
        assert_eq!(b.get(Control::Forward), Binding { key: Some(KeyCode::KeyW), mouse: None });
        assert_eq!(b.get(Control::Use), Binding { key: None, mouse: Some(MouseButton::Left) });
        assert_eq!(b.get(Control::Block), Binding { key: Some(KeyCode::AltLeft), mouse: Some(MouseButton::Right) });
        assert_eq!(b.get(Control::TogglePov), Binding { key: Some(KeyCode::KeyF), mouse: Some(MouseButton::Middle) });
        assert_eq!(b.get(Control::CrouchSneak).key, Some(KeyCode::ControlLeft));
        assert_eq!(b.get(Control::AlwaysRun).key, Some(KeyCode::CapsLock));
        assert_eq!(b.get(Control::AutoMove).key, Some(KeyCode::KeyQ));
        assert_eq!(b.get(Control::MenuMode).key, Some(KeyCode::Tab));
        assert_eq!(b.get(Control::AmmoSwap).key, Some(KeyCode::Digit2));
        assert_eq!(b.get(Control::QuickLoad).key, Some(KeyCode::F9));
        assert_eq!(b.get(Control::LowerWeapon).key, Some(KeyCode::KeyH));
        // NVForever's newer controls start unbound, so single player keeps its keys.
        for c in [Control::PipBoyGlance, Control::Sprint] {
            assert_eq!(b.get(c), Binding::default(), "{c:?}");
        }
        assert_eq!(Bindings::name(Control::Rest), "Rest");
        // Every control has a key or a button, but the Tweaks tab's, which start unbound;
        // the console and the screenshot at the end on their old keys.
        // (NVForever's own newer controls have none until the player binds them; Sprint:
        // #3000, Photo Mode: #3634.)
        let unbound = [Control::PipBoyGlance, Control::Sprint, Control::PhotoMode];
        for (c, _, _) in GAME_CONTROLS[..TWEAK_CONTROLS].iter().filter(|(c, _, _)| !unbound.contains(c)) {
            let x = b.get(*c);
            assert!(x.key.is_some() || x.mouse.is_some(), "{c:?}");
        }
        let extra = GAME_CONTROLS.len() - MODE_CONTROLS - BOUND_EXTRA_CONTROLS;
        // Push to Talk, the voice chat's, starts on B and the co-op Chat on Y (keys no other
        // default binding uses).
        for (c, _, _) in GAME_CONTROLS[TWEAK_CONTROLS..extra].iter().filter(|(c, _, _)| !matches!(c, Control::VoicePushToTalk | Control::Chat)) {
            assert_eq!(b.get(*c), Binding { key: None, mouse: None }, "{c:?}");
        }
        assert_eq!(b.get(Control::VoicePushToTalk), Binding { key: Some(KeyCode::KeyB), mouse: None });
        assert_eq!(b.get(Control::Chat), Binding { key: Some(KeyCode::KeyY), mouse: None });
        assert_eq!(b.get(Control::Console), Binding { key: Some(KeyCode::Backquote), mouse: None });
        assert_eq!(b.get(Control::Screenshot), Binding { key: Some(KeyCode::F12), mouse: None });
    }

    /// An INI from before the voice chat has no Push to Talk line: the default B must not
    /// land on a control that already uses B (read without a swap), or the microphone would
    /// open with that control. A free B, or a line the player wrote, is kept.
    #[test]
    fn push_to_talk_default_never_shares_a_key() {
        let ptt = Control::VoicePushToTalk;
        let b_key = Binding { key: Some(KeyCode::KeyB), mouse: None };
        // An old INI binds Jump to B and has no Push to Talk line.
        let mut taken = Bindings::game_defaults();
        taken.set(Control::Jump, b_key);
        let old: String = with_controls("", &taken).lines().filter(|l| !l.starts_with("Voice: Push to Talk")).map(|l| format!("{l}
")).collect();
        let mut back = Bindings::game_defaults();
        assert_eq!(back.get(ptt), b_key);
        read_controls(&old, &mut back, &mut vec![]);
        assert_eq!(back.get(Control::Jump), b_key);
        assert_eq!(back.get(ptt), Binding { key: None, mouse: None });
        // B free in the old INI: the default stays.
        let free: String = with_controls("", &Bindings::game_defaults()).lines().filter(|l| !l.starts_with("Voice: Push to Talk")).map(|l| format!("{l}
")).collect();
        let mut back = Bindings::game_defaults();
        read_controls(&free, &mut back, &mut vec![]);
        assert_eq!(back.get(ptt), b_key);
        // A Push to Talk line (B written by the player) is theirs, shared or not.
        let written = with_controls("", &taken);
        assert!(written.contains("Voice: Push to Talk="), "{written}");
        let mut back = Bindings::game_defaults();
        read_controls(&written, &mut back, &mut vec![]);
        assert_eq!(back.get(ptt), b_key);
    }

    /// The co-op Chat starts on Y [design, #8124]; an INI from before it whose controls
    /// already use Y leaves Chat unbound, so its line never opens on another control's key.
    #[test]
    fn chat_default_never_shares_a_key() {
        let y = Binding { key: Some(KeyCode::KeyY), mouse: None };
        let mut taken = Bindings::game_defaults();
        taken.set(Control::Jump, y);
        let old: String = with_controls("", &taken).lines().filter(|l| !l.starts_with("Chat=")).map(|l| format!("{l}\n")).collect();
        let mut back = Bindings::game_defaults();
        assert_eq!(back.get(Control::Chat), y);
        read_controls(&old, &mut back, &mut vec![]);
        assert_eq!(back.get(Control::Jump), y);
        assert_eq!(back.get(Control::Chat), Binding { key: None, mouse: None });
        let free: String = with_controls("", &Bindings::game_defaults()).lines().filter(|l| !l.starts_with("Chat=")).map(|l| format!("{l}\n")).collect();
        let mut back = Bindings::game_defaults();
        read_controls(&free, &mut back, &mut vec![]);
        assert_eq!(back.get(Control::Chat), y);
    }

    /// Photo Mode's one binding, its opener (#3634, the maintainer's decision): no key and no
    /// controller button until the player binds them; kept in the INI as the others are.
    #[test]
    fn photo_mode_is_unbound_by_default() {
        let b = Bindings::game_defaults();
        assert_eq!(b.get(Control::PhotoMode), Binding::default());
        assert_eq!(b.pad(Control::PhotoMode), None);
        assert_eq!(Bindings::by_name("Photo Mode"), Some(Control::PhotoMode));
        assert!(with_controls("", &b).contains("Photo Mode="));
        assert_eq!(b.get(Control::ToggleVisualPreset), Binding::default());
        assert_eq!(b.pad(Control::ToggleVisualPreset), None);
        assert_eq!(Bindings::by_name("Toggle Visual Preset"), Some(Control::ToggleVisualPreset));
        assert!(with_controls("", &b).contains("Toggle Visual Preset="));
        assert_eq!(b.get(Control::VisualPresetEditor), Binding::default());
        assert_eq!(b.pad(Control::VisualPresetEditor), None);
        assert_eq!(Bindings::by_name("Visual Preset Editor"), Some(Control::VisualPresetEditor));
        assert!(with_controls("", &b).contains("Visual Preset Editor="));
    }

    /// Sprint (#3000, the maintainer's decision on #3002): no key and no button by default, and
    /// Run keeps Left Shift whatever Sprint's state; a Sprint key the player sets is any
    /// binding (a swap with the control that had it).
    #[test]
    fn sprint_is_unbound_by_default_and_run_keeps_shift() {
        let mut b = Bindings::game_defaults();
        assert_eq!(b.get(Control::Sprint), Binding::default(), "no key by default");
        assert_eq!(b.pad(Control::Sprint), None, "no button by default");
        assert_eq!(b.get(Control::Run).key, Some(KeyCode::ShiftLeft));
        assert_eq!(b.text_on(Control::Sprint), "None");
        assert!(with_controls("", &b).contains("Sprint="), "kept in the INI as the others are");
        // Bound to a free key: Run is untouched.
        assert!(b.rebind(Control::Sprint, Input::Key(KeyCode::KeyG)).is_empty());
        assert_eq!((b.get(Control::Sprint).key, b.get(Control::Run).key), (Some(KeyCode::KeyG), Some(KeyCode::ShiftLeft)));
        // Bound to Run's key: the Controls tab's usual swap, no special case.
        let mut b = Bindings::game_defaults();
        assert_eq!(b.rebind(Control::Sprint, Input::Key(KeyCode::ShiftLeft)), [Control::Run]);
        assert_eq!((b.get(Control::Sprint).key, b.get(Control::Run).key), (Some(KeyCode::ShiftLeft), None));
    }

    #[test]
    fn shared_keys_leave_the_other_control_alone() {
        let mut b = Bindings::game_defaults();
        b.allow_duplicates = true;
        let jump = b.get(Control::Jump).key;
        assert!(b.rebind(Control::Activate, Input::Key(jump.unwrap())).is_empty());
        assert_eq!(b.get(Control::Jump).key, jump, "Jump keeps its key");
        assert_eq!(b.get(Control::Activate).key, jump);
    }

    /// The glance's tab keys are Q and E in its own input mode: the game controls on Q and E
    /// (Auto Move, Activate) keep them, and rebinding one side never takes the other's.
    #[test]
    fn the_glance_controls_share_keys_with_the_game_but_not_with_each_other() {
        let mut b = Bindings::game_defaults();
        assert_eq!((b.get(Control::GlancePagePrev).key, b.get(Control::GlancePageNext).key), (Some(KeyCode::KeyQ), Some(KeyCode::KeyE)));
        assert_eq!((b.get(Control::AutoMove).key, b.get(Control::Activate).key), (Some(KeyCode::KeyQ), Some(KeyCode::KeyE)), "the game keeps its keys");
        assert!(Control::GlancePagePrev.in_glance() && !Control::Activate.in_glance());
        // A game control taking the glance's key leaves the glance's alone, and the other way.
        assert_eq!(b.rebind(Control::Jump, Input::Key(KeyCode::KeyE)), [Control::Activate], "the game's own swap");
        assert_eq!(b.get(Control::GlancePageNext).key, Some(KeyCode::KeyE));
        let mut b = Bindings::game_defaults();
        assert!(b.rebind(Control::GlancePageNext, Input::Key(KeyCode::KeyG)).is_empty());
        assert_eq!((b.get(Control::GlancePageNext).key, b.get(Control::Activate).key), (Some(KeyCode::KeyG), Some(KeyCode::KeyE)));
        // Two glance controls never share: the Controls tab's swap, also with duplicates allowed.
        for dup in [false, true] {
            let mut b = Bindings::game_defaults();
            b.allow_duplicates = dup;
            assert_eq!(b.rebind(Control::GlancePagePrev, Input::Key(KeyCode::KeyE)), [Control::GlancePageNext], "duplicates {dup}");
            assert_eq!((b.get(Control::GlancePagePrev).key, b.get(Control::GlancePageNext).key, b.get(Control::Activate).key), (Some(KeyCode::KeyE), Some(KeyCode::KeyQ), Some(KeyCode::KeyE)));
        }
        assert_eq!(Bindings::by_name("Glance Previous Page"), Some(Control::GlancePagePrev));
        assert!(with_controls("", &b).contains("Glance Next Page="));
        // A controller button: the same rule.
        let mut b = Bindings::game_defaults();
        let p = PadInput::Button(GamepadButton::LeftTrigger);
        b.set_pad(Control::Jump, Some(p));
        assert!(b.rebind_pad(Control::GlancePageNext, p).is_empty());
        assert_eq!(b.pad(Control::Jump), Some(p));
    }

    #[test]
    fn bindings_are_written_by_name_and_read_back() {
        let b = Bindings::game_defaults();
        assert_eq!(b.get(Control::Block).text(), "Left Alt, Right Mouse");
        assert_eq!(b.get(Control::Use).text(), "Left Mouse");
        assert_eq!(Binding::default().text(), "None");
        for (c, x) in b.all() {
            assert_eq!(Binding::parse(&x.text()), Ok(x), "{c:?}");
        }
        assert_eq!(Binding::parse(" left alt , RIGHT MOUSE "), Ok(b.get(Control::Block)));
        assert_eq!(Binding::parse("Mouse 7"), Ok(Binding { key: None, mouse: Some(MouseButton::Other(6)) }));
        assert_eq!(Binding::parse(""), Ok(Binding::default()));
        assert!(Binding::parse("W, E").is_err());
        assert!(Binding::parse("Banana").is_err());
        assert!(Binding::parse("Escape").is_err());
        assert_eq!(Bindings::by_name("crouch/sneak"), Some(Control::CrouchSneak));

        let ini = "[Game]\nPath=F:\\FNV\n";
        let text = with_controls(ini, &b);
        assert!(text.starts_with("[Game]\nPath=F:\\FNV\n\n[Controls]\nForward=W\nBack=S\n"), "{text}");
        assert!(text.contains("\nMouse Sensitivity=0.0020\n"));
        let mut back = Bindings::game_defaults();
        let (found, changed) = read_controls(&text, &mut back, &mut Vec::new());
        assert_eq!((found, changed.len()), (LINES, 0));

        let edited = ini_set(&ini_set(&text, SECTION, "Jump", "J"), SECTION, "Invert Y", "1");
        let edited = ini_set(&edited, SECTION, "Vats", "Purple");
        let mut bad = Vec::new();
        let (_, changed) = read_controls(&edited, &mut back, &mut bad);
        assert_eq!(changed, ["Jump Space -> J", "Invert Y 1"]);
        assert_eq!(back.get(Control::Jump).key, Some(KeyCode::KeyJ));
        assert!(back.invert_y);
        assert_eq!(back.get(Control::Vats).key, Some(KeyCode::KeyV), "a bad line keeps the default");
        assert_eq!(bad.len(), 1);

        // The controller's rumble, on by default (the game's bGamePadRumble=1).
        assert!(text.contains("
Rumble=1"), "{text}");
        let (_, changed) = read_controls(&ini_set(&edited, PAD_SECTION, RUMBLE_KEY, "0"), &mut back, &mut bad);
        assert_eq!(changed, ["[Controller] Rumble 0"]);
        assert!(!back.rumble);
    }

    #[test]
    fn a_rebind_swaps_with_the_control_that_had_the_input() {
        let mut b = Bindings::game_defaults();
        // Jump to W: Forward had W and gets Space.
        assert_eq!(b.rebind(Control::Jump, Input::Key(KeyCode::KeyW)), [Control::Forward]);
        assert_eq!(b.get(Control::Jump).key, Some(KeyCode::KeyW));
        assert_eq!(b.get(Control::Forward).key, Some(KeyCode::Space));
        // A free key takes nothing from anyone; the mouse button is kept.
        assert!(b.rebind(Control::Block, Input::Key(KeyCode::KeyK)).is_empty());
        assert_eq!(b.get(Control::Block), Binding { key: Some(KeyCode::KeyK), mouse: Some(MouseButton::Right) });
        // Attack to the right button: Block had it and gets Attack's left button.
        assert_eq!(b.rebind(Control::Use, Input::Mouse(MouseButton::Right)), [Control::Block]);
        assert_eq!(b.get(Control::Block).mouse, Some(MouseButton::Left));
        assert_eq!(b.get(Control::Use).mouse, Some(MouseButton::Right));
    }

    /// #9763: a mouse button bound to a control moves there from the control that had it,
    /// and clearing the control takes off its mouse button as well as its key, which an INI
    /// keeps.
    #[test]
    fn clearing_a_control_takes_its_mouse_button_too() {
        let mut world = World::new();
        world.insert_resource(Bindings::game_defaults());
        let get = |w: &World, c| w.resource::<Bindings>().get(c);
        // The World Map has no key until the player binds one.
        rebind(&mut world, Control::OpenWorldMap, Input::Key(KeyCode::KeyM));
        let key = Some(KeyCode::KeyM);
        rebind(&mut world, Control::OpenWorldMap, Input::Mouse(MouseButton::Right));
        assert_eq!(get(&world, Control::OpenWorldMap), Binding { key, mouse: Some(MouseButton::Right) });
        assert_eq!(get(&world, Control::Block).mouse, None, "the button moved from Block");
        clear_binding(&mut world, Control::OpenWorldMap);
        assert_eq!(get(&world, Control::OpenWorldMap), Binding::default());
        // The button is free: Block takes it back from nobody.
        assert!(world.resource_mut::<Bindings>().rebind(Control::Block, Input::Mouse(MouseButton::Right)).is_empty());
        let text = with_controls("", world.resource::<Bindings>());
        let mut back = Bindings::game_defaults();
        read_controls(&text, &mut back, &mut Vec::new());
        assert_eq!(back.get(Control::OpenWorldMap), Binding::default(), "cleared in the INI too");
    }

    /// #6536: Vanity Camera's key is Grab's (Z) until bound elsewhere: rebinding Grab takes it
    /// along (the control that had the new key gets Z), a third control taking their key
    /// moves both, and binding Vanity Camera elsewhere leaves Grab its key and hands the
    /// control that had the new one none; an INI from before it gives it Grab's key.
    #[test]
    fn the_vanity_camera_key_is_grabs_until_bound_elsewhere() {
        let (z, v, space) = (Some(KeyCode::KeyZ), Some(KeyCode::KeyV), Some(KeyCode::Space));
        let mut b = Bindings::game_defaults();
        assert_eq!((b.get(Control::Grab).key, b.get(Control::VanityCamera).key), (z, z));
        assert_eq!(b.rebind(Control::Grab, Input::Key(KeyCode::KeyV)), [Control::Vats, Control::VanityCamera]);
        assert_eq!((b.get(Control::Grab).key, b.get(Control::VanityCamera).key, b.get(Control::Vats).key), (v, v, z));
        assert_eq!(b.rebind(Control::Jump, Input::Key(KeyCode::KeyV)), [Control::Grab, Control::VanityCamera]);
        assert_eq!((b.get(Control::Grab).key, b.get(Control::VanityCamera).key), (space, space), "still together");
        assert_eq!(b.rebind(Control::VanityCamera, Input::Key(KeyCode::KeyE)), [Control::Activate]);
        assert_eq!((b.get(Control::VanityCamera).key, b.get(Control::Grab).key, b.get(Control::Activate).key), (Some(KeyCode::KeyE), space, None));
        assert_eq!(b.get(Control::GlancePageNext).key, Some(KeyCode::KeyE), "the glance keeps its own");
        assert!(b.rebind(Control::VanityCamera, Input::Key(KeyCode::Space)).is_empty(), "back on Grab's key, no swap");
        // An INI from before Vanity Camera: Grab's key as read; one with its line keeps it.
        let mut b = Bindings::game_defaults();
        read_controls("[Controls]\nJump=Z\nGrab=Space\n", &mut b, &mut Vec::new());
        assert_eq!(b.get(Control::VanityCamera).key, space);
        let mut b = Bindings::game_defaults();
        read_controls("[Controls]\nGrab=Space\nVanity Camera=K\n", &mut b, &mut Vec::new());
        assert_eq!(b.get(Control::VanityCamera).key, Some(KeyCode::KeyK));
    }

    /// #6536: armed, a second press of Vanity Camera's key within the double-tap window is
    /// its press and nothing else; the key held past the window is a hold (Grab's press); a
    /// single tap, or two too far apart, is neither; not armed, neither.
    #[test]
    fn a_double_tap_is_the_vanity_cameras_and_a_hold_grabs() {
        const DT: f32 = 1.0 / 60.0;
        let w = crate::control::DOUBLE_TAP;
        // Runs of frames (down, how many): the double tap's and the hold's presses.
        let run = |armed: bool, runs: &[(bool, usize)]| {
            let (mut t, mut before) = (KeyTaps::default(), false);
            let (mut double, mut held) = (0, 0);
            for &(down, n) in runs {
                for _ in 0..n {
                    t.step(armed, down, down && !before, w, DT);
                    before = down;
                    double += usize::from(t.double.just_pressed());
                    held += usize::from(t.held.just_pressed());
                }
            }
            (double, held)
        };
        assert_eq!(run(true, &[(true, 3), (false, 3), (true, 3), (false, 20)]), (1, 0), "a double tap");
        assert_eq!(run(true, &[(true, 3), (false, 30)]), (0, 0), "a single tap");
        assert_eq!(run(true, &[(true, 30), (false, 5)]), (0, 1), "a hold");
        assert_eq!(run(true, &[(true, 3), (false, 20), (true, 3), (false, 30)]), (0, 0), "two taps too far apart");
        assert_eq!(run(false, &[(true, 3), (false, 3), (true, 3), (false, 20), (true, 30)]), (0, 0), "not armed");
        // Held from before the arming: a hold already, with no fresh press of it.
        let mut t = KeyTaps::default();
        t.step(false, true, true, w, DT);
        t.step(true, true, false, w, DT);
        assert!(t.held.pressed && !t.held.just_pressed());
        t.step(true, false, false, w, DT);
        assert!(t.held.just_released());
    }

    /// #6536: through the controls, Vanity Camera never takes a plain press of its key, and
    /// while its double tap is armed Grab on the same key reads the hold, not the key.
    #[test]
    fn grab_on_the_vanity_key_reads_the_hold_while_armed() {
        let w = crate::control::DOUBLE_TAP;
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>().init_resource::<Bindings>().init_resource::<KeyTaps>();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyZ);
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        let c = sys.get(app.world()).unwrap();
        assert!(c.just_pressed(Control::Grab) && !c.pressed(Control::VanityCamera), "not armed: Z grabs at once");
        app.world_mut().resource_mut::<KeyTaps>().step(true, true, true, w, 0.01);
        let c = sys.get(app.world()).unwrap();
        assert!(!c.pressed(Control::Grab) && !c.just_pressed(Control::Grab) && !c.pressed(Control::VanityCamera), "the first press: neither yet");
        app.world_mut().resource_mut::<KeyTaps>().step(true, true, false, w, 0.5);
        let c = sys.get(app.world()).unwrap();
        assert!(c.just_pressed(Control::Grab) && c.pressed(Control::Grab) && !c.pressed(Control::VanityCamera), "held past the window: Grab's");
        let mut t = KeyTaps::default();
        t.step(true, true, true, w, 0.01);
        t.step(true, false, false, w, 0.05);
        t.step(true, true, true, w, 0.05);
        *app.world_mut().resource_mut::<KeyTaps>() = t;
        let c = sys.get(app.world()).unwrap();
        assert!(c.just_pressed(Control::VanityCamera) && !c.pressed(Control::Grab), "a double tap: Vanity Camera's");
    }

    #[test]
    fn the_ini_is_filled_in_and_a_rebind_is_kept() {
        let dir = std::env::temp_dir().join(format!("nvf-controls-{}", std::process::id()));
        let path = dir.join("NVForever.ini");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "[Game]\nPath=F:\\FNV\n\n[Controls]\nJump=J\n").unwrap();
        let start = || {
            let mut app = App::new();
            app.init_resource::<Bindings>();
            app.insert_resource(crate::settings::SettingsFile(Some(path.clone())));
            app.add_systems(PostStartup, apply_stored);
            app.update();
            app
        };
        let mut app = start();
        assert_eq!(app.world().resource::<Bindings>().get(Control::Jump).key, Some(KeyCode::KeyJ));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[Controls]\nJump=J\nForward=W\n") && text.contains("Path=F:\\FNV"), "{text}");
        rebind(app.world_mut(), Control::Activate, Input::Key(KeyCode::KeyF));
        let app = start();
        let b = app.world().resource::<Bindings>();
        assert_eq!(b.get(Control::Activate).key, Some(KeyCode::KeyF));
        assert_eq!(b.get(Control::TogglePov).key, Some(KeyCode::KeyE), "the swap is kept too");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_follows_bindings() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>().init_resource::<Bindings>();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Middle);
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        let c = sys.get(app.world()).expect("resources");
        assert!(c.pressed(Control::TogglePov) && c.just_pressed(Control::TogglePov));
        assert!(!c.pressed(Control::Use));
    }

    /// The free camera keeps the player's keys but the Pip-Boy glance's: G raises the glance while the camera watches
    /// (its menu then stops the camera flying, `crate::free_cam::fly`); W still flies the camera, not the player.
    #[test]
    fn the_free_camera_leaves_the_glance_key_to_the_player() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>().init_resource::<KeyboardCapture>();
        let mut b = Bindings::game_defaults();
        b.set(Control::PipBoyGlance, Binding { key: Some(KeyCode::KeyG), mouse: None });
        app.insert_resource(b);
        let mut free = crate::free_cam::FreeCam::default();
        (free.on, free.active) = (true, true);
        app.insert_resource(free);
        for k in [KeyCode::KeyG, KeyCode::KeyW] {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(k);
        }
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        let c = sys.get(app.world()).unwrap();
        assert!(c.suppressed());
        assert!(c.just_pressed(Control::PipBoyGlance), "G raises the glance under the free camera");
        assert!(!c.just_pressed(Control::Forward) && !c.pressed(Control::Forward), "W flies the camera");
        app.world_mut().resource_mut::<KeyboardCapture>().0 = true;
        assert!(!sys.get(app.world()).unwrap().just_pressed(Control::PipBoyGlance), "a text field keeps every key");
    }

    /// A live tool (nvforever's visual preset editor) holds every play control while open
    /// and for the rest of the frame it closes in (`crate::live_tool`).
    #[test]
    fn a_live_tool_holds_every_play_control() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>().init_resource::<Bindings>().init_resource::<crate::live_tool::LiveTool>();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        assert!(sys.get(app.world()).unwrap().just_pressed(Control::Forward));
        app.world_mut().resource_mut::<crate::live_tool::LiveTool>().open("test");
        let c = sys.get(app.world()).unwrap();
        assert!(c.suppressed());
        for k in [Control::Forward, Control::Use] {
            assert!(!c.pressed(k) && !c.just_pressed(k), "{k:?}");
        }
        app.world_mut().resource_mut::<crate::live_tool::LiveTool>().close();
        assert!(sys.get(app.world()).unwrap().suppressed(), "held for the rest of the closing frame");
    }

    #[test]
    fn a_text_field_holding_the_keys_hides_them_from_the_controls() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().init_resource::<ButtonInput<MouseButton>>().init_resource::<Bindings>().init_resource::<KeyboardCapture>();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        assert!(sys.get(app.world()).unwrap().just_pressed(Control::Forward));
        app.world_mut().resource_mut::<KeyboardCapture>().0 = true;
        let c = sys.get(app.world()).unwrap();
        assert!(c.suppressed() && !c.pressed(Control::Forward) && !c.just_pressed(Control::Forward));
        // Let go while the field holds the keys (the frame it closes too): no release either.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::KeyW);
        assert!(!sys.get(app.world()).unwrap().just_released(Control::Forward));
        app.world_mut().resource_mut::<KeyboardCapture>().0 = false;
        assert!(sys.get(app.world()).unwrap().just_released(Control::Forward));
    }

    #[test]
    fn an_open_overlay_captures_gameplay_controls() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Bindings>()
            .init_resource::<KeyboardCapture>()
            .init_resource::<OverlayCapture>();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        let mut sys = bevy::ecs::system::SystemState::<ControlInput>::new(app.world_mut());
        assert!(sys.get(app.world()).unwrap().pressed(Control::Forward));
        assert!(sys.get(app.world()).unwrap().pressed(Control::Use));
        app.world_mut().resource_mut::<OverlayCapture>().0 = true;
        let c = sys.get(app.world()).unwrap();
        assert!(c.captured() && c.suppressed());
        assert!(!c.pressed(Control::Forward) && !c.pressed(Control::Use));
    }

    #[test]
    fn the_changed_controls_go_back_one_by_one_without_a_swap() {
        use crate::settings_view::ControlRow as R;
        let mut app = App::new();
        app.init_resource::<Bindings>();
        let world = app.world_mut();
        assert!(changed_controls(world.resource::<Bindings>()).is_empty());
        // Jump to W (Forward gets Space), the controller's Jump to RB, the stick slower, no rumble.
        let mut b = world.resource_mut::<Bindings>();
        b.rebind(Control::Jump, Input::Key(KeyCode::KeyW));
        b.rebind_pad(Control::Jump, PadInput::Button(GamepadButton::RightTrigger));
        b.stick_sensitivity = 0.5;
        b.rumble = false;
        let changed = changed_controls(world.resource::<Bindings>());
        assert_eq!(
            changed,
            [
                R::Binding(Control::Forward, InputDevice::KeyboardMouse),
                R::Binding(Control::Jump, InputDevice::KeyboardMouse),
                R::Binding(Control::Jump, InputDevice::Controller),
                R::Binding(Control::Vats, InputDevice::Controller),
                R::Sensitivity(InputDevice::Controller),
                R::Rumble,
            ]
        );
        // Jump's key alone back: Forward keeps Space (no swap), everything else as it was.
        restore_rows(world, &[R::Binding(Control::Jump, InputDevice::KeyboardMouse), R::Rumble]);
        let b = world.resource::<Bindings>();
        assert_eq!(b.get(Control::Jump).key, Some(KeyCode::Space));
        assert_eq!(b.get(Control::Forward).key, Some(KeyCode::Space), "Forward is not given W back");
        assert!(b.rumble);
        assert_eq!(changed_controls(b), [R::Binding(Control::Forward, InputDevice::KeyboardMouse), R::Binding(Control::Jump, InputDevice::Controller), R::Binding(Control::Vats, InputDevice::Controller), R::Sensitivity(InputDevice::Controller)]);
        restore_rows(world, &changed_controls(world.resource::<Bindings>()));
        assert!(changed_controls(world.resource::<Bindings>()).is_empty());
    }

    #[test]
    fn android_defaults_set_look_and_vertical_sensitivity_to_1_25_while_desktop_keeps_1_0() {
        let android = Bindings::game_defaults_for_platform(true);
        assert!((android.sensitivity() - 1.25).abs() < 1e-6);
        assert!((android.vertical_sensitivity() - 1.25).abs() < 1e-6);
        assert!((android.vertical[1] - 1.25).abs() < 1e-6);
        let desktop = Bindings::game_defaults_for_platform(false);
        assert!((desktop.sensitivity() - 1.0).abs() < 1e-6);
        assert!((desktop.vertical_sensitivity() - 1.0).abs() < 1e-6);
        assert!((desktop.vertical[1] - 1.0).abs() < 1e-6);
    }
}
