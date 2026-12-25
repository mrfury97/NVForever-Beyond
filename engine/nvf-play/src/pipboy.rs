//! The Pip-Boy (docs/spec-notes/pipboy.md): Tab raises the player's left arm with the
//! Pip-Boy to the view, and its screen shows the Pip-Boy menus, under three buttons on
//! the device (STATS, ITEMS, DATA), each with five tabs along the screen's foot.
//!
//! - **The menus are drawn into a texture** ([`PipBoyScreen`]): a 2D camera renders the
//!   menu's interface nodes into an image, and the player's body (nvforever,
//!   `pipboy_arm.rs`) puts that image on the Pip-Boy model's screen. The menus are laid
//!   out on a canvas 1024 × 768 [documented: `menus\globals.xml` `_pipboy_width` and
//!   `_pipboy_height`; the three menu files lay out inside it]. The image is 960 high so
//!   that a length of the interface (`interface::u`, 960 to the height of the view it is
//!   drawn in) is one of its pixels, and the canvas is its top left 1024 × 768 [design].
//!   Where nothing shows the model's screen (no body, no Pip-Boy worn) the image is drawn
//!   flat in the middle of the window instead [design].
//! - **Opening and closing.** Tab (the control Menu Mode) opens the player's inventory
//!   model (`menu::open_menus`, `Mode::Inventory`), which pauses the game
//!   (`PlayState::Menu`); while that model is open the Pip-Boy is up. One first-person
//!   clip, `characters\_1stperson\locomotion\male\pipboy.kf` (0.73 s,
//!   [`CLIP_SECONDS`]), both brings it up and puts it away: up to its `Hit` key (0.33 s,
//!   [`HOLD_SECONDS`]) the arm comes up until the screen is straight before the eye,
//!   facing it; after the key the arm goes away down [observed: the key; the screen's
//!   place against the camera through the clip, docs/spec-notes/pipboy.md §1]. So the
//!   clip is held at `Hit` while the menus are open and plays on from there when they
//!   close [hypothesis: the original holds it there]. The view is first person while
//!   it is up and goes back to what it was [hypothesis]. A script that has turned the
//!   Pip-Boy off keeps it down (`menu::open_menus`).
//! - **Pages.** [`Page`]: STATS, ITEMS and DATA, chosen by the buttons on the device (the
//!   body reports a click on one as [`PipBoyInput::Page`]) or F1, F2, F3 [hypothesis: the
//!   PC keys are not captured]; each page remembers its tab. The tabs: the names along
//!   the screen's foot, clicked, or A/D and Left/Right [design].
//! - **The pointer.** The window's pointer moves over the device; where it lies on the
//!   screen, it is passed to the menu's nodes as a pointer of their own
//!   ([`PIPBOY_POINTER`], Bevy's picking) so the menus take hovers and clicks as any
//!   other interface does. The body finds the spot on the model's screen
//!   ([`PipBoyScreen::pointer`]) on the shape as the arm's bones pose it (nvforever
//!   `pipboy_arm.rs`; Bevy's mesh ray casts see neither the skinning nor meshes kept on
//!   the GPU only, which is why clicks on the model did nothing until 2026-10-11); for
//!   the flat image this module finds it.
//! - **The screen menu** (docs/design/screen-menu.md): the same menus without the arm,
//!   the image drawn full screen over the world blacked out, as the barter menu is, with
//!   the device's three buttons as a header in place of the page's title. It is the
//!   frame in use ([`Frame`]) whenever the player wears no Pip-Boy, so the inventory never
//!   needs one, and when the Gameplay setting Use Pip-Boy is off, which also takes the
//!   Pip-Boy and its glove off (on puts them back on) [design: owner, 2026-10-31].
//!   Nothing moves the arm, the view or the blur then; the pages do not know which frame
//!   they are in.
//! - **Drawing.** [`frame`] draws what every page shares (the background, the tab line)
//!   and gives the pages their tools; each page module ([`stats`], [`items`], [`data`])
//!   fills the [`PageBody`] node with its own system, so a page can read what it needs.

pub mod data;
pub mod device_screen;
pub mod frame;
pub mod glance;
pub mod hotkey_panel;
pub mod items;
pub mod touch_items;
pub mod touch_scroll;
pub mod touch_presentation;
pub mod tab_swipe;
pub mod scrollbar;
pub mod gesture;
pub mod item_mod;
pub mod labels;
pub mod repair;
pub mod sounds;
pub mod stats;
mod test_aid;
pub mod transition;

use crate::control::{PlayerControl, Pov};
use fnv_game::game::menus;
use crate::menu::model::Mode;
use crate::menu::ActiveMenu;
use crate::PlaySet;
use bevy::asset::{uuid::Uuid, RenderAssetUsages};
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::input::ButtonState;
use bevy::picking::pointer::{Location, PointerAction, PointerId, PointerInput};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::window::{PrimaryWindow, WindowEvent};

/// The Pip-Boy clip's length, seconds [observed: `pipboy.kf` `Pipboy` sequence, stop
/// time 0.7333].
pub const CLIP_SECONDS: f32 = 0.733_333_3;

/// Where the clip is held while the Pip-Boy is up: its `Hit` key [observed: 0.3333 s].
pub const HOLD_SECONDS: f32 = 0.333_333_3;

/// Minimum raise or lower phase duration, seconds (guards against divide-by-zero or
/// stalled transitions on malformed zero-length `.kf` replacers) [design, #6756].
pub const MIN_PHASE_SECONDS: f32 = 0.01;

/// Authored raise/lower durations (seconds) of the loaded `pipboy.kf` / `pipboyfemale.kf`
/// clip. Defaults to the vanilla clip (`HOLD_SECONDS` raise, `CLIP_SECONDS - HOLD_SECONDS`
/// lower) so stock behavior is unchanged; faster or slower `.kf` replacers scale
/// [`PipBoy::advance`] so raise and lower finish in the clip's authored wall-clock time
/// [design, #6756].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipBoyTiming {
    pub raise_seconds: f32,
    pub lower_seconds: f32,
}

impl Default for PipBoyTiming {
    fn default() -> Self {
        Self {
            raise_seconds: HOLD_SECONDS,
            lower_seconds: CLIP_SECONDS - HOLD_SECONDS,
        }
    }
}

impl PipBoyTiming {
    /// Derive raise/lower wall-clock durations from a clip's `start`, `stop`, and optional
    /// `Hit` text-key time. Falls back to vanilla [`Self::default`] when the clip has a
    /// non-positive or non-finite span, and clamps positive phases to [`MIN_PHASE_SECONDS`].
    pub fn from_clip(start: f32, stop: f32, hit: Option<f32>) -> Self {
        if !start.is_finite() || !stop.is_finite() || stop <= start {
            return Self::default();
        }
        let span = stop - start;
        let hit_t = hit
            .filter(|h| h.is_finite() && *h > start && *h < stop)
            .unwrap_or(start + span * (HOLD_SECONDS / CLIP_SECONDS));
        Self {
            raise_seconds: (hit_t - start).max(MIN_PHASE_SECONDS),
            lower_seconds: (stop - hit_t).max(MIN_PHASE_SECONDS),
        }
    }

    /// Speed multiplier applied to `dt` while advancing [`PipBoy::clip_time`] in `0..HOLD_SECONDS`.
    pub fn raise_rate(self) -> f32 {
        HOLD_SECONDS / self.raise_seconds.max(MIN_PHASE_SECONDS)
    }

    /// Speed multiplier applied to `dt` while advancing [`PipBoy::clip_time`] in `HOLD_SECONDS..CLIP_SECONDS`.
    pub fn lower_rate(self) -> f32 {
        (CLIP_SECONDS - HOLD_SECONDS) / self.lower_seconds.max(MIN_PHASE_SECONDS)
    }
}

/// The raise clip [observed: archive file list].
pub const RAISE_CLIP: &str = "meshes\\characters\\_1stperson\\locomotion\\male\\pipboy.kf";

/// The canvas the Pip-Boy menus are laid out on, interface units [documented:
/// globals.xml].
pub const CANVAS: Vec2 = Vec2::new(1024.0, 768.0);

/// The image the menus are drawn into, pixels (one per interface unit; module docs).
pub const TARGET: UVec2 = UVec2::new(1280, 960);

/// The screen menu: how high the image of the canvas is drawn, interface units (960 to
/// the view's height) [design: 92% of the view; docs/design/screen-menu.md §3.3].
pub const SCREEN_IMAGE_H: f32 = 884.0;
/// The part of the canvas the screen menu shows: the menus' rectangle (`frame::MAIN`, 50
/// in from the top left) and as much again right and below, so the menus sit centred and
/// the canvas's empty right and bottom are left out [design].
pub const SCREEN_CROP: Vec2 = Vec2::new(955.0, 750.0);
/// The image's magnification at most in the screen menu (a very high window).
const MAX_SCALE: f32 = 3.0;
/// The screen menu's shade: one even black over the whole window, square to its edges
/// [design: the owner, 2026-10-31: "black out the entire background", "black should extend
/// the entire screen", "square up against the edge of the screen"; the barter menu's 0.93
/// (`interface::TOP_MENU_SHADE`) let the world show through the dimmed hints and the map].
const SHADE: f32 = 0.98;

/// The pointer on the Pip-Boy's screen, for Bevy's picking.
pub const PIPBOY_POINTER: PointerId = PointerId::Custom(Uuid::from_u128(0x6e76_665f_7069_7062_6f79_5f70_6f69_6e74));

/// Where the pointer on the screen is found for the frame ([`PipBoyScreen::pointer`]): after
/// the body is posed and before the tile input (`crate::tiles::stats_menu::feed`), which takes
/// this frame's button with it, so a move and a press in one frame act at the new place. The
/// device's system is nvforever's `pipboy_arm`; the flat image's is here.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PointerSet;
/// Admission boundary for mobile projected pointer input before Bevy picking.
#[derive(SystemSet,Debug,Clone,Copy,PartialEq,Eq,Hash)]
pub struct TouchPointerSet;

/// The model's slot eligibility changed since the last pointer projection.
#[derive(Resource, Default, PartialEq, Eq)]
pub struct PointerPresentationChanged(pub bool);

/// Hidden draws are arranged before the clip advances [design: nvforever/pipboy_arm.rs].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WarmSet;

/// Which system finds the pointer this frame ([`pointer_source`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerSource {
    Device,
    Flat,
}

/// One producer of [`PipBoyScreen::pointer`] for the frame, from the frame in use and whether
/// the model shows the image: the device only while both say so. The two can disagree for a
/// moment (`follow_frame` changes the frame before the body gives the model's screen up), and
/// the flat image then has it, so the two systems can never overwrite each other.
pub fn pointer_source(frame: Frame, on_model: bool) -> PointerSource {
    if frame == Frame::Device && on_model {
        PointerSource::Device
    } else {
        PointerSource::Flat
    }
}

/// The three pages, in the order of the device's buttons.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Page {
    Stats,
    #[default]
    Items,
    Data,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Stats, Page::Items, Page::Data];

    /// The page's title at the screen's top left: its setting's text when the load order
    /// defines it (`labels`, #1443), else the setting's name in capitals [design: headings
    /// in capitals are NVForever's choice, the words the settings' names, #2984; the
    /// built-in table's `sInventoryItems` and `sData` follow these, #2212].
    pub fn title(self) -> &'static str {
        use labels::label;
        match self {
            Page::Stats => label("sStats", "STATS"),
            Page::Items => label("sInventoryItems", "ITEMS"),
            Page::Data => label("sData", "DATA"),
        }
    }

    /// The page's tabs, left to right: each one's setting's text when the load order
    /// defines it (`labels`, #1443), else the words of the setting's name [design, #2984;
    /// "S.P.E.C.I.A.L." as the data's own text spells it, #1740].
    pub fn tabs(self) -> [&'static str; 5] {
        use labels::label;
        match self {
            Page::Stats => [
                label("sStatsStatus", "Status"),
                label("sStatsSpecial", "S.P.E.C.I.A.L."),
                label("sStatsSkills", "Skills"),
                label("sStatsPerks", "Perks"),
                label("sStatsGeneral", "General"),
            ],
            Page::Items => [
                label("sInventoryWeapons", "Weapons"),
                label("sInventoryApparel", "Apparel"),
                label("sInventoryAid", "Aid"),
                label("sInventoryMisc", "Misc"),
                label("sInventoryAmmo", "Ammo"),
            ],
            Page::Data => [
                label("sLocalMapTabText", "Local Map"),
                label("sWorldMapTabText", "World Map"),
                label("sQuestsTabText", "Quests"),
                label("sMiscTabText", "Misc"),
                label("sCommsTabText", "Radio"),
            ],
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Where the menus are shown: on the arm's device, or full screen without it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Frame {
    #[default]
    Device,
    Screen,
}

/// The Gameplay setting Use Pip-Boy: on, the Pip-Boy and its glove are worn and the menus
/// come up on the arm; off, both are taken off and the menus are on the screen.
#[derive(Resource, Clone, Copy, Debug)]
pub struct UsePipBoy {
    pub on: bool,
    /// Set by the setting; the player's Pip-Boy and glove are put on or taken off to match
    /// once there is a player ([`apply_use`]).
    pub pending: bool,
}

impl Default for UsePipBoy {
    fn default() -> UsePipBoy {
        UsePipBoy { on: true, pending: false }
    }
}

impl UsePipBoy {
    /// The setting changed (the settings page, the INI at start, the test aid).
    pub fn set(&mut self, on: bool) {
        self.on = on;
        self.pending = true;
    }
}

/// The setting's key in `NVForever.ini`.
pub const SETTING_KEY: &str = "UsePipBoy";

/// The player's Pip-Boy Glove, the hand worn with the Pip-Boy [observed: FalloutNV.esm
/// ARMO 00025B83 `PipBoyGlove`; the Pip-Boy itself is 00015038 `PipBoy`].
const PIPBOY_GLOVE: u32 = 0x0002_5B83;
const PIPBOY: u32 = 0x0001_5038;

/// The frame the menus use: the screen when the setting says so or no Pip-Boy is worn.
pub fn frame_for(on_screen: bool, wears_pipboy: bool) -> Frame {
    if on_screen || !wears_pipboy {
        Frame::Screen
    } else {
        Frame::Device
    }
}

/// The Pip-Boy's body slot among an armour's biped flags [documented: ARMO BMDT; the same
/// bit as `fnv_actor::resolve::slot::PIPBOY`, which the body draws on the arm].
const PIPBOY_SLOT: u32 = 1 << 6;

/// Whether `id` belongs to the Pip-Boy body slot: uses the live session slot override when
/// non-zero (`SetEquipmentSlotsMask`), falling back to the authored ESM slot mask when the
/// live mask was temporarily zeroed (`SetEquipmentSlotsMask 0`, e.g. Power Armor Pip-Boy
/// hiding/holo-panel mods that restore bit 6 on open) [design].
fn is_pipboy_slot(sim: &crate::sim::SimState, id: fnv_sim::FormId) -> bool {
    let slots = sim
        .world
        .effective_slots(id)
        .filter(|&s| s != 0)
        .or_else(|| sim.forms.item(id).and_then(|i| i.slots));
    slots.is_some_and(|s| s & PIPBOY_SLOT != 0)
}

/// Whether the player wears a Pip-Boy: an equipped item in the Pip-Boy's body slot.
pub fn wears_pipboy(sim: &crate::sim::SimState) -> bool {
    let Some(inv) = sim.world.peek(fnv_sim::FormId::PLAYER_REF).and_then(|r| r.inventory.as_ref()) else { return false };
    inv.equipped().into_iter().any(|id| is_pipboy_slot(sim, id))
}

/// Where the Pip-Boy is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    /// Down: not shown.
    #[default]
    Down,
    /// Coming up to the view.
    Raising,
    /// Up, held before the view.
    Up,
    /// Going back down.
    Lowering,
}

