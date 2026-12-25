//! Split screen: two players on one PC, each in a window of their own on half the screen.
//! Player 2's game is a second run of this program that joins this one as a co-op guest
//! over 127.0.0.1, so in the host's world player 2 is a stand-in like any guest
//! (`crate::coop` `stand_ins`), and only its camera, controls, HUD and menus run in its own
//! game [design].
//!
//! - **Starting it** (player 1): the Co-op screen's Add Player 2 (`nvf_play::split_screen`)
//!   turns split screen on in the running game; the main menu's Split Screen entry loads a
//!   save with it on; `--split` starts with it on. All three need the Co-op switch on (the
//!   command line turns it on for that run). Once in the world, this game hosts a lobby for
//!   this PC only (`crate::coop::Coop::host_local`: 127.0.0.1, no router port, no firewall
//!   prompt), moves its window to the top half (the left half side by side), and starts
//!   player 2's game on the other half. A load restarts this game (`crate::handoff`), and
//!   the new run's command line has `--split` while split screen is on
//!   ([`with_split_arg`]); it finds player 2's game still running and takes it over rather
//!   than starting another.
//! - **Ending it**: End Split Screen (the Co-op screen), or player 2 going Back from the
//!   picker: player 2's game closes, player 1's window gets the whole screen back as it was
//!   and the lobby opened for player 2 closes. A game that is a guest in another player's
//!   lobby cannot start it.
//! - **`--split-p2 <dir>`** (player 2, started by player 1): `<dir>` is player 1's session
//!   folder. This game's window is borderless on its half, owned by player 1's window (they
//!   move, minimise and stay on top together) and never keeps the focus, so the keyboard
//!   stays player 1's (Focus, below). It quits when player 1's game has been gone for
//!   [`P1_GONE`] (a load's new run of player 1's game names itself in `p1.txt` from its
//!   first frames, before its save is in, and the run handing over names it there as it
//!   starts it: [`name_in_p1_file`]). It joins the lobby `p1.txt` names (`join=127.0.0.1:<port>#<secret>`,
//!   [`p2_join`]) under the name [`P2_NAME`], as any guest does.
//! - **Linux**: each window is placed on its half, which X11 allows and Wayland does not,
//!   so split screen's games (`--split`, `--split-p2`, a load's restart of player 1's) take
//!   an X11 window, XWayland under a Wayland desktop ([`window_system_at_start`]). Add
//!   Player 2 in a game already on a Wayland window, or a desktop with no X11 at all, does
//!   not start it and says why ([`split_refused`]). Whether a game is still running is read
//!   from `/proc` ([`process_alive`]). Owning, stacking, the focus hand-back and the black
//!   backdrop are Windows' only so far: on Linux the halves are two placed borderless windows.
//! - **Characters**: player 2 plays one of four premades (`fnv_game::split_premade`) or a
//!   copy of player 1's current character. Player 1's game writes those five saves into
//!   player 2's home ([`premade_saves`], fresh each session, under the reserved names
//!   `Premade - <Name>` and `Premade - Current character`) and starts player 2's on its
//!   main menu, black, with the Load Game page up: its list of saves is the picker. Player
//!   2's own saves stay where they are and show there beside the five.
//! - **Session files** in `<player 1's home>\split\`: `p1.txt` (player 1's process, window,
//!   the layout, the screen's rectangle and the loopback address and secret player 2's game
//!   joins, which it follows when a load's restart had to take another port) and `p2.txt`
//!   (player 2's process and the port its controller arrives on). Player 2's own home is
//!   `split\p2-home` beside them.
//! - **Controllers** [design: each connected controller, and the mouse and keyboard, are
//!   assigned to a window when split screen starts]. Player 1's game reads every controller
//!   and gives them out on split screen's first frame, however it started (Add Player 2,
//!   the main menu's entry, `--split`, a load's restart; [`assign_pads`]): the keyboard and
//!   mouse are player 1's. A player 1 who plays on a controller (the Input Device setting)
//!   keeps the one it last used ([`LastPad`]) or takes the first connected, and player 2
//!   gets the next. A player 1 on the keyboard and mouse leaves player 2 the first pick: the
//!   only controller is player 2's even if player 1 used it before (#6107). Only real
//!   controllers are dealt: one gilrs found no mapping for is not, unless it sent input
//!   ([`Dealt::dealable`], #6303). A load's new run gives player 2
//!   the controller it had (`p2pad` in `p1.txt`). One plugged in later while player 2 has
//!   none is player 2's ([`plugged_in_goes_to`]); the first one that presses A
//!   (South) while player 2 has none is too, a fallback ([`pressed_goes_to`]). The assignment is logged and shown
//!   in player 1's corner messages. Player 1's game never acts on player 2's controller (its
//!   `Gamepad` is taken off, so nothing in this game reads it) and relays its buttons and
//!   sticks to player 2's game every frame (127.0.0.1 UDP, [`PadState`]). Player 2's game
//!   reads no real controller and plays the relayed one as a controller of its own, so its
//!   menus and controls work unchanged; what arrives is checked first ([`PadState::decode`],
//!   [`PadGuard`]). A controller that comes back after being unplugged (same name, vendor
//!   and product) is player 2's again. Ending split screen gives every device back to
//!   player 1's game.
//! - **Focus.** Windows sends the keyboard only to the window with the focus [documented:
//!   Win32 keyboard input, the foreground window's thread], winit sends raw mouse motion
//!   only while one of the program's windows has it (`DeviceEvents::WhenFocused`, its
//!   default) and Windows Gaming Input, which reads the controllers (gilrs), gives a program
//!   controller input only while a window of its own has it [documented: gilrs 0.11
//!   lib.rs, "Windows Gaming Input requires an in focus window"]. So both players' input
//!   rests on player 1's window keeping the focus, and player 2's never using what it gets:
//!   - player 2's game drops this PC's keyboard and mouse before anything sees them
//!     (`bevy::winit::hardware_input`, the vendored bevy_winit), whichever window has the
//!     focus; test aids' own input still works there;
//!   - player 2's window is borderless from its start and never activated by a click
//!     (`WS_EX_NOACTIVATE`); winit shows a window again, activating it, when a flag such
//!     as its frame changes after its first show, which is how player 2's window could take
//!     the focus [documented: winit 0.30 `WindowFlags::apply_diff`] [design: both players' input
//!     went to one window];
//!   - should player 2's window have the focus all the same, its game hands it straight
//!     back to player 1's window, the next frame ([`p2_give_focus_back`]; a program may give
//!     the focus away while it holds it).
//! - **Player 2's start** ([`start_p2`]): its command line is player 1's as acted on
//!   ([`p2_args`]; a game started with no arguments has its `--play` only there), its own
//!   console goes to `split\p2-console.txt`, so what it says before its log is up is kept,
//!   and player 1's game watches its process: one that ends with an error ends split screen
//!   at once, with player 2's console's last lines in player 1's log and a corner message
//!   ([`p2_ended`]).
//! - **The taskbar**: neither half covers the monitor, so Windows kept the taskbar over
//!   their bottom edge; player 1's window is marked full screen for the taskbar while split
//!   ([`mark_fullscreen`]) and unmarked when it ends; that alone did not lower it on
//!   Windows 11, so player 1's window is also topmost while either half has the focus
//!   ([`set_on_top`]).
//! - **The backdrop** ([`backdrop`]): a black window over the whole monitor, under both
//!   halves, from split screen's first frame till it ends, so nothing behind shows while
//!   the windows move or player 2's game loads (it says player 2 is joining meanwhile).
//!
//! Not in this part: player 2 joining another player's lobby through player 1's game, the
//! XP catch-up and the premades' progress kept with the host save, a cover over the
//! windows while a load restarts (the backdrop's black shows meanwhile).
//!
//! Log: `split: split screen on`, `split: split screen ended (...)`,
//! `split: player 2's command line: ...`, `split: player 2's game (pid ...) ended (...)`,
//! `split: player 1's window marked full screen for the taskbar ...`,
//! `split: player 2's game started (pid ...)`, `split: backdrop up under the halves ...`,
//! `split: backdrop: ...`, `split: backdrop gone (...)`, `split: the halves are over the taskbar`,
//! `split: controllers assigned (...)`, `split: player 2's controller is ...`,
//! `split: player 2's controller unplugged`, `split: every controller is player 1's again ...`,
//! `split: focus: ...`, `split: input: ...`, `split: player 1's game is gone: quitting`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use bevy::input::gamepad::{gamepad_connection_system, gamepad_event_processing_system, Gamepad, GamepadAxis, GamepadButton, GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent};
use bevy::prelude::*;
use fnv_util::words::{fill, tr};
use bevy::window::{MonitorSelection, Monitor, PrimaryMonitor, PrimaryWindow, RawHandleWrapper, WindowMode};
use nvf_play::split_screen::{SplitAtStart, SplitLayout, SplitScreen};

pub(crate) mod backdrop;
pub(crate) mod sound;
pub(crate) mod view;

/// How the screen is split [design: a setting, top and bottom by default].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    TopBottom,
    SideBySide,
}

impl Layout {
    fn key(self) -> &'static str {
        match self {
            Layout::TopBottom => "top-bottom",
            Layout::SideBySide => "side-by-side",
        }
    }
    /// The layout the settings page's Split screen layout row chose.
    fn of_setting(l: SplitLayout) -> Layout {
        match l {
            SplitLayout::TopBottom => Layout::TopBottom,
            SplitLayout::SideBySide => Layout::SideBySide,
        }
    }
    fn setting(self) -> SplitLayout {
        match self {
            Layout::TopBottom => SplitLayout::TopBottom,
            Layout::SideBySide => SplitLayout::SideBySide,
        }
    }
    fn parse(s: &str) -> Layout {
        if s.trim() == "side-by-side" {
            Layout::SideBySide
        } else {
            Layout::TopBottom
        }
    }
}

/// Player 1's half and player 2's, as (top-left corner, size) in physical pixels, of a
/// screen at `pos` of `size`.
pub fn halves(pos: IVec2, size: UVec2, layout: Layout) -> [(IVec2, UVec2); 2] {
    match layout {
        Layout::TopBottom => {
            let top = size.y / 2;
            [(pos, UVec2::new(size.x, top)), (pos + IVec2::new(0, top as i32), UVec2::new(size.x, size.y - top))]
        }
        Layout::SideBySide => {
            let left = size.x / 2;
            [(pos, UVec2::new(left, size.y)), (pos + IVec2::new(left as i32, 0), UVec2::new(size.x - left, size.y))]
        }
    }
}

/// Set in player 2's game (and kept by its restarts, `crate::handoff`): its window never
/// takes the focus.
pub const P2_ENV: &str = "NVF_SPLIT_P2";
/// Set in player 1's game while split screen is on (kept by a load's restart): the secret of
/// the lobby opened for player 2, so the new run opens it with the same one.
const SECRET_ENV: &str = "NVF_SPLIT_SECRET";
/// Player 2's name in the lobby.
pub const P2_NAME: &str = "Player 2";

/// Player 2's game quits when player 1's has been gone this long: longer than a load's
/// restart takes to hand over (`crate::handoff`) [design].
const P1_GONE: f32 = 15.0;
/// Player 1's game ends split screen when player 2's has been gone this long: longer than
/// player 2's own restart takes, with a load's start-up, when it picks a character
/// [design].
const P2_GONE: f32 = 60.0;
/// Whether split screen was turned on or off since this run started: 0 as the command line
/// says, [`ARG_ON`], [`ARG_OFF`].
static SPLIT_ARG: AtomicU8 = AtomicU8::new(0);
const ARG_ON: u8 = 1;
const ARG_OFF: u8 = 2;

/// This run's command line as a load's new run takes it (main.rs `command_line`): with
/// `--split` while split screen is on (or the main menu's Split Screen entry loads a save),
/// without it once it has ended.
pub fn with_split_arg(args: &mut Vec<String>) {
    split_arg(args, SPLIT_ARG.load(Ordering::Relaxed));
}

fn split_arg(args: &mut Vec<String>, state: u8) {
    match state {
        ARG_ON if !args.iter().any(|a| a == "--split") => args.push("--split".into()),
        ARG_OFF => args.retain(|a| a != "--split"),
        _ => {}
    }
}
/// How often the session files are read and written again (seconds).
const FILE_EVERY: f32 = 1.0;
/// The relay's packets: magic, then [`PadState::encode`].
const MAGIC: &[u8; 4] = b"NVSP";

/// The longest controller name a packet carries (bytes).
const MAX_NAME: usize = 64;

/// How many bytes of `s`, at most `max`, end on a character's end.
fn whole_chars(s: &str, max: usize) -> usize {
    (0..=max.min(s.len())).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
}
/// The longest packet: magic, the connected flag, the name's length and bytes, vendor and
/// product, and every button and axis.
const MAX_PACKET: usize = MAGIC.len() + 2 + MAX_NAME + 8 + (BUTTONS.len() + AXES.len()) * 4;
/// The most packets of the relay player 2's game reads in a second [design: player 1's game
/// sends one a frame; a frame rate over this is read at this rate, and a flood from another
/// program on this PC costs no more].
const PAD_PACKETS_PER_SEC: u32 = 1000;

/// What player 2's game lets in of the controller relay: packets from player 1's game only
/// (its socket's port, which `p1.txt` names, on this PC's loopback), at most
/// [`PAD_PACKETS_PER_SEC`] a second. Before `p1.txt` names the port nothing is read.
#[derive(Debug, Default)]
struct PadGuard {
    from_port: Option<u16>,
    window: f32,
    count: u32,
}

impl PadGuard {
    /// Whether the packet from `from`, at `now` (seconds), is to be read.
    fn accepts(&mut self, from: SocketAddr, now: f32) -> bool {
        if !from.ip().is_loopback() || self.from_port != Some(from.port()) {
            return false;
        }
        if now - self.window >= 1.0 || now < self.window {
            (self.window, self.count) = (now, 0);
        }
        self.count = self.count.saturating_add(1);
        self.count <= PAD_PACKETS_PER_SEC
    }
}

/// The buttons and axes the relay carries, in its order.
const BUTTONS: [GamepadButton; 19] = [
    GamepadButton::South,
    GamepadButton::East,
    GamepadButton::North,
    GamepadButton::West,
    GamepadButton::C,
    GamepadButton::Z,
    GamepadButton::LeftTrigger,
    GamepadButton::LeftTrigger2,
    GamepadButton::RightTrigger,
    GamepadButton::RightTrigger2,
    GamepadButton::Select,
    GamepadButton::Start,
    GamepadButton::Mode,
    GamepadButton::LeftThumb,
    GamepadButton::RightThumb,
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
];
const AXES: [GamepadAxis; 6] = [GamepadAxis::LeftStickX, GamepadAxis::LeftStickY, GamepadAxis::LeftZ, GamepadAxis::RightStickX, GamepadAxis::RightStickY, GamepadAxis::RightZ];

/// Player 2's controller as the relay carries it: which controller (for its button
/// names), whether it is plugged in, and every button's and axis's value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PadState {
    pub name: String,
    pub vendor: Option<u16>,
    pub product: Option<u16>,
    pub connected: bool,
    pub buttons: [f32; BUTTONS.len()],
    pub axes: [f32; AXES.len()],
}

impl PadState {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.push(u8::from(self.connected));
        let name = &self.name.as_bytes()[..whole_chars(&self.name, MAX_NAME)];
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        for id in [self.vendor, self.product] {
            b.extend_from_slice(&id.map_or(u32::MAX, u32::from).to_le_bytes());
        }
        for v in self.buttons.iter().chain(&self.axes) {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    /// A packet's pad state, or `None` for one that is not exactly what [`PadState::encode`]
    /// makes: the longest a name is and every length, flag, button (0 to 1) and axis (-1 to 1)
    /// in range, finite, and nothing left over. Anything else is dropped whole, never
    /// clamped, so no value this game plays is one the relay could not have sent.
    pub fn decode(b: &[u8]) -> Option<PadState> {
        if b.len() > MAX_PACKET {
            return None;
        }
        let b = b.strip_prefix(MAGIC)?;
        let (&connected, b) = b.split_first()?;
        if connected > 1 {
            return None;
        }
        let (&n, b) = b.split_first()?;
        if n as usize > MAX_NAME {
            return None;
        }
        let name = std::str::from_utf8(b.get(..n as usize)?).ok()?.to_owned();
        let mut b = &b[n as usize..];
        let mut word = || -> Option<[u8; 4]> {
            let w = b.get(..4)?.try_into().ok()?;
            b = &b[4..];
            Some(w)
        };
        let id = |w: [u8; 4]| u16::try_from(u32::from_le_bytes(w)).ok();
        let vendor = id(word()?);
        let product = id(word()?);
        let mut s = PadState { name, vendor, product, connected: connected != 0, ..default() };
        for v in s.buttons.iter_mut().chain(s.axes.iter_mut()) {
            *v = f32::from_le_bytes(word()?);
        }
        let in_range = s.buttons.iter().all(|v| (0.0..=1.0).contains(v)) && s.axes.iter().all(|v| (-1.0..=1.0).contains(v));
        (in_range && b.is_empty()).then_some(s)
    }
}

/// The command line's part (main.rs).
#[derive(Debug, Clone, Default)]
pub struct SplitArgs {
    /// `--split`: start split screen once in the world.
    pub start: bool,
    /// `--split-p2 <dir>`: this game is player 2's; the session folder.
    pub p2: Option<PathBuf>,
}

pub struct SplitPlugin(pub SplitArgs);

impl Plugin for SplitPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(view::SplitViewPlugin);
        if let Some(dir) = self.0.p2.clone() {
            // Its HUD and menus are drawn for its half (player 1's file says which).
            app.insert_resource(at_start(&dir, true));
            let socket = bind_relay().and_then(|s| s.set_nonblocking(true).map(|_| s)).map_err(|e| warn!("split: no controller relay: {e}")).ok();
            // This PC's keyboard and mouse are player 1's, whichever window has the focus
            // (module notes, Focus): dropped before anything in this game sees them.
            bevy::winit::hardware_input::set_ignored(true);
            info!("split: player 2's game ignores this PC's keyboard and mouse (they are player 1's); it plays the controller player 1's game relays");
            app.insert_resource(nvf_play::audio_out::SplitSound::default()).insert_resource(nvf_play::split_screen::PlayerTwo).insert_resource(P2 { dir, socket, guard: PadGuard::default(), pad: None, last: PadState::default(), owner: None, mine: None, placed: None, half: None, p1_seen: 0.0, file_at: f32::NEG_INFINITY, picker: Picker::Waiting, restacked: false })
                .init_resource::<InputCount>()
                .add_systems(PreUpdate, p2_receive.before(gamepad_connection_system))
                .add_systems(PreUpdate, p2_strip_real_pads.after(gamepad_connection_system).before(gamepad_event_processing_system))
                .add_systems(PreUpdate, p2_count_input.before(bevy::input::InputSystems))
                .add_systems(Update, (p2_session, p2_give_focus_back.after(p2_session), p2_picker, split_ui.after(p2_session), sound::p2_sound));
        } else {
            // Player 1's game, or one that may become it (the menus' entries).
            nvf_play::split_screen::register_layout(app, "Display");
            if self.0.start {
                if let Some(home) = fnv_install::EngineHome::default_root() {
                    app.insert_resource(at_start(&home.join("split"), false));
                }
            }
            app.insert_resource(SplitScreen { available: true, ask: self.0.start.then_some(true), ..default() })
                .init_resource::<LastPad>()
                .init_resource::<InputCount>()
                .add_systems(PreUpdate, note_last_pad.after(gamepad_connection_system).before(gamepad_event_processing_system))
                .add_systems(PreUpdate, p1_route_pads.run_if(resource_exists::<P1>).after(note_last_pad).before(gamepad_event_processing_system))
                .add_systems(PreUpdate, p1_count_input.run_if(resource_exists::<P1>).before(bevy::input::InputSystems))
                .init_resource::<P2Reaper>()
                .add_systems(Update, reap_p2.before(split_asks))
                .add_systems(Last, p1_quits)
                .add_systems(Update, (split_asks, p1_session.run_if(resource_exists::<P1>), p1_watch_focus.run_if(resource_exists::<P1>), split_ui, p1_backdrop.run_if(p1_or_just_ended), sound::p1_sound).chain().before(crate::window_mode::ApplyWindowMode));
            test_pads::setup(app);
        }
    }
}

/// The HUD and the menus drawn for this game's half while split screen is on, and at the
/// run's own scales once it is over, as soon as either changes
/// (`nvf_play::interface::set_split_ui`): split screen started from the pause menu, its
/// layout changed on the settings page (both games: player 2's follows player 1's file),
/// split screen ended (player 1's game; player 2's closes). The HUD's pieces are made
/// again at the new scale (`nvf_play::interface::HudBuild`). A game that starts in split
/// screen has its half's from the start (`SplitAtStart`), kept until its window is on it.
fn split_ui(p1: Option<Res<P1>>, p2: Option<Res<P2>>, split: Option<Res<SplitScreen>>, mut build: Option<ResMut<nvf_play::interface::HudBuild>>) {
    let asked = split.as_deref().is_some_and(|s| s.ask == Some(true));
    let Some(half) = wanted_half(p1.as_deref().map(|p| p.half), p2.as_deref().map(|p| p.half), asked) else { return };
    nvf_play::interface::set_split_ui(half.map(|h| nvf_play::interface::split_ui_factors(h.as_vec2())), build.as_deref_mut());
}