/// The Pip-Boy's state.
#[derive(Resource, Debug, Default)]
pub struct PipBoy {
    pub phase: Phase,
    /// Seconds into the clip: from 0 coming up to [`HOLD_SECONDS`], held there while up,
    /// on to [`CLIP_SECONDS`] going down.
    pub clip_time: f32,
    /// Authored raise/lower durations of the loaded `pipboy.kf` / `pipboyfemale.kf` clip.
    pub timing: PipBoyTiming,
    /// Owned direct arm preview: rendered on the real rig, without menu input.
    manual_pose: bool,
    pub page: Page,
    /// Where the menus are shown while up.
    pub frame: Frame,
    /// Each page's tab (0 to 4).
    pub tabs: [usize; 3],
    /// The view before the Pip-Boy came up, given back when it is down.
    saved_pov: Option<Pov>,
    /// The tab of the tab line under the pointer ([`frame::hover_boxes`]).
    pub hover_tab: Option<usize>,
    /// Hidden rendering interval; a real opening still reports its page [design: pipboy_arm.rs].
    pub warming: Option<Warming>,
    pub warmed: bool,
    /// A page and tab to open on, asked by a Tweaks tab key before the inventory opens
    /// (`crate::tweaks`) [design: docs/design/tweaks.md].
    pub open_at: Option<(Page, usize)>,
    /// [design: nvforever/player_body.rs] True until the borrowed pose is restored.
    pub pose_hidden: bool,
    /// The order of the item pages' list (the Clicking the Tab Sorts tweak).
    pub item_sort: crate::menu::model::SortBy,
    /// The live Pip-Boy (`glance`, `crate::menu::LiveMenu`): the same pages and rules, held
    /// lower in the view ([`glance::GLANCE_HOLD`]) and with the game running under it. Kept
    /// level with `LiveMenu` by `glance::update`.
    pub live: bool,
}

/// One hidden draw interval [design: nvforever/pipboy_arm.rs].
#[derive(Debug)]
pub struct Warming {
    pub since: std::time::Instant,
    pub frames: u32,
    pub asked_at: u32,
    pub covered: bool,
    pub device: bool,
    pub saved_frame: Frame,
    pub saved_page: Option<(Page, usize)>,
    pub drawn: bool,
}

impl PipBoy {
    /// Whether a direct arm gesture owns the clip clock and pose.
    pub fn manual_pose(&self) -> bool {
        self.manual_pose
    }

    /// Whether to draw the Pip-Boy, including hidden warming [design: nvforever/pipboy_arm.rs].
    pub fn shown(&self) -> bool {
        self.warming.is_some() || self.phase != Phase::Down
    }

    /// Where the clip is held while up: the full Pip-Boy's `Hit` key, the live one's lower
    /// point [design].
    pub fn hold(&self) -> f32 {
        if self.live {
            glance::GLANCE_HOLD
        } else {
            HOLD_SECONDS
        }
    }

    /// Whether the menus take input (coming up or up, after hidden warming) [design: this file].
    pub fn open(&self) -> bool {
        !self.manual_pose && self.warming.is_none() && matches!(self.phase, Phase::Raising | Phase::Up)
    }

    /// [design: this file] A real opening reports its page and accepts Close during a hold.
    pub fn opening(&self) -> bool {
        !self.manual_pose && matches!(self.phase, Phase::Raising | Phase::Up) && !self.warming.as_ref().is_some_and(|w| w.covered)
    }

    /// The menu-open callback can run during the held raise. Preserve its
    /// capture until lowering, excluding hidden startup warm-up.
    fn app_open(&self) -> bool {
        !self.live && self.opening() && self.on_arm()
    }

    /// Whether to draw the device on the arm, including hidden warming [design: this file].
    pub fn on_arm(&self) -> bool {
        self.warming.as_ref().map_or(self.shown() && self.frame == Frame::Device, |w| w.device)
    }

    /// The hidden pose's time, independent of the player's clip [design: player_body.rs].
    pub fn warm_clip(&self) -> Option<f32> {
        self.warming.as_ref().filter(|w| w.device).map(|w| if w.covered { HOLD_SECONDS } else { 0.0 })
    }

    /// A new rig/material must be drawn again, within the original cap [design: pipboy_arm.rs].
    pub fn invalidate_warm(&mut self) {
        self.warmed = false;
        if let Some(w) = &mut self.warming {
            w.drawn = false;
        }
    }

    /// The tab of the page shown.
    pub fn tab(&self) -> usize {
        self.tabs[self.page.index()]
    }

    /// Move the clip on by `dt` seconds; true when the Pip-Boy reached the top or the
    /// bottom in this step.
    pub fn advance(&mut self, dt: f32) -> bool {
        if self.warming.is_some() || self.manual_pose {
            return false;
        }
        let raise_dt = dt * self.timing.raise_rate();
        let lower_dt = dt * self.timing.lower_rate();
        match self.phase {
            Phase::Raising => {
                self.clip_time = (self.clip_time + raise_dt).min(self.hold());
                if self.clip_time >= self.hold() {
                    self.phase = Phase::Up;
                    return true;
                }
            }
            Phase::Lowering => {
                self.clip_time = (self.clip_time + lower_dt).min(CLIP_SECONDS);
                if self.clip_time >= CLIP_SECONDS {
                    self.phase = Phase::Down;
                    self.clip_time = 0.0;
                    return true;
                }
            }
            // The live Pip-Boy made the full one (Tab): on up to the full hold.
            Phase::Up if self.clip_time < self.hold() => self.clip_time = (self.clip_time + raise_dt).min(self.hold()),
            Phase::Down | Phase::Up => {}
        }
        false
    }

    /// Come up. Put back up on the way down, it comes up from as far down as it got
    /// [design: the way down mirrored onto the way up].
    pub fn raise(&mut self) {
        // The screen menu has no clip: up at once.
        if self.frame == Frame::Screen {
            (self.phase, self.clip_time) = (Phase::Up, HOLD_SECONDS);
            return;
        }
        match self.phase {
            Phase::Down => (self.phase, self.clip_time) = (Phase::Raising, 0.0),
            Phase::Lowering => (self.phase, self.clip_time) = (Phase::Raising, (2.0 * HOLD_SECONDS - self.clip_time).clamp(0.0, self.hold())),
            Phase::Raising | Phase::Up => {}
        }
    }

    /// Go down: on from `Hit` (from where it got to, if it was still coming up
    /// [design]).
    pub fn lower(&mut self) {
        if self.frame == Frame::Screen && self.shown() {
            (self.phase, self.clip_time) = (Phase::Down, 0.0);
            return;
        }
        if matches!(self.phase, Phase::Raising | Phase::Up) {
            self.phase = Phase::Lowering;
            // The live one, held before the key, goes down on the way the clip mirrors [design].
            self.clip_time = if self.live { (2.0 * HOLD_SECONDS - self.clip_time).max(HOLD_SECONDS) } else { self.clip_time.max(HOLD_SECONDS) };
        }
    }

    /// Show a page, or step a page's tab.
    pub fn apply(&mut self, input: PipBoyInput) {
        match input {
            PipBoyInput::Page(p) => self.page = p,
            PipBoyInput::Tab(t) => self.tabs[self.page.index()] = t.min(4),
            PipBoyInput::StepTab(by) => {
                let t = &mut self.tabs[self.page.index()];
                *t = (*t as i32 + by).rem_euclid(5) as usize;
            }
        }
    }
}

/// What the player asks of the Pip-Boy's pages.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum PipBoyInput {
    /// Show this page (a button on the device, F1–F3).
    Page(Page),
    /// Show this tab of the page shown.
    Tab(usize),
    /// The next (1) or previous (-1) tab, round the ends.
    StepTab(i32),
}

/// The image the menus are drawn into, and where it is shown.
#[derive(Resource)]
pub struct PipBoyScreen {
    pub image: Handle<Image>,
    pub camera: Entity,
    /// The model's screen shows the image (the body sets it each frame).
    pub on_model: bool,
    /// Where the window's pointer lies on the canvas (interface units from its top left),
    /// if on it: set by the body from the model's screen, or here from the flat image.
    pub pointer: Option<Vec2>,
    /// The image's pixels to a canvas unit: 1 on the device, more in the screen menu so
    /// the larger picture stays sharp ([`image_scale`]).
    pub scale: f32,
}

impl PipBoyScreen {
    /// The render target the screen camera draws into, and the pointer is located on.
    pub fn target(&self) -> ImageRenderTarget {
        ImageRenderTarget { handle: self.image.clone(), scale_factor: self.scale }
    }
}

/// Test aid (`NVF_PLAY_TEST_PIPBOY`'s `point=` and `click=`): what the pointer is put on
/// in place of the window's, and a click to make there.
#[derive(Resource, Debug, Default)]
pub struct PipBoyAid {
    pub target: Option<AidTarget>,
    /// A click on the target in progress: 3 asked, 2 the pointer is on it, 1 pressed.
    pub click: u8,
    /// The click is with the right button (`rclick=`).
    pub right: bool,
    /// A drag of the map shown (canvas units), as the left button held and moved would
    /// (`drag=`), taken by the DATA page.
    pub drag: Vec2,
    /// A note of the Notes list to select and use (`note=`), taken by the DATA page.
    pub note: Option<u32>,
    /// The maps' Place Marker (`placemarker`), as X or a click on its hint, taken by the
    /// DATA page.
    pub place_marker: bool,
}

/// Where the test aid points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AidTarget {
    /// The middle of a page's button on the device.
    Button(Page),
    /// A point of the canvas, on the screen (through the model where it is shown).
    Canvas(Vec2),
}

/// The pointer on the Pip-Boy's screen moved this frame ([`drive_pointer`]). Only a pointer
/// that moves takes a list's selection: a row redrawn or scrolled under a resting pointer
/// leaves the choice the keys or the D-pad made alone [design, #2310: as the repair
/// services menu, `crate::repair`, and the ITEMS page drawn from its file,
/// `crate::tiles::container_menu::hover_selects`].
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PointerMoved(pub bool);

/// Whether a row the pointer comes onto (a `PointerOver`) takes the selection: the pointer
/// moved this frame. Without the resource (tools, tests) it always does.
pub fn hover_takes(moved: Option<&PointerMoved>) -> bool {
    moved.is_none_or(|m| m.0)
}

/// The node a page fills, under the menus' root (canvas units from its top left).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageBody {
    pub page: Page,
    pub tab: usize,
}

/// The root of the menus drawn into the image.
#[derive(Component)]
pub struct PipBoyRoot;

/// The flat image in the window (no model screen).
#[derive(Component)]
pub struct FlatScreen;

/// The screen menu's black shade over the window, which holds the header and the image.
#[derive(Component)]
pub struct ScreenShade;

pub struct PipBoyPlugin;

/// [design] Input claimed by the Pip-Boy's lists or a covering message lasts through the frame.
#[derive(Resource, Default)]
pub struct KeysTaken {
    key: bool,
    message: bool,
}

impl KeysTaken {
    pub fn take(&mut self) {
        self.key = true;
    }

    pub fn taken(&self) -> bool {
        self.key || self.message
    }

    pub(crate) fn hold_for_message(&mut self) {
        self.message = true;
    }

    pub(crate) fn held_for_message(&self) -> bool {
        self.message
    }
}

/// [design] Frame-local capture only. Leave the exit keys with the engine even
/// when an app has captured navigation or stops responding.
#[allow(clippy::too_many_arguments)]
fn route_app_input(
    bridge: Option<Res<crate::codemod_p3c::Phase3cBridge>>,
    pip: Res<PipBoy>,
    // `TakingKeys`, not `PageKeys`: this system writes `KeysTaken`, which `PageKeys` reads
    // (#8999); both in one system is a Bevy access conflict that panics at start-up.
    keys: crate::pad::TakingKeys,
    scroll: Option<Res<bevy::input::mouse::AccumulatedMouseScroll>>,
    mut taken: ResMut<KeysTaken>,
    mut script: ResMut<crate::script::ScriptState>,
    mut sim: ResMut<crate::sim::SimState>,
    mut menu: MessageWriter<crate::menu::MenuInput>,
) {
    let Some(bridge) = bridge else { return };
    let Some(owner) = bridge.captured_owner(pip.app_open()) else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    if box_holds_keys(Some(&rt.game), None) { return; }
    let keys = keys.snapshot();
    use KeyCode::*;
    if keys.any_just_pressed([Tab, Escape]) {
        bridge.captured_owner(false);
        menu.write(crate::menu::MenuInput(crate::menu::model::Command::Close));
        taken.take();
        return;
    }
    let Some(host) = rt.codemods.as_ref().and_then(|s| s.host.clone()) else { return };
    let Ok(mut host) = host.try_lock() else { return };
    taken.hold_for_message();
    let wheel = scroll.as_ref().map_or(0.0, |s| s.delta.y);
    let inputs = [
        (keys.any_just_pressed([ArrowUp, KeyW]), "up"),
        (keys.any_just_pressed([ArrowDown, KeyS]), "down"),
        (keys.any_just_pressed([ArrowLeft, KeyA]), "left"),
        (keys.any_just_pressed([ArrowRight, KeyD]), "right"),
        (keys.any_just_pressed([Enter, Space, KeyE]), "accept"),
        (keys.just_pressed(Backspace), "back"),
        (wheel > 0.0, "scroll-up"), (wheel < 0.0, "scroll-down"),
        (keys.any_just_pressed([PageUp, KeyQ]), "prev-tab"),
        (keys.any_just_pressed([PageDown, KeyR]), "next-tab"),
    ];
    for (pressed, action) in inputs {
        if pressed && bridge.captured_owner(true).as_ref() == Some(&owner) {
            crate::script::with_world(rt, &mut sim, |rt| host.pipboy_input(&mut rt.game, &owner, action));
        }
    }
}

/// [design, #2553] First runs once per frame, before any Update key handler.
pub(crate) fn clear_keys_taken(mut taken: ResMut<KeysTaken>) {
    *taken = KeysTaken::default();
}

impl Plugin for PipBoyPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::PipBoy.configure(app);
        gesture::install(app);
        app.add_plugins(touch_scroll::TouchPointerPlugin);
        touch_presentation::install(app);
        app.init_resource::<scrollbar::ItemsScroll>().add_plugins(scrollbar::ScrollbarPlugin);
        app.init_resource::<PipBoy>()
            .init_resource::<KeysTaken>()
            .init_resource::<crate::ui_sounds::HoverSoundGap>()
            .init_resource::<UsePipBoy>()
            .init_resource::<PipBoyAid>()
            .init_resource::<PointerMoved>()
            .init_resource::<frame::Kit>()
            .init_resource::<data::DataState>()
            .init_resource::<stats::Prepared>()
            .init_resource::<device_screen::ScreenFx>()
            .init_resource::<transition::PageChange>()
            .init_resource::<transition::ScreenLook>()
            .init_resource::<repair::PipRepair>()
            .add_message::<repair::RepairInput>()
            .init_resource::<item_mod::PipItemMod>()
            .init_resource::<hotkey_panel::HotkeyHold>()
            .add_message::<item_mod::ModInput>()
            .add_message::<PipBoyInput>()
            .add_message::<stats::UseHint>()
            .add_message::<sounds::TabHovered>()
            .add_message::<data::travel::FastTravelAsk>()
            .add_message::<data::SummonCompanions>()
            .add_systems(Update, data::summon_companions.in_set(crate::PlaySet::Sync))
            .add_message::<data::travel::FastTravelGo>()
            .add_message::<data::travel::FastTravelConfirmed>()
            .init_resource::<data::travel::Pending>()
            .init_resource::<data::travel::WeatherHold>()
            .init_resource::<data::WaveScope>()
            .init_resource::<script_toggle::UnshownHold>()
            .add_systems(Startup, setup_screen)
            .add_systems(Update, route_app_input.before(crate::menu::MenuSystems)
                .before(PlaySet::Input).before(PointerSet).before(PlaySet::Ui).run_if(crate::codemods::host_active))
            .add_systems(First, clear_keys_taken)
            // Before the menus open this frame's requests (`crate::menu::open_menus`).
            // The scripts' requests in the frame they were made, before the menus act on
            // them: unordered, it could run before the scripts and act a frame late (#6113).
            .add_systems(Update, script_toggle::scripts_toggle.after(crate::script::run_scripts).after(PlaySet::Scripts).before(crate::menu::MenuSystems))
            .add_systems(Update, sync_pipboy_lowering_before_scripts.in_set(crate::ScriptStep::PipBoy).before(crate::script::run_scripts))
            .add_systems(Update, hotkey_panel::controller.after(PlaySet::Physics).before(crate::tiles::inventory_menu::feed).before(PlaySet::Activation))
            .add_systems(
                Update,
                (
                    (apply_use, follow_menu.after(crate::menu::MenuSystems), gesture::drive, follow_frame).chain(),
                    reset_manager,
                    close_keys.run_if(|pip: Res<PipBoy>| pip.opening()).run_if(takes_keys),
                    (keys, apply_input).chain().run_if(pipboy_open).run_if(takes_keys),
                    repair::keys.run_if(takes_keys).run_if(|hold: Res<hotkey_panel::HotkeyHold>| hold.controller.is_none()),
                    item_mod::keys.run_if(takes_keys).run_if(|hold: Res<hotkey_panel::HotkeyHold>| hold.controller.is_none()),
                    hotkey_panel::track,
                    items::keys.run_if(takes_keys),
                    (report_menu, advance, sync_pipboy_mode).chain(),
                    script_toggle::drop_unshown,
                    camera_on,
                    (image_scale, flat_screen).chain(),
                    // With `MapMenu` on, the DATA page's preparation too, before the tile pages'
                    // decisions and the frame (`data::prepare`); off, it does nothing.
                    // Gate full `data::prepare` behind `pip.shown() || pip.is_changed()` so closed
                    // gameplay frames don't lock `ResMut<ScriptState>`/`PhysState`/`Assets<Image>`;
                    // `data::track_world` keeps read-only quest/map-marker tracking running while closed.
                    (
                        stats::prepare.run_if(|pip: Res<PipBoy>| pip.shown() || pip.is_changed()),
                        data::prepare.run_if(|pip: Res<PipBoy>| pip.shown() || pip.is_changed()),
                        data::track_world.run_if(|pip: Res<PipBoy>| !pip.shown() && !pip.is_changed()),
                    )
                        .chain(),
                    (
                        frame::draw,
                        (device_screen::draw, device_screen::sweep, transition::run).chain(),
                        (stats::draw, items::draw, data::draw),
                        (hotkey_panel::draw_over_tiles, data::trace_over_tiles, data::popup_over_tiles, data::wave_moves).chain(),
                        stats::use_hints,
                        frame::hover_boxes,
                    )
                        .chain()
                        .run_if(|pip: Res<PipBoy>| pip.shown() || pip.is_changed()),
                    data::travel::systems(),
                    sounds::play,
                )
                    .chain()
                    .in_set(PlaySet::Ui),
            )
            .configure_sets(Update, WarmSet.after(follow_frame).before(reset_manager))
            .configure_sets(Update, PointerSet.after(crate::player::BodySet).before(PlaySet::Activation))
            .add_systems(Update, flat_pointer.in_set(PointerSet))
            // The glance (`glance`): it gives way before the full Pip-Boy follows the
            // menus; what it holds back is known before the frame's input is read.
            .add_systems(Update, glance::hold_controls.before(PlaySet::Input))
            .add_systems(Update, ((glance::update, glance::lower_on_events, glance::refresh_inventory).chain().after(crate::menu::MenuSystems).before(follow_menu), glance::tab_keys.run_if(takes_keys).before(apply_input), glance::page_buttons.run_if(takes_keys).before(apply_input), glance::mirror.after(advance)).in_set(PlaySet::Ui));
        glance::setup(app);
        test_aid::setup(app);
        crate::save::add_save_hook(app, data::CUSTOM_MARKER_SAVE_HOOK);
        crate::save::add_save_hook(app, data::QUEST_ORDER_SAVE_HOOK);
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: SETTING_KEY,
                group: crate::pause::GROUP_MENUS,
                label: "Use Pip-Boy",
                note: "On: the Pip-Boy is worn and the menus come up on the arm. Off: it is taken off and the menus show full screen, as always without a Pip-Boy.",
                switches: "",
                get: |w| w.resource::<UsePipBoy>().on,
                set: |w, on| w.resource_mut::<UsePipBoy>().set(on),
                slider: None,
            },
        );
    }
}

/// Whether the Pip-Boy's menus take input.
pub fn pipboy_open(pip: Res<PipBoy>) -> bool {
    pip.open()
}

/// Whether the Pip-Boy's keys are its own: not while the tutorial menu is open over it
/// (`crate::tutorial_menu`, whose A, S and E are Next, Previous and Close), and with the
/// page drawn from its tiles not in the frame a menu over it closes either: that key was the
/// menu's (`crate::tiles::stats_menu::StatsTiles::modal`,
/// `crate::tiles::repair_menu::RepairTiles::modal`, `crate::tiles::inventory_menu::InventoryTiles::modal`,
/// `crate::tiles::map_menu::MapTiles::modal`, `crate::tiles::item_mod_menu::ItemModTiles::modal`). A question box over the DATA page (fast travel's,
/// Place Marker's) holds none of them, whichever drawing shows it: Tab closes the Pip-Boy and the
/// box with it, as it always did, and Esc opens the pause menu over both ([`esc_pauses`]); the box over the page drawn from its tiles holds only
/// the tile input (`crate::tiles::map_menu::MapTiles::popup_owns`).
pub(crate) fn takes_keys(script: Option<Res<crate::script::ScriptState>>, tiles: Option<Res<crate::tiles::stats_menu::StatsTiles>>, repair_tiles: Option<Res<crate::tiles::repair_menu::RepairTiles>>, inventory: Option<Res<crate::tiles::inventory_menu::InventoryTiles>>, map: Option<Res<crate::tiles::map_menu::MapTiles>>, item_mod: Option<Res<crate::tiles::item_mod_menu::ItemModTiles>>, taken: Option<Res<KeysTaken>>) -> bool {
    !taken.is_some_and(|t| t.held_for_message())
        && !box_holds_keys(script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game), tiles.as_deref())
        && !repair_tiles.is_some_and(|t| t.modal) && !inventory.is_some_and(|t| t.modal)
        && !map.is_some_and(|t| t.modal) && !item_mod.is_some_and(|t| t.modal)
}

/// The rule of [`takes_keys`], by the scripts' open menu and the tiles' state: a box over the
/// Pip-Boy holds its keys. Also read by the STATS page's own keys (`stats::prepare`).
pub(crate) fn box_holds_keys(game: Option<&fnv_game::Game<'_>>, tiles: Option<&crate::tiles::stats_menu::StatsTiles>) -> bool {
    game.is_some_and(|g| matches!(g.menu, Some(menus::TUTORIAL | menus::BOOK)) || g.pipboy_under_message().is_some())
        || tiles.is_some_and(|t| t.modal)
}

/// The menu code the Pip-Boy shows (`MenuMode`): its page's, or the repair list's or the
/// mod menu's while one is open [documented: GECK wiki GetSelectedItemRef, "Inventory Menu
/// (1002)", "Pipboy STATS Menu (1003)", "Pipboy DATA Menu (1023)", "Pipboy Repair Menu
/// (1035)"; GetMenuTargetRef, "1061 The weapon being modded"].
pub fn menu_code(page: Page, repairing: bool, modding: bool) -> u16 {
    match page {
        _ if repairing => menus::REPAIR,
        _ if modding => menus::ITEM_MOD,
        Page::Stats => menus::STATS,
        Page::Items => menus::INVENTORY,
        Page::Data => menus::MAP,
    }
}

/// While the Pip-Boy is up, the scripts' open menu is its page's code ([`menu_code`];
/// it opens as the inventory, 1002, `crate::script::engine_menu_opened`). Logged:
/// `pipboy: menu code <code>`.
fn report_menu(
    pip: Res<PipBoy>,
    repair: Res<repair::PipRepair>,
    modding: Res<item_mod::PipItemMod>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    script: Option<ResMut<crate::script::ScriptState>>,
) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    // The regular menus already emit through Game::open_menu / set_pipboy_menu.
    // A live glance bypasses MenuMode, so report only its real visible page edges
    // to Code Mods without pausing gameplay or firing script menu handlers.
    if let Some(mods) = rt.codemods.as_mut() {
        let page = (pip.live && pip.open()).then(|| menu_code(pip.page, repair.is_open(), modding.is_open()));
        if page != mods.live_pipboy_page {
            for (code, open) in [(mods.live_pipboy_page, false), (page, true)] {
                if let Some(code) = code {
                    rt.game.queue_code_mod_event(fnv_game::code_mod::Event::Menu { code, open });
                }
            }
            mods.live_pipboy_page = page;
        }
    }
    if !pip.opening() || pip.live {
        return;
    }
    crate::menu::publish_pipboy_sub_menu_picks(&mut rt.game, Some(&repair), Some(&modding), false);
    let code = menu_code(pip.page, repair.is_open(), modding.is_open());
    if rt.game.menu != Some(code) {
        let changed = match sim.as_deref_mut() {
            Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.set_pipboy_menu(code)),
            None => rt.game.set_pipboy_menu(code),
        };
        if changed {
            info!("pipboy: menu code {code}");
        }
    }
    crate::menu::publish_pipboy_sub_menu_picks(&mut rt.game, Some(&repair), Some(&modding), true);
}

/// The `GetPipBoyMode` transition override for the current Pip-Boy animation phase:
/// `Some(2)` opening (`Phase::Raising`), `Some(4)` closing (`Phase::Lowering`), `Some(0)`
/// while covered during hidden startup warming, and `None` in `Phase::Down`, `Phase::Up`,
/// or `manual_pose` so `GetPipBoyMode` evaluates live `Game::menu_open(menus::PIPBOY)`
/// (`3` / `0`) immediately on same-frame `TogglePipBoy` / `CloseAllMenus` calls
/// [documented: GECK wiki GetPipBoyMode; observed: `w4c_b3_06_toggle_pipboy_tab`; design].
pub fn pipboy_mode(pip: &PipBoy) -> Option<u8> {
    // The live Pip-Boy reports the Pip-Boy's mode as the full one does: 2 raising, 3 up, 4 going
    // down, 0 once the arm is away. A script that asks (Hit - B42 Inject: a use from a Pip-Boy
    // takes its direct branch and starts the animation only when the mode is 0) sees the same
    // from the live Pip-Boy as from the full one [design]. It is still no menu to the scripts
    // otherwise: `Game::menu` stays empty and the game goes on.
    if pip.live {
        return match pip.phase {
            Phase::Raising => Some(2),
            Phase::Up => Some(3),
            Phase::Lowering => Some(4),
            Phase::Down => None,
        };
    }
    if pip.warming.as_ref().is_some_and(|w| w.covered) {
        return Some(0);
    }
    if pip.manual_pose {
        return None;
    }
    match pip.phase {
        Phase::Raising => Some(2),
        Phase::Lowering => Some(4),
        Phase::Down | Phase::Up => None,
    }
}

/// Sync the Pip-Boy's animation phase into `fnv_game::Game` so scripts querying
/// `GetPipBoyMode` see `2` while raising and `4` throughout the lowering/dismissal
/// animation rather than dropping immediately to `0` when the menu closes, while resting
/// phases defer to live `Game::menu_open(menus::PIPBOY)` [design].
fn sync_pipboy_mode(pip: Res<PipBoy>, script: Option<ResMut<crate::script::ScriptState>>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    rt.game.ui.pipboy_mode = pipboy_mode(&pip);
}