/// The half this game's interface is to be drawn for: `Some(Some(size))` on a half,
/// `Some(None)` not split, `None` not known yet (no change): player 2's game (`p2`, its
/// half from player 1's file) and player 1's (`p1`, the half its window is put on) once
/// they know theirs; a game where split screen is neither on nor `asked` for, none.
fn wanted_half(p1: Option<Option<UVec2>>, p2: Option<Option<UVec2>>, asked: bool) -> Option<Option<UVec2>> {
    match (p2, p1) {
        (Some(half), _) | (None, Some(half)) => half.map(Some),
        (None, None) if asked => None,
        (None, None) => Some(None),
    }
}

/// A game starting in split screen: the screen as player 1's file last said (16:9 until
/// there is one), and the layout from it for player 2's game (player 1's own takes its
/// setting).
fn at_start(dir: &Path, p2: bool) -> SplitAtStart {
    let text = std::fs::read_to_string(dir.join("p1.txt")).unwrap_or_default();
    let screen = kv(&text, "screen").and_then(|v| {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| Vec2::new(n[2], n[3]))
    });
    let layout = kv(&text, "layout").map(|l| Layout::parse(&l).setting());
    SplitAtStart { screen: screen.unwrap_or(Vec2::new(1920.0, 1080.0)), layout: if p2 { Some(layout.unwrap_or_default()) } else { None } }
}

// ---- Player 1 -------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum P1State {
    /// Not in the world yet.
    Waiting,
    /// Asked to host; waiting for the lobby to be open.
    Hosting,
    /// Player 2's game is running (or was started).
    Running,
}

#[derive(Default)]
struct PadRoute {
    /// The controllers were assigned (split screen's first frame, [`assign_pads`]).
    assigned: bool,
    /// Player 1's controller, if it has one (it always has the keyboard and mouse).
    p1: Option<Entity>,
    /// Player 2's controller, while plugged in.
    p2: Option<Entity>,
    /// Player 2's state as relayed (also its name and ids, to know it again).
    state: PadState,
    /// Player 2's controller's place among the connected ones when it was given (for
    /// `p1.txt`: a load's new run gives it the same one, [`kept_p2_pad`]).
    p2_place: Option<usize>,
    /// Player 2's controller's input was relayed (logged once).
    relayed_noted: bool,
}

/// The controller this game's player last used (a button pressed, or a stick or trigger
/// pushed well past its dead zone), before and during split screen: player 1's at split
/// screen's start ([`assign_pads`]). Also every controller that was used so far: one with no
/// mapping counts as a controller once it was ([`Dealt::dealable`]).
#[derive(Resource, Default)]
struct LastPad {
    last: Option<Entity>,
    used: Vec<Entity>,
}

/// A controller's name, vendor and product.
type PadKind = (String, Option<u16>, Option<u16>);

/// A connected controller as split screen deals it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dealt {
    pad: Entity,
    /// Its buttons and sticks have a known layout (gilrs found a mapping, or its driver gives
    /// one): `gilrs::connected_without_mapping` is false.
    mapped: bool,
    /// It sent input in this game (a button pressed, a stick pushed: [`LastPad`]).
    used: bool,
}

impl Dealt {
    /// Whether split screen gives it out unasked: a controller with no mapping that never
    /// sent input is likely no controller at all (a keyboard's or mouse's extra HID
    /// interface that calls itself one [hypothesis: #6303's vendor 0x3434 device]), so it is
    /// never dealt ahead of, or instead of, a real one; pressing A on it still claims it.
    fn dealable(self) -> bool {
        self.mapped || self.used
    }
}

/// Who gets which controller when split screen starts (module notes, Controllers): the
/// keyboard and mouse are always player 1's, and only dealable controllers
/// ([`Dealt::dealable`]) are given out. A player 1 who plays on a controller (`pad_player`:
/// the Input Device setting) keeps the one it last used (`last`), or takes the first. A
/// player 1 on the keyboard and mouse needs none: player 2 is dealt first, any controller
/// but the one player 1 last used, or that one if it is the only one (#6107); player 1
/// keeps it only when there is another for player 2. `connected` is in the order the
/// controllers were connected; `kept` is player 2's from before a load's restart
/// ([`kept_p2_pad`]), which stays player 2's. Returns (player 1's, player 2's).
fn assign_pads(connected: &[Dealt], last: Option<Entity>, pad_player: bool, kept: Option<Entity>) -> (Option<Entity>, Option<Entity>) {
    let kept = kept.filter(|k| connected.iter().any(|d| d.pad == *k));
    let dealable: Vec<Entity> = connected.iter().filter(|d| d.dealable()).map(|d| d.pad).collect();
    let last = last.filter(|l| dealable.contains(l) && Some(*l) != kept);
    if pad_player {
        let p1 = last.or_else(|| dealable.iter().copied().find(|e| Some(*e) != kept));
        let p2 = kept.or_else(|| dealable.iter().copied().find(|e| Some(*e) != p1));
        return (p1, p2);
    }
    let p2 = kept.or_else(|| dealable.iter().copied().find(|e| Some(*e) != last)).or(last);
    let p1 = last.filter(|l| Some(*l) != p2);
    (p1, p2)
}

/// Who takes a press of `pressed` (a button past half way) on a controller that is not
/// player 2's while split screen is on: player 2 when it presses A (South) while player 2 has
/// none, unless it is the controller of a player 1 who plays on one (a keyboard and mouse
/// player 1 hands its controller over this way, #6107); player 1 when it has none and plays
/// on a controller, or player 2 has one already; otherwise no one (it stays this game's,
/// unassigned, so player 2 can still claim it).
fn pressed_goes_to(south: bool, is_p1s: bool, p1_has: bool, p2_has: bool, pad_player: bool) -> PluggedIn {
    if south && !p2_has && !(is_p1s && pad_player) {
        PluggedIn::PlayerTwo
    } else if !p1_has && (pad_player || p2_has) {
        PluggedIn::PlayerOne
    } else {
        PluggedIn::NoOne
    }
}

/// How the dealing line names a controller: its name, entity, vendor and product, and
/// whether it has a mapping (a phantom device shows in a log, #6303).
fn pad_line(kind: &PadKind, d: &Dealt) -> String {
    let hex = |v: Option<u16>| v.map_or_else(|| "?".to_string(), |v| format!("{v:04x}"));
    let mapping = match (d.mapped, d.used) {
        (true, _) => "mapped",
        (false, true) => "no mapping, used",
        (false, false) => "no mapping, not given out",
    };
    format!("{} ({}, vendor {} product {}, {mapping})", kind.0, d.pad, hex(kind.1), hex(kind.2))
}

/// Whether gilrs connected a controller of this kind with no mapping (the vendored gilrs
/// notes them, `engine/vendor/README.md`).
fn without_mapping(kind: &PadKind) -> bool {
    gilrs::connected_without_mapping(&kind.0, kind.1, kind.2)
}

/// Who takes a controller plugged in while split screen is on: player 1 when it plays on
/// a controller (`pad_player`) and has none, else player 2 when it has none; otherwise no
/// one (it stays this game's, as an unassigned one does, and pressing A on it gives it to
/// player 2 once player 2 has none). A controller with no mapping goes to no one
/// ([`Dealt::dealable`]; `mapped` false).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluggedIn {
    PlayerOne,
    PlayerTwo,
    NoOne,
}

fn plugged_in_goes_to(p1_has: bool, p2_has: bool, pad_player: bool, mapped: bool) -> PluggedIn {
    if !mapped {
        PluggedIn::NoOne
    } else if pad_player && !p1_has {
        PluggedIn::PlayerOne
    } else if !p2_has {
        PluggedIn::PlayerTwo
    } else {
        PluggedIn::NoOne
    }
}

/// Player 2's controller as a load's new run of player 1's game finds it again: the one at
/// the same place among the connected ones (`place`), if it is the same kind (name, vendor
/// and product), else the first of that kind (`kinds[i]` is connected controller `i`'s).
fn kept_p2_pad(kinds: &[PadKind], place: Option<usize>, kind: &PadKind) -> Option<usize> {
    if kind.0.is_empty() {
        return None;
    }
    place.filter(|p| kinds.get(*p) == Some(kind)).or_else(|| kinds.iter().position(|k| k == kind))
}

/// Keyboard and mouse input this PC gave this game (counted each frame, logged once a
/// second while split screen is on): the evidence of which game it reaches.
#[derive(Resource, Default)]
struct InputCount {
    keys: u32,
    buttons: u32,
    motion: u32,
    logged_at: f32,
    dropped_logged: u64,
    /// How many lines this has logged ([`input_log_due`]).
    logs: u32,
}

/// The first input line comes a second after the input does, the next ones this often (a
/// minute and a half of play with the stick or a click is no news each second).
const INPUT_LOG_EVERY: f32 = 300.0;

/// Whether the input counts are logged now: the first time soon, then rarely.
fn input_log_due(logs: u32, since: f32) -> bool {
    since >= if logs == 0 { 1.0 } else { INPUT_LOG_EVERY }
}

#[derive(Resource)]
struct P1 {
    dir: PathBuf,
    layout: Layout,
    state: P1State,
    socket: Option<UdpSocket>,
    p2_at: Option<SocketAddr>,
    file_at: f32,
    placed: Option<(IVec2, UVec2)>,
    /// The size of this game's half once it is on it (its HUD and menus are drawn for it,
    /// [`split_ui`]).
    half: Option<UVec2>,
    pads: PadRoute,
    /// The host save this session belongs to (its file's stem): the one loaded, then
    /// each one written.
    save: Option<String>,
    /// A save for player 2's character was asked for (there was none).
    asked_save: bool,
    /// When player 2's game was last seen running (seconds).
    p2_seen: f32,
    /// This game's window before split screen took half the screen.
    before: Option<WindowBefore>,
    /// The loopback port and secret of the lobby this game opened for player 2, for
    /// `p1.txt`: a load's restart may have to take another port ([`p2_session`]).
    lobby: Option<(u16, u64)>,
    /// Player 2's window (from `p2.txt`), to name it in the focus log.
    p2_hwnd: Option<isize>,
    /// Whether this game's window had the focus (logged as it changes).
    focused: Option<bool>,
    /// Player 2's game as this game started it, watched for an early end
    /// ([`p2_ended`]); `None` once it ended or when this game took over one already running.
    p2_child: Option<std::process::Child>,
    /// This game's window, once marked full screen for the taskbar ([`mark_fullscreen`]).
    marked: Option<isize>,
    /// This game's window is kept over the taskbar now ([`set_on_top`]).
    on_top: bool,
    /// The new run a load hands this game over to, named in `p1.txt` ([`name_in_p1_file`]).
    handed_to: Option<u32>,
}

impl P1 {
    /// Split screen just asked for, player 2 not started yet.
    fn new(dir: PathBuf, layout: Layout, socket: Option<UdpSocket>, save: Option<String>) -> P1 {
        P1 {
            dir,
            layout,
            state: P1State::Waiting,
            socket,
            p2_at: None,
            file_at: f32::NEG_INFINITY,
            placed: None,
            half: None,
            pads: PadRoute::default(),
            save,
            asked_save: false,
            p2_seen: 0.0,
            before: None,
            lobby: None,
            p2_hwnd: None,
            focused: None,
            p2_child: None,
            marked: None,
            on_top: false,
            handed_to: None,
        }
    }

    /// The port the relayed controller is sent from.
    fn pad_port(&self) -> Option<u16> {
        self.socket.as_ref().and_then(|s| s.local_addr().ok()).map(|a| a.port())
    }
}

/// The controller relay's socket: on 127.0.0.1, a port of the system's choosing, and on
/// Windows bound exclusively (`SO_EXCLUSIVEADDRUSE`), so no other program can bind the same
/// port beside it and read or send in its place.
#[cfg(windows)]
fn bind_relay() -> std::io::Result<UdpSocket> {
    use std::os::windows::io::FromRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        bind, closesocket, setsockopt, socket, WSAStartup, AF_INET, INVALID_SOCKET, IN_ADDR, IN_ADDR_0, IPPROTO_UDP, SOCKADDR, SOCKADDR_IN, SOCK_DGRAM, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, WSADATA,
    };
    // SAFETY: plain Winsock calls on a socket made here; on any failure it is closed, and on
    // success the std socket owns it.
    unsafe {
        // Counted, so a second start is harmless; std starts Winsock the same way.
        let mut data: WSADATA = std::mem::zeroed();
        if WSAStartup(0x0202, &mut data) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let s = socket(AF_INET as i32, SOCK_DGRAM, IPPROTO_UDP);
        if s == INVALID_SOCKET {
            return Err(std::io::Error::last_os_error());
        }
        let on: i32 = 1;
        let addr = SOCKADDR_IN { sin_family: AF_INET, sin_port: 0, sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets()) } }, sin_zero: [0; 8] };
        let ok = setsockopt(s, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&on as *const i32).cast(), std::mem::size_of::<i32>() as i32) == 0
            && bind(s, (&addr as *const SOCKADDR_IN).cast::<SOCKADDR>(), std::mem::size_of::<SOCKADDR_IN>() as i32) == 0;
        if !ok {
            let e = std::io::Error::last_os_error();
            closesocket(s);
            return Err(e);
        }
        Ok(UdpSocket::from_raw_socket(s as _))
    }
}

#[cfg(not(windows))]
fn bind_relay() -> std::io::Result<UdpSocket> {
    UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
}

/// Whether this game is split screen's player 1: `NVF_SPLIT_P1` is `1` (set when split
/// screen starts and kept across a load's new run). The one test every user of it makes.
pub(crate) fn is_p1() -> bool {
    std::env::var_os(P1_ENV).is_some_and(|v| v == "1")
}

/// The variable [`is_p1`] reads.
const P1_ENV: &str = "NVF_SPLIT_P1";

/// The window system a game runs on, where it matters (Linux): split screen places each
/// game's window on its half, which X11 allows and Wayland does not [documented: Wayland's
/// xdg-shell has no request for a window's position on the screen; X11 windows are moved
/// with ConfigureWindow].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowSystem {
    /// Not Linux, or neither is there (winit then builds no window).
    Other = 0,
    X11 = 1,
    Wayland = 2,
}

/// This run's [`WindowSystem`], decided before its window is made ([`window_system_at_start`]).
static WINDOW_SYSTEM: AtomicU8 = AtomicU8::new(WindowSystem::Other as u8);

fn window_system() -> WindowSystem {
    match WINDOW_SYSTEM.load(Ordering::Relaxed) {
        1 => WindowSystem::X11,
        2 => WindowSystem::Wayland,
        _ => WindowSystem::Other,
    }
}

/// The window system a Linux game takes, from whether Wayland (`WAYLAND_DISPLAY` or
/// `WAYLAND_SOCKET`) and X11 (`DISPLAY`) are there, read as winit reads them (set and not
/// empty; vendor/winit `platform_impl/linux` `EventLoop::new`): winit takes Wayland first.
/// A split screen game (`split`) takes X11 where it is there, which under a Wayland desktop
/// is XWayland, so its window can be placed on its half [design: split screen keeps two
/// placed windows; on Linux they are X11 windows].
fn window_system_for(split: bool, wayland: bool, x11: bool) -> WindowSystem {
    match (wayland, x11) {
        (_, true) if split => WindowSystem::X11,
        (true, _) => WindowSystem::Wayland,
        (false, true) => WindowSystem::X11,
        (false, false) => WindowSystem::Other,
    }
}

/// Decides this game's window system before Bevy's window plugin builds its event loop
/// (main.rs, before Bevy's plugins are added): on Linux a split screen game (`split`:
/// `--split`, `--split-p2`, or [`is_p1`] kept by a load's restart) asks for X11 where
/// Wayland would be taken (`bevy::winit::window_system`). The line for the log once it is
/// up, when X11 was asked for. Other systems: nothing.
pub fn window_system_at_start(split: bool) -> Option<String> {
    let set = |name: &str| cfg!(target_os = "linux") && std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let wayland = set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET");
    let picked = window_system_for(split, wayland, set("DISPLAY"));
    WINDOW_SYSTEM.store(picked as u8, Ordering::Relaxed);
    (picked == WindowSystem::X11 && wayland).then(|| {
        bevy::winit::window_system::set_x11(true);
        "split: this game's window is an X11 one (XWayland): under Wayland split screen cannot place its windows".to_string()
    })
}

/// Why split screen cannot start in this run, if it cannot: on Linux, a game whose window
/// is a Wayland one (`run`) cannot place it on its half. Where X11 is there too (`x11`, XWayland), a
/// run started with split screen on gets an X11 window ([`window_system_at_start`]): the
/// main menu's Split Screen entry starts one (its load restarts the game with `--split`).
fn split_refused(run: WindowSystem, x11: bool) -> Option<&'static str> {
    match run {
        WindowSystem::Wayland if x11 => Some(WAYLAND_RUN),
        WindowSystem::Wayland => Some(NO_X11),
        _ => None,
    }
}

/// Shown when Add Player 2 is asked in a Linux game on a Wayland window [design].
const WAYLAND_RUN: &str = "Split screen needs an X11 window here: start it from the main menu's Split Screen entry.";
/// Shown when a Linux desktop has Wayland and no XWayland [design].
const NO_X11: &str = "Split screen needs X11 or XWayland, which this desktop doesn't have.";

/// A lobby for this PC only as `p1.txt` names it: `127.0.0.1:<port>#<secret in hex>`.
pub(crate) fn join_text(port: u16, secret: u64) -> String {
    format!("127.0.0.1:{port}#{secret:x}")
}

/// The address and secret of a `join=` value ([`join_text`]); `None` for anything else, any
/// address but 127.0.0.1 included (player 2's socket is IPv4 and bound there, so `[::1]` or
/// 127.0.0.2 could never be reached from it).
pub(crate) fn parse_join(text: &str) -> Option<(SocketAddr, u64)> {
    let (at, secret) = text.trim().split_once('#')?;
    let at: SocketAddr = at.parse().ok().filter(|a: &SocketAddr| a.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST) && a.port() != 0)?;
    let secret = u64::from_str_radix(secret, 16).ok().filter(|s| *s != 0)?;
    Some((at, secret))
}

/// The token player 2's game says Hello with to the lobby whose secret is `secret`: the
/// same for every run of player 2's game in that lobby, so a run started again (a pick or a
/// load hands over to a new process, on a new loopback port, without a goodbye) takes back
/// the slot the last run held, as a known token does (`nvf_coop::net`, a known token is a
/// guest coming back). A token of its own each run made the host, still holding the last
/// run's slot, give the new run the next one: player 2's game said `co-op: Joined the
/// host's game as player 3` [observed: split screen with TTW, a pick from the Load page, logs
/// nvforever-20261221-053404-23968.log (player 1) and nvforever-20261221-053515-73776.log
/// (player 2)]. A guest over the network keeps its key's token across runs in the same way
/// (`coop::connect`). Any join by a loopback code (`127.0.0.1:port#secret`) takes it, which on
/// this PC is only ever player 2's game; a second game joining by the same code would share
/// player 2's slot. The token tells the host nothing the Hello's proof does not already carry,
/// and the host sees the same run's next process by its new loopback port (`Event::Restarted`),
/// so it forgets the last run's trades and duels [design].
pub(crate) fn p2_token(secret: u64) -> u64 {
    // SplitMix64's finaliser over the secret and a constant of this use.
    let mut z = secret ^ 0x5049_4C41_5945_5232;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)).max(1)
}

/// The lobby player 2's game joins, from player 1's session file in `dir`.
pub(crate) fn p2_join(dir: &Path) -> Option<(SocketAddr, u64)> {
    read_kv(&dir.join("p1.txt"), "join").and_then(|v| parse_join(&v))
}

/// A window as it was, to give it back.
#[derive(Debug, Clone)]
struct WindowBefore {
    mode: WindowMode,
    decorations: bool,
    position: WindowPosition,
    size: UVec2,
    /// It already had its half (a run a load started in split screen, placed as the run
    /// before left it): given back maximised, with its frame.
    maximise: bool,
}

impl WindowBefore {
    fn of(w: &Window, half: (IVec2, UVec2)) -> WindowBefore {
        let size = UVec2::new(w.resolution.physical_width(), w.resolution.physical_height());
        let maximise = !w.decorations && w.mode == WindowMode::Windowed && size == half.1;
        WindowBefore { mode: w.mode, decorations: w.decorations || maximise, position: if maximise { WindowPosition::Centered(MonitorSelection::Current) } else { w.position }, size: if maximise { half.1 * 3 / 4 } else { size }, maximise }
    }

    fn give_back(&self, w: &mut Window) {
        w.decorations = self.decorations;
        w.position = self.position;
        w.resolution.set_physical_resolution(self.size.x, self.size.y);
        w.mode = self.mode;
        if self.maximise {
            w.set_maximized(true);
        }
    }
}