/// Bridge the one-frame gap between `OnExit(PlayState::Menu)` (`close_menu`, which clears
/// `ActiveMenu` before `Update`) and `PlaySet::Ui` (`follow_menu`, which calls `pip.lower()`):
/// when the device Pip-Boy is still `Phase::Raising` or `Phase::Up` after the inventory menu
/// closed, publish `GetPipBoyMode == 4` before `PlaySet::Scripts::run_scripts` so scripts
/// waiting on `!menumode && !GetPipBoyMode` do not observe a spurious 1-frame `0` dip before
/// the lowering animation begins [design].
fn sync_pipboy_lowering_before_scripts(
    pip: Res<PipBoy>,
    active: Option<Res<ActiveMenu>>,
    script: Option<ResMut<crate::script::ScriptState>>,
) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    let inventory_open = active.as_deref().and_then(|a| a.0.as_ref()).is_some_and(|m| m.mode == Mode::Inventory);
    if !inventory_open
        && pip.frame == Frame::Device
        && !pip.manual_pose
        && !pip.live
        && !pip.warming.as_ref().is_some_and(|w| w.covered)
        && matches!(pip.phase, Phase::Raising | Phase::Up)
    {
        rt.game.ui.pipboy_mode = Some(4);
    }
}

#[cfg(test)]
mod mode_transition_tests;

pub mod script_toggle;

/// ResetPipboyManager (`fnv_game::functions::ui::reset_pipboy_manager`): the Pip-Boy's
/// pages start again on their defaults (ITEMS, every page on its first tab) and its
/// light (NVForever's flashlight, `crate::flashlight`) goes off [documented: GECK wiki
/// ResetPipboyManager, the look back to its default and the light off; hypothesis: the
/// pages]. While the Pip-Boy is up (the live glance included) the pages are not changed under
/// the player: the reset waits until it is down [design]. Logged: `pipboy: manager reset (…)`.
fn reset_manager(
    script: Option<Res<crate::script::ScriptState>>,
    mut seen: Local<u64>,
    mut pending: Local<bool>,
    mut pip: ResMut<PipBoy>,
    light: Option<ResMut<crate::flashlight::Flashlight>>,
) {
    let Some(n) = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.ui.pipboy_resets) else { return };
    let asked = n > *seen;
    *seen = n;
    if !asked && !*pending {
        return;
    }
    if !reset_pages(&mut pip, &mut pending) {
        return;
    }
    let lit = light.is_some_and(|mut l| {
        let on = l.on;
        if on {
            l.toggle();
        }
        on
    });
    info!("pipboy: manager reset (ResetPipboyManager): page {} tab {}{}", pip.page.title(), pip.page.tabs()[pip.tab()], if lit { ", light off" } else { "" });
}

/// The reset's page half: the default page and first tabs when the Pip-Boy is down; while it is up the
/// reset is kept (`pending`) and made once it is down [design]. Whether it was made.
fn reset_pages(pip: &mut PipBoy, pending: &mut bool) -> bool {
    if pip.phase != Phase::Down {
        *pending = true;
        return false;
    }
    *pending = false;
    pip.page = Page::default();
    pip.tabs = [0; 3];
    true
}

#[cfg(test)]
mod reset_tests {
    use super::*;

    #[test]
    fn a_reset_waits_for_the_pip_boy_to_go_down() {
        let mut pip = PipBoy { page: Page::Stats, phase: Phase::Up, ..default() };
        pip.tabs = [2, 1, 0];
        let mut pending = false;
        assert!(!reset_pages(&mut pip, &mut pending));
        assert!(pending);
        assert_eq!(pip.page, Page::Stats);
        pip.phase = Phase::Down;
        assert!(reset_pages(&mut pip, &mut pending));
        assert!(!pending);
        assert_eq!((pip.page, pip.tabs), (Page::default(), [0; 3]));
    }
}

fn setup_screen(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let size = Extent3d { width: TARGET.x, height: TARGET.y, ..default() };
    let mut image = Image::new_fill(size, TextureDimension::D2, &[0, 0, 0, 255], TextureFormat::Bgra8UnormSrgb, RenderAssetUsages::default());
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    let image = images.add(image);
    let camera = commands
        .spawn((
            Name::new("Pip-Boy screen camera"),
            Camera2d,
            Camera { order: -2, is_active: false, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() },
            RenderTarget::Image(ImageRenderTarget::from(image.clone())),
        ))
        .id();
    commands.insert_resource(PipBoyScreen { image, camera, on_model: false, pointer: None, scale: 1.0 });
}

/// The Pip-Boy is up while the player's inventory is open, and in first person (on the
/// arm; the screen menu leaves the view alone).
fn follow_menu(active: Res<ActiveMenu>, mut pip: ResMut<PipBoy>, mut control: ResMut<PlayerControl>, use_pipboy: Res<UsePipBoy>, sim: Option<Res<crate::sim::SimState>>, tweaks: Option<Res<crate::tweaks::TweakSettings>>) {
    if pip.manual_pose { return; }
    let inventory = active.0.as_ref().is_some_and(|m| m.mode == Mode::Inventory);
    if inventory && !matches!(pip.phase, Phase::Raising | Phase::Up) {
        if pip.phase == Phase::Down {
            // The player's tweak always opens on the inventory [design: docs/design/tweaks.md].
            if tweaks.is_some_and(|t| t.pipboy_opens_items) {
                pip.page = Page::Items;
            }
            // A Tweaks tab key asked for a page and tab [design: docs/design/tweaks.md].
            if let Some((page, tab)) = pip.open_at.take() {
                pip.page = page;
                pip.tabs[page.index()] = tab;
            }
            pip.frame = frame_for(!use_pipboy.on, sim.as_deref().is_some_and(wears_pipboy));
            info!("pipboy: frame {:?}", pip.frame);
            if pip.frame == Frame::Device && !keeps_view(&pip, &control) {
                pip.saved_pov = Some(control.pov);
            }
            info!("pipboy: up, page {} tab {}", pip.page.title(), pip.page.tabs()[pip.tab()]);
            if keeps_view(&pip, &control) {
                info!("pipboy glance: third person kept: the body raises its arm, the screen small in the corner");
            }
        }
        pip.raise();
        if pip.frame == Frame::Device && !keeps_view(&pip, &control) {
            control.pov = Pov::First;
            control.orbit = default();
        }
    } else if !inventory && matches!(pip.phase, Phase::Raising | Phase::Up) {
        info!("pipboy: down");
        pip.lower();
    }
}

/// Whether the Pip-Boy coming up leaves the view as it is: the live one (the glance) in third person, as the free
/// camera leaves it (`crate::free_cam` sets third person). The body then raises its arm to look at the wrist (the
/// game's own `PipboyExamine` idle, nvforever `pipboy_check.rs`) and the screen is drawn small in the lower left
/// ([`flat_screen`], [`glance_flat`]), so the player keeps walking in the view they chose [design,
/// #5023: in third person the glance stays a glance]. The full Pip-Boy (Tab) goes to first person as before.
pub fn keeps_view(pip: &PipBoy, control: &PlayerControl) -> bool {
    pip.live && control.pov == Pov::Third
}

/// While the menus are up, follow the setting and the Pip-Boy being put on or taken off
/// (ITEMS > Apparel): to the screen menu, the view goes back to what it was and the arm
/// is gone; to a warm device, the arm is up at once. A cold device raises from the
/// bottom so the hidden hold can precede it [design: nvforever/pipboy_arm.rs, #1803].
fn follow_frame(mut pip: ResMut<PipBoy>, mut control: ResMut<PlayerControl>, use_pipboy: Res<UsePipBoy>, sim: Option<Res<crate::sim::SimState>>) {
    if pip.phase != Phase::Up {
        return;
    }
    let want = frame_for(!use_pipboy.on, sim.as_deref().is_some_and(wears_pipboy));
    if want == pip.frame {
        return;
    }
    pip.frame = want;
    info!("pipboy: frame {want:?}");
    match want {
        Frame::Screen => {
            if let Some(p) = pip.saved_pov.take() {
                control.pov = p;
            }
        }
        Frame::Device => {
            if pip.warmed {
                pip.clip_time = HOLD_SECONDS;
            } else {
                (pip.phase, pip.clip_time) = (Phase::Raising, 0.0);
            }
            if !keeps_view(&pip, &control) {
                pip.saved_pov = Some(control.pov);
                control.pov = Pov::First;
                control.orbit = default();
            }
        }
    }
}

/// What the setting asks of the player's equipment, as (item, put on) pairs. Off, at any
/// time: take off whatever is worn in the Pip-Boy's slot and the Pip-Boy Glove, so a loaded
/// save or a script that equips them (Doc Mitchell's) does not bring them back while the
/// setting is off. On, only when the setting has just changed (`changed`): put on a carried
/// Pip-Boy (the Pip-Boy 3000 first) if none is worn, and the glove with it if carried; the
/// glove never alone [design: owner, 2026-10-31; the coordinator's review of #1229].
pub fn use_changes(on: bool, changed: bool, worn: &[fnv_sim::FormId], carried: &[fnv_sim::FormId], in_slot: impl Fn(fnv_sim::FormId) -> bool) -> Vec<(fnv_sim::FormId, bool)> {
    let glove = fnv_sim::FormId(PIPBOY_GLOVE);
    if !on {
        return worn.iter().filter(|&&id| in_slot(id) || id == glove).map(|&id| (id, false)).collect();
    }
    if !changed {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut device = worn.iter().any(|&id| in_slot(id));
    if !device {
        let mut pipboys: Vec<fnv_sim::FormId> = carried.iter().copied().filter(|&id| in_slot(id)).collect();
        pipboys.sort_by_key(|id| id.0 != PIPBOY);
        if let Some(&id) = pipboys.first() {
            out.push((id, true));
            device = true;
        }
    }
    if device && !worn.contains(&glove) && carried.contains(&glove) {
        out.push((glove, true));
    }
    out
}

/// Make the player's equipment follow the setting ([`use_changes`]): while it is off every
/// frame, while on only once it changed and there is a player. A change the game refuses
/// (a script's equip lock) is logged once.
fn apply_use(mut use_pipboy: ResMut<UsePipBoy>, mut pip: ResMut<PipBoy>, sim: Option<ResMut<crate::sim::SimState>>, mut refused: Local<Vec<fnv_sim::FormId>>) {
    if use_pipboy.on && !use_pipboy.pending {
        return;
    }
    let Some(mut sim) = sim else { return };
    let player = fnv_sim::FormId::PLAYER_REF;
    let Some(inv) = sim.world.peek(player).and_then(|r| r.inventory.as_ref()) else { return };
    let changed = std::mem::take(&mut use_pipboy.pending);
    if changed && use_pipboy.on {
        pip.invalidate_warm();
    }
    let worn = inv.equipped();
    let carried: Vec<fnv_sim::FormId> = if use_pipboy.on { inv.iter().filter(|&(_, n)| n > 0).map(|(id, _)| id).collect() } else { Vec::new() };
    let changes = use_changes(use_pipboy.on, changed, &worn, &carried, |id| is_pipboy_slot(&sim, id));
    if changed {
        refused.clear();
    }
    for (id, on) in changes {
        if refused.contains(&id) {
            continue;
        }
        let done = if on { sim.world.equip(player, id).map(|_| true) } else { sim.world.unequip(player, id) };
        match done {
            Ok(_) => info!("pipboy: Use Pip-Boy {}: {} {id}", if on { "on" } else { "off" }, if on { "put on" } else { "took off" }),
            Err(e) => {
                warn!("pipboy: Use Pip-Boy: {id} not changed: {e:?}");
                refused.push(id);
            }
        }
    }
}

/// The clip runs on the menus' clock ([`crate::pause::AidTime`]): the inventory is a menu,
/// and under `--menu-pause original` (the setting "menu pause") its opening stops the
/// virtual clock, which held the Pip-Boy at the bottom until it was closed, when only
/// the way down played (#1330). Logged: `pipboy: raised`.
fn advance(time: crate::pause::AidTime, mut pip: ResMut<PipBoy>, mut control: ResMut<PlayerControl>) {
    if pip.phase == Phase::Down {
        if let Some(p) = pip.saved_pov.take() {
            control.pov = p;
        }
    }
    // Up short of its hold: the live Pip-Boy made the full one comes on up (`PipBoy::advance`).
    if !matches!(pip.phase, Phase::Raising | Phase::Lowering) && !(pip.phase == Phase::Up && pip.clip_time < pip.hold()) {
        return;
    }
    if pip.advance(time.delta_secs_f64() as f32) {
        match pip.phase {
            Phase::Down => {
                if let Some(p) = pip.saved_pov.take() {
                    control.pov = p;
                }
            }
            _ => info!("pipboy: raised"),
        }
    }
}

/// The screen camera draws only while the Pip-Boy shows; in the screen menu onto a clear
/// image, so the menus lie on the shade behind them and not on a black box; on the device
/// onto the screen's undercoat (`device_screen.rs`).
fn camera_on(pip: Res<PipBoy>, screen: Option<Res<PipBoyScreen>>, fx: Res<device_screen::ScreenFx>, mut cams: Query<&mut Camera>) {
    let Some(screen) = screen else { return };
    let on = pip.shown();
    if let Ok(mut c) = cams.get_mut(screen.camera) {
        if c.is_active != on {
            c.is_active = on;
            if !c.is_active {
                info!("pipboy: screen camera off");
            }
        }
        let clear = if !pip.shown() {
            Color::BLACK
        } else if pip.frame == Frame::Screen {
            Color::NONE
        } else {
            device_screen::undercoat(fx.kept)
        };
        if !matches!(c.clear_color, ClearColorConfig::Custom(now) if now == clear) {
            c.clear_color = ClearColorConfig::Custom(clear);
        }
    }
}

/// Keys of the Pip-Boy: Tab closes it (the live Pip-Boy: the glance's key, `glance`), and
/// so does a controller's B; Esc and Start open the pause menu over it ([`esc_pauses`]);
/// F1–F3 the pages; A/D and Left/Right the tabs; none while the menus' "How many?" prompt
/// is open. The ITEMS page's own keys are in [`items`].
pub(crate) fn close_keys(
    keys: crate::pad::PageKeys,
    prompt: Res<crate::menu::PromptKeys>,
    active: Res<crate::menu::ActiveMenu>,
    (pip, repair, modding): (Res<PipBoy>, Res<repair::PipRepair>, Res<item_mod::PipItemMod>),
    (taken, pad): (Res<KeysTaken>, Option<Res<crate::pad::MenuKeys>>),
    mut menu: MessageWriter<crate::menu::MenuInput>,
) {
    let keys = keys.snapshot();
    use KeyCode::*;
    // "How many?" has the keys (`crate::menu`).
    if prompt.held(&active) || taken.taken() {
        return;
    }
    // Esc goes back from the repair list (`repair`) and the mod menu (`item_mod`), Tab
    // still puts the Pip-Boy away.
    // Tab on the live Pip-Boy makes it the full one (`glance::update`), it does not close it.
    // Esc elsewhere opens the pause menu over the Pip-Boy (`crate::pause`, [`esc_pauses`]);
    // a controller's B, which presses Esc in menus, still puts it away (#8986) [design].
    let back = keys.just_pressed(Escape) && pad.is_some_and(|p| p.esc_is_back());
    if (keys.just_pressed(Tab) && !pip.live) || (back && !repair.is_open() && !modding.is_open()) {
        menu.write(crate::menu::MenuInput(crate::menu::model::Command::Close));
    }
}

/// What [`esc_pauses`] reads.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct EscPauses<'w> {
    active: Option<Res<'w, ActiveMenu>>,
    pip: Option<Res<'w, PipBoy>>,
    paused: Option<Res<'w, crate::pause::Paused>>,
    repair: Option<Res<'w, repair::PipRepair>>,
    modding: Option<Res<'w, item_mod::PipItemMod>>,
    prompt: Option<Res<'w, crate::menu::PromptKeys>>,
    taken: Option<Res<'w, KeysTaken>>,
    pad: Option<Res<'w, crate::pad::MenuKeys>>,
}