/// The menus' asks (`nvf_play::split_screen::SplitScreen`): turns split screen on (player
/// 1's session, [`p1_session`]) or off ([`end_split`]); keeps the entries' state and the
/// command line a load's new run gets ([`with_split_arg`]).
#[allow(clippy::too_many_arguments)]
fn split_asks(
    mut commands: Commands,
    mut split: ResMut<SplitScreen>,
    p1: Option<ResMut<P1>>,
    mut reaper: ResMut<P2Reaper>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut connections: MessageWriter<GamepadConnectionEvent>,
    mut saved: MessageReader<nvf_play::save::SaveDone>,
    mut last_save: Local<Option<Option<String>>>,
    layout: Res<SplitLayout>,
    mut to_menu: MessageReader<nvf_play::pause::MainMenuRequest>,
    (mut lobby, mut switch, coop): (MessageWriter<nvf_play::lobby::LobbyRequest>, ResMut<nvf_play::lobby::CoopSwitch>, Option<Res<crate::coop::Coop>>),
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    // Quit to Main Menu ends split screen: player 2's game closes and the main menu's run
    // starts without `--split` [design: quitting to the main menu ends split screen; before, the main menu came back in player 1's half with player 2's
    // black under it]. A load from the pause menu keeps it.
    if to_menu.read().count() > 0 && (p1.is_some() || split.on_load) {
        split.on_load = false;
        if p1.is_some() {
            split.ask = Some(false);
        }
    }
    let last_save = last_save.get_or_insert_with(loaded_stem);
    for d in saved.read().filter(|d| d.result.is_ok()) {
        *last_save = d.path.file_stem().map(|s| s.to_string_lossy().into_owned());
    }
    // Not in another player's lobby, nor hosting a network one: player 2 would have to join
    // that lobby through this game's relay (not in this part, docs/design/coop-networking.md
    // §17). The lobby split screen opens for this PC only does not count.
    let elsewhere = coop.as_deref().is_some_and(|c| c.is_guest() || (c.is_host() && !c.local_only()));
    if split.available == elsewhere {
        split.available = !elsewhere;
    }
    let refused = split_refused(window_system(), std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()));
    match split.ask.take() {
        Some(true) if elsewhere => warn!("split: this game is in a network lobby (a guest, or its host): no split screen here"),
        Some(true) if p1.is_none() && refused.is_some() => {
            let why = refused.unwrap_or_default();
            warn!("split: not started: this game's window is a Wayland one, which cannot be placed on its half ({why})");
            if let Some(c) = corner.as_mut() {
                c.push(fnv_util::words::tr(why).to_string().into());
            }
        }
        Some(true) if p1.is_none() => {
            // Co-op is off by default: starting split screen from the command line turns
            // it on for this run (not kept).
            if !switch.on {
                switch.on = true;
                info!("split: the Co-op switch is on for this run (split screen needs it)");
            }
            if let Some(home) = fnv_install::EngineHome::default_root() {
                let socket = bind_relay().map_err(|e| warn!("split: no controller relay: {e}")).ok();
                // Player 2's game plays only its own interface sounds, so this game hears
                // the world at player 2's stand-in too (coop.rs `second_listener` fills it).
                std::env::set_var(P1_ENV, "1");
                commands.insert_resource(nvf_play::sfx::SecondListener::default());
                commands.insert_resource(P1::new(home.join("split"), Layout::of_setting(*layout), socket, last_save.clone()));
                split.on = true;
                info!("split: split screen on");
            } else {
                warn!("split: no home folder: split screen not started");
            }
        }
        Some(false) => {
            if let Some(mut p1) = p1 {
                let mut window = windows.single_mut().ok();
                end_split(&mut commands, &mut p1, &mut reaper, window.as_deref_mut(), &mut connections, &mut lobby, coop.as_deref(), "asked");
            }
            split.on = false;
        }
        _ => {}
    }
    SPLIT_ARG.store(if split.on || split.on_load { ARG_ON } else { ARG_OFF }, Ordering::Relaxed);
}

/// Player 2's game after split screen ended: still to be waited for.
#[derive(Resource, Default)]
struct P2Reaper {
    /// The child, and when it was told to end.
    child: Option<(std::process::Child, std::time::Instant)>,
}

/// How long player 2's game has to quit once told to ([`end_split`]) before it is ended.
const P2_QUIT_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// Waits for a child told to end: let go once it has exited, ended when it has had `within`
/// to quit and has not. True while one is still there.
fn reap(child: &mut Option<(std::process::Child, std::time::Instant)>, now: std::time::Instant, within: std::time::Duration) -> bool {
    let Some((c, told)) = child.as_mut() else { return false };
    match c.try_wait() {
        Ok(Some(status)) => {
            info!("split: player 2's game (pid {}) exited ({status})", c.id());
        }
        Ok(None) if now.saturating_duration_since(*told) < within => return true,
        Ok(None) => {
            warn!("split: player 2's game (pid {}) did not quit in {} s: ending it", c.id(), within.as_secs());
            let _ = c.kill();
            let _ = c.wait();
        }
        Err(e) => warn!("split: player 2's game (pid {}) could not be waited for: {e}", c.id()),
    }
    *child = None;
    false
}

/// How long a quitting player 1's game waits for player 2's to quit once told to
/// ([`p1_quits`]) before ending it: player 2's game, a guest, autosaves its own game first
/// when the host ends the lobby (`crate::coop` leave, up to its `SAVE_WAIT`), so a little
/// longer than that [design].
const P2_QUIT_ON_EXIT: std::time::Duration = std::time::Duration::from_secs(crate::coop::leave::SAVE_WAIT as u64 + 2);

/// [`reap`] until the child has quit or has been ended: at most `within` and a little.
fn reap_now(child: &mut Option<(std::process::Child, std::time::Instant)>, within: std::time::Duration) {
    while reap(child, std::time::Instant::now(), within) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Player 1's game quits (`AppExit`) during split screen, or soon after it ended: player 2's
/// game is told at once (`end=1`, [`p2_session`]) instead of finding player 1 gone after
/// [`P1_GONE`], and the game this one started is waited for and ended if it hangs
/// ([`P2_QUIT_ON_EXIT`]). A load's restart (the handoff is leaving) keeps split screen: the
/// new run takes it over.
fn p1_quits(mut exit: MessageReader<AppExit>, p1: Option<ResMut<P1>>, mut reaper: ResMut<P2Reaper>, handoff: Option<Res<crate::handoff::Handoff>>) {
    if exit.read().last().is_none() {
        return;
    }
    if let Some(mut p1) = p1 {
        if handoff.is_some_and(|h| h.leaving()) {
            info!("split: this run hands over to a new one: split screen goes on there");
            return;
        }
        tell_p2_to_quit(&mut p1, &mut reaper);
    }
    reap_now(&mut reaper.child, P2_QUIT_ON_EXIT);
}

/// `end=1` in `p1.txt` (once), and the game this one started handed to the reaper.
fn tell_p2_to_quit(p1: &mut P1, reaper: &mut P2Reaper) {
    let file = p1.dir.join("p1.txt");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if kv(&text, "end").as_deref() != Some("1") {
        write_file(&file, &format!("{text}end=1\n"));
    }
    info!("split: the game quits: player 2's game is told to quit");
    if let Some(child) = p1.p2_child.take() {
        reaper.child = Some((child, std::time::Instant::now()));
    }
}

/// [`reap`], each frame, whether or not split screen is on.
fn reap_p2(mut reaper: ResMut<P2Reaper>) {
    if reaper.child.is_some() {
        reap(&mut reaper.child, std::time::Instant::now(), P2_QUIT_WITHIN);
    }
}

/// Ends split screen: player 2's game is told to close (`end=1` in `p1.txt`,
/// [`p2_session`]), this game's window is given back, player 2's controller is this
/// game's again, and the lobby opened for player 2 closes once empty.
#[allow(clippy::too_many_arguments)]
fn end_split(commands: &mut Commands, p1: &mut P1, reaper: &mut P2Reaper, window: Option<&mut Window>, connections: &mut MessageWriter<GamepadConnectionEvent>, lobby: &mut MessageWriter<nvf_play::lobby::LobbyRequest>, coop: Option<&crate::coop::Coop>, why: &str) {
    let file = p1.dir.join("p1.txt");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    write_file(&file, &format!("{text}end=1\n"));
    let _ = std::fs::remove_file(p1.dir.join("p2.txt"));
    // Player 2's game is kept, to be waited for and, if it does not quit, ended
    // ([`reap_p2`]): not let go of with the session.
    if let Some(child) = p1.p2_child.take() {
        reaper.child = Some((child, std::time::Instant::now()));
    }
    if let Some(h) = p1.marked {
        mark_fullscreen(h, false);
        if p1.on_top {
            set_on_top(h, false);
        }
    }
    if let (Some(w), Some(before)) = (window, &p1.before) {
        before.give_back(w);
    }
    // Player 2's window goes at once, not when its game has quit: it sits over this game's
    // window, so it covered player 1's returning picture for a moment [design]. Off the
    // screen, not hidden: a hidden window gets no more frames, so player 2's game never read
    // the end and stayed, frozen [design].
    if let Some(h) = p1.p2_hwnd {
        put_away(h);
    }
    if let Some(e) = p1.pads.p2 {
        let st = &p1.pads.state;
        connections.write(GamepadConnectionEvent::new(e, GamepadConnection::Connected { name: st.name.clone(), vendor_id: st.vendor, product_id: st.product }));
    }
    info!("split: every controller is player 1's again (and the keyboard and mouse)");
    std::env::remove_var(P1_ENV);
    commands.remove_resource::<nvf_play::sfx::SecondListener>();
    std::env::remove_var(SECRET_ENV);
    commands.remove_resource::<P1>();
    // The lobby opened for player 2 (this PC only) closes with split screen.
    if coop.is_some_and(|c| c.local_only()) {
        info!("split: closing the lobby opened for player 2");
        lobby.write(nvf_play::lobby::LobbyRequest::Close);
    }
    info!("split: split screen ended ({why})");
}

fn button_index(b: GamepadButton) -> Option<usize> {
    BUTTONS.iter().position(|x| *x == b)
}

fn axis_index(a: GamepadAxis) -> Option<usize> {
    AXES.iter().position(|x| *x == a)
}

/// Notes the controller this game's player uses ([`LastPad`]); not player 2's.
fn note_last_pad(mut last: ResMut<LastPad>, mut raw: MessageReader<RawGamepadEvent>, p1: Option<Res<P1>>) {
    let p2 = p1.as_deref().and_then(|p| p.pads.p2);
    for e in raw.read() {
        let used = match e {
            RawGamepadEvent::Button(b) if b.value > 0.5 => Some(b.gamepad),
            RawGamepadEvent::Axis(a) if a.value.abs() > 0.5 => Some(a.gamepad),
            _ => None,
        };
        if let Some(g) = used.filter(|g| Some(*g) != p2) {
            last.last = Some(g);
            if !last.used.contains(&g) {
                last.used.push(g);
            }
        }
    }
}

fn pad_kind(g: &Gamepad, n: Option<&Name>) -> PadKind {
    (n.map_or_else(String::new, |n| n.as_str().to_string()), g.vendor_id(), g.product_id())
}

/// Before this game's controller systems: gives the controllers out when split screen
/// starts ([`assign_pads`]) and as they are plugged in ([`plugged_in_goes_to`]), gives
/// player 2 the first other one that presses A while it has none, keeps player 2's out of
/// this game, and relays it.
fn p1_route_pads(
    mut commands: Commands,
    mut p1: ResMut<P1>,
    mut raw: MessageReader<RawGamepadEvent>,
    pads: Query<(Entity, &Gamepad, Option<&Name>)>,
    last: Res<LastPad>,
    bindings: Option<Res<nvf_play::bindings::Bindings>>,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    let p1 = &mut *p1;
    let pad_player = bindings.is_some_and(|b| b.device == nvf_play::bindings::InputDevice::Controller);
    let r = &mut p1.pads;
    // The log says it in English with the controllers' entities; the corner message says it in
    // the chosen language, without them.
    let mut say = |logged: String, shown: String| {
        info!("split: {logged}");
        if let Some(c) = corner.as_mut() {
            c.push(shown.into());
        }
    };
    if !r.assigned {
        r.assigned = true;
        // Under the stand-in controllers' test aid only they are given out (a real one
        // plugged into the test machine would come first otherwise).
        let mut connected: Vec<(Entity, PadKind)> = pads.iter().filter(|(_, g, _)| test_pads::gives_out(g.vendor_id())).map(|(e, g, n)| (e, pad_kind(g, n))).collect();
        connected.sort_by_key(|(e, _)| e.index_u32());
        let kinds: Vec<PadKind> = connected.iter().map(|(_, k)| k.clone()).collect();
        let entities: Vec<Entity> = connected.iter().map(|(e, _)| *e).collect();
        let dealt: Vec<Dealt> = connected.iter().map(|(e, k)| Dealt { pad: *e, mapped: !without_mapping(k), used: last.used.contains(e) }).collect();
        // A load's new run: player 2's game is still running, with the controller it had.
        let kept = kept_from_file(&p1.dir).and_then(|(place, kind)| kept_p2_pad(&kinds, place, &kind)).map(|i| entities[i]);
        let (mine, theirs) = assign_pads(&dealt, last.last, pad_player, kept);
        let kind_of = |e: Entity| entities.iter().position(|x| *x == e).map(|i| kinds[i].clone()).unwrap_or_default();
        r.p1 = mine;
        if let Some(e) = theirs {
            let (name, vendor, product) = kind_of(e);
            r.state = PadState { name, vendor, product, connected: true, ..default() };
            r.p2 = Some(e);
            r.p2_place = entities.iter().position(|x| *x == e);
        }
        let p1_part = mine.map_or_else(|| "the keyboard and mouse".to_string(), |e| format!("the keyboard and mouse and {} ({e})", kind_of(e).0));
        let p2_part = theirs.map_or_else(|| "no controller yet (plug one in, or press A on one)".to_string(), |e| format!("{} ({e}){}", kind_of(e).0, if kept.is_some() { ", as before the load" } else { "" }));
        let devices = dealt.iter().zip(&kinds).map(|(d, k)| pad_line(k, d)).collect::<Vec<_>>().join("; ");
        info!(
            "split: controllers assigned ({} connected, player 1 last used {:?}, plays on {}): player 1 has {p1_part}; player 2 has {p2_part}; connected: {}",
            entities.len(),
            last.last,
            if pad_player { "a controller" } else { "the keyboard and mouse" },
            if devices.is_empty() { "none" } else { &devices }
        );
        let p1_says = mine.map_or_else(|| "keyboard and mouse".to_string(), |e| format!("keyboard, mouse and {}", kind_of(e).0));
        let p2_says = theirs.map_or_else(|| "press A on a controller".to_string(), |e| kind_of(e).0);
        let one = mine.map_or_else(|| tr("keyboard and mouse").to_string(), |e| fill(tr("keyboard, mouse and {name}"), &[("name", &kind_of(e).0)]));
        let two = theirs.map_or_else(|| tr("press A on a controller").to_string(), |e| kind_of(e).0);
        say(format!("Player 1: {p1_says}. Player 2: {p2_says}."), fill(tr("Player 1: {one}. Player 2: {two}."), &[("one", &one), ("two", &two)]));
    }
    for e in raw.read() {
        match e {
            RawGamepadEvent::Connection(c) => match &c.connection {
                GamepadConnection::Connected { name, vendor_id, product_id } => {
                    let same = !r.state.name.is_empty() && r.state.name == *name && r.state.vendor == *vendor_id && r.state.product == *product_id;
                    if r.p2.is_none() && same && !r.state.connected {
                        r.p2 = Some(c.gamepad);
                        r.state.connected = true;
                        say(format!("Player 2's controller is back ({name})"), fill(tr("Player 2's controller is back ({name})"), &[("name", name)]));
                    } else if r.p1 != Some(c.gamepad) && r.p2 != Some(c.gamepad) {
                        let mapped = !without_mapping(&(name.clone(), *vendor_id, *product_id));
                        match plugged_in_goes_to(r.p1.is_some(), r.p2.is_some(), pad_player, mapped) {
                            PluggedIn::PlayerTwo => {
                                r.state = PadState { name: name.clone(), vendor: *vendor_id, product: *product_id, connected: true, ..default() };
                                r.p2 = Some(c.gamepad);
                                r.p2_place = None;
                                say(format!("Player 2's controller is {name} ({}): plugged in", c.gamepad), fill(tr("Player 2's controller is {name}: plugged in"), &[("name", name)]));
                            }
                            PluggedIn::PlayerOne => {
                                r.p1 = Some(c.gamepad);
                                info!("split: player 1's controller is {name} ({}): plugged in", c.gamepad);
                            }
                            PluggedIn::NoOne => {
                                if !mapped {
                                    info!("split: {name} ({}) plugged in with no mapping: not given out (press A on it to make it player 2's)", c.gamepad);
                                }
                            }
                        }
                    }
                }
                GamepadConnection::Disconnected => {
                    if r.p2 == Some(c.gamepad) {
                        r.p2 = None;
                        r.state.connected = false;
                        r.state.buttons = Default::default();
                        r.state.axes = Default::default();
                        say("Player 2's controller unplugged".to_string(), tr("Player 2's controller unplugged").to_string());
                    } else if r.p1 == Some(c.gamepad) {
                        r.p1 = None;
                        info!("split: player 1's controller unplugged");
                    }
                }
            },
            RawGamepadEvent::Button(RawGamepadButtonChangedEvent { gamepad, button, value }) => {
                if Some(*gamepad) == r.p2 {
                    if let Some(i) = button_index(*button) {
                        r.state.buttons[i] = *value;
                    }
                    if !r.relayed_noted && *value > 0.5 {
                        r.relayed_noted = true;
                        info!("split: player 2's controller pressed {button:?}: relayed to player 2's game, not read by this one");
                    }
                } else if *value > 0.5 {
                    // The fallback for a controller that came without being given: one that
                    // presses A while player 2 has none is player 2's, a keyboard and mouse
                    // player 1's own too ([`pressed_goes_to`]).
                    let p2_has = r.p2.is_some() || r.state.connected;
                    match pressed_goes_to(*button == GamepadButton::South, r.p1 == Some(*gamepad), r.p1.is_some(), p2_has, pad_player) {
                        PluggedIn::PlayerTwo => {
                            let (name, vendor, product) = pads.get(*gamepad).map_or_else(|_| PadKind::default(), |(_, g, n)| pad_kind(g, n));
                            say(format!("Player 2's controller is {name} ({gamepad}): A pressed"), fill(tr("Player 2's controller is {name}: A pressed"), &[("name", &name)]));
                            if r.p1 == Some(*gamepad) {
                                r.p1 = None;
                                info!("split: player 1 plays on the keyboard and mouse: its controller is player 2's now");
                            }
                            r.state = PadState { name, vendor, product, connected: true, ..default() };
                            r.p2 = Some(*gamepad);
                            r.p2_place = None;
                        }
                        PluggedIn::PlayerOne => {
                            r.p1 = Some(*gamepad);
                            info!("split: player 1's controller is {gamepad}: player 1 used it");
                        }
                        PluggedIn::NoOne => {}
                    }
                }
            }
            RawGamepadEvent::Axis(RawGamepadAxisChangedEvent { gamepad, axis, value }) => {
                if Some(*gamepad) == r.p2 {
                    if let Some(i) = axis_index(*axis) {
                        r.state.axes[i] = *value;
                    }
                }
            }
        }
    }
    // Player 2's controller is not this game's.
    if let Some(p2) = r.p2.filter(|e| pads.contains(*e)) {
        commands.entity(p2).remove::<Gamepad>();
    }
    if let (Some(s), Some(at)) = (&p1.socket, p1.p2_at) {
        if r.state.connected || !r.state.name.is_empty() {
            let _ = s.send_to(&r.state.encode(), at);
        }
    }
}

/// Player 2's controller as `p1.txt` keeps it ([`p2_pad_value`]) while player 2's game is
/// running: for a load's new run of this game.
fn kept_from_file(dir: &Path) -> Option<(Option<usize>, PadKind)> {
    live_pid(&std::fs::read_to_string(dir.join("p2.txt")).unwrap_or_default())?;
    parse_p2_pad(&read_kv(&dir.join("p1.txt"), "p2pad")?)
}

/// `p2pad=<place>|<name>|<vendor>|<product>` in `p1.txt`.
fn p2_pad_value(r: &PadRoute) -> Option<String> {
    let st = &r.state;
    let id = |v: Option<u16>| v.map_or_else(String::new, |v| v.to_string());
    (r.p2.is_some() && !st.name.is_empty()).then(|| format!("{}|{}|{}|{}", r.p2_place.map_or_else(String::new, |p| p.to_string()), st.name.replace(['|', '\n'], " "), id(st.vendor), id(st.product)))
}

fn parse_p2_pad(v: &str) -> Option<(Option<usize>, PadKind)> {
    let mut it = v.split('|');
    let place = it.next()?.trim().parse().ok();
    let name = it.next()?.to_string();
    let vendor = it.next().and_then(|x| x.trim().parse().ok());
    let product = it.next().and_then(|x| x.trim().parse().ok());
    Some((place, (name, vendor, product)))
}

/// Counts the keyboard and mouse input this PC gave player 1's game, and logs it once a
/// second while there was some (then every few minutes, [`input_log_due`]), with whether its window has the focus.
fn p1_count_input(
    time: Res<Time>,
    mut n: ResMut<InputCount>,
    mut keys: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut buttons: MessageReader<bevy::input::mouse::MouseButtonInput>,
    mut motion: MessageReader<bevy::input::mouse::MouseMotion>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    n.keys += keys.read().filter(|k| k.window != Entity::PLACEHOLDER && k.state.is_pressed()).count() as u32;
    n.buttons += buttons.read().filter(|b| b.window != Entity::PLACEHOLDER && b.state.is_pressed()).count() as u32;
    n.motion += motion.read().count() as u32;
    let now = time.elapsed_secs();
    if input_log_due(n.logs, now - n.logged_at) && n.keys + n.buttons + n.motion > 0 {
        let focused = windows.single().is_ok_and(|w| w.focused);
        info!("split: input: player 1's game read {} key presses, {} mouse clicks and {} mouse moves from this PC (its window focused: {focused})", n.keys, n.buttons, n.motion);
        *n = InputCount { logged_at: now, logs: n.logs + 1, dropped_logged: n.dropped_logged, ..default() };
    }
}

/// Logs where the focus is while split screen is on: the keyboard, the mouse's moves and
/// the controllers (Windows Gaming Input) reach only the game whose window has it (module
/// notes, Focus).
fn p1_watch_focus(mut p1: ResMut<P1>, windows: Query<&Window, With<PrimaryWindow>>) {
    let Ok(w) = windows.single() else { return };
    // Over the taskbar while the halves are played: while this game's window has the
    // focus, or player 2's (which gives it back). Another program's window, or the
    // taskbar itself (the Windows key, a click on it), taking the focus puts it back
    // under them, so they show as over any game.
    // The windows are put there with the backdrop ([`p1_backdrop`], later in the chain).
    if p1.marked.is_some() {
        let fg = (!w.focused).then(foreground_window).flatten();
        let want = w.focused || (fg.is_some() && fg == p1.p2_hwnd);
        if want != p1.on_top {
            p1.on_top = want;
            info!("split: the halves go {} the taskbar", if want { "over" } else { "back under" });
        }
    }
    if p1.focused == Some(w.focused) {
        return;
    }
    p1.focused = Some(w.focused);
    if w.focused {
        info!("split: focus: player 1's window has it (the keyboard, mouse and controllers reach this game)");
    } else {
        let fg = foreground_window();
        let whose = if fg.is_some() && fg == p1.p2_hwnd { "player 2's window (which gives it back)" } else { "another program's window" };
        info!("split: focus: player 1's window lost it to {whose}");
    }
}

/// Player 1's session: hosting, its window on its half, player 2's game, the files.
/// What starting player 2 reads from player 1's game: its scripts, world and lobby.
type GameParts<'w> = (Option<Res<'w, nvf_play::script::ScriptState>>, Option<Res<'w, nvf_play::PlayWorld>>, Option<ResMut<'w, crate::coop::Coop>>);