/// Whether Esc (a controller's Start) opens the pause menu over the Pip-Boy, full or live,
/// which stays open under it and is back as it was on Continue (`crate::pause`, #8986: an
/// owner request; what the original does is not checked [hypothesis],
/// docs/handoff/observer-checks/8986-pipboy-esc-pause.md). Not while the repair list or the
/// mod menu is open (Esc goes back a step there), nor while "How many?", a box over the
/// Pip-Boy or the page's own list has the keys ([`takes_keys`], read with this), nor for a
/// controller's B, which puts the Pip-Boy away ([`close_keys`]).
pub(crate) fn esc_pauses(input: EscPauses) -> bool {
    let Some(pip) = input.pip.as_deref() else { return false };
    let Some(active) = input.active.as_deref() else { return false };
    active.0.as_ref().is_some_and(|m| m.mode == Mode::Inventory)
        && pip.opening()
        && !input.paused.is_some_and(|p| p.0)
        && !input.repair.is_some_and(|r| r.is_open())
        && !input.modding.is_some_and(|m| m.is_open())
        && !input.prompt.is_some_and(|p| p.held(active))
        && !input.taken.is_some_and(|t| t.taken())
        && !input.pad.is_some_and(|p| p.esc_is_back())
}

pub(crate) fn keys(keys: crate::pad::PageKeys, prompt: Res<crate::menu::PromptKeys>, active: Res<ActiveMenu>, pip: Res<PipBoy>, stats: Option<Res<stats::StatsView>>, taken: Res<KeysTaken>, mut out: MessageWriter<PipBoyInput>) {
    let keys = keys.snapshot();
    use KeyCode::*;
    if taken.taken() || prompt.held(&active) || keys.any_just_pressed([Tab, Escape]) {
        return;
    }
    for (k, p) in [(F1, Page::Stats), (F2, Page::Items), (F3, Page::Data)] {
        if keys.just_pressed(k) {
            out.write(PipBoyInput::Page(p));
        }
    }
    // [design] RAD owns keyboard A too, even with no RadAway carried. The arrows
    // still step tabs; no other STATS view owns A/D or Left/Right (stats::keys).
    let rad = pip.page == Page::Stats && pip.tab() == 0 && stats.is_some_and(|s| s.status == 1);
    if keys.just_pressed(ArrowLeft) || (keys.just_pressed(KeyA) && !rad) {
        out.write(PipBoyInput::StepTab(-1));
    }
    if keys.any_just_pressed([KeyD, ArrowRight]) {
        out.write(PipBoyInput::StepTab(1));
    }
}

pub(crate) fn apply_input(bridge: Option<Res<crate::codemod_p3c::Phase3cBridge>>, mut input: MessageReader<PipBoyInput>, mut pip: ResMut<PipBoy>, tweaks: Option<Res<crate::tweaks::TweakSettings>>, mut hud: Option<ResMut<crate::activate::HudMessage>>) {
    if bridge.is_some_and(|b| b.captured_owner(pip.app_open()).is_some()) {
        input.clear();
        return;
    }
    for &i in input.read() {
        // The player's tweak: a click on the ITEMS tab already open changes the list's
        // order [design: docs/design/tweaks.md].
        if i == PipBoyInput::Tab(pip.tab()) && pip.page == Page::Items && tweaks.as_ref().is_some_and(|t| t.tab_click_sorts) {
            pip.item_sort = pip.item_sort.next();
            info!("pipboy: items {} (tweak)", pip.item_sort.line().to_lowercase());
            if let Some(h) = hud.as_mut() {
                h.show(pip.item_sort.line().to_string());
            }
            continue;
        }
        let before = (pip.page, pip.tab());
        pip.apply(i);
        if (pip.page, pip.tab()) != before {
            info!("pipboy: {} {}", pip.page.title(), pip.page.tabs()[pip.tab()]);
        }
    }
}

/// The image's scale the flat image's crop was made for.
#[derive(Component, Clone, Copy, PartialEq)]
struct FlatCrop {
    scale: f32,
    dimensions: Vec2,
    safe: crate::touch_safe_area::SafeInsets,
    window: Option<Vec2>,
    physical: Option<(UVec2, f32)>,
    ui_scale: f32,
    menu_scale: f32,
    /// The live Pip-Boy's small image in the lower left ([`glance_flat`]), not the screen menu's.
    small: bool,
}
impl FlatCrop {
    /// `small`: the live Pip-Boy's image, `Some` of its size chosen (`glance::GlanceSize::third_person`, #6621).
    #[allow(clippy::too_many_arguments)]
    fn desired(scale: f32, zoom: f32, safe: crate::touch_safe_area::SafeInsets, window: Option<&Window>, ui_scale: f32, dismissal: touch_presentation::DismissalSpace, small: Option<f32>) -> Self {
        let logical = window.map(|w| w.resolution.size());
        let safe = dismissal.padding(safe,logical);
        let dimensions = touch_presentation::flat_dimensions(zoom, logical, safe) * small.map_or(1.0, |size| glance::third_person_scale(GLANCE_FLAT_SCALE, size));
        let small = small.is_some();
        Self { scale, dimensions, safe, window: logical,
            physical: window.map(|w| (UVec2::new(w.physical_width(), w.physical_height()), w.scale_factor())),
            ui_scale, menu_scale: crate::interface::unit_scale(), small }
    }
    fn valid(&self) -> bool {
        self.scale.is_finite() && self.scale > 0.0 && self.dimensions.is_finite() && self.dimensions.min_element() > 0.0
            && self.window.is_some_and(|size| size.is_finite() && size.min_element() > 0.0
                && self.safe.left + self.safe.right < size.x && self.safe.top + self.safe.bottom < size.y)
            && self.physical.is_some_and(|(size, density)| size.min_element() > 0 && density.is_finite() && density > 0.0)
            && self.ui_scale.is_finite() && self.ui_scale > 0.0
            && self.menu_scale.is_finite() && self.menu_scale > 0.0
            && crate::touch_safe_area::SafeInsets::from_array([self.safe.left, self.safe.top, self.safe.right, self.safe.bottom]).is_some()
    }
}

type FlatNodes<'w, 's> = Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform, Option<&'static FlatCrop>), With<FlatScreen>>;
/// Read-only presentation metadata shared by the standalone flat display and
/// pointer adapters. Crop ownership stays private to the display system.
#[derive(bevy::ecs::system::SystemParam)]
pub struct FlatPresentation<'w, 's> {
    crops: Query<'w, 's, &'static FlatCrop, With<FlatScreen>>,
    nodes: FlatNodes<'w, 's>,
    shades: Query<'w, 's, Entity, With<ScreenShade>>,
    dismissal: Option<Res<'w, touch_presentation::DismissalSpace>>,
}

/// The scale of the image for the frame in use: 1 on the device; in the screen menu as
/// many of the window's pixels as the canvas is drawn over, so the picture is not
/// magnified, at most [`MAX_SCALE`]. The image is made again at that size, and the
/// camera told, so the menus still lay out on the canvas's units.
fn image_scale(pip: Res<PipBoy>, sizing: Option<Res<touch_presentation::PipBoySize>>, screen: Option<ResMut<PipBoyScreen>>, windows: Query<&Window, With<PrimaryWindow>>, mut images: ResMut<Assets<Image>>, mut targets: Query<&mut RenderTarget>) {
    let Some(mut screen) = screen else { return };
    let want = match (pip.shown() && pip.warming.is_none() && pip.frame == Frame::Screen, windows.single()) {
        (true, Ok(w)) => (w.physical_height() as f32 * SCREEN_IMAGE_H * sizing.as_deref().map_or(1.0, touch_presentation::PipBoySize::ratio) / 960.0 / SCREEN_CROP.y).clamp(1.0, MAX_SCALE),
        _ => 1.0,
    };
    // Steps of an eighth, so a window dragged a pixel does not remake the image.
    let want = (want * 8.0).round() / 8.0;
    if want == screen.scale {
        return;
    }
    let size = Extent3d { width: (TARGET.x as f32 * want).round() as u32, height: (TARGET.y as f32 * want).round() as u32, ..default() };
    let Some(mut image) = images.get_mut(&screen.image) else { return };
    image.resize(size);
    screen.scale = want;
    if let Ok(mut t) = targets.get_mut(screen.camera) {
        *t = RenderTarget::Image(screen.target());
    }
    info!("pipboy: image scale {want}");
}

/// The live Pip-Boy's flat image's size against the screen menu's [design: about two fifths of the window's height,
/// the size of the glance's screen in first person, `player_body::GLANCE_SCALE`].
pub const GLANCE_FLAT_SCALE: f32 = 0.42;
/// Where the live Pip-Boy's flat image sits: from the window's left edge (hundredths of its width) and from its
/// foot (hundredths of its height), above the HUD's health bar [design].
pub const GLANCE_FLAT_AT: Vec2 = Vec2::new(2.0, 12.0);

/// Whether the flat image is the live Pip-Boy's small one: the glance with no arm on which to show it (third person,
/// [`keeps_view`]; the free camera), never the full Pip-Boy or the screen menu.
pub fn glance_flat(pip: &PipBoy) -> bool {
    pip.live
}

/// The live Pip-Boy's flat image's size chosen (Gameplay: Pip-Boy glance size, third person, #6621), `None`
/// for the screen menu's ([`glance_flat`]).
fn glance_flat_size(pip: &PipBoy, size: Option<&glance::GlanceSize>) -> Option<f32> {
    glance_flat(pip).then(|| size.map_or(1.0, |s| s.third_person))
}

/// Where nothing shows the model's screen, and always in the screen menu, the image is
/// drawn flat in the middle of the window over the world blacked out, under the header's
/// strip (docs/design/screen-menu.md §3); [`flat_pointer`] finds the pointer on it.
/// Standalone consumers may pair this display system and ordinary Bevy UI layout
/// with [`flat_pointer`]; the display alone owns the private crop metadata.
#[allow(clippy::too_many_arguments)]
pub fn flat_screen(
    mut commands: Commands,
    pip: Res<PipBoy>,
    sizing: Option<Res<touch_presentation::PipBoySize>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    safe: Option<Res<crate::touch_safe_area::SafeInsets>>,
    ui_scale: Option<Res<UiScale>>,
    screen: Option<Res<PipBoyScreen>>,
    flat: FlatPresentation<'_, '_>,
    glance_size: Option<Res<glance::GlanceSize>>,
) {
    let Some(screen) = screen else { return };
    // Only once the arm is all the way up: the body takes the screen a frame or more after
    // the Pip-Boy starts up (later still from third person, the first-person body not yet
    // drawn), and the flat image flashed in the middle of the window until it did (the
    // owner's playtest list 5, item 2).
    let want = pip.phase == Phase::Up && (pip.frame == Frame::Screen || !screen.on_model);
    // A change of the image's scale needs the image node's crop made again.
    let zoom = sizing.as_deref().map_or(1.0, touch_presentation::PipBoySize::ratio);
    let safe = safe.as_deref().copied().unwrap_or_default();
    let wanted = FlatCrop::desired(screen.scale, zoom, safe, windows.single().ok(), ui_scale.as_deref().map_or(1.0, |s| s.0), flat.dismissal.as_deref().copied().unwrap_or_default(), glance_flat_size(&pip, glance_size.as_deref()));
    let window = wanted.window;
    let dimensions = wanted.dimensions;
    let safe = wanted.safe;
    let padding = window.map_or(UiRect::ZERO, |s| UiRect { left: Val::Vw(100.0 * safe.left / s.x), right: Val::Vw(100.0 * safe.right / s.x), top: Val::Vh(100.0 * safe.top / s.y), bottom: Val::Vh(100.0 * safe.bottom / s.y) });
    if !want || !wanted.valid() {
        for e in &flat.shades {
            commands.entity(e).despawn();
        }
        return;
    }
    if flat.crops.iter().next() == Some(&wanted) {
        return;
    }
    for e in &flat.shades {
        commands.entity(e).despawn();
    }
    // The world blacked out; in it, the canvas's image, centred.
    let shade = Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        padding,
        ..default()
    };
    let crop = Rect::new(0.0, 0.0, SCREEN_CROP.x * screen.scale, SCREEN_CROP.y * screen.scale);
    // The live Pip-Boy with no arm to show it on (third person, the free camera): small in the lower left
    // over the world, which is not darkened, as the glance's screen sits in first person [design].
    let (shade, backdrop) = if wanted.small {
        let shade = Node { align_items: AlignItems::FlexStart, justify_content: JustifyContent::FlexEnd, padding: UiRect { left: Val::Vw(GLANCE_FLAT_AT.x), bottom: Val::Vh(GLANCE_FLAT_AT.y), ..padding }, ..shade };
        info!("pipboy glance: the screen small in the lower left ({:.0} x {:.0} of the window's height in hundredths), the world not darkened", dimensions.x, dimensions.y);
        (shade, Color::NONE)
    } else {
        (shade, Color::BLACK.with_alpha(SHADE))
    };
    commands.spawn((ScreenShade, shade, BackgroundColor(backdrop), GlobalZIndex(90), Pickable::IGNORE, Name::new("Pip-Boy screen menu"))).with_children(|s| {
        let mut image = s.spawn((FlatScreen, wanted, Node { width: Val::Vh(dimensions.x), height: Val::Vh(dimensions.y), flex_shrink: 0.0, ..default() }, ImageNode { rect: Some(crop), ..ImageNode::new(screen.image.clone()) }));
        // The live Pip-Boy's small screen has no device beside it whose page buttons the mouse could
        // click: a row of them stands over it (#6622).
        if wanted.small {
            image.with_children(|i| glance::spawn_page_buttons(i, dimensions.y));
        }
    });
}

/// Where a cursor in physical pixels lies on the canvas shown in a node of `size` around
/// `centre`, if on it.
pub fn crop_point(cursor: Vec2, centre: Vec2, size: Vec2) -> Option<Vec2> {
    let p = (cursor - (centre - size / 2.0)) / size * SCREEN_CROP;
    (p.x >= 0.0 && p.y >= 0.0 && p.x < SCREEN_CROP.x && p.y < SCREEN_CROP.y).then_some(p)
}

/// The pointer on the flat image: the test aid's point, else the window's cursor unless it
/// sleeps under the controller (`crate::pad::pointer`).
fn flat_point(aid: &PipBoyAid, windows: &Query<&Window, With<PrimaryWindow>>, sleeping: bool, computed: &ComputedNode, at: &UiGlobalTransform) -> Option<Vec2> {
    if let Some(AidTarget::Canvas(p)) = aid.target {
        return Some(p);
    }
    let cursor = windows.single().ok().filter(|_| !sleeping).and_then(|w| w.physical_cursor_position())?;
    crop_point(cursor, at.translation, computed.size())
}

type FlatPointerSizing<'w> = (Option<Res<'w, touch_presentation::PipBoySize>>, Option<Res<'w, crate::touch_safe_area::SafeInsets>>, Option<Res<'w, UiScale>>, Option<Res<'w, glance::GlanceSize>>);
type FlatPointerInput<'w,'s> = (
    Option<Res<'w,crate::pad::pointer::PadPointer>>,Option<ResMut<'w,touch_items::TouchItems>>,
    Option<ResMut<'w,data::touch_map::TouchMap>>,Query<'w,'s,Entity,With<PrimaryWindow>>,
    Query<'w,'s,Entity,With<FlatScreen>>,
    Option<Res<'w,crate::ui_pointer::TouchUiCapture>>,
);
/// The flat image's pointer for this frame's tile input ([`PointerSet`]), from the cursor now
/// and the image's place as last laid out. Nothing while the device has the pointer
/// ([`pointer_source`]). Until the image stands up the last place stays: the hand-built page
/// compares it with a row's hover, so a reopening under a resting cursor selects nothing
/// (`stats::View::drawn_at`).
pub fn flat_pointer(
    pip: Res<PipBoy>,
    screen: Option<ResMut<PipBoyScreen>>,
    flat: FlatPresentation<'_, '_>,
    windows: Query<&Window, With<PrimaryWindow>>,
    aid: Res<PipBoyAid>,
    (pad_pointer, mut touch, mut map, window_ids, flat_ids, overlay): FlatPointerInput<'_,'_>,
    (sizing, safe, ui_scale, glance_size): FlatPointerSizing<'_>,
) {
    let Some(mut screen) = screen else {if let Some(map)=map.as_deref_mut(){map.publish(None);}return};
    if pointer_source(pip.frame, screen.on_model) != PointerSource::Flat {
        return;
    }
    let Some((computed, at, crop)) = flat.nodes.iter().next().filter(|_| pip.phase == Phase::Up) else {
        if let Some(touch) = touch.as_deref_mut() { touch.cancel(); }
        if let Some(map)=map.as_deref_mut(){map.publish(None);}
        return;
    };
    let window = windows.single().ok();
    let zoom=sizing.as_deref().map_or(1.0,touch_presentation::PipBoySize::ratio);
    let safe=safe.as_deref().copied().unwrap_or_default();
    let ui=ui_scale.as_deref().map_or(1.0,|s|s.0);
    let wanted=FlatCrop::desired(screen.scale,zoom,safe,window,ui,flat.dismissal.as_deref().copied().unwrap_or_default(),glance_flat_size(&pip,glance_size.as_deref()));
    let valid=wanted.valid() && crop==Some(&wanted) && computed.size().is_finite()
        && computed.size().min_element()>0.0 && at.translation.is_finite();
    if let Some(touch) = touch.as_deref_mut() {
        if !valid {touch.cancel();}
        else {
            let scale=window.map_or(1.0,|w|w.scale_factor());
            touch.flat_geometry(computed.size(),at.translation);
            touch.project(|position|crop_point(position*scale,at.translation,computed.size()));
        }
    }
    if let Some(map)=map.as_deref_mut() {
        let projection=(|| {
            use data::touch_map::{Presentation,Projection,ProjectionStamp};
            if !valid || pip.phase!=Phase::Up || pip.page!=Page::Data || pip.tab()>data::WORLD {return None;}
            let window=window?;
            let stamp=ProjectionStamp::new(window_ids.single().ok()?,window,&screen,false,
                Presentation{safe:wanted.safe,menu:crate::interface::unit_scale(),ui,size:zoom})
                .with_flat(flat_ids.single().ok()?,computed.size(),at.translation)?;
            let (centre,size,scale)=(at.translation,computed.size(),window.scale_factor());
            Projection::new(stamp,move|point|crop_point(point*scale,centre,size))
        })();
        map.publish(projection);
    }
    let now = if overlay.as_ref().is_some_and(|o| o.pointer_suppressed()) { None }
        else { flat_point(&aid, &windows, crate::pad::pointer::asleep(pad_pointer.as_deref()), computed, at) };
    if screen.pointer != now {
        screen.pointer = now;
    }
}

/// Pass the pointer on the screen, and the mouse's buttons, to the menus' nodes (as Bevy's
/// `render_ui_to_texture` example does).
type TouchPointerContext<'w> = (
    Option<ResMut<'w,touch_items::TouchItems>>,touch_items::Admission<'w>,
    Option<ResMut<'w,touch_scroll::WheelFrame>>,touch_scroll::Routing<'w>,
    Option<Res<'w,touch_scroll::PhysicalPriority>>,
);
#[allow(clippy::too_many_arguments)]
pub(crate) fn drive_pointer(
    mut commands: Commands,
    pip: Res<PipBoy>,
    screen: Option<Res<PipBoyScreen>>,
    mut last: Local<Option<Vec2>>,
    mut spawned: Local<bool>,
    (mut window_events, switching, presentation): (
        MessageReader<WindowEvent>, Option<Res<crate::pad::SwitchingInput>>, Option<Res<PointerPresentationChanged>>,
    ),
    mut out: MessageWriter<PointerInput>,
    mut aid: ResMut<PipBoyAid>,
    mut moved: ResMut<PointerMoved>,
    (mut touch, touch_admission, mut touch_wheel, touch_routing, physical_priority): TouchPointerContext<'_>,
    mut navigation: tab_swipe::Navigation,
    (script, paused): (Option<Res<crate::script::ScriptState>>, Option<Res<crate::pause::Paused>>),
) {
    moved.set_if_neq(PointerMoved(false));
    if let Some(wheel)=touch_wheel.as_deref_mut() {wheel.clear();}
    if let Some(touch)=touch.as_deref_mut() {touch.begin_frame();}
    let Some(screen) = screen else {if let Some(touch)=touch.as_deref_mut(){touch.cancel();} navigation.cancel();return };
    if touch.as_ref().is_none_or(|t|t.contact_id().is_none()) {navigation.cancel();}
    if !*spawned {
        commands.spawn(PIPBOY_POINTER);
        *spawned = true;
    }
    let target = RenderTarget::Image(screen.target());
    let Some(target) = target.normalize(None) else { return };
    if presentation.as_ref().is_some_and(|changed| changed.0) {
        window_events.clear();
        navigation.cancel();
        aid.click = 0;
        *last = None;
        let position = Vec2::splat(-1.0);
        if let Some(touch) = touch.as_deref_mut() {
            touch.cancel();
            touch.take_cancel();
            out.write(PointerInput::new(touch_items::POINTER, Location { target: target.clone(), position }, PointerAction::Cancel));
        }
        out.write(PointerInput::new(PIPBOY_POINTER, Location { target, position }, PointerAction::Cancel));
        return;
    }
    // A message box over the Pip-Boy, or the pause menu over it (#8986), has the pointer: the
    // clicks meant for them are not the pages'.
    let paused_over = paused.is_some_and(|p| p.0);
    if paused_over || script.as_ref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.pipboy_under_message().is_some()) {
        if paused_over {
            window_events.clear();
        }
        navigation.cancel();
        if let Some(touch) = touch.as_deref_mut() {
            touch.cancel();
            if touch.take_cancel() {
                out.write(PointerInput::new(touch_items::POINTER, Location { target: target.clone(), position: Vec2::splat(-1.0) }, PointerAction::Cancel));
            }
        }
        if last.take().is_some() {
            out.write(PointerInput::new(PIPBOY_POINTER, Location { target, position: Vec2::splat(-1.0) }, PointerAction::Cancel));
        }
        return;
    }
    if let Some(touch) = touch.as_deref_mut() {
        touch.session(&pip,&screen);
        if !touch_admission.allows_contact(touch.contact_id()) || physical_priority.as_ref().is_some_and(|p|p.active) {touch.cancel();navigation.cancel();}
        // Spawning an existing PointerId twice would split press ownership.
        // The independent touch entity is installed by the mobile plugin.
        if touch.take_cancel() {
            out.write(PointerInput::new(touch_items::POINTER, Location { target: target.clone(), position: Vec2::splat(-1.0) }, PointerAction::Cancel));
        }
        if let Some((point, at)) = touch.take_projected() {
            let nav = navigation.observe(&pip,&screen,&point,touch.contact_id(),at,touch_routing.navigation_regions(&pip));
            if nav {
                touch.suppress_navigation();
                out.write(PointerInput::new(touch_items::POINTER,Location {target:target.clone(),position:at.unwrap_or(Vec2::splat(-1.0))},PointerAction::Cancel));
            } else {
            let scroll=touch.take_scroll();
            let position=scroll.map(|(anchor,_)|anchor).or(at).unwrap_or(Vec2::splat(-1.0));
            moved.set_if_neq(PointerMoved(true));
            out.write(PointerInput::new(touch_items::POINTER,Location{target:target.clone(),position},PointerAction::Move{delta:Vec2::ZERO}));
            if let Some((anchor,pixels))=scroll.filter(|_|pip.page!=Page::Data || pip.tab()>data::WORLD) {
                if let Some(wheel)=touch_wheel.as_deref_mut() {wheel.set(&pip,anchor,pixels);}
                out.write(PointerInput::new(touch_items::POINTER,Location{target:target.clone(),position:anchor},PointerAction::Scroll {
                    unit:bevy::input::mouse::MouseScrollUnit::Pixel,x:0.0,y:pixels,phase:point.phase,
                }));
            }
            let native=touch.route_native(touch_routing.native_at(&pip,touch.pointer_frame().at));
            let action=match point.phase {
                _ if native=>Some(PointerAction::Cancel),
                bevy::input::touch::TouchPhase::Started if at.is_some()=>Some(PointerAction::Press(PointerButton::Primary)),
                bevy::input::touch::TouchPhase::Moved | bevy::input::touch::TouchPhase::Ended if touch.suppress_click()=>Some(PointerAction::Cancel),
                bevy::input::touch::TouchPhase::Ended=>Some(PointerAction::Release(PointerButton::Primary)),
                bevy::input::touch::TouchPhase::Canceled=>Some(PointerAction::Cancel),_=>None,
            };
            if let Some(action)=action {out.write(PointerInput::new(touch_items::POINTER,Location{target:target.clone(),position},action));}
            }
        }
    }
    let at = screen.pointer.filter(|_| pip.open());
    // Off the screen the pointer goes to a corner no node is in.
    let position = at.unwrap_or(Vec2::new(TARGET.x as f32 - 1.0, TARGET.y as f32 - 1.0));
    if Some(position) != *last {
        moved.set_if_neq(PointerMoved(true));
        let delta = last.map_or(Vec2::ZERO, |l| position - l);
        out.write(PointerInput::new(PIPBOY_POINTER, Location { target: target.clone(), position }, PointerAction::Move { delta }));
        *last = Some(position);
    }
    for e in window_events.read() {
        let WindowEvent::MouseButtonInput(input) = e else { continue };
        if switching.as_ref().is_some_and(|s| !s.allows_mouse(input)) {
            continue;
        }
        if at.is_none() {
            continue;
        }
        let button = match input.button {
            MouseButton::Left => PointerButton::Primary,
            MouseButton::Right => PointerButton::Secondary,
            MouseButton::Middle => PointerButton::Middle,
            _ => continue,
        };
        let action = match input.state {
            ButtonState::Pressed => PointerAction::Press(button),
            ButtonState::Released => PointerAction::Release(button),
        };
        out.write(PointerInput::new(PIPBOY_POINTER, Location { target: target.clone(), position }, action));
    }
    // The test aid's click: a frame on the spot first, then a press, then a release.
    let aid_button = if aid.right { PointerButton::Secondary } else { PointerButton::Primary };
    match aid.click {
        3 => aid.click = 2,
        1 | 2 if at.is_none() => {
            warn!("test aid: pipboy click at {:?}: not on the screen", aid.target);
            aid.click = 0;
        }
        2 => {
            out.write(PointerInput::new(PIPBOY_POINTER, Location { target: target.clone(), position }, PointerAction::Press(aid_button)));
            aid.click = 1;
        }
        1 => {
            out.write(PointerInput::new(PIPBOY_POINTER, Location { target, position }, PointerAction::Release(aid_button)));
            info!("test aid: pipboy clicked the screen at ({:.0}, {:.0})", position.x, position.y);
            aid.click = 0;
        }
        _ => {}
    }
}

/// The page or tab clicked on the screen: a node with this is clickable.
#[derive(Component, Clone, Copy, Debug)]
pub struct Clickable(pub PipBoyInput);