#[allow(clippy::too_many_arguments)]
fn p1_session(
    time: Res<Time>,
    mut p1: ResMut<P1>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut windows: Query<(&mut Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>,
    monitors: Query<&Monitor, With<PrimaryMonitor>>,
    mut saved: MessageReader<nvf_play::save::SaveDone>,
    (script, play, mut coop): GameParts,
    (mut split, mut save_asks, layout): (ResMut<SplitScreen>, MessageWriter<nvf_play::save::SaveRequest>, Res<SplitLayout>),
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    (reaper, handoff): (Res<P2Reaper>, Option<Res<crate::handoff::Handoff>>),
) {
    let now = time.elapsed_secs();
    // A load hands this game over to a new run: from the moment it is started, player 2's
    // game is told the new run's process, so it waits for that one through its whole
    // load however long its frames take, not for this one, which ends soon (#7090). This
    // run writes the file no more meanwhile; if the new run fails, this one goes on and
    // names itself again.
    if handoff.as_deref().is_some_and(|h| h.leaving()) {
        if let Some(pid) = handoff.as_deref().and_then(|h| h.new_run()).filter(|&pid| p1.handed_to != Some(pid)) {
            p1.handed_to = Some(pid);
            name_in_p1_file(&p1.dir, pid);
            info!("split: player 2's game is told the new run's process ({pid}) for the load");
        }
        p1.file_at = now;
        return;
    }
    // Until player 2's game is running again: a load's new run names itself in the file
    // the run before wrote (which already names it, but for a run before that one), from
    // its first frames and while its save loads (#7090).
    if p1.state != P1State::Running && now - p1.file_at >= FILE_EVERY {
        p1.file_at = now;
        name_in_p1_file(&p1.dir, std::process::id());
    }
    // The settings page's layout, at once: both windows are placed again (player 2's
    // follows the file, written now).
    let want = Layout::of_setting(*layout);
    if p1.layout != want {
        info!("split: layout {}", want.key());
        p1.layout = want;
        p1.file_at = f32::NEG_INFINITY;
    }
    for d in saved.read().filter(|d| d.result.is_ok()) {
        p1.save = d.path.file_stem().map(|s| s.to_string_lossy().into_owned());
        p1.file_at = f32::NEG_INFINITY;
    }
    let in_world = sim.is_some() && !main_menu.as_deref().is_some_and(|m| m.open);
    // The screen splits at once [design]: player 1's half as soon as split screen is on in
    // the world, before player 2's game is up (its half is black until it is).
    if in_world || p1.state != P1State::Waiting {
        if let (Ok((mut window, handle)), Ok(monitor)) = (windows.single_mut(), monitors.single()) {
            let mine = halves(monitor.physical_position, UVec2::new(monitor.physical_width, monitor.physical_height), p1.layout)[0];
            if p1.before.is_none() {
                p1.before = Some(WindowBefore::of(&window, mine));
            }
            p1.half = Some(mine.1);
            let changed = place(&mut window, mine);
            if changed && p1.placed != Some(mine) {
                p1.placed = Some(mine);
                info!("split: player 1's window on {:?} at {}x{}", mine.0, mine.1.x, mine.1.y);
            }
            // The halves are the screen: no taskbar over them ([`mark_fullscreen`]). Once
            // the window is on its half: leaving full screen unmarks it (winit's own mark
            // of a full-screen window), after this frame's systems.
            if p1.marked.is_none() && !changed {
                if let Some(h) = handle.and_then(hwnd_of) {
                    p1.marked = Some(h);
                    if mark_fullscreen(h, true) {
                        info!("split: player 1's window marked full screen for the taskbar (it goes under the halves)");
                    } else {
                        warn!("split: the taskbar did not take player 1's window as full screen");
                    }
                }
            }
        }
    }
    match p1.state {
        P1State::Waiting if in_world => {
            let Some(coop) = coop.as_deref_mut() else {
                warn!("split: co-op is not in this build: split screen cannot start");
                split.ask = Some(false);
                return;
            };
            // For this PC only: no router port, no firewall prompt. A load's new run opens
            // it again with the secret the run before used, so player 2's game knows it.
            let secret = std::env::var(SECRET_ENV).ok().and_then(|v| u64::from_str_radix(&v, 16).ok()).and_then(nvf_coop::seam::SharedSecret::new);
            info!("split: opening a lobby for player 2 (this PC only)");
            match coop.host_local(secret) {
                Ok((port, secret)) => {
                    std::env::set_var(SECRET_ENV, format!("{secret:x}"));
                    p1.lobby = Some((port, secret));
                }
                Err(why) => {
                    warn!("split: no lobby for player 2: {why}");
                    if let Some(c) = corner.as_mut() {
                        c.push(fnv_util::words::tr(P2_STOPPED).to_string().into());
                    }
                    split.ask = Some(false);
                    return;
                }
            }
            p1.state = P1State::Hosting;
        }
        P1State::Hosting => {
            // Player 2's character is made from this game's newest save: a game with none (a new
            // game) saves one first.
            let saves = fnv_install::EngineHome::user().map(|h| h.saves());
            if saves.as_deref().and_then(newest_save).is_none() {
                if !p1.asked_save {
                    p1.asked_save = true;
                    info!("split: no save yet: saving one for player 2's character");
                    save_asks.write(nvf_play::save::SaveRequest { name: "Split screen".into(), kind: fnv_save::SaveKind::Auto });
                }
                return;
            }
            if p1.lobby.is_some() {
                let (Ok((_, handle)), Ok(monitor)) = (windows.single(), monitors.single()) else { return };
                let screen = (monitor.physical_position, UVec2::new(monitor.physical_width, monitor.physical_height));
                let p2_half = halves(screen.0, screen.1, p1.layout)[1];
                write_p1_file(&p1.dir, p1.layout, screen, handle.and_then(hwnd_of), p1.save.as_deref(), p1.lobby, p1.pad_port(), p2_pad_value(&p1.pads).as_deref());
                if let Some(pid) = live_pid(&std::fs::read_to_string(p1.dir.join("p2.txt")).unwrap_or_default()) {
                    info!("split: player 2's game is already running (pid {pid}): taking it over");
                } else {
                    // The last one's game is gone before a new one starts: two never run
                    // at once, nor does a new one take the old one's files.
                    if reaper.child.is_some() {
                        return;
                    }
                    let data = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.data);
                    let game = match (data, sim.as_deref(), play.as_deref()) {
                        (Some(data), Some(sim), Some(play)) => {
                            let opening = fnv_game::split_premade::Opening::find(data, sim.refs);
                            let location = opening.outside.map(|o| nvf_play::console::place_name(&play.0, o.cell.0));
                            Some(PremadeData { data, forms: sim.forms, plugins: nvf_play::save::plugin_list(&play.0), opening, location })
                        }
                        _ => None,
                    };
                    // The scripts' data is up a little after the world is: player 2's
                    // characters wait for it, rather than player 2 never starting.
                    if game.is_none() {
                        return;
                    }
                    match start_p2(&p1.dir, p2_half, game.as_ref()) {
                        Ok(child) => p1.p2_child = Some(child),
                        Err(e) => {
                            warn!("split: player 2's game not started: {}", e.why);
                            if let Some(c) = corner.as_mut() {
                                let home = p1.dir.parent().unwrap_or(&p1.dir);
                                let text = p2_not_started_text(e.kind, &crate::crash::redact(&home.display().to_string()));
                                // Long enough to read the folder and what to allow.
                                c.push(nvf_play::script_events::Note { text, seconds: Some(P2_REFUSED_SECONDS), ..Default::default() });
                            }
                            split.ask = Some(false);
                            return;
                        }
                    }
                }
                p1.state = P1State::Running;
                p1.p2_seen = now;
            }
        }
        _ => {}
    }
    if p1.state != P1State::Running {
        return;
    }
    // Player 2's game ended with an error (it could not start, or it crashed): split
    // screen ends at once and the player is told, rather than player 1 waiting on a half
    // that stays black [design: no window].
    let p1 = &mut *p1;
    let p2_file = p1.dir.join("p2.txt");
    let current = || live_pid(&std::fs::read_to_string(&p2_file).unwrap_or_default());
    if let Some(why) = p2_ended(&mut p1.p2_child, &p1.dir, current) {
        warn!("split: {why}");
        if let Some(c) = corner.as_mut() {
            c.push(fnv_util::words::tr(P2_STOPPED).to_string().into());
        }
        split.ask = Some(false);
        return;
    }
    let Ok((mut window, handle)) = windows.single_mut() else { return };
    let Ok(monitor) = monitors.single() else { return };
    let screen = (monitor.physical_position, UVec2::new(monitor.physical_width, monitor.physical_height));
    // Re-applied each frame (`place`).
    let mine = halves(screen.0, screen.1, p1.layout)[0];
    p1.half = Some(mine.1);
    // Not before the black backdrop is on the screen under it ([`backdrop::ready`]).
    if (p1.placed.is_some() || backdrop::ready()) && place(&mut window, mine) && p1.placed != Some(mine) {
        p1.placed = Some(mine);
        info!("split: player 1's window on {:?} at {}x{}", mine.0, mine.1.x, mine.1.y);
    }
    if now - p1.file_at >= FILE_EVERY {
        p1.file_at = now;
        write_p1_file(&p1.dir, p1.layout, screen, handle.and_then(hwnd_of), p1.save.as_deref(), p1.lobby, p1.pad_port(), p2_pad_value(&p1.pads).as_deref());
        if trim_console(&p1.dir.join(P2_CONSOLE), P2_CONSOLE_MAX, P2_CONSOLE_KEEP) {
            info!("split: player 2's console cut down to its last {} KB", P2_CONSOLE_KEEP >> 10);
        }
        let p2 = std::fs::read_to_string(p1.dir.join("p2.txt")).unwrap_or_default();
        p1.p2_at = kv(&p2, "port").and_then(|v| v.parse::<u16>().ok()).map(|port| SocketAddr::from(([127, 0, 0, 1], port)));
        p1.p2_hwnd = kv(&p2, "hwnd").and_then(|v| v.parse::<isize>().ok()).filter(|h| *h != 0);
        // Player 2 went Back from the picker ([`p2_back_ends`]), or its game is gone.
        if live_pid(&p2).is_some() {
            p1.p2_seen = now;
        }
        if kv(&p2, "left").as_deref() == Some("1") {
            info!("split: player 2 left ({}); its last lines: {}", kv(&p2, "why").unwrap_or_else(|| "no reason given".into()), p2_last_lines(&p1.dir, 12));
            split.ask = Some(false);
        } else if now - p1.p2_seen > P2_GONE {
            info!("split: player 2's game is gone; its last lines: {}", p2_last_lines(&p1.dir, 12));
            split.ask = Some(false);
        }
    }
}

/// A borderless window at `rect`; true when anything had to change. Called every frame:
/// leaving full screen restores the window's size from before it (winit), after this
/// frame's size, so a size that didn't hold is asked for again [design: player 1's window kept 1280 wide].
fn place(window: &mut Window, (at, size): (IVec2, UVec2)) -> bool {
    let mut changed = false;
    if window.mode != WindowMode::Windowed {
        window.mode = WindowMode::Windowed;
        changed = true;
    }
    if window.decorations {
        window.decorations = false;
        changed = true;
    }
    if window.position != WindowPosition::At(at) {
        window.position = WindowPosition::At(at);
        changed = true;
    }
    if window.resolution.physical_width() != size.x || window.resolution.physical_height() != size.y {
        window.resolution.set_physical_resolution(size.x, size.y);
        changed = true;
    }
    changed
}

/// `join`: the loopback lobby player 2's game joins ([`P1::lobby`]), as
/// `join=127.0.0.1:<port>#<secret>`. `padport`: the port the relayed controller is sent from
/// (player 2's game takes packets from it only, [`PadGuard`]). `p2pad`: player 2's
/// controller ([`p2_pad_value`]).
#[allow(clippy::too_many_arguments)]
fn write_p1_file(dir: &Path, layout: Layout, (at, size): (IVec2, UVec2), hwnd: Option<isize>, save: Option<&str>, join: Option<(u16, u64)>, padport: Option<u16>, p2pad: Option<&str>) {
    let join = join.map(|(p, secret)| format!("join={}\n", join_text(p, secret))).unwrap_or_default();
    let padport = padport.map(|p| format!("padport={p}\n")).unwrap_or_default();
    let pad = p2pad.map(|p| format!("p2pad={p}\n")).unwrap_or_default();
    let text = format!("pid={}\n{}hwnd={}\nlayout={}\nscreen={},{},{},{}\nsave={}\n{join}{padport}{pad}", std::process::id(), started_line(std::process::id()), hwnd.unwrap_or(0), layout.key(), at.x, at.y, size.x, size.y, save.unwrap_or(""));
    write_file(&dir.join("p1.txt"), &text);
}

/// `p1.txt` names process `pid`, the rest kept as it is (the lobby, the screen, player 2's
/// controller): the new run a load starts, named by the run handing over as it starts it
/// and by the new run itself until it writes the whole file, so player 2's game sees
/// player 1's running all through the load ([`P1_GONE`] is shorter than a slow machine's
/// load, #2407). No file, nothing to keep: nothing is written.
fn name_in_p1_file(dir: &Path, pid: u32) {
    let path = dir.join("p1.txt");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let named = with_pid(&text, pid, &started_line(pid));
    if named != text {
        write_file(&path, &named);
    }
}

/// `text` (a `p1.txt`) naming process `pid` (`started`: its [`started_line`]), its other
/// lines kept in order.
fn with_pid(text: &str, pid: u32, started: &str) -> String {
    let rest: String = text.lines().filter(|l| !matches!(l.split_once('=').map(|(k, _)| k.trim()), Some("pid" | "started"))).map(|l| format!("{l}\n")).collect();
    format!("pid={pid}\n{started}{rest}")
}

/// Writes through a temporary file, so the other game never reads half of it.
fn write_file(path: &Path, text: &str) {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).is_err() {
        debug!("split: {} not written", path.display());
    }
}

/// `key=value` from a session file.
fn read_kv(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    kv(&text, key)
}

fn kv(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()))
}

/// What making the premades' saves needs of this game: its data (editor IDs, leveled
/// lists) and its load order.
struct PremadeData {
    data: &'static fnv_game::GameData,
    forms: &'static fnv_sim::FormStore,
    plugins: Vec<fnv_save::PluginEntry>,
    /// Doc Mitchell's opening done, for the premades' defaults.
    opening: fnv_game::split_premade::Opening,
    /// The name of the place outside Doc Mitchell's house, for the load list.
    location: Option<String>,
}

/// Starts player 2's game: this program again, joining this game's lobby for this PC
/// ([`p2_join`]), in its own home on player 2's half. Its saves are the four premades
/// ([`premade_saves`]), and it starts on its main menu, black, with the Load Game page up
/// ([`p2_picker`]), so player 2 picks one there.
fn start_p2(dir: &Path, (at, size): (IVec2, UVec2), game: Option<&PremadeData>) -> Result<std::process::Child, NotStarted> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = dir.join("p2-home");
    std::fs::create_dir_all(home.join("saves")).map_err(|e| NotStarted::io(&home.join("saves"), e))?;
    let mine = fnv_install::EngineHome::user().ok_or_else(|| NotStarted::from("no home folder".to_string()))?;
    let theirs = fnv_install::EngineHome::new(&home);
    // Player 2 plays with player 1's settings (the game's folder among them) and load order.
    let _ = std::fs::copy(mine.config_file(), theirs.config_file());
    if mine.plugins_file().is_file() {
        let _ = std::fs::copy(mine.plugins_file(), theirs.plugins_file());
    }
    let made = premade_saves(&mine.saves(), &home, game)?;
    let args = p2_args(&crate::command_line(), dir, (at, size));
    // What player 2's game writes before its log is up (a refused command line, a game
    // folder it cannot use) and its console after, where player 1's game can read it
    // ([`p2_ended`]): a game started from a shortcut has no console.
    let console_path = dir.join(P2_CONSOLE);
    // Appended to, so [`trim_console`] can cut it down while player 2's game writes it.
    let _ = std::fs::write(&console_path, b"");
    let console = std::fs::OpenOptions::new().create(true).append(true).open(&console_path).map_err(|e| NotStarted::io(&console_path, e))?;
    let console2 = console.try_clone().map_err(|e| NotStarted::io(&console_path, e))?;
    info!("split: player 2's command line: {} {}", exe.display(), args.join(" "));
    let mut cmd = std::process::Command::new(exe);
    cmd.stdin(std::process::Stdio::null()).stdout(console).stderr(console2);
    // Test aids `NVF_SPLIT_TEST_P2_<NAME>`: player 2's game gets each as its own
    // `NVF_PLAY_TEST_<NAME>` (e.g. `NVF_SPLIT_TEST_P2_LOBBY=25:pick=0`,
    // `NVF_SPLIT_TEST_P2_SHOT_DIR`, `NVF_SPLIT_TEST_P2_GOTO`), so the two games' aids
    // and shots of one moment don't collide; player 1's game keeps the plain ones.
    for (name, value) in std::env::vars_os() {
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix("NVF_SPLIT_TEST_P2_")) else { continue };
        cmd.env(format!("NVF_PLAY_TEST_{rest}"), value).env_remove(&name);
    }
    let child = cmd
        .args(&args)
        .env(fnv_install::HOME_ENV, &home)
        .env(P2_ENV, "1")
        .env_remove(P1_ENV)
        .env_remove(SECRET_ENV)
        .env_remove(test_pads::ENV)
        .spawn()
        .map_err(|e| NotStarted { kind: Some(e.kind()), why: e.to_string() })?;
    info!("split: player 2's game started (pid {}) to pick from {made}", child.id());
    write_file(&dir.join("p2.txt"), &format!("pid={}\n{}", child.id(), started_line(child.id())));
    Ok(child)
}

/// Player 2's console, in player 1's session folder ([`start_p2`]).
const P2_CONSOLE: &str = "p2-console.txt";

/// Past this many bytes player 2's console is cut down to its last [`P2_CONSOLE_KEEP`].
const P2_CONSOLE_MAX: u64 = 1 << 20;
const P2_CONSOLE_KEEP: u64 = 64 << 10;

/// Cuts the file at `path` down to its last `keep` bytes once it is over `max`; true when it
/// did. Player 2's game appends to it ([`start_p2`]), so what it writes next goes after the
/// kept part.
fn trim_console(path: &Path, max: u64, keep: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else { return false };
    if len <= max {
        return false;
    }
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(path) else { return false };
    let mut tail = Vec::new();
    let read = f.seek(SeekFrom::Start(len.saturating_sub(keep))).and_then(|_| f.read_to_end(&mut tail));
    // Whole lines: from the first line break on.
    let start = tail.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
    read.is_ok() && f.set_len(0).is_ok() && f.seek(SeekFrom::Start(0)).and_then(|_| f.write_all(&tail[start..])).is_ok()
}

/// What player 1 is told when player 2's game could not start or stopped (its corner
/// messages; the reason is in the log).
const P2_STOPPED: &str = "Player 2's game stopped. Split screen ended; the log says why.";