/// Send a [`Clickable`]'s input when it is clicked.
pub fn on_click(click: On<PointerClick>, nodes: Query<&Clickable>, mut out: MessageWriter<PipBoyInput>) {
    if let Ok(c) = nodes.get(click.entity) {
        out.write(c.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warming(covered: bool, device: bool) -> Warming {
        Warming { since: std::time::Instant::now(), frames: 0, asked_at: 0, covered, device, saved_frame: Frame::Device, saved_page: None, drawn: false }
    }

    /// #8999 on main's Code Mods app input: `route_app_input` writes `KeysTaken` and reads the
    /// keys; with `PageKeys` (which reads `KeysTaken`) the system's parameters conflicted and
    /// every game start panicked (Bevy B0002). Initialising the system must not panic.
    #[test]
    fn app_input_routing_has_no_conflicting_parameters() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let _ = world.run_system_once(route_app_input);
    }

    #[test]
    fn hidden_warming_draws_without_opening_a_menu_or_advancing_the_clip() {
        let mut p = PipBoy { warming: Some(warming(true, true)), ..default() };
        assert!(p.shown() && p.on_arm());
        assert!(!p.open());
        assert_eq!(p.warm_clip(), Some(HOLD_SECONDS));
        assert!(!p.advance(9.0));
        assert_eq!((p.phase, p.clip_time, p.saved_pov), (Phase::Down, 0.0, None));
        p.warming = None;
        assert!(!p.shown() && !p.on_arm());
    }

    #[test]
    fn capture_survives_the_real_held_raise_but_not_lowering_or_startup() {
        let mut pip = PipBoy { phase: Phase::Raising, frame: Frame::Device, warming: Some(warming(false, true)), ..default() };
        assert!(!pip.open());
        assert!(pip.app_open());
        pip.warming = None;
        assert!(pip.app_open());
        pip.lower();
        assert!(!pip.app_open());
        pip.phase = Phase::Raising;
        pip.warming = Some(warming(true, true));
        assert!(!pip.app_open());
    }

    #[test]
    fn a_held_raise_can_close_and_a_screen_only_warm_has_no_arm() {
        let mut p = PipBoy::default();
        p.raise();
        p.warming = Some(warming(false, true));
        assert_eq!(p.warm_clip(), Some(0.0));
        assert!(!p.advance(9.0));
        assert_eq!(p.clip_time, 0.0);
        p.lower();
        assert_eq!(p.phase, Phase::Lowering);
        p.warming = Some(warming(true, false));
        assert!(!p.on_arm());
        assert_eq!(p.warm_clip(), None);
    }

    #[test]
    fn tab_and_b_dispatch_close_through_the_held_raise_key_path() {
        // Esc from the keyboard (or Start) pauses over the Pip-Boy instead (#8986); a
        // controller's B, which presses Esc in menus, still closes it.
        for (key, back, closes) in [(KeyCode::Tab, false, true), (KeyCode::Escape, true, true), (KeyCode::Escape, false, false)] {
            let mut app = App::new();
            app.init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<crate::menu::PromptKeys>()
                .init_resource::<ActiveMenu>()
                .init_resource::<KeysTaken>()
                .init_resource::<repair::PipRepair>()
                .init_resource::<item_mod::PipItemMod>()
                .add_message::<crate::menu::MenuInput>()
                .insert_resource(PipBoy { phase: Phase::Raising, warming: Some(warming(false, true)), ..default() })
                .insert_resource(crate::pad::MenuKeys::with_back(back))
                .add_systems(Update, close_keys.run_if(|pip: Res<PipBoy>| pip.opening()).run_if(takes_keys));
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.update();
            let messages: Vec<_> = app.world_mut().resource_mut::<Messages<crate::menu::MenuInput>>().drain().collect();
            assert_eq!(messages.len(), usize::from(closes), "{key:?} back {back}");
            if closes {
                assert_eq!(messages[0].0, crate::menu::model::Command::Close);
            }
        }
    }

    #[test]
    fn a_held_opening_reports_the_real_page_but_startup_is_silent() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(repair::PipRepair::default());
        world.insert_resource(item_mod::PipItemMod::default());
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        for page in [Page::Stats, Page::Data] {
            world.resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.open_menu(menus::INVENTORY);
            world.insert_resource(PipBoy { page, phase: Phase::Raising, warming: Some(warming(false, true)), ..default() });
            world.run_system_once(report_menu).unwrap();
            assert_eq!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu,
                Some(if page == Page::Stats { menus::STATS } else { menus::MAP }));
            world.resource_mut::<crate::script::ScriptState>().rt.as_mut().unwrap().game.close_menu();
            world.resource_mut::<PipBoy>().warming.as_mut().unwrap().covered = true;
            world.run_system_once(report_menu).unwrap();
            assert_eq!(world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap().game.menu, None);
        }
    }

    #[test]
    fn item_mod_menu_open_handler_sees_target_weapon_ref_and_live_world() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        use fnv_sim::inventory::Extra;
        use fnv_sim::FormId;

        const TEST_WEAPON: FormId = FormId(0x0000_434F);
        let mut script = crate::script::ScriptState::over_no_plugins();
        {
            let rt = script.rt.as_mut().unwrap();
            let files = fnv_ui::MemSource::default().with(
                "menus/hud.xml",
                r#"<menu name="HUDMainMenu"><class>&HUDMainMenu;</class><_OpenRef>0</_OpenRef><_OpenStr>-1</_OpenStr><_OpenMods>-1</_OpenMods><_CloseRef>0</_CloseRef></menu>"#,
            );
            fnv_game::ui_loading::load(&mut rt.game, Box::new(files), ["menus/hud.xml".to_owned()]);
            rt.game.run_query(
                &format!(
                    r#"Begin Function {{}}
                        SetWeaponRequiredStrength 3 {id:#x}
                        SetOnMenuOpenEventHandler (Begin Function {{int menu}}
                            ref rWeap
                            rWeap = GetMenuTargetRef 1061
                            SetUIFloat "HUDMainMenu/_OpenRef" (IsFormValid rWeap)
                            SetUIFloat "HUDMainMenu/_OpenStr" (rWeap.GetWeaponRequiredStrength)
                            SetUIFloat "HUDMainMenu/_OpenMods" (rWeap.GetWeaponRefModFlags)
                        End) 1 1061
                        SetOnMenuCloseEventHandler (Begin Function {{int menu}}
                            ref rWeap
                            rWeap = GetMenuTargetRef 1061
                            SetUIFloat "HUDMainMenu/_CloseRef" (IsFormValid rWeap)
                        End) 1 1061
                    End"#,
                    id = TEST_WEAPON.0
                ),
                RunCtx::default(),
            ).unwrap();
            rt.game.open_menu(menus::INVENTORY);
        }

        let mut weapon = crate::sim::test_world::item_base(TEST_WEAPON.0);
        if let fnv_sim::forms::BaseData::Item(item) = &mut weapon.data {
            item.kind = fnv_sim::forms::ItemKind::Weapon;
        }
        let mut sim = crate::sim::test_world::sim(vec![weapon], vec![]);
        sim.world.add_item(FormId::PLAYER_REF, TEST_WEAPON, 1).unwrap();
        assert!(sim.world.inventory_mut(FormId::PLAYER_REF).unwrap().set_mods_one(TEST_WEAPON, Extra::default(), 5));

        let mut world = World::new();
        world.insert_resource(sim);
        world.insert_resource(script);
        world.insert_resource(repair::PipRepair::default());
        world.insert_resource(item_mod::PipItemMod(Some(item_mod::Session {
            offer: item_mod::Offer {
                item: TEST_WEAPON,
                extra: Extra { mods: 5, ..Extra::default() },
                name: "Test Sidearm +".into(),
                icon: None,
                choices: Vec::new(),
            },
            first: 0,
            selected: 0,
        })));
        world.insert_resource(PipBoy { page: Page::Items, phase: Phase::Up, ..default() });

        // Opening ItemModMenu (1061) must publish the target weapon ref and swap the live world
        // BEFORE OnMenuOpen(1061) fires, even when publish_menu_picks has not run yet.
        world.run_system_once(report_menu).unwrap();
        {
            let rt = world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap();
            assert_eq!(rt.game.menu, Some(menus::ITEM_MOD));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_OpenRef"), Some(1.0));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_OpenStr"), Some(3.0));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_OpenMods"), Some(5.0));
        }
        // Verify with_world restored SimState::world cleanly after the handler ran.
        assert_eq!(world.resource_mut::<crate::sim::SimState>().world.item_count(FormId::PLAYER_REF, TEST_WEAPON), Ok(1));

        // Closing ItemModMenu must let OnMenuClose(1061) still read GetMenuTargetRef 1061,
        // then clear the closed menu's picks afterwards.
        world.resource_mut::<item_mod::PipItemMod>().0 = None;
        world.run_system_once(report_menu).unwrap();
        {
            let mut state = world.resource_mut::<crate::script::ScriptState>();
            let rt = state.rt.as_mut().unwrap();
            assert_eq!(rt.game.menu, Some(menus::INVENTORY));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_CloseRef"), Some(1.0));
            assert_eq!(
                rt.game.run_query("Begin Function {}\nSetFunctionValue (GetMenuTargetRef 1061)\nEnd", RunCtx::default()).unwrap(),
                XVal::Ref(0)
            );
        }
    }

    #[test]
    fn repair_menu_open_and_close_handlers_see_target_and_selected_part_refs() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;
        use fnv_sim::inventory::Extra;
        use fnv_sim::FormId;

        const TARGET_ITEM: FormId = FormId(0x0000_5101);
        const PART_ITEM: FormId = FormId(0x0000_5102);
        let mut script = crate::script::ScriptState::over_no_plugins();
        {
            let rt = script.rt.as_mut().unwrap();
            let files = fnv_ui::MemSource::default().with(
                "menus/hud.xml",
                r#"<menu name="HUDMainMenu"><class>&HUDMainMenu;</class><_OpenTarget>0</_OpenTarget><_OpenSelected>0</_OpenSelected><_CloseTarget>0</_CloseTarget></menu>"#,
            );
            fnv_game::ui_loading::load(&mut rt.game, Box::new(files), ["menus/hud.xml".to_owned()]);
            rt.game.run_query(
                r#"Begin Function {}
                    SetOnMenuOpenEventHandler (Begin Function {int menu}
                        ref rTarget
                        ref rSelected
                        rTarget = GetMenuTargetRef 1035
                        rSelected = GetSelectedItemRef
                        SetUIFloat "HUDMainMenu/_OpenTarget" (IsFormValid rTarget)
                        SetUIFloat "HUDMainMenu/_OpenSelected" (IsFormValid rSelected)
                    End) 1 1035
                    SetOnMenuCloseEventHandler (Begin Function {int menu}
                        ref rTarget
                        rTarget = GetMenuTargetRef 1035
                        SetUIFloat "HUDMainMenu/_CloseTarget" (IsFormValid rTarget)
                    End) 1 1035
                End"#,
                RunCtx::default(),
            ).unwrap();
            rt.game.open_menu(menus::INVENTORY);
        }

        let target_base = crate::sim::test_world::item_base(TARGET_ITEM.0);
        let part_base = crate::sim::test_world::item_base(PART_ITEM.0);
        let mut sim = crate::sim::test_world::sim(vec![target_base, part_base], vec![]);
        sim.world.add_item(FormId::PLAYER_REF, TARGET_ITEM, 1).unwrap();
        sim.world.add_item(FormId::PLAYER_REF, PART_ITEM, 1).unwrap();

        let mut world = World::new();
        world.insert_resource(sim);
        world.insert_resource(script);
        world.insert_resource(item_mod::PipItemMod::default());
        world.insert_resource(repair::PipRepair(Some(repair::Session {
            offer: repair::Offer {
                item: TARGET_ITEM,
                extra: Extra::default(),
                name: "Test Gear".into(),
                gear: fnv_game::repair::Gear::Weapon,
                condition: 0.5,
                icon: None,
                parts: vec![repair::Part {
                    item: PART_ITEM,
                    extra: Extra::default(),
                    name: "Test Spare".into(),
                    condition: 0.6,
                    kit: false,
                }],
            },
            skill: 50.0,
            settings: fnv_game::repair::MergeSettings::default(),
            first: 0,
            selected: 1,
            preview: false,
        })));
        world.insert_resource(PipBoy { page: Page::Items, phase: Phase::Up, ..default() });

        world.run_system_once(report_menu).unwrap();
        {
            let rt = world.resource::<crate::script::ScriptState>().rt.as_ref().unwrap();
            assert_eq!(rt.game.menu, Some(menus::REPAIR));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_OpenTarget"), Some(1.0));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_OpenSelected"), Some(1.0));
        }
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, TARGET_ITEM), Ok(1));
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, PART_ITEM), Ok(1));
        }

        world.resource_mut::<repair::PipRepair>().0 = None;
        world.run_system_once(report_menu).unwrap();
        {
            let mut state = world.resource_mut::<crate::script::ScriptState>();
            let rt = state.rt.as_mut().unwrap();
            assert_eq!(rt.game.menu, Some(menus::INVENTORY));
            assert_eq!(rt.game.ui_tree.get_float("HUDMainMenu/_CloseTarget"), Some(1.0));
            assert_eq!(
                rt.game.run_query("Begin Function {}\nSetFunctionValue (GetMenuTargetRef 1035)\nEnd", RunCtx::default()).unwrap(),
                XVal::Ref(0)
            );
        }
    }

    #[test]
    fn the_screen_camera_stops_after_a_hidden_warm() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let camera = world.spawn(Camera { is_active: false, ..default() }).id();
        world.insert_resource(PipBoyScreen { camera, image: Handle::default(), on_model: false, pointer: None, scale: 1.0 });
        world.insert_resource(device_screen::ScreenFx::default());
        world.insert_resource(glance::Glance::default());
        world.insert_resource(PipBoy { warming: Some(warming(true, true)), ..default() });
        world.run_system_once(camera_on).unwrap();
        assert!(world.get::<Camera>(camera).unwrap().is_active);
        world.resource_mut::<PipBoy>().warming = None;
        world.run_system_once(camera_on).unwrap();
        assert!(!world.get::<Camera>(camera).unwrap().is_active);
    }

    /// #2310: the screen's pointer counts as moved on the frame its place changes only.
    #[test]
    fn the_pointer_moved_only_on_the_frame_its_place_changed() {
        let mut app = App::new();
        app.add_message::<PointerInput>().add_message::<WindowEvent>().init_resource::<bevy::picking::pointer::PointerMap>();
        app.insert_resource(PipBoy::default()).init_resource::<PipBoyAid>().init_resource::<PointerMoved>();
        let camera = app.world_mut().spawn_empty().id();
        app.insert_resource(PipBoyScreen { image: Handle::default(), camera, on_model: false, pointer: None, scale: 1.0 });
        app.add_systems(Update, drive_pointer);
        app.update();
        assert_eq!(*app.world().resource::<PointerMoved>(), PointerMoved(true), "the first place");
        app.update();
        assert_eq!(*app.world().resource::<PointerMoved>(), PointerMoved(false), "at rest");
        assert!(!hover_takes(Some(&PointerMoved(false))));
        assert!(hover_takes(Some(&PointerMoved(true))));
        assert!(hover_takes(None), "tools without the resource keep the hover");
    }

    #[test]
    fn one_system_finds_the_pointer_whatever_the_frame_and_the_model_say() {
        assert_eq!(pointer_source(Frame::Device, true), PointerSource::Device);
        assert_eq!(pointer_source(Frame::Device, false), PointerSource::Flat, "nothing shows the model's screen");
        assert_eq!(pointer_source(Frame::Screen, true), PointerSource::Flat, "the frame changed, the body has not let go yet");
        assert_eq!(pointer_source(Frame::Screen, false), PointerSource::Flat);
    }

    #[test]
    fn the_flat_pointer_keeps_its_last_place_while_the_image_is_not_up() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(PipBoy::default());
        world.insert_resource(PipBoyAid::default());
        let camera = world.spawn_empty().id();
        let last = Some(Vec2::new(200.0, 240.0));
        world.insert_resource(PipBoyScreen { image: Handle::default(), camera, on_model: false, pointer: last, scale: 1.0 });
        assert_ne!(world.resource::<PipBoy>().phase, Phase::Up);
        world.run_system_once(flat_pointer).unwrap();
        assert_eq!(world.resource::<PipBoyScreen>().pointer, last, "down, with no image");
    }

    #[test]
    fn a_cursor_is_found_on_the_flat_image_by_its_crop() {
        // An image twice the crop's size, its middle at 1000, 800.
        let size = SCREEN_CROP * 2.0;
        let centre = Vec2::new(1000.0, 800.0);
        assert_eq!(crop_point(centre, centre, size), Some(SCREEN_CROP / 2.0));
        assert_eq!(crop_point(centre - size / 2.0, centre, size), Some(Vec2::ZERO));
        assert_eq!(crop_point(centre - size / 2.0 - Vec2::X, centre, size), None);
        assert_eq!(crop_point(centre + size / 2.0, centre, size), None);
    }

    #[test]
    fn each_page_has_its_menu_code() {
        assert_eq!(Page::ALL.map(|p| menu_code(p, false, false)), [1003, 1002, 1023]);
        assert!(Page::ALL.iter().all(|&p| menu_code(p, true, false) == 1035));
        assert!(Page::ALL.iter().all(|&p| menu_code(p, false, true) == 1061));
        assert!(Page::ALL.iter().all(|&p| menus::answers(menus::PIPBOY, menu_code(p, false, false))));
        assert!(menus::answers(menus::PIPBOY, menus::ITEM_MOD));
    }

    #[test]
    fn the_clip_holds_at_hit_while_up() {
        let mut p = PipBoy::default();
        p.raise();
        assert_eq!(p.phase, Phase::Raising);
        assert!(!p.advance(0.2));
        assert!(p.advance(0.2));
        assert_eq!((p.phase, p.clip_time), (Phase::Up, HOLD_SECONDS));
        // Held there.
        assert!(!p.advance(5.0));
        assert_eq!(p.clip_time, HOLD_SECONDS);
        // Down: on from Hit to the end.
        p.lower();
        assert!(!p.advance(0.1));
        assert!((p.clip_time - (HOLD_SECONDS + 0.1)).abs() < 1e-6);
        // Put back up on the way down: up from as far down as it got.
        p.raise();
        assert_eq!(p.phase, Phase::Raising);
        assert!((p.clip_time - (HOLD_SECONDS - 0.1)).abs() < 1e-6);
        assert!(p.advance(0.1));
        p.lower();
        assert!(p.advance(1.0));
        assert_eq!((p.phase, p.clip_time), (Phase::Down, 0.0));
    }

    #[test]
    fn custom_pipboy_clip_timing_scales_raise_and_lower_speed() {
        // Default timing matches vanilla 0.3333 s raise / 0.4000 s lower.
        let vanilla = PipBoyTiming::default();
        assert!((vanilla.raise_rate() - 1.0).abs() < 1e-6);
        assert!((vanilla.lower_rate() - 1.0).abs() < 1e-6);

        // 3x faster custom clip: stop = 0.244444 s, Hit = 0.111111 s.
        let fast = PipBoyTiming::from_clip(0.0, CLIP_SECONDS / 3.0, Some(HOLD_SECONDS / 3.0));
        assert!((fast.raise_rate() - 3.0).abs() < 1e-4);
        assert!((fast.lower_rate() - 3.0).abs() < 1e-4);

        let mut p = PipBoy { timing: fast, ..Default::default() };
        p.raise();
        assert!(!p.advance(0.05));
        assert_eq!(p.phase, Phase::Raising);
        // Finishes raise in ~0.111 s (well under vanilla 0.333 s).
        assert!(p.advance(0.07));
        assert_eq!((p.phase, p.clip_time), (Phase::Up, HOLD_SECONDS));

        p.lower();
        assert!(!p.advance(0.06));
        assert_eq!(p.phase, Phase::Lowering);
        // Finishes lower in ~0.133 s (well under vanilla 0.400 s).
        assert!(p.advance(0.08));
        assert_eq!((p.phase, p.clip_time), (Phase::Down, 0.0));
    }

    #[test]
    fn malformed_and_tiny_pipboy_clip_timings_are_clamped_safely() {
        // Zero / reversed / non-finite spans fall back to vanilla defaults without NaN or div-by-zero.
        assert_eq!(PipBoyTiming::from_clip(0.0, 0.0, None), PipBoyTiming::default());
        assert_eq!(PipBoyTiming::from_clip(1.0, 0.5, Some(0.2)), PipBoyTiming::default());
        assert_eq!(PipBoyTiming::from_clip(0.0, f32::NAN, None), PipBoyTiming::default());

        // Very tiny positive clips clamp to MIN_PHASE_SECONDS and stay finite.
        let tiny = PipBoyTiming::from_clip(0.0, 0.002, Some(0.001));
        assert_eq!(tiny.raise_seconds, MIN_PHASE_SECONDS);
        assert_eq!(tiny.lower_seconds, MIN_PHASE_SECONDS);
        assert!(tiny.raise_rate().is_finite() && tiny.lower_rate().is_finite());

        // Missing or out-of-range Hit falls back to the vanilla split ratio of the clip.
        let no_hit = PipBoyTiming::from_clip(0.0, CLIP_SECONDS / 2.0, None);
        assert!((no_hit.raise_seconds - HOLD_SECONDS / 2.0).abs() < 1e-5);
        assert!((no_hit.lower_seconds - (CLIP_SECONDS - HOLD_SECONDS) / 2.0).abs() < 1e-5);
    }

    /// Under `--menu-pause original` the inventory stops the virtual clock: the Pip-Boy
    /// still comes up, on real time (#1330).
    #[test]
    fn the_pipboy_comes_up_while_a_menu_holds_the_picture() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .insert_resource(crate::pause::PlayClock::frozen_frame(0.2))
            .init_resource::<PlayerControl>()
            .init_resource::<PipBoy>()
            .add_systems(Update, advance);
        app.world_mut().resource_mut::<PipBoy>().raise();
        // The virtual clock gives no time (its delta is 0); the menus' clock does.
        app.update();
        assert_eq!(app.world().resource::<PipBoy>().phase, Phase::Raising);
        app.update();
        assert_eq!(app.world().resource::<PipBoy>().phase, Phase::Up);
    }

    #[test]
    fn use_pipboy_off_always_takes_the_pipboy_and_glove_off() {
        use fnv_sim::FormId;
        let (pip, glove, pimp, shirt) = (FormId(PIPBOY), FormId(PIPBOY_GLOVE), FormId(0x0001_0001), FormId(0x0002_0002));
        let in_slot = |id: FormId| id == pip || id == pimp;
        // Off: whatever is worn in the slot and the glove come off, changed or not (a
        // loaded save, a script's equip); other clothes stay.
        for changed in [true, false] {
            assert_eq!(use_changes(false, changed, &[pimp, glove, shirt], &[], in_slot), vec![(pimp, false), (glove, false)]);
            assert!(use_changes(false, changed, &[shirt], &[pip, glove], in_slot).is_empty());
        }
    }

    #[test]
    fn use_pipboy_on_puts_them_on_once_and_the_glove_only_with_a_pipboy() {
        use fnv_sim::FormId;
        let (pip, glove, pimp) = (FormId(PIPBOY), FormId(PIPBOY_GLOVE), FormId(0x0001_0001));
        let in_slot = |id: FormId| id == pip || id == pimp;
        // Turned on: the Pip-Boy 3000 before another carried Pip-Boy, then the glove.
        assert_eq!(use_changes(true, true, &[], &[pimp, glove, pip], in_slot), vec![(pip, true), (glove, true)]);
        // A Pip-Boy already worn: only the glove.
        assert_eq!(use_changes(true, true, &[pimp], &[pimp, glove], in_slot), vec![(glove, true)]);
        // No Pip-Boy carried: not the glove alone either.
        assert!(use_changes(true, true, &[], &[glove], in_slot).is_empty());
        // On and unchanged: the player may take them off by hand.
        assert!(use_changes(true, false, &[], &[pip, glove], in_slot).is_empty());
    }

    #[test]
    fn the_screen_menu_is_used_without_a_pipboy() {
        assert_eq!(frame_for(false, true), Frame::Device);
        assert_eq!(frame_for(true, true), Frame::Screen);
        assert_eq!(frame_for(false, false), Frame::Screen);
        assert_eq!(frame_for(true, false), Frame::Screen);
    }

    #[test]
    fn the_screen_menu_opens_and_shuts_at_once() {
        let mut p = PipBoy { frame: Frame::Screen, ..default() };
        p.raise();
        assert_eq!(p.phase, Phase::Up);
        assert!(p.open() && p.shown() && !p.on_arm());
        p.apply(PipBoyInput::Page(Page::Data));
        p.apply(PipBoyInput::Tab(2));
        p.lower();
        assert_eq!((p.phase, p.clip_time), (Phase::Down, 0.0));
        assert!(!p.shown());
        // The page and its tab are kept for the next time, in either frame.
        p.frame = Frame::Device;
        p.raise();
        assert_eq!(p.phase, Phase::Raising);
        assert!(p.on_arm());
        assert_eq!((p.page, p.tab()), (Page::Data, 2));
    }

    #[test]
    fn each_page_keeps_its_tab() {
        let mut p = PipBoy::default();
        p.apply(PipBoyInput::Tab(2));
        p.apply(PipBoyInput::Page(Page::Stats));
        assert_eq!(p.tab(), 0);
        p.apply(PipBoyInput::StepTab(-1));
        assert_eq!(p.tab(), 4);
        p.apply(PipBoyInput::Page(Page::Items));
        assert_eq!(p.tab(), 2);
        p.apply(PipBoyInput::StepTab(3));
        assert_eq!(p.tab(), 0);
    }

    #[test]
    fn overlay_capture_cancels_real_preupdate_touch_pointer_before_press_and_keeps_physical_route(){
        use bevy::input::{touch::{TouchInput,TouchPhase},mouse::MouseButtonInput};
        let mut app=App::new();app.init_resource::<bevy::picking::pointer::PointerMap>()
            .add_message::<PointerInput>().add_message::<WindowEvent>()
            .init_resource::<PipBoyAid>().init_resource::<PointerMoved>()
            .init_resource::<ButtonInput<KeyCode>>().init_resource::<touch_items::TouchItems>()
            .insert_resource(touch_items::OverlayCapture(true))
            .insert_resource(PipBoy{phase:Phase::Up,..default()})
            .add_systems(PreUpdate,drive_pointer.in_set(TouchPointerSet));
        let camera=app.world_mut().spawn_empty().id();
        app.insert_resource(PipBoyScreen{image:Handle::default(),camera,on_model:false,pointer:Some(Vec2::splat(100.)),scale:1.0});
        {let mut touch=app.world_mut().resource_mut::<touch_items::TouchItems>();
            touch.event(&TouchInput {window:Entity::PLACEHOLDER,id:8,phase:TouchPhase::Started,position:Vec2::splat(100.),force:None},0);
            touch.project(Some);
        }
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.world_mut().write_message(WindowEvent::MouseButtonInput(MouseButtonInput{window:Entity::PLACEHOLDER,button:MouseButton::Right,state:ButtonState::Pressed}));
        app.update();
        let events:Vec<_>=app.world_mut().resource_mut::<Messages<PointerInput>>().drain().collect();
        assert!(events.iter().any(|p|p.pointer_id==touch_items::POINTER && matches!(p.action,PointerAction::Cancel)));
        assert!(!events.iter().any(|p|p.pointer_id==touch_items::POINTER && matches!(p.action,PointerAction::Press(_)|PointerAction::Release(_))));
        assert!(events.iter().any(|p|p.pointer_id==PIPBOY_POINTER && matches!(p.action,PointerAction::Press(PointerButton::Secondary))));
        assert!(app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyCode::KeyW));
        assert!(!app.world().resource::<touch_items::TouchItems>().busy());
    }

    #[test]
    fn flat_screen_rebuilds_crop_in_same_frame_after_window_resize() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .insert_resource(PipBoy { phase: Phase::Up, frame: Frame::Screen, ..default() })
            .add_systems(Startup, setup_screen)
            .add_systems(Update, (image_scale, flat_screen).chain());
        let window = app
            .world_mut()
            .spawn((
                Window {
                    resolution: bevy::window::WindowResolution::new(1360, 768),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.update();

        let screen_scale = app.world().resource::<PipBoyScreen>().scale;
        assert_eq!(screen_scale, 1.0);
        {
            let mut q = app.world_mut().query_filtered::<(&FlatCrop, &ImageNode), With<FlatScreen>>();
            let (crop, img) = q.single(app.world()).expect("initial FlatScreen spawned");
            assert_eq!(crop.scale, 1.0);
            assert_eq!(img.rect, Some(Rect::new(0.0, 0.0, SCREEN_CROP.x, SCREEN_CROP.y)));
        }

        // Resize from 1360x768 windowed to 3440x1369: image_scale updates to 1.625 and
        // flat_screen must replace the stale FlatScreen in the same frame without dropping out.
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set(3440.0, 1369.0);
        app.update();

        let screen = app.world().resource::<PipBoyScreen>();
        assert_eq!(screen.scale, 1.625);
        let expected_extent = Extent3d {
            width: (TARGET.x as f32 * 1.625).round() as u32,
            height: (TARGET.y as f32 * 1.625).round() as u32,
            depth_or_array_layers: 1,
        };
        assert_eq!(
            app.world().resource::<Assets<Image>>().get(&screen.image).unwrap().texture_descriptor.size,
            expected_extent
        );
        {
            let mut q = app.world_mut().query_filtered::<(&FlatCrop, &ImageNode), With<FlatScreen>>();
            let (crop, img) = q.single(app.world()).expect("FlatScreen rebuilt in same frame on resize");
            assert_eq!(crop.scale, 1.625);
            assert_eq!(
                img.rect,
                Some(Rect::new(0.0, 0.0, SCREEN_CROP.x * 1.625, SCREEN_CROP.y * 1.625))
            );
        }
        {
            let mut shades = app.world_mut().query_filtered::<Entity, With<ScreenShade>>();
            assert_eq!(shades.iter(app.world()).count(), 1, "stale ScreenShade despawned cleanly");
        }
    }

}