/// What player 1 is told when player 2's game could not start because a file it needs in
/// NVForever's home could not be written (#9225: a player's `p2-console.txt` open was
/// refused, "Access is denied. (os error 5)", while the same home was read). `{folder}` is
/// the home, with the player's own folder as `%USERPROFILE%` ([`crate::crash::redact`]).
/// What may refuse it is a [hypothesis] from that report: Windows Security's Controlled
/// Folder Access, the folder's permissions, or a OneDrive-kept Documents folder.
const P2_WRITE_REFUSED: &str = "Player 2's game could not start: Windows refused writing to {folder}. Allow NVForever in Windows Security's Controlled folder access, or check the folder's permissions or OneDrive, then try again.";

/// The seconds [`P2_WRITE_REFUSED`] and [`P2_STOPPED`] stay when player 2's game did not
/// start [design: long enough to read a folder and what to allow].
const P2_REFUSED_SECONDS: f32 = 8.0;

/// Why player 2's game did not start ([`start_p2`]): what the log says, and the kind of
/// the file error behind it when there was one, which chooses the corner message
/// ([`p2_not_started_text`]).
#[derive(Debug)]
struct NotStarted {
    why: String,
    kind: Option<std::io::ErrorKind>,
}

impl NotStarted {
    /// A file error on `path`.
    fn io(path: &Path, e: std::io::Error) -> NotStarted {
        NotStarted { kind: Some(e.kind()), why: format!("{}: {e}", path.display()) }
    }
}

impl From<String> for NotStarted {
    fn from(why: String) -> NotStarted {
        NotStarted { why, kind: None }
    }
}

/// A save that could not be written keeps its file error's kind.
impl From<fnv_save::SaveError> for NotStarted {
    fn from(e: fnv_save::SaveError) -> NotStarted {
        let kind = match &e {
            fnv_save::SaveError::Io(_, io) => Some(io.kind()),
            _ => None,
        };
        NotStarted { why: e.to_string(), kind }
    }
}

/// Player 1's corner message when player 2's game did not start: a refused write
/// (`PermissionDenied`, and `ReadOnlyFilesystem`) says which folder and what to allow
/// ([`P2_WRITE_REFUSED`]); anything else is [`P2_STOPPED`], its reason in the log.
fn p2_not_started_text(kind: Option<std::io::ErrorKind>, folder: &str) -> String {
    use std::io::ErrorKind;
    match kind {
        Some(ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => fnv_util::words::tr(P2_WRITE_REFUSED).replace("{folder}", folder),
        _ => fnv_util::words::tr(P2_STOPPED).to_string(),
    }
}

/// Player 2's command line, from this game's as acted on (`line`: main.rs `command_line`,
/// with the mode a start without one gets, `--play --menu`): without this game's load,
/// window and co-op arguments, on its main menu on its half. `--menu` needs `--play`, which
/// a game started with no arguments (a shortcut, a double-click) has only on the acted-on
/// line, not on the one it was started with [design: the same
/// command line refused with "the following required arguments were not provided: --play",
/// exit code 2, before any log].
fn p2_args(line: &[String], dir: &Path, (at, size): (IVec2, UVec2)) -> Vec<String> {
    let mut args = crate::restart_args(line);
    strip_coop_args(&mut args);
    if !args.iter().any(|a| a == "--play") {
        args.insert(0, "--play".into());
    }
    args.extend(["--menu".into(), "--split-p2".into(), dir.display().to_string(), "--size".into(), format!("{}x{}", size.x, size.y), "--window-at".into(), format!("{},{}", at.x, at.y)]);
    args
}

/// Player 2's game, when it has ended with an error: why, with the end of its console
/// ([`P2_CONSOLE`]), for the log. A clean end is not one (a load's restart hands over to a
/// new run, which writes its own `pid` to `p2.txt`; an end of that one is seen there,
/// `P2_GONE`), nor an error end once another run of player 2's (`current`) has taken over.
/// The child is let go once it has ended.
fn p2_ended(child: &mut Option<std::process::Child>, dir: &Path, current: impl Fn() -> Option<u32>) -> Option<String> {
    let status = child.as_mut()?.try_wait().ok()??;
    let pid = child.take().map_or(0, |c| c.id());
    if status.success() {
        info!("split: player 2's game (pid {pid}) ended ({status}); its last lines: {}", p2_last_lines(dir, 12));
        return None;
    }
    if let Some(other) = current().filter(|p| *p != pid) {
        info!("split: player 2's game (pid {pid}) ended ({status}); its new run (pid {other}) plays on");
        return None;
    }
    let console = std::fs::read(dir.join(P2_CONSOLE)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    Some(format!("player 2's game (pid {pid}) ended ({status}); its console: {}", console_tail(&console, 12)))
}

/// Player 2's own log's last `n` lines (newest `nvforever-*.log` in its home's `logs`), on
/// one line, for player 1's log: a split-screen report holds player 1's log only, so this is
/// how it says why player 2's game ended (#5497).
fn p2_last_lines(dir: &Path, n: usize) -> String {
    let logs = dir.join("p2-home").join("logs");
    let newest = std::fs::read_dir(&logs).into_iter().flatten().flatten().filter(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.starts_with("nvforever-") && name.ends_with(".log")
    }).max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let text = newest.and_then(|e| {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(e.path()).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(64 << 10))).ok()?;
        let mut b = Vec::new();
        f.read_to_end(&mut b).ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    }).unwrap_or_default();
    console_tail(&text, n)
}

/// The last `n` lines of a console's text that say something, without its colour codes,
/// on one line.
fn console_tail(text: &str, n: usize) -> String {
    let plain = strip_ansi(text);
    let lines: Vec<&str> = plain.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    let tail = &lines[lines.len().saturating_sub(n)..];
    if tail.is_empty() {
        "(nothing)".into()
    } else {
        tail.join(" | ")
    }
}

/// `text` without its ANSI escape sequences (`ESC [ ... letter`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The start of the file name of each save [`premade_saves`] makes. Player 2's own saves
/// are `Save <n>`, `quicksave`, `autosave` or what its player typed; none of those starts
/// like this, so a generated save never lands on one of them, and the next session's
/// rewrite of the generated ones leaves every other file alone.
const GENERATED_PREFIX: &str = "Premade - ";

/// The file name (stem) of the premade `name`'s save.
fn premade_stem(name: &str) -> String {
    format!("{GENERATED_PREFIX}{name}")
}

/// The file name (stem) of the copy of player 1's current character.
fn continue_stem() -> String {
    format!("{GENERATED_PREFIX}Current character")
}

/// One save [`premade_saves`] makes: its file name (stem), header, picture and body.
struct Generated {
    stem: String,
    header: fnv_save::SaveHeader,
    shot: Vec<u8>,
    body: Vec<u8>,
}

/// Writes `saves` into `dir` (each over its own last session's file) and nothing else:
/// player 2's own saves in `dir` stay where they are. Errors if a stem is not a name a
/// save may be written under, or does not carry [`GENERATED_PREFIX`].
fn write_generated(dir: &Path, saves: &[Generated]) -> Result<(), NotStarted> {
    for g in saves {
        if !g.stem.starts_with(GENERATED_PREFIX) {
            return Err(format!("{}: not a reserved name", g.stem).into());
        }
        let to = fnv_save::path_of(dir, &g.stem)?;
        fnv_save::write(&to, &g.header, &g.shot, &g.body, false)?;
    }
    Ok(())
}

/// Player 2's generated saves, in `<p2 home>\saves`: one per premade (`Premade - <Name>`:
/// the premade's defaults on top of this game's newest save,
/// `fnv_game::split_premade::premade_snapshot`) and a copy of player 1's current character
/// (`Premade - Current character`: this game's newest save as it is; joining takes only
/// the character, the world is the host's). They are fresh templates, rewritten each
/// session.
///
/// Player 2's own saves in that folder (those its game made, including any made from these)
/// are not touched: they show on the Load Game page beside the generated ones. Returns what
/// was made, for the log.
fn premade_saves(host_saves: &Path, p2_home: &Path, game: Option<&PremadeData>) -> Result<String, NotStarted> {
    use fnv_game::split_premade::{premade_snapshot, resolve, PREMADES};
    let saves = p2_home.join("saves");
    let Some(game) = game else { return Err("the game's data is not loaded yet".to_string().into()) };
    // The base of them all: this game's newest save, read once.
    let b = read_base(host_saves, &game.plugins)?;
    let mut made = Vec::new();
    let mut out = Vec::new();
    for (n, p) in PREMADES.iter().enumerate() {
        let r = resolve(p, |e| game.data.by_edid(e), game.forms, b.header.saved_unix ^ (n as u64 + 1));
        if !r.missing.is_empty() {
            warn!("split: {}: not in the load order: {}", p.name, r.missing.join(", "));
        }
        let mut body = b.body.clone();
        body.game = premade_snapshot(&body.game, p, &r, &game.opening);
        body.engine.magazine = None;
        body.engine.magazine_ammo = None;
        if game.opening.done.as_ref().is_some_and(|d| body.engine.active_quest == Some(d.quest.0)) {
            body.engine.active_quest = None;
        }
        let mut h = b.header.clone();
        h.kind = fnv_save::SaveKind::Manual;
        h.player_name = p.name.to_string();
        h.level = 1;
        h.plugins = game.plugins.clone();
        // Its place: right outside Doc Mitchell's house (where a load starts it).
        if let Some(o) = game.opening.outside {
            h.place = fnv_save::Place { world: o.world.map(|w| w.0).or(h.place.world), interior: None, feet: o.pos, heading_deg: o.rot[2].to_degrees(), pitch_deg: 0.0 };
            if let Some(l) = &game.location {
                h.location = l.clone();
            }
        }
        let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        out.push(Generated { stem: premade_stem(p.name), header: h, shot: b.shot.clone(), body: bytes });
        made.push(format!("{} (defaults)", p.name));
    }
    // Player 1's current character as it is: nothing held, nothing mid-reload.
    let mut body = b.body.clone();
    body.engine.magazine = None;
    body.engine.magazine_ammo = None;
    let mut h = b.header.clone();
    h.kind = fnv_save::SaveKind::Manual;
    h.plugins = game.plugins.clone();
    let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    made.push(format!("{} ({})", continue_stem(), h.player_name));
    out.push(Generated { stem: continue_stem(), header: h, shot: b.shot.clone(), body: bytes });
    write_generated(&saves, &out)?;
    Ok(made.join(", "))
}

/// The save the generated saves are made from.
struct Base {
    header: fnv_save::SaveHeader,
    shot: Vec<u8>,
    body: nvf_play::save::SaveBody,
}

/// This game's newest save, remapped to the load order running now.
fn read_base(host_saves: &Path, plugins: &[fnv_save::PluginEntry]) -> Result<Base, String> {
    let path = newest_save(host_saves).ok_or("no save for player 2's characters yet: save once first")?;
    let shot = fnv_save::read(&path).map(|f| f.shot).unwrap_or_default();
    let (header, body, _) = nvf_play::save::read_for_load(&path, plugins)?;
    Ok(Base { header, shot, body })
}

/// Takes this game's own co-op and split arguments out of a command line for player 2's
/// (it joins the lobby `p1.txt` names, whatever lobby this game's own line asks for).
fn strip_coop_args(args: &mut Vec<String>) {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let name = a.split('=').next().unwrap_or(a);
        match name {
            "--split" => i += 1,
            "--host" | "--join" | "--coop-name" | "--split-p2" => i += if a.contains('=') { 1 } else { 2 },
            _ => {
                out.push(a.clone());
                i += 1;
            }
        }
    }
    *args = out;
}

/// The stem of the save this run was started with (`--load`), if any.
fn loaded_stem() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.iter().position(|a| a == "--load").and_then(|i| args.get(i + 1).cloned()).or_else(|| args.iter().find_map(|a| a.strip_prefix("--load=").map(String::from)))?;
    Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned())
}

fn newest_save(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "nvfsave"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

// ---- Player 2 -------------------------------------------------------------------------

#[derive(Resource)]
struct P2 {
    dir: PathBuf,
    socket: Option<UdpSocket>,
    /// What of the relay's packets is read ([`PadGuard`]).
    guard: PadGuard,
    /// The relayed controller's entity in this game.
    pad: Option<Entity>,
    last: PadState,
    owner: Option<isize>,
    /// This game's window.
    mine: Option<isize>,
    placed: Option<(IVec2, UVec2)>,
    /// The size of this game's half, from player 1's file ([`split_ui`]).
    half: Option<UVec2>,
    /// When player 1's game was last seen running (seconds).
    p1_seen: f32,
    file_at: f32,
    /// Where player 2 is in picking its character ([`p2_picker`]).
    picker: Picker,
    /// The window was put back above player 1's once (logged once).
    restacked: bool,
}

/// Player 2's character picker, the main menu's Load Game page ([`p2_picker`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picker {
    /// The main menu is not up yet.
    Waiting,
    /// The page was asked for.
    Asked,
    /// The page is up.
    Up,
    /// Done: a character was picked (this run ends in a load), or Back ended split screen.
    Done,
}

/// On the relayed controller: not one of this machine's real ones.
#[derive(Component)]
struct RelayedPad;

/// The most packets one frame reads from the relay socket, accepted or not: a program
/// sending to the port faster than that cannot keep this game in the loop.
const MAX_READS_PER_FRAME: usize = 64;

/// Reads up to [`MAX_READS_PER_FRAME`] packets from the relay socket: the newest state that
/// was accepted ([`PadGuard`]) and decoded, and how many packets were read.
fn drain_pad(s: &UdpSocket, guard: &mut PadGuard, now: f32) -> (Option<PadState>, usize) {
    let mut newest = None;
    // One byte more than the longest packet: a longer one is read as too long, not cut.
    let mut buf = [0u8; MAX_PACKET + 1];
    let mut reads = 0;
    while reads < MAX_READS_PER_FRAME {
        let Ok((n, from)) = s.recv_from(&mut buf) else { break };
        reads += 1;
        if !guard.accepts(from, now) {
            continue;
        }
        if let Some(st) = PadState::decode(&buf[..n]) {
            newest = Some(st);
        }
    }
    (newest, reads)
}

/// Plays the relayed controller as this game's own: connected, its buttons and axes as
/// they change.
fn p2_receive(time: Res<Time<Real>>, mut commands: Commands, mut p2: ResMut<P2>, mut connections: MessageWriter<GamepadConnectionEvent>, mut raw: MessageWriter<RawGamepadEvent>) {
    let p2 = &mut *p2;
    let Some(s) = &p2.socket else { return };
    let now = time.elapsed_secs();
    let (newest, _) = drain_pad(s, &mut p2.guard, now);
    let Some(st) = newest else { return };
    if st.connected && p2.pad.is_none() {
        let e = commands.spawn(RelayedPad).id();
        let c = GamepadConnectionEvent::new(e, GamepadConnection::Connected { name: st.name.clone(), vendor_id: st.vendor, product_id: st.product });
        connections.write(c.clone());
        raw.write(RawGamepadEvent::Connection(c));
        p2.pad = Some(e);
        p2.last = PadState { connected: true, ..st.clone() };
        p2.last.buttons = Default::default();
        p2.last.axes = Default::default();
        info!("split: player 2's controller connected ({})", st.name);
    } else if !st.connected {
        if let Some(e) = p2.pad.take() {
            let c = GamepadConnectionEvent::new(e, GamepadConnection::Disconnected);
            connections.write(c.clone());
            raw.write(RawGamepadEvent::Connection(c));
            info!("split: player 2's controller unplugged");
        }
        p2.last = st;
        return;
    }
    let Some(e) = p2.pad else { return };
    for (i, b) in BUTTONS.iter().enumerate() {
        if st.buttons[i] != p2.last.buttons[i] {
            raw.write(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(e, *b, st.buttons[i])));
        }
    }
    for (i, a) in AXES.iter().enumerate() {
        if st.axes[i] != p2.last.axes[i] {
            raw.write(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(e, *a, st.axes[i])));
        }
    }
    p2.last = st;
}

/// This machine's real controllers are player 1's: this game reads only the relayed one.
fn p2_strip_real_pads(mut commands: Commands, pads: Query<Entity, (With<Gamepad>, Without<RelayedPad>)>) {
    for e in &pads {
        commands.entity(e).remove::<Gamepad>();
    }
}

/// This PC's keyboard and mouse never reach player 2's game (`bevy::winit::hardware_input`
/// drops them): logs how many were dropped, once a second while more come, and warns of
/// any that reached it all the same (only test aids' own input may).
fn p2_count_input(
    time: Res<Time>,
    mut n: ResMut<InputCount>,
    mut keys: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut buttons: MessageReader<bevy::input::mouse::MouseButtonInput>,
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    mut motion: MessageReader<bevy::input::mouse::MouseMotion>,
) {
    n.keys += keys.read().filter(|k| k.window != Entity::PLACEHOLDER).count() as u32;
    n.buttons += buttons.read().filter(|b| b.window != Entity::PLACEHOLDER).count() as u32 + wheel.read().filter(|w| w.window != Entity::PLACEHOLDER).count() as u32;
    n.motion += motion.read().count() as u32;
    let now = time.elapsed_secs();
    if !input_log_due(n.logs, now - n.logged_at) {
        return;
    }
    let dropped = bevy::winit::hardware_input::dropped();
    let reached = n.keys + n.buttons + n.motion;
    if reached > 0 {
        warn!("split: input: {} key, {} mouse button and {} mouse move events from this PC reached player 2's game", n.keys, n.buttons, n.motion);
    }
    if dropped != n.dropped_logged {
        info!("split: input: player 2's game dropped {} keyboard and mouse events from this PC so far ({} more); none reached it", dropped, dropped - n.dropped_logged);
    }
    let logs = if reached > 0 || dropped != n.dropped_logged { n.logs + 1 } else { n.logs };
    *n = InputCount { logged_at: now, dropped_logged: dropped, logs, ..default() };
}

/// Player 2's window never keeps the focus: whatever gave it to it (a click before its
/// window was made unable to take it, Windows showing it again, another program), this
/// game hands it straight back to player 1's window, which it may do while it holds it
/// (module notes, Focus). Checked every frame.
fn p2_give_focus_back(p2: Res<P2>, mut given: Local<u32>, mut logged_at: Local<f32>, time: Res<Time>) {
    let (Some(mine), Some(owner)) = (p2.mine, p2.owner) else { return };
    if foreground_window() != Some(mine) {
        return;
    }
    let ok = give_foreground(owner);
    *given += 1;
    let now = time.elapsed_secs();
    if *given == 1 || now - *logged_at >= 1.0 {
        *logged_at = now;
        info!("split: focus: player 2's window had it: given back to player 1's window ({}, {} time(s) so far)", if ok { "done" } else { "Windows refused" }, *given);
    }
}

/// Player 2's session: its window on its half, owned by player 1's; its files; quitting
/// when player 1's game is gone. On the real clock: the game's stands still while the
/// world is paused (player 1's load pauses it for both), and this game must go on
/// following player 1's file then, to join the new run's lobby (#7090).
fn p2_session(time: Res<Time<Real>>, mut p2: ResMut<P2>, mut windows: Query<(&mut Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>, mut exit: MessageWriter<AppExit>, coop: Option<Res<crate::coop::Coop>>) {
    let now = time.elapsed_secs();
    if now - p2.file_at < FILE_EVERY {
        return;
    }
    p2.file_at = now;
    let Ok((mut window, handle)) = windows.single_mut() else { return };
    let text = std::fs::read_to_string(p2.dir.join("p1.txt")).unwrap_or_default();
    // Player 1 ended split screen ([`end_split`]).
    if kv(&text, "end").as_deref() == Some("1") {
        info!("split: player 1 ended split screen: quitting");
        exit.write(AppExit::Success);
        return;
    }
    p2.guard.from_port = kv(&text, "padport").and_then(|v| v.parse().ok());
    let port = p2.socket.as_ref().and_then(|s| s.local_addr().ok()).map_or(0, |a| a.port());
    p2.mine = handle.and_then(hwnd_of);
    write_file(&p2.dir.join("p2.txt"), &format!("pid={}\n{}port={port}\nhwnd={}\n", std::process::id(), started_line(std::process::id()), p2.mine.unwrap_or(0)));
    let p1_alive = live_pid(&text).is_some();
    if p1_alive || p2.p1_seen == 0.0 {
        p2.p1_seen = now.max(f32::MIN_POSITIVE);
    } else if now - p2.p1_seen > P1_GONE {
        info!("split: player 1's game is gone: quitting");
        exit.write(AppExit::Success);
        return;
    }
    // Player 1's game came back from a load's restart on another port (its old one was
    // taken): join it there, keeping this player's place.
    if let (Some((at, _)), Some(coop)) = (kv(&text, "join").and_then(|v| parse_join(&v)), coop) {
        if coop.follow_host(at) {
            info!("split: player 1's game is at {at} now");
        }
    }
    let layout = kv(&text, "layout").map_or(Layout::TopBottom, |l| Layout::parse(&l));
    if let Some(v) = kv(&text, "screen") {
        let n: Vec<i64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [x, y, w, h] = n[..] {
            let half = halves(IVec2::new(x as i32, y as i32), UVec2::new(w.max(2) as u32, h.max(2) as u32), layout)[1];
            p2.half = Some(half.1);
            if place(&mut window, half) && p2.placed != Some(half) {
                p2.placed = Some(half);
                info!("split: player 2's window on {:?} at {}x{}", half.0, half.1.x, half.1.y);
            }
        }
    }
    let owner = kv(&text, "hwnd").and_then(|v| v.parse::<isize>().ok()).filter(|h| *h != 0);
    if let (Some(owner), Some(mine)) = (owner, handle.and_then(hwnd_of)) {
        if p2.owner != Some(owner) {
            own_by(mine, owner);
            p2.owner = Some(owner);
            info!("split: player 2's window owned by player 1's");
            raise_over(mine, owner);
        }
        // Setting the owner after the window was made doesn't stack it again, and a window
        // that is never activated is never brought up, so it could stay under other
        // windows [design: player 2's half showed the desktop]: so this one is kept right above player 1's in the stack, whatever is in
        // front (a dialog can hold the foreground [design]), without
        // taking the focus.
        if raise_over(mine, owner) && !p2.restacked {
            p2.restacked = true;
            info!("split: player 2's window stacked above player 1's");
        }
    }
}

/// Player 2's game starts on its main menu, black, joining player 1's lobby for this PC
/// ([`p2_join`]). This opens the Load Game page once, which lists the four premades' saves
/// ([`premade_saves`]) and is player 2's picker: picking one loads it (`nvf_play::save`,
/// `crate::handoff`), in a new run started with `--load <Name>.nvfsave`, which joins again.
/// Back from the page ends split screen [design: the simpler of reopening the picker and
/// ending]: player 2's game tells player 1's it left (`left=1` in `p2.txt`) and quits;
/// player 1's gets the whole screen back ([`p1_session`]).
fn p2_picker(mut p2: ResMut<P2>, main_menu: Option<Res<nvf_play::main_menu::MainMenu>>, page: Res<nvf_play::pause::Page>, mut request: ResMut<nvf_play::pause::PageRequest>, mut exit: MessageWriter<AppExit>) {
    let up = main_menu.is_some_and(|m| m.open);
    match p2.picker {
        Picker::Waiting if up => {
            request.0 = Some(nvf_play::pause::Page::Load { selected: 0 });
            p2.picker = Picker::Asked;
            info!("split: player 2 picks a character");
        }
        Picker::Asked if matches!(*page, nvf_play::pause::Page::Load { .. }) => {
            // Only what the player does while the page is up counts: a stale flag from an
            // earlier pick that failed must not read a later Back as a pick.
            nvf_play::pause::LOAD_PAGE_PICKED.store(false, std::sync::atomic::Ordering::Relaxed);
            nvf_play::pause::LOAD_PAGE_BACK.store(false, std::sync::atomic::Ordering::Relaxed);
            p2.picker = Picker::Up;
        }
        Picker::Up if up && *page == nvf_play::pause::Page::Main && request.0.is_none() => {
            // Only Back on the page ends split screen. Picking a save also sends the page to
            // the column (the load starts), which ended it too: player 2's game quit 6-14 s
            // after joining, as soon as its player picked (#5497). Anything else that
            // closes the page opens the picker again.
            let flag = |f: &std::sync::atomic::AtomicBool| f.swap(false, std::sync::atomic::Ordering::Relaxed);
            if flag(&nvf_play::pause::LOAD_PAGE_PICKED) {
                // Picking a character sends the page to the column as the load starts; this
                // run ends in the load and the new run joins again (module notes).
                info!("split: player 2 picked a character: loading it");
                p2.picker = Picker::Done;
                return;
            }
            if !nvf_play::pause::LOAD_PAGE_BACK.load(std::sync::atomic::Ordering::Relaxed) {
                info!("split: player 2's character picker was closed by something other than Back (joining the host's world?): opening it again");
                request.0 = Some(nvf_play::pause::Page::Load { selected: 0 });
                p2.picker = Picker::Asked;
                return;
            }
            nvf_play::pause::LOAD_PAGE_BACK.store(false, std::sync::atomic::Ordering::Relaxed);
            p2.picker = Picker::Done;
            info!("split: player 2 went back from the picker: leaving split screen");
            write_file(&p2.dir.join("p2.txt"), &format!("pid={}
{}left=1
why=went back from the character picker
", std::process::id(), started_line(std::process::id())));
            exit.write(AppExit::Success);
        }
        _ => {}
    }
}

/// While split screen is on ([`P1`]), and on the frame after it ends (to take the backdrop
/// down): a single player's frames never run [`p1_backdrop`], a main-thread system.
fn p1_or_just_ended(p1: Option<Res<P1>>, mut existed: Local<bool>) -> bool {
    let now = p1.is_some();
    let ended = *existed && !now;
    *existed = now;
    now || ended
}

/// The black backdrop under both halves ([`backdrop`]): up from split screen's first
/// frame (this runs after [`split_asks`] and before player 1's window goes to its half,
/// which Bevy's window systems apply later in the frame) till split screen ends; it says
/// player 2 is joining while player 2's window isn't showing.
fn p1_backdrop(p1: Option<Res<P1>>, mut panel: Local<backdrop::Backdrop>, windows: Query<&RawHandleWrapper, With<PrimaryWindow>>, monitors: Query<&Monitor, With<PrimaryMonitor>>, _main_thread: bevy::ecs::system::NonSendMarker) {
    let Some(p1) = p1 else {
        panel.hide("split screen ended");
        return;
    };
    let (Ok(handle), Ok(monitor)) = (windows.single(), monitors.single()) else { return };
    let Some(mine) = hwnd_of(handle) else { return };
    let screen = (monitor.physical_position, UVec2::new(monitor.physical_width, monitor.physical_height));
    let p2_half = halves(screen.0, screen.1, p1.layout)[1];
    let joining = !p1.p2_hwnd.is_some_and(backdrop::shown);
    panel.show(mine, p1.p2_hwnd, backdrop::Look { screen, p2_half, joining }, p1.on_top);
}

// ---- Windows --------------------------------------------------------------------------

fn hwnd_of(h: &RawHandleWrapper) -> Option<isize> {
    match h.get_window_handle() {
        wgpu::rwh::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

/// Makes `window` owned by `owner` (they move, minimise and stay on top together) and
/// never activated by a click, so the keyboard stays with the owning window.
#[cfg(windows)]
fn own_by(window: isize, owner: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWLP_HWNDPARENT, GWL_EXSTYLE, WS_EX_NOACTIVATE};
    let hwnd = window as windows_sys::Win32::Foundation::HWND;
    // SAFETY: both are top-level windows of this machine's games; the calls only change
    // window attributes, and fail harmlessly on a window that has gone.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
    }
}

#[cfg(not(windows))]
fn own_by(_window: isize, _owner: isize) {}

/// Puts `window` directly above `owner` in the stack (at the top when `owner` is), without
/// activating it, so the keyboard stays where it is; true when it had to move and Windows
/// moved it.
#[cfg(windows)]
fn raise_over(window: isize, owner: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindow, GetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GW_HWNDPREV, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOPMOST};
    type Hwnd = windows_sys::Win32::Foundation::HWND;
    // SAFETY: top-level windows of the two players' games; the calls only read and change
    // the stacking order, and fail harmlessly on a window that has gone.
    unsafe {
        let above = GetWindow(owner as Hwnd, GW_HWNDPREV);
        if above as isize == window {
            return false;
        }
        let topmost = |w: Hwnd| !w.is_null() && GetWindowLongPtrW(w, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0;
        // Player 1's window in the topmost band (split screen over the taskbar): this one
        // goes in the band too, right over it. Raised to the top of the windows that are not
        // topmost, it took its owner along out of the band, under the black backdrop, player
        // 1's half black for a frame [design].
        // Otherwise inserting after an always-on-top window would make this one always on top.
        let after = if topmost(owner as Hwnd) {
            if above.is_null() { HWND_TOPMOST } else { above }
        } else if above.is_null() || topmost(above) {
            HWND_TOP
        } else {
            above
        };
        SetWindowPos(window as Hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0
    }
}

#[cfg(not(windows))]
fn raise_over(_window: isize, _owner: isize) -> bool {
    false
}

/// The window that has the focus (the foreground window), if any.
#[cfg(windows)]
fn foreground_window() -> Option<isize> {
    // SAFETY: reads which window is in the foreground; no pointers are passed.
    let w = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    (!w.is_null()).then_some(w as isize)
}

#[cfg(not(windows))]
fn foreground_window() -> Option<isize> {
    None
}

/// Gives the focus to `window`; true when Windows did. A process may do this while one of
/// its windows has the focus [documented: Win32 `SetForegroundWindow`'s conditions].
#[cfg(windows)]
fn give_foreground(window: isize) -> bool {
    // SAFETY: `window` is player 1's top-level window; the call fails harmlessly if it has
    // gone.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(window as windows_sys::Win32::Foundation::HWND) != 0 }
}

#[cfg(not(windows))]
fn give_foreground(_window: isize) -> bool {
    false
}

/// Marks player 1's window as a full-screen one (`on`), or as an ordinary one again, for the
/// taskbar: while a window so marked is the active one, the taskbar goes to the bottom of
/// the stack instead of staying over it [documented: Win32 `ITaskbarList2::MarkFullscreenWindow`].
/// Windows takes only a window that covers its whole monitor as full screen on its own, and
/// neither half does, so without it the taskbar stayed over the halves' bottom edge
/// [design]. Done on a thread of its own, in a
/// single-threaded COM apartment of its own (the taskbar's object asks for one). True when
/// the taskbar took it.
#[cfg(windows)]
fn mark_fullscreen(window: isize, on: bool) -> bool {
    use std::ffi::c_void;
    use windows_sys::core::{GUID, HRESULT};
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    /// `ITaskbarList2`'s table of functions: `IUnknown`'s, `ITaskbarList`'s, then its own
    /// [documented: shobjidl_core.h, the order the interfaces declare them].
    #[repr(C)]
    struct TaskbarList2 {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        add_tab: usize,
        delete_tab: usize,
        activate_tab: usize,
        set_active_alt: usize,
        mark_fullscreen_window: unsafe extern "system" fn(*mut c_void, *mut c_void, i32) -> HRESULT,
    }
    /// IID_ITaskbarList2 [documented: shobjidl_core.h].
    const IID_ITASKBARLIST2: GUID = GUID::from_u128(0x602d4995_b13a_429b_a66e_1935e44f4317);
    let run = move || {
        // SAFETY: COM is set up and torn down on this thread only; the object is checked,
        // used through its documented table and released before the apartment ends.
        unsafe {
            let init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut list: *mut c_void = std::ptr::null_mut();
            let made = CoCreateInstance(&windows_sys::Win32::UI::Shell::TaskbarList, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ITASKBARLIST2, &mut list);
            let mut ok = false;
            if made >= 0 && !list.is_null() {
                let table = &**(list as *mut *const TaskbarList2);
                ok = (table.hr_init)(list) >= 0 && (table.mark_fullscreen_window)(list, window as *mut c_void, i32::from(on)) >= 0;
                (table.release)(list);
            }
            if init >= 0 {
                CoUninitialize();
            }
            ok
        }
    };
    std::thread::Builder::new().name("split taskbar".into()).spawn(run).ok().and_then(|t| t.join().ok()).unwrap_or(false)
}

#[cfg(not(windows))]
fn mark_fullscreen(_window: isize, _on: bool) -> bool {
    false
}

/// Puts window `window` (player 2's, another process's) off the screen, without waiting on
/// its game; it stays shown, so its game goes on to quit.
#[cfg(windows)]
fn put_away(window: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER};
    // Its place in the stack is left: an owned window stays over its owner, so sending it
    // to the bottom took player 1's window down too, under every program [design: 4 s of desktop after Quit to Main Menu].
    // SAFETY: moves another process's window; fails harmlessly once it is gone.
    unsafe {
        SetWindowPos(window as _, std::ptr::null_mut(), -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}
#[cfg(not(windows))]
fn put_away(_window: isize) {}

/// Puts player 1's window over the taskbar (`on`: always on top), or back among the other
/// windows; used as split screen ends. While split screen is on, the backdrop keeps the
/// whole stack instead ([`backdrop`]): player 2's window, owned from another process, did
/// not follow player 1's into the topmost band [design]. Marking the window full screen for the taskbar ([`mark_fullscreen`]) was not
/// enough: the taskbar stayed over the halves' bottom edge with the mark taken [design]. True when Windows did it.
#[cfg(windows)]
fn set_on_top(window: isize, on: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE};
    // SAFETY: `window` is this process's own top-level window; only its z-order changes.
    unsafe { SetWindowPos(window as _, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0 }
}

#[cfg(not(windows))]
fn set_on_top(_window: isize, _on: bool) -> bool {
    false
}

/// `started=<when process `pid` began>` and a newline, for a session file, or nothing where
/// that cannot be told: with `pid` it names one process, which a process that later got the
/// same number is not ([`live_pid`]).
fn started_line(pid: u32) -> String {
    process_started(pid).map(|t| format!("started={t}\n")).unwrap_or_default()
}

/// The process a session file's text names (`pid=`, with `started=` when it has it), when
/// it is still running: a number a later process was given is not the one the file names,
/// so a stale file never keeps a half black or a player 2's game running.
fn live_pid(text: &str) -> Option<u32> {
    let pid = kv(text, "pid")?.parse::<u32>().ok()?;
    if !process_alive(pid) {
        return None;
    }
    let named = kv(text, "started").and_then(|v| v.parse::<u64>().ok());
    match (named, process_started(pid)) {
        (Some(named), Some(now)) if named != now => None,
        _ => Some(pid),
    }
}

/// When process `pid` began (Windows' creation time, in 100 ns units since 1601); `None`
/// where it cannot be told.
#[cfg(windows)]
fn process_started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is checked and closed here; the times are written to locals.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        CloseHandle(h);
        ok.then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// When process `pid` began (Linux: clock ticks after boot, `/proc/<pid>/stat`); `None` for
/// one that is gone or has ended (a zombie).
#[cfg(target_os = "linux")]
fn process_started(pid: u32) -> Option<u64> {
    proc_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?).filter(|s| s.running).map(|s| s.started)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_started(_pid: u32) -> Option<u64> {
    None
}

/// What split screen reads of a Linux process's `/proc/<pid>/stat` line.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProcStat {
    /// Not ended: a zombie (`Z`, ended but not yet waited for, as player 2's game is to
    /// player 1's until it is reaped) or dead (`X`) process is not running.
    running: bool,
    /// Field 22, `starttime`: when it began, in clock ticks after boot.
    started: u64,
}

/// A `/proc/<pid>/stat` line read [documented: proc(5), /proc/pid/stat: field 3 `state`,
/// field 22 `starttime`]. Field 2 is the program's name in parentheses, which may itself
/// hold spaces and parentheses, so the fields after it are counted from its last `)`.
#[cfg(any(target_os = "linux", test))]
fn proc_stat(text: &str) -> Option<ProcStat> {
    let mut rest = text[text.rfind(')')? + 1..].split_ascii_whitespace();
    let state = rest.next()?;
    // Fields 4 to 21, then 22.
    let started = rest.nth(18)?.parse().ok()?;
    Some(ProcStat { running: !matches!(state, "Z" | "X" | "x"), started })
}

/// Whether process `pid` is running.
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is checked and closed here.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Whether process `pid` is running (Linux: its `/proc` entry is there and it has not
/// ended). Before, this was always true on Linux, so a player 2 whose player 1 had gone
/// never quit ([`P1_GONE`]) and player 1 never saw player 2's game gone ([`P2_GONE`]).
#[cfg(target_os = "linux")]
fn process_alive(pid: u32) -> bool {
    process_started(pid).is_some()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn process_alive(_pid: u32) -> bool {
    true
}

/// Test aid `NVF_PLAY_TEST_SPLIT_PADS=<n>[,<seconds>:<pad>:<input>[:<hold seconds>]...]`
/// (player 1's game): `n` stand-in controllers ("Test controller 1" ...) connected from the
/// start as a real one is, and their inputs at world seconds (`nvf_play::pause::AidTime`),
/// let go after `hold` (0.2 s by default), as raw controller input, so they go through
/// split screen's controller assignment and relay like real ones (no second real
/// controller needed). An input is a button (`South`, `Start`, ... as in [`BUTTONS`]) or a
/// stick pushed, `<axis>=<value>` (`LeftStickY=1`, `RightStickX=-0.8`, as in [`AXES`]).
/// Player 2's game is started without it.
pub(crate) mod test_pads {
    use super::*;

    pub const ENV: &str = "NVF_PLAY_TEST_SPLIT_PADS";

    /// The stand-ins' vendor id.
    const VENDOR: u16 = 0x7E57;

    /// Whether split screen gives out a controller of vendor `vendor` when it starts: any,
    /// unless this aid is set, when only its stand-ins are.
    pub(super) fn gives_out(vendor: Option<u16>) -> bool {
        std::env::var_os(ENV).is_none() || vendor == Some(VENDOR)
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Press {
        Button(GamepadButton),
        Axis(GamepadAxis, f32),
    }

    impl Press {
        fn parse(s: &str) -> Option<Press> {
            if let Some((a, v)) = s.split_once('=') {
                let axis = AXES.iter().copied().find(|x| format!("{x:?}").eq_ignore_ascii_case(a.trim()))?;
                return Some(Press::Axis(axis, v.trim().parse::<f32>().ok()?.clamp(-1.0, 1.0)));
            }
            BUTTONS.iter().copied().find(|b| format!("{b:?}").eq_ignore_ascii_case(s.trim())).map(Press::Button)
        }

        fn event(self, pad: Entity, on: bool) -> RawGamepadEvent {
            match self {
                Press::Button(b) => RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, b, if on { 1.0 } else { 0.0 })),
                Press::Axis(a, v) => RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, a, if on { v } else { 0.0 })),
            }
        }
    }

    #[derive(Resource, Default)]
    struct TestPads {
        count: usize,
        pads: Vec<Entity>,
        due: Vec<(f32, usize, Press, f32)>,
        down: Vec<(f32, usize, Press)>,
    }

    fn parse(v: &str) -> Result<TestPads, String> {
        let mut items = v.split(',').map(str::trim).filter(|i| !i.is_empty());
        let count = items.next().ok_or("no count")?.parse::<usize>().map_err(|e| e.to_string())?;
        let mut due = Vec::new();
        for i in items {
            let f: Vec<&str> = i.split(':').collect();
            let (Some(at), Some(pad), Some(b)) = (f.first().and_then(|x| x.parse::<f32>().ok()), f.get(1).and_then(|x| x.parse::<usize>().ok()), f.get(2).and_then(|x| Press::parse(x))) else {
                return Err(format!("{i}: not <seconds>:<pad>:<button or axis=value>[:<hold>]"));
            };
            if pad >= count {
                return Err(format!("{i}: pad {pad} of {count}"));
            }
            due.push((at, pad, b, f.get(3).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.2)));
        }
        Ok(TestPads { count, due, ..default() })
    }

    pub(super) fn setup(app: &mut App) {
        let Ok(v) = std::env::var(ENV) else { return };
        match parse(&v) {
            Ok(t) => {
                app.insert_resource(t).add_systems(PreUpdate, drive.before(gamepad_connection_system));
            }
            Err(e) => warn!("{ENV}: {e}"),
        }
    }

    fn drive(mut commands: Commands, mut t: ResMut<TestPads>, time: nvf_play::pause::AidTime, mut connections: MessageWriter<GamepadConnectionEvent>, mut raw: MessageWriter<RawGamepadEvent>) {
        let t = &mut *t;
        if t.pads.len() < t.count {
            for n in 0..t.count {
                let e = commands.spawn(nvf_play::AidPad).id();
                let c = GamepadConnectionEvent::new(e, GamepadConnection::Connected { name: format!("Test controller {}", n + 1), vendor_id: Some(VENDOR), product_id: Some(n as u16) });
                connections.write(c);
                t.pads.push(e);
                info!("test aid: {ENV}: Test controller {} connected ({e})", n + 1);
            }
            return;
        }
        let Some(now) = time.world_secs() else { return };
        t.down.retain(|&(until, pad, b)| {
            if now < until {
                return true;
            }
            raw.write(b.event(t.pads[pad], false));
            info!("test aid: {ENV}: Test controller {} let go of {b:?}", pad + 1);
            false
        });
        let mut i = 0;
        while i < t.due.len() {
            let (at, pad, b, hold) = t.due[i];
            if now < at {
                i += 1;
                continue;
            }
            t.due.remove(i);
            raw.write(b.event(t.pads[pad], true));
            t.down.push((now + hold, pad, b));
            info!("test aid: {ENV}: Test controller {} pressed {b:?} ({})", pad + 1, t.pads[pad]);
        }
    }

    #[cfg(test)]
    #[test]
    fn the_aid_reads_its_pads_and_presses() {
        let t = parse("2, 3:0:South, 80.5:1:start:1, 90:0:LeftStickY=1:5, 91:1:rightstickx=-0.5").unwrap();
        assert_eq!(t.count, 2);
        assert_eq!(
            t.due,
            vec![
                (3.0, 0, Press::Button(GamepadButton::South), 0.2),
                (80.5, 1, Press::Button(GamepadButton::Start), 1.0),
                (90.0, 0, Press::Axis(GamepadAxis::LeftStickY, 1.0), 5.0),
                (91.0, 1, Press::Axis(GamepadAxis::RightStickX, -0.5), 0.2),
            ]
        );
        assert!(parse("1,3:1:South").is_err(), "pad out of range");
        assert!(parse("1,3:0:Jump").is_err());
        assert!(parse("1,3:0:Tilt=1").is_err());
    }
}

#[cfg(test)]
mod tests {
    /// Player 2's game not started for a refused write (#9225): the corner message names
    /// the folder and what to allow; for any other reason it is the plain one, the reason
    /// in the log.
    #[test]
    fn a_refused_write_names_the_folder_and_what_to_allow() {
        use std::io::ErrorKind;
        let folder = r"%USERPROFILE%\Documents\My Games\NVForever";
        for kind in [ErrorKind::PermissionDenied, ErrorKind::ReadOnlyFilesystem] {
            let text = p2_not_started_text(Some(kind), folder);
            assert!(text.contains(folder) && text.contains("Controlled folder access") && !text.contains("{folder}"), "{kind:?}: {text}");
        }
        for kind in [None, Some(ErrorKind::NotFound), Some(ErrorKind::Other), Some(ErrorKind::StorageFull)] {
            assert_eq!(p2_not_started_text(kind, folder), P2_STOPPED, "{kind:?}");
        }
        // The kind is kept from a file error, and from a save's.
        let denied = || std::io::Error::from(ErrorKind::PermissionDenied);
        assert_eq!(NotStarted::io(Path::new("p2-console.txt"), denied()).kind, Some(ErrorKind::PermissionDenied));
        assert_eq!(NotStarted::from(fnv_save::SaveError::Io("a.fos".into(), denied())).kind, Some(ErrorKind::PermissionDenied));
        assert_eq!(NotStarted::from("no save yet".to_string()).kind, None);
    }

    /// A single player's frames never run the backdrop's system; split screen's do, and
    /// the frame after it ends runs it once more (the backdrop comes down), then never.
    #[test]
    fn the_backdrop_runs_only_in_split_screen_and_once_after() {
        #[derive(Resource, Default)]
        struct Ran(u32);
        let mut app = App::new();
        app.init_resource::<Ran>().add_systems(Update, (|mut r: ResMut<Ran>| r.0 += 1).run_if(p1_or_just_ended));
        let ran = |app: &mut App, frames: u32| {
            let before = app.world().resource::<Ran>().0;
            for _ in 0..frames {
                app.update();
            }
            app.world().resource::<Ran>().0 - before
        };
        assert_eq!(ran(&mut app, 5), 0, "single player: never");
        app.insert_resource(P1::new(PathBuf::new(), Layout::TopBottom, None, None));
        assert_eq!(ran(&mut app, 3), 3, "split screen: every frame");
        app.world_mut().remove_resource::<P1>();
        assert_eq!(ran(&mut app, 4), 1, "ended: once, to hide the backdrop");
    }

    use super::*;

    fn pads(n: u32) -> Vec<Entity> {
        (0..n).map(|i| Entity::from_raw_u32(10 + i).unwrap()).collect()
    }

    /// Synthetic controllers as split screen deals them: mapped, not used yet.
    fn dealt(c: &[Entity]) -> Vec<Dealt> {
        c.iter().map(|&pad| Dealt { pad, mapped: true, used: false }).collect()
    }

    #[test]
    fn controllers_are_assigned_when_split_screen_starts() {
        let c = pads(3);
        let d = dealt(&c);
        // Keyboard and mouse player 1, no controller used: the first controller is player 2's.
        assert_eq!(assign_pads(&d, None, false, None), (None, Some(c[0])));
        // Player 1 last used the second one: it keeps it; player 2 takes the next connected.
        assert_eq!(assign_pads(&d, Some(c[1]), false, None), (Some(c[1]), Some(c[0])));
        assert_eq!(assign_pads(&d, Some(c[0]), false, None), (Some(c[0]), Some(c[1])));
        // Only controllers (player 1 plays on one): the first is player 1's, the second player 2's.
        assert_eq!(assign_pads(&d[..2], None, true, None), (Some(c[0]), Some(c[1])));
        assert_eq!(assign_pads(&d[..2], Some(c[1]), true, None), (Some(c[1]), Some(c[0])));
        // One controller and a player 1 on a controller: player 1's; player 2 has none yet.
        assert_eq!(assign_pads(&d[..1], None, true, None), (Some(c[0]), None));
        assert_eq!(assign_pads(&d[..1], Some(c[0]), true, None), (Some(c[0]), None));
        // None connected.
        assert_eq!(assign_pads(&[], None, true, None), (None, None));
        assert_eq!(assign_pads(&[], None, false, None), (None, None));
        // A controller last used but unplugged since is no one's.
        assert_eq!(assign_pads(&d[1..], Some(c[0]), false, None), (None, Some(c[1])));
        // A load's new run: player 2 keeps the one it had, even if player 1 used it last.
        assert_eq!(assign_pads(&d, Some(c[2]), true, Some(c[2])), (Some(c[0]), Some(c[2])));
        assert_eq!(assign_pads(&d, Some(c[0]), false, Some(c[1])), (Some(c[0]), Some(c[1])));
    }

    /// #6107: keyboard and mouse plus one controller. Player 1 on the keyboard and mouse
    /// gives the only controller to player 2, whatever it used before split screen started.
    #[test]
    fn keyboard_and_mouse_player_1_leaves_the_only_controller_to_player_2() {
        let c = pads(1);
        let d = dealt(&c);
        assert_eq!(assign_pads(&d, Some(c[0]), false, None), (None, Some(c[0])), "used by player 1 before");
        assert_eq!(assign_pads(&d, None, false, None), (None, Some(c[0])), "never used");
        // Pressing A on it hands it over to a player 2 with none, from a keyboard and mouse
        // player 1 holding it; a player 1 who plays on it keeps it.
        assert_eq!(pressed_goes_to(true, true, true, false, false), PluggedIn::PlayerTwo);
        assert_eq!(pressed_goes_to(true, true, true, false, true), PluggedIn::NoOne);
        // Another button: a keyboard and mouse player 1 does not take it while player 2 has none.
        assert_eq!(pressed_goes_to(false, false, false, false, false), PluggedIn::NoOne);
        assert_eq!(pressed_goes_to(true, false, false, false, false), PluggedIn::PlayerTwo);
        // Player 2 has one: the next one used is player 1's, if it has none.
        assert_eq!(pressed_goes_to(true, false, false, true, false), PluggedIn::PlayerOne);
        assert_eq!(pressed_goes_to(false, false, false, false, true), PluggedIn::PlayerOne);
        assert_eq!(pressed_goes_to(false, false, true, true, false), PluggedIn::NoOne);
    }

    /// #6303: a device with no mapping that never sent input (a phantom HID "controller") is
    /// not dealt; a real pad connected after it is player 2's.
    #[test]
    fn a_controller_with_no_mapping_is_not_dealt_unasked() {
        let c = pads(3);
        let phantom = Dealt { pad: c[0], mapped: false, used: false };
        let xbox = Dealt { pad: c[1], mapped: true, used: false };
        // The report's setup: the phantom first, then an Xbox pad; player 1 on the keyboard.
        assert_eq!(assign_pads(&[phantom, xbox], None, false, None), (None, Some(c[1])));
        // Only the phantom: no one gets it (pressing A on it would still claim it).
        assert_eq!(assign_pads(&[phantom], None, false, None), (None, None));
        assert_eq!(assign_pads(&[phantom], None, true, None), (None, None));
        // A controller player: the real pad is player 1's, the phantom is not player 2's.
        assert_eq!(assign_pads(&[phantom, xbox], None, true, None), (Some(c[1]), None));
        // One with no mapping that was used is a controller after all.
        let used = Dealt { used: true, ..phantom };
        assert_eq!(assign_pads(&[used, xbox], None, false, None), (None, Some(c[0])));
        assert_eq!(assign_pads(&[used, xbox], Some(c[0]), true, None), (Some(c[0]), Some(c[1])));
        // Player 2's from before a load's restart stays player 2's.
        assert_eq!(assign_pads(&[phantom, xbox], None, false, Some(c[0])), (None, Some(c[0])));
        // Plugged in later: no one's, while a mapped one is player 2's.
        assert_eq!(plugged_in_goes_to(false, false, false, false), PluggedIn::NoOne);
        assert_eq!(plugged_in_goes_to(false, false, false, true), PluggedIn::PlayerTwo);
        // The log names each device's vendor, product and mapping.
        let kind = ("HID-compliant game controller".to_string(), Some(0x3434), Some(0xd030));
        assert_eq!(pad_line(&kind, &phantom), format!("HID-compliant game controller ({}, vendor 3434 product d030, no mapping, not given out)", c[0]));
        assert!(pad_line(&("Xbox".into(), None, None), &xbox).ends_with("vendor ? product ?, mapped)"));
    }

    #[test]
    fn a_controller_plugged_in_later_goes_to_player_2_while_it_has_none() {
        assert_eq!(plugged_in_goes_to(false, false, false, true), PluggedIn::PlayerTwo);
        assert_eq!(plugged_in_goes_to(true, false, true, true), PluggedIn::PlayerTwo);
        assert_eq!(plugged_in_goes_to(false, true, false, true), PluggedIn::NoOne);
        // A controller player with none yet takes it first (the "only controllers" rule).
        assert_eq!(plugged_in_goes_to(false, false, true, true), PluggedIn::PlayerOne);
        assert_eq!(plugged_in_goes_to(true, true, true, true), PluggedIn::NoOne);
    }

    #[test]
    fn a_loads_new_run_finds_player_2s_controller_again() {
        let k = |n: &str, p: u16| (n.to_string(), Some(0x045E_u16), Some(p));
        let kinds = vec![k("Xbox", 1), k("Xbox", 1), k("DualSense", 2)];
        assert_eq!(kept_p2_pad(&kinds, Some(1), &k("Xbox", 1)), Some(1), "same place, same kind");
        assert_eq!(kept_p2_pad(&kinds, Some(0), &k("DualSense", 2)), Some(2), "moved: the first of its kind");
        assert_eq!(kept_p2_pad(&kinds, None, &k("Other", 3)), None);
        let line = "1|Xbox Wireless Controller|1118|";
        assert_eq!(parse_p2_pad(line), Some((Some(1), ("Xbox Wireless Controller".to_string(), Some(1118), None))));
        let mut r = PadRoute { p2: Some(Entity::from_raw_u32(3).unwrap()), p2_place: Some(1), ..default() };
        r.state.name = "Xbox Wireless Controller".into();
        r.state.vendor = Some(1118);
        assert_eq!(p2_pad_value(&r).as_deref(), Some(line));
        r.p2 = None;
        assert_eq!(p2_pad_value(&r), None, "not while player 2 has none");
    }

    #[test]
    fn this_pcs_keyboard_and_mouse_are_the_dropped_input() {
        use bevy::winit::hardware_input::is_hardware_input;
        use winit::event::WindowEvent;
        assert!(is_hardware_input(&WindowEvent::ModifiersChanged(Default::default())));
        assert!(!is_hardware_input(&WindowEvent::Focused(true)));
        assert!(!is_hardware_input(&WindowEvent::CloseRequested));
    }

    #[test]
    fn top_and_bottom_halves_cover_the_screen() {
        let [a, b] = halves(IVec2::new(-1920, 0), UVec2::new(1920, 1081), Layout::TopBottom);
        assert_eq!(a, (IVec2::new(-1920, 0), UVec2::new(1920, 540)));
        assert_eq!(b, (IVec2::new(-1920, 540), UVec2::new(1920, 541)));
    }

    #[test]
    fn side_by_side_halves_cover_the_screen() {
        let [a, b] = halves(IVec2::ZERO, UVec2::new(2561, 1440), Layout::SideBySide);
        assert_eq!(a, (IVec2::ZERO, UVec2::new(1280, 1440)));
        assert_eq!(b, (IVec2::new(1280, 0), UVec2::new(1281, 1440)));
    }

    #[test]
    fn the_relay_round_trips_a_controller() {
        let mut s = PadState { name: "Xbox Wireless Controller".into(), vendor: Some(0x045E), product: None, connected: true, ..default() };
        s.buttons[0] = 1.0;
        s.axes[3] = -0.25;
        assert_eq!(PadState::decode(&s.encode()), Some(s));
        assert_eq!(PadState::decode(b"XXXX"), None);
        // A name that is too long is cut at a character, never in the middle of one.
        let long = PadState { name: "\u{e9}".repeat(100), connected: true, ..default() };
        let back = PadState::decode(&long.encode()).expect("the cut name still decodes");
        assert!(back.name.len() <= MAX_NAME && back.name.chars().all(|c| c == '\u{e9}'));
    }

    /// Player 2's game plays what the relay carries as a controller, so a packet that
    /// player 1's game could not have made is dropped whole, never clamped: values that are
    /// not finite or out of range (a button 0 to 1, an axis -1 to 1), a flag that is not 0
    /// or 1, a name longer than the relay's, bytes left over, a name that is not text, a
    /// packet cut short or too long.
    #[test]
    fn a_relayed_pad_state_that_could_not_have_been_sent_is_dropped_whole() {
        let mut s = PadState { name: "Pad".into(), connected: true, ..default() };
        s.buttons[1] = 1.0;
        s.axes[0] = 1.0;
        s.axes[1] = -1.0;
        let good = s.encode();
        assert_eq!(PadState::decode(&good), Some(s), "the extremes are fine");
        let values = good.len() - (BUTTONS.len() + AXES.len()) * 4;
        let with = |i: usize, v: f32| {
            let mut b = good.clone();
            b[values + i * 4..values + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            b
        };
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.01, -0.01, 2.0e9] {
            assert_eq!(PadState::decode(&with(0, bad)), None, "button {bad}");
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.01, -1.01, 2.0e9] {
            assert_eq!(PadState::decode(&with(BUTTONS.len() + 2, bad)), None, "axis {bad}");
        }
        let mut b = good.clone();
        b[MAGIC.len()] = 2;
        assert_eq!(PadState::decode(&b), None, "a flag that is neither 0 nor 1");
        let mut b = good.clone();
        b[MAGIC.len() + 1] = (MAX_NAME + 1) as u8;
        assert_eq!(PadState::decode(&b), None, "a name longer than the relay's");
        let mut b = good.clone();
        b.push(0);
        assert_eq!(PadState::decode(&b), None, "a byte left over");
        assert_eq!(PadState::decode(&good[..good.len() - 1]), None, "cut short");
        let mut b = good.clone();
        b[MAGIC.len() + 2] = 0xFF;
        assert_eq!(PadState::decode(&b), None, "a name that is not text");
        assert_eq!(PadState::decode(&[0u8; MAX_PACKET + 1]), None, "too long");
    }

    /// Player 2's game reads the relay from player 1's game only: its port on this PC's
    /// loopback, which `p1.txt` names; nothing before that, nothing from another program's
    /// port or another PC, and at most [`PAD_PACKETS_PER_SEC`] a second.
    /// A session file names a process by its number and when it began: a later process with
    /// the same number is not the one it names.
    #[test]
    fn a_session_file_names_a_process_not_just_a_number() {
        let me = std::process::id();
        assert_eq!(live_pid(&format!("pid={me}\n")), Some(me), "no start time: the number alone");
        assert_eq!(live_pid(&format!("pid={me}\n{}", started_line(me))), Some(me));
        assert_eq!(live_pid("pid=nope\n"), None);
        assert_eq!(live_pid("hwnd=1\n"), None);
        #[cfg(any(windows, target_os = "linux"))]
        {
            let began = process_started(me).expect("start time");
            assert_eq!(live_pid(&format!("pid={me}\nstarted={}\n", began + 10_000_000)), None, "a reused number");
            assert_eq!(live_pid(&format!("pid={me}\nstarted={began}\n")), Some(me));
        }
    }

    /// A Linux `/proc/<pid>/stat` line: the state and start time are counted from the
    /// name's last `)`, so a name with spaces and parentheses reads right; an ended
    /// (zombie or dead) process is not running; a cut or garbled line reads as nothing.
    #[test]
    fn a_linux_process_line_gives_its_state_and_start() {
        let line = |name: &str, state: &str| format!("4242 ({name}) {state} 1 4242 4242 0 -1 4194560 100 0 0 0 5 3 0 0 20 0 9 0 123456 1000000 300 18446744073709551615 1 1 0 0 0 0 0 4096 0 0 0 17 3 0 0 0 0 0\n");
        assert_eq!(proc_stat(&line("nvforever", "S")), Some(ProcStat { running: true, started: 123456 }));
        assert_eq!(proc_stat(&line("nv forever) (x", "R")), Some(ProcStat { running: true, started: 123456 }), "a name with spaces and parentheses");
        assert_eq!(proc_stat(&line("nvforever", "Z")), Some(ProcStat { running: false, started: 123456 }), "ended, not yet waited for");
        assert_eq!(proc_stat(&line("nvforever", "X")).map(|s| s.running), Some(false));
        assert_eq!(proc_stat("4242 (nvforever) S 1 2 3"), None, "cut short");
        assert_eq!(proc_stat("no name here"), None);
        assert_eq!(proc_stat(&line("nvforever", "S").replace("123456", "soon")), None);
    }

    /// On Linux a split screen game takes X11 wherever it is there (XWayland under a
    /// Wayland desktop), so its window can be placed; any other game keeps winit's own
    /// pick (Wayland first). Without X11 a split screen game is on Wayland too.
    #[test]
    fn a_split_screen_game_takes_x11_where_there_is_one() {
        use WindowSystem::*;
        for (split, wayland, x11, want) in [
            (true, true, true, X11),
            (true, false, true, X11),
            (true, true, false, Wayland),
            (true, false, false, Other),
            (false, true, true, Wayland),
            (false, false, true, X11),
            (false, true, false, Wayland),
            (false, false, false, Other),
        ] {
            assert_eq!(window_system_for(split, wayland, x11), want, "split {split}, Wayland {wayland}, X11 {x11}");
        }
    }

    /// Split screen does not start on a Wayland window: where XWayland is there the player
    /// is sent to the main menu's entry (whose restart gets an X11 window), else told there
    /// is no X11. Any other window starts it.
    #[test]
    fn split_screen_is_refused_only_on_a_wayland_window() {
        assert_eq!(split_refused(WindowSystem::Wayland, true), Some(WAYLAND_RUN));
        assert_eq!(split_refused(WindowSystem::Wayland, false), Some(NO_X11));
        for x11 in [true, false] {
            assert_eq!(split_refused(WindowSystem::X11, x11), None);
            assert_eq!(split_refused(WindowSystem::Other, x11), None);
        }
    }

    /// Linux: a process that has ended is not running, even before its parent has waited
    /// for it (a zombie, as player 2's game is to player 1's until reaped), and its number
    /// then names nothing; this game's own process is running and has a start time.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_ended_linux_process_is_not_running() {
        let me = std::process::id();
        assert!(process_alive(me) && process_started(me).is_some());
        let mut child = std::process::Command::new("true").spawn().expect("a child that ends at once");
        let pid = child.id();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while process_alive(pid) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!process_alive(pid), "ended, not yet waited for");
        assert_eq!(live_pid(&format!("pid={pid}\n")), None);
        child.wait().expect("reaped");
        assert!(!process_alive(pid), "reaped");
    }

    /// Player 2's console never grows without bound: past the limit it keeps its last lines.
    #[test]
    fn player_2s_console_is_cut_down_to_its_last_lines() {
        let dir = std::env::temp_dir().join(format!("nvf-split-console-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.txt");
        let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&path, &lines).unwrap();
        assert!(!trim_console(&path, 1 << 20, 100), "under the limit: left as it is");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), lines);
        assert!(trim_console(&path, 500, 100));
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(kept.len() <= 100 && kept.ends_with("line 199\n") && kept.starts_with("line "), "{kept:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The input lines come once soon, then rarely.
    #[test]
    fn input_is_logged_once_and_then_rarely() {
        assert!(!input_log_due(0, 0.5) && input_log_due(0, 1.0));
        assert!(!input_log_due(1, 1.0) && !input_log_due(5, 100.0) && input_log_due(1, INPUT_LOG_EVERY));
    }

    /// Player 2's game, told to end, is waited for, and ended when it does not quit.
    #[test]
    fn player_2s_game_that_does_not_quit_is_ended_and_waited_for() {
        use std::time::{Duration, Instant};
        #[cfg(windows)]
        let mut cmd = std::process::Command::new("ping");
        #[cfg(windows)]
        cmd.args(["-n", "60", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut cmd = std::process::Command::new("sleep");
        #[cfg(not(windows))]
        cmd.arg("60");
        let child = cmd.stdout(std::process::Stdio::null()).spawn().expect("a long-running child");
        let told = Instant::now();
        let mut slot = Some((child, told));
        let within = Duration::from_secs(5);
        assert!(reap(&mut slot, told + Duration::from_secs(1), within), "within its time: still waited for");
        assert!(slot.is_some());
        assert!(!reap(&mut slot, told + within, within), "past its time: ended");
        assert!(slot.is_none());
        assert!(!reap(&mut slot, told, within), "nothing to wait for");
    }

    /// Player 1's game quitting tells player 2's at once (`end=1`, written once) and ends one
    /// that hangs past its time (here 1 s; the game waits [`P2_QUIT_ON_EXIT`], longer than a
    /// guest's autosave); with nothing quitting, nothing is told.
    #[test]
    fn player_1_quitting_tells_player_2_and_ends_one_that_hangs() {
        use std::time::{Duration, Instant};
        assert!(P2_QUIT_ON_EXIT.as_secs_f64() > crate::coop::leave::SAVE_WAIT, "longer than player 2's autosave");
        let dir = std::env::temp_dir().join(format!("nvf-split-quit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p1.txt"), "pid=1\n").unwrap();
        #[cfg(windows)]
        let mut cmd = std::process::Command::new("ping");
        #[cfg(windows)]
        cmd.args(["-n", "60", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut cmd = std::process::Command::new("sleep");
        #[cfg(not(windows))]
        cmd.arg("60");
        let mut p1 = P1::new(dir.clone(), Layout::TopBottom, None, None);
        p1.p2_child = Some(cmd.stdout(std::process::Stdio::null()).spawn().expect("a hanging player 2"));
        // No quit: the system tells nothing.
        let mut app = App::new();
        app.add_message::<AppExit>().init_resource::<P2Reaper>().add_systems(Last, p1_quits);
        app.update();
        assert_eq!(kv(&std::fs::read_to_string(dir.join("p1.txt")).unwrap(), "end"), None, "no quit: nothing told");
        let mut reaper = P2Reaper::default();
        tell_p2_to_quit(&mut p1, &mut reaper);
        tell_p2_to_quit(&mut p1, &mut reaper);
        let text = std::fs::read_to_string(dir.join("p1.txt")).unwrap();
        assert_eq!(text.matches("end=1").count(), 1, "player 2 is told once: {text:?}");
        assert!(p1.p2_child.is_none() && reaper.child.is_some());
        let started = Instant::now();
        reap_now(&mut reaper.child, Duration::from_secs(1));
        assert!(reaper.child.is_none(), "the hanging player 2 is ended and waited for");
        assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A frame reads at most [`MAX_READS_PER_FRAME`] packets, whether or not each one was
    /// accepted: a flood to the port leaves the rest for the next frames.
    #[test]
    fn a_frame_reads_a_bounded_number_of_relay_packets_accepted_or_not() {
        let rx = bind_relay().expect("relay socket");
        rx.set_nonblocking(true).unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let to = rx.local_addr().unwrap();
        assert_eq!(to.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        // The guest knows no sender yet: every packet is refused, and still counts as a read.
        let mut guard = PadGuard::default();
        for _ in 0..(MAX_READS_PER_FRAME * 3) {
            tx.send_to(&[1, 2, 3], to).unwrap();
        }
        // Loopback delivery is not instant: wait until the queue holds all of them.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (newest, reads) = drain_pad(&rx, &mut guard, 0.0);
        assert!(newest.is_none());
        assert_eq!(reads, MAX_READS_PER_FRAME);
        // The next frame reads on from where this one stopped.
        assert_eq!(drain_pad(&rx, &mut guard, 0.0).1, MAX_READS_PER_FRAME);
    }

    /// Nothing else on this PC can bind the relay's port beside it.
    #[cfg(windows)]
    #[test]
    fn the_relay_port_is_bound_exclusively_on_windows() {
        let rx = bind_relay().expect("relay socket");
        assert!(UdpSocket::bind(rx.local_addr().unwrap()).is_err());
    }

    #[test]
    fn player_2_reads_the_relay_from_player_1s_port_on_this_pc_at_a_bounded_rate() {
        let from = |ip: &str, port: u16| SocketAddr::new(ip.parse().unwrap(), port);
        let mut g = PadGuard::default();
        assert!(!g.accepts(from("127.0.0.1", 5000), 0.0), "nothing before player 1's file names the port");
        g.from_port = Some(5000);
        assert!(g.accepts(from("127.0.0.1", 5000), 0.0));
        assert!(!g.accepts(from("127.0.0.1", 5001), 0.0), "another program's port");
        assert!(!g.accepts(from("192.168.1.9", 5000), 0.0), "another PC");
        assert!(!g.accepts(from("8.8.8.8", 5000), 0.0), "the internet");
        let mut g = PadGuard { from_port: Some(5000), ..default() };
        let read = (0..PAD_PACKETS_PER_SEC * 3).filter(|_| g.accepts(from("127.0.0.1", 5000), 0.5)).count();
        assert_eq!(read as u32, PAD_PACKETS_PER_SEC, "a flood in one second is read at the limit");
        assert!(g.accepts(from("127.0.0.1", 5000), 1.6), "the next second is read again");
    }

    /// Player 2's game joins a lobby on this PC only: `p1.txt`'s `join` names a loopback
    /// address, a port and a secret, and nothing else is a join here.
    #[test]
    fn a_join_names_a_lobby_on_this_pc_and_a_secret_only() {
        assert_eq!(parse_join("127.0.0.1:51234#abc"), Some((SocketAddr::from(([127, 0, 0, 1], 51_234)), 0xabc)));
        assert_eq!(parse_join(&join_text(1234, u64::MAX)), Some((SocketAddr::from(([127, 0, 0, 1], 1234)), u64::MAX)));
        for bad in ["192.168.1.2:47960#abc", "10.0.0.1:1#1", "8.8.8.8:53#1", "127.0.0.1:0#1", "[::1]:5000#1", "127.0.0.2:5000#1", "127.255.255.254:5000#1", "localhost:5000#1", "127.0.0.1:5#0", "127.0.0.1:5", "127.0.0.1:5#zz", "#1", "ABCD-EFGH", "", " "] {
            assert_eq!(parse_join(bad), None, "{bad:?}");
        }
    }

    /// Every run of player 2's game in one lobby says Hello with one token, so a run started
    /// again takes back its slot; another lobby's token differs, none is 0 and none is the
    /// secret.
    #[test]
    fn player_twos_runs_in_one_lobby_share_a_token() {
        for secret in [1u64, 0xabc, 0x5049_4C41_5945_5232, u64::MAX] {
            assert_ne!(p2_token(secret), 0, "{secret:#x}");
            assert_ne!(p2_token(secret), secret, "{secret:#x}");
        }
        assert_ne!(p2_token(0xabc), p2_token(0xabd));
        let (_, secret) = parse_join(&join_text(51_234, 0xfeed)).unwrap();
        assert_eq!(p2_token(secret), p2_token(0xfeed), "the token follows the join text's secret");
    }

    /// What `split_ui` asks for with neither player's resource and no ask: the run's own scales.
    fn split_ui_wanted_while_off() -> bool {
        wanted_half(None, None, false) != Some(None)
    }

    /// With split screen off nothing of it is on: a command line goes on as it is, no
    /// session file is read for a join, and no window is held.
    #[test]
    fn with_split_screen_off_nothing_changes() {
        let mut a: Vec<String> = ["--play", "--data", "D"].map(String::from).to_vec();
        split_arg(&mut a, 0);
        assert_eq!(a, ["--play", "--data", "D"]);
        let dir = std::env::temp_dir().join(format!("nvf-split-none-{}", std::process::id()));
        assert_eq!(p2_join(&dir), None, "no session, no join");
        assert!(!split_ui_wanted_while_off());
    }

    #[test]
    fn player_2s_command_line_drops_this_games_coop_arguments() {
        let mut a: Vec<String> = ["--play", "--split", "--host", "47960", "--coop-name=Host", "--data", "D"].map(String::from).to_vec();
        strip_coop_args(&mut a);
        assert_eq!(a, ["--play", "--data", "D"]);
    }

    /// A game started with no arguments (a shortcut) has `--play` only on
    /// its acted-on line; player 2's line must parse either way [design: `--menu` without `--play` refused].
    #[test]
    fn player_2s_command_line_parses_however_player_1_started() {
        use clap::Parser;
        let half = (IVec2::new(0, 720), UVec2::new(2560, 720));
        let dir = Path::new(r"C:\home\split");
        let parses = |line: Vec<String>| {
            let args = p2_args(&line, dir, half);
            let full: Vec<String> = std::iter::once("nvforever".to_string()).chain(args.iter().cloned()).collect();
            crate::Args::try_parse_from(&full).map(|_| args).map_err(|e| e.to_string())
        };
        let owner = crate::with_default_mode(vec!["nvforever".into()])[1..].to_vec();
        for line in [vec![], owner, ["--play", "--load", "x.nvfsave", "--split", "--host", "47960"].map(String::from).to_vec(), ["--data", "D", "--play", "--menu"].map(String::from).to_vec()] {
            let args = parses(line.clone()).unwrap_or_else(|e| panic!("{line:?}: {e}"));
            assert_eq!(args.iter().filter(|a| *a == "--play").count(), 1, "{args:?}");
            assert_eq!(args.iter().filter(|a| *a == "--menu").count(), 1, "{args:?}");
            assert!(!args.iter().any(|a| a == "--load" || a == "--split" || a == "--host"), "{args:?}");
        }
    }

    #[test]
    fn player_2s_console_end_is_read_without_its_colours() {
        let text = "\u{1b}[2m2026\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m one\n\nerror: the following required arguments were not provided:\n  --play\n\nUsage: nvforever.exe --play --menu\n";
        assert_eq!(console_tail(text, 3), "error: the following required arguments were not provided: |   --play | Usage: nvforever.exe --play --menu");
        assert_eq!(console_tail(text, 9), "2026  INFO one | error: the following required arguments were not provided: |   --play | Usage: nvforever.exe --play --menu");
        assert_eq!(console_tail("", 3), "(nothing)");
    }

    #[test]
    fn player_1s_log_can_quote_player_2s_last_lines() {
        let dir = std::env::temp_dir().join(format!("nvf-split-p2log-{}", std::process::id()));
        let logs = dir.join("p2-home").join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        assert_eq!(p2_last_lines(&dir, 3), "(nothing)", "no log yet");
        std::fs::write(logs.join("nvforever-20261203-010101-7.log"), "one
two
three
four
").unwrap();
        std::fs::write(logs.join("events-20261203-010101-7.jsonl"), "{}
").unwrap();
        assert_eq!(p2_last_lines(&dir, 2), "three | four");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5497: the page dropping to the column without Back (joining the host's world did
    /// it) must not end split screen; Back must.
    #[test]
    fn player_2s_picker_ends_split_screen_on_back_only() {
        use nvf_play::pause::{Page, PageRequest, LOAD_PAGE_BACK, LOAD_PAGE_PICKED};
        use std::sync::atomic::Ordering;
        let dir = std::env::temp_dir().join(format!("nvf-split-picker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new();
        app.add_message::<AppExit>().init_resource::<PageRequest>().insert_resource(Page::Main)
            .insert_resource({
                let mut menu = nvf_play::main_menu::MainMenu::default();
                menu.open = true;
                menu
            })
            .insert_resource(P2 { dir: dir.clone(), socket: None, guard: PadGuard::default(), pad: None, last: PadState::default(), owner: None, mine: None, placed: None, half: None, p1_seen: 0.0, file_at: f32::NEG_INFINITY, picker: Picker::Waiting, restacked: false })
            .add_systems(Update, p2_picker);
        let exits = |app: &App| app.world().resource::<Messages<AppExit>>().len();
        app.update();
        assert_eq!(app.world().resource::<PageRequest>().0, Some(Page::Load { selected: 0 }), "the picker is asked for");
        // The page comes up; then something else drops it to the column.
        app.world_mut().resource_mut::<PageRequest>().0 = None;
        *app.world_mut().resource_mut::<Page>() = Page::Load { selected: 0 };
        app.update();
        LOAD_PAGE_BACK.store(false, Ordering::Relaxed);
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        app.update();
        assert_eq!(exits(&app), 0, "no Back: player 2 stays");
        assert_eq!(app.world().resource::<PageRequest>().0, Some(Page::Load { selected: 0 }), "the picker is opened again");
        // A pick: the page goes to the column as the load starts; no exit, no reopening.
        app.world_mut().resource_mut::<PageRequest>().0 = None;
        *app.world_mut().resource_mut::<Page>() = Page::Load { selected: 0 };
        app.update();
        app.update();
        nvf_play::pause::LOAD_PAGE_PICKED.store(true, Ordering::Relaxed);
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        app.update();
        assert_eq!(exits(&app), 0, "a pick is not Back");
        assert_eq!(app.world().resource::<PageRequest>().0, None, "and the picker stays shut while the load starts");
        assert_eq!(app.world().resource::<P2>().picker, Picker::Done);
        app.world_mut().resource_mut::<P2>().picker = Picker::Waiting;
        app.update();
        app.world_mut().resource_mut::<PageRequest>().0 = None;
        // A pick that failed (the page stays on Load, the flag stays up), then Back.
        app.world_mut().resource_mut::<PageRequest>().0 = None;
        *app.world_mut().resource_mut::<Page>() = Page::Load { selected: 0 };
        app.update();
        app.update();
        LOAD_PAGE_PICKED.store(true, Ordering::Relaxed);
        app.update();
        // (pause.rs clears the pick when it sets Back.)
        LOAD_PAGE_PICKED.store(false, Ordering::Relaxed);
        LOAD_PAGE_BACK.store(true, Ordering::Relaxed);
        *app.world_mut().resource_mut::<Page>() = Page::Main;
        app.update();
        assert_eq!(exits(&app), 1, "Back leaves split screen");
        let text = std::fs::read_to_string(dir.join("p2.txt")).unwrap();
        assert!(text.contains("left=1") && text.contains("why=went back"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn player_2s_game_ending_with_an_error_is_seen_and_a_clean_end_is_not() {
        let dir = std::env::temp_dir().join(format!("nvf-split-ended-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(P2_CONSOLE), "error: refused\n").unwrap();
        let ended = |code: u32, current: Option<u32>| {
            let mut child = Some(std::process::Command::new("cmd").args(["/c", &format!("exit {code}")]).spawn().unwrap());
            child.as_mut().unwrap().wait().unwrap();
            let why = p2_ended(&mut child, &dir, || current);
            assert!(child.is_none(), "let go once ended");
            why
        };
        let why = ended(2, None).expect("an error end is seen");
        assert!(why.contains("exit code: 2") && why.ends_with("its console: error: refused"), "{why}");
        assert_eq!(ended(0, None), None, "a clean end (a load's restart) is not");
        assert_eq!(ended(1, Some(u32::MAX)), None, "another run of player 2's plays on");
        let mut none = None;
        assert_eq!(p2_ended(&mut none, &dir, || None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_loads_new_run_keeps_split_screen_as_it_is_now() {
        let line = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut a = line(&["--play", "--data", "D"]);
        split_arg(&mut a, ARG_ON);
        assert_eq!(a, line(&["--play", "--data", "D", "--split"]));
        split_arg(&mut a, ARG_ON);
        assert_eq!(a.iter().filter(|x| *x == "--split").count(), 1);
        split_arg(&mut a, ARG_OFF);
        assert_eq!(a, line(&["--play", "--data", "D"]));
        let mut b = line(&["--play", "--split"]);
        split_arg(&mut b, 0);
        assert_eq!(b, line(&["--play", "--split"]));
    }

    #[test]
    fn the_interface_follows_the_half_while_split_and_comes_back_after() {
        let half = UVec2::new(2560, 720);
        // Player 2's game: its half once player 1's file says it; not before.
        assert_eq!(wanted_half(None, Some(Some(half)), false), Some(Some(half)));
        assert_eq!(wanted_half(None, Some(None), false), None);
        // Player 1's: its half once its window is put on it (Add Player 2, a layout change).
        assert_eq!(wanted_half(Some(Some(UVec2::new(1280, 1440))), None, false), Some(Some(UVec2::new(1280, 1440))));
        assert_eq!(wanted_half(Some(None), None, false), None, "split on, not in the world yet: as it is");
        // Asked for, not on yet (a game started with --split): as it is.
        assert_eq!(wanted_half(None, None, true), None);
        // Split screen over (or never on): the run's own scales.
        assert_eq!(wanted_half(None, None, false), Some(None));
    }

    #[test]
    fn session_files_read_by_key() {
        let t = "pid=12\nhwnd=0\nlayout=side-by-side\n";
        assert_eq!(kv(t, "pid").as_deref(), Some("12"));
        assert_eq!(Layout::parse(&kv(t, "layout").unwrap()), Layout::SideBySide);
        assert_eq!(kv(t, "port"), None);
    }

    /// Player 1's file says where player 2's game joins, so a load's restart that had to
    /// take another port is followed ([`p2_session`]).
    #[test]
    fn player_1s_file_says_where_player_2_joins() {
        let dir = std::env::temp_dir().join(format!("nvf-split-join-{}", std::process::id()));
        write_p1_file(&dir, Layout::TopBottom, (IVec2::ZERO, UVec2::new(2560, 1440)), None, Some("Save 1"), Some((51_234, 0xABC)), Some(51_000), Some("1|Xbox|1118|"));
        assert_eq!(p2_join(&dir), Some((SocketAddr::from(([127, 0, 0, 1], 51_234)), 0xABC)));
        assert_eq!(read_kv(&dir.join("p1.txt"), "padport").as_deref(), Some("51000"));
        write_p1_file(&dir, Layout::TopBottom, (IVec2::ZERO, UVec2::new(2560, 1440)), None, None, None, None, None);
        assert_eq!(p2_join(&dir), None, "not before player 1 has a lobby");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A load's new run names itself in the file the run before wrote, keeping the rest:
    /// player 2's game sees player 1's running through the load (#7090).
    #[test]
    fn a_loads_new_run_names_itself_in_player_1s_file() {
        let old = "pid=4242\nstarted=99\nhwnd=7\nlayout=topbottom\nscreen=0,0,2560,1440\nsave=Save 1\njoin=127.0.0.1:51234#abc\npadport=51000\n";
        let named = with_pid(old, 17, "started=123\n");
        assert_eq!(named, "pid=17\nstarted=123\nhwnd=7\nlayout=topbottom\nscreen=0,0,2560,1440\nsave=Save 1\njoin=127.0.0.1:51234#abc\npadport=51000\n");
        assert_eq!(with_pid(&named, 17, "started=123\n"), named, "written once, then the same");
        assert_eq!(with_pid(old, 17, ""), named.replace("started=123\n", ""), "no start time where it cannot be told");
        let dir = std::env::temp_dir().join(format!("nvf-split-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        name_in_p1_file(&dir, std::process::id());
        assert!(!dir.join("p1.txt").exists(), "no file before split screen: none made");
        write_file(&dir.join("p1.txt"), old);
        name_in_p1_file(&dir, std::process::id());
        let text = std::fs::read_to_string(dir.join("p1.txt")).unwrap();
        assert_eq!(live_pid(&text), Some(std::process::id()));
        assert_eq!(p2_join(&dir), Some((SocketAddr::from(([127, 0, 0, 1], 51_234)), 0xABC)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn generated(stem: &str, name: &str, body: &str) -> Generated {
        let mut header = fnv_save::SaveHeader::new(fnv_save::SaveKind::Manual);
        header.player_name = name.into();
        Generated { stem: stem.into(), header, shot: Vec::new(), body: body.as_bytes().to_vec() }
    }

    fn session(dir: &Path, tag: &str) {
        let mut all: Vec<Generated> = ["Ranger", "Bruiser", "Talker", "Scout"].iter().map(|n| generated(&premade_stem(n), n, tag)).collect();
        all.push(generated(&continue_stem(), "Courier", tag));
        write_generated(dir, &all).unwrap();
    }

    fn body_of(dir: &Path, stem: &str) -> Vec<u8> {
        fnv_save::read(&fnv_save::path_of(dir, stem).unwrap()).unwrap().body
    }

    #[test]
    fn generated_saves_are_written_and_player_2s_own_stay_across_sessions() {
        let dir = std::env::temp_dir().join(format!("nvf-p2-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        session(&dir, "one");
        for n in ["Ranger", "Bruiser", "Talker", "Scout"] {
            assert_eq!(body_of(&dir, &premade_stem(n)), b"one", "{n}");
        }
        assert_eq!(body_of(&dir, &continue_stem()), b"one", "the copy of player 1's character");
        // Player 2's own saves, one made from a premade, and the rolling slots; some named
        // like the premades or the old "Continue" (a save its player typed).
        let own = ["Save 1", "Save 2", "quicksave", "autosave", "Ranger", "Continue"];
        for n in own {
            let mut g = generated(n, "Ranger", &format!("mine {n}"));
            g.header.kind = fnv_save::SaveKind::Manual;
            let to = fnv_save::path_of(&dir, n).unwrap();
            fnv_save::write(&to, &g.header, &g.shot, &g.body, false).unwrap();
        }
        // The next session rewrites the generated ones and leaves player 2's alone.
        session(&dir, "two");
        for n in own {
            assert_eq!(body_of(&dir, n), format!("mine {n}").as_bytes(), "{n} untouched");
        }
        assert_eq!(body_of(&dir, &premade_stem("Ranger")), b"two", "a fresh template");
        assert_eq!(body_of(&dir, &continue_stem()), b"two");
        assert!(!dir.join("old-saves").exists() && !dir.parent().unwrap().join("old-saves").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generated_names_cannot_be_the_names_player_2s_game_gives_its_saves() {
        use fnv_game::split_premade::PREMADES;
        let mut stems: Vec<String> = PREMADES.iter().map(|p| premade_stem(p.name)).collect();
        stems.push(continue_stem());
        for s in &stems {
            assert!(fnv_save::check_manual_name(s).is_ok(), "{s} is a name a save may have");
            assert!(s.starts_with(GENERATED_PREFIX));
            // Not `Save <n>`, not a rolling slot, not a bare premade name.
            assert!(!s.starts_with("Save ") && !["quicksave", "autosave", "systemsave"].iter().any(|r| r.eq_ignore_ascii_case(s)));
            assert!(!PREMADES.iter().any(|p| p.name.eq_ignore_ascii_case(s)) && !s.eq_ignore_ascii_case("Continue"));
        }
        let mut sorted = stems.clone();
        sorted.sort_by_key(|s| s.to_lowercase());
        sorted.dedup_by_key(|s| s.to_lowercase());
        assert_eq!(sorted.len(), stems.len(), "no two generated saves share a name");
        // Never writes under a name outside the reserved prefix.
        let dir = std::env::temp_dir().join(format!("nvf-p2-reserved-{}", std::process::id()));
        assert!(write_generated(&dir, &[generated("Save 1", "x", "")]).is_err());
        assert!(!dir.exists());
    }
}
