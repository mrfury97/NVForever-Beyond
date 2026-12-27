//! The developer console (docs/design/console.md): the key left of 1 (`` ` ``, `~`;
//! [`KeyCode::Backquote`], the key's place whatever the keyboard layout prints on it)
//! opens a command line over the world, as the original's console does [hypothesis:
//! from playing it; nothing of its look is copied]. It is a `PlayState::Menu`: the world
//! and the game clock stand still, the cursor is free (`crate::menu`).
//!
//! - **A line is a script function call** as script source spells it:
//!   `[reference.]Function argument …` (`player.additem 0000000F 100`, `GetAV Health`,
//!   `SunnyRef.MoveTo player`). The function is looked up in the function table by name or
//!   alias; each argument is read by the parameter's encoding (an actor value or another
//!   enumeration by name or number, an axis, a string, else a number or a form: an Editor
//!   ID, a FormID with or without `0x`, `player`). Without `reference.` the call runs on
//!   the selected reference. The call goes through `Game::call_function` inside the
//!   script frame (`crate::script`), so what it changes reaches the world as a script's
//!   changes do; its return value is printed (`>> 100.00`).
//! - **Console commands of its own**: `help [text]` (every record and function whose name
//!   or Editor ID contains the text, not case sensitive; `"two words"` is one phrase), `prid <reference>` (select it), `coc <cell>` (travel to the cell's
//!   COC spot, `crate::player::safe::cell_spot`), `tgm` (god mode, `crate::combat`),
//!   `cls` / `clear` (empty the scrollback), `advlevel` / `AdvancePCLevel` (the player's
//!   level up by one and the level-up menu open, `crate::levelup`; the catalogue gives
//!   it no console number), `poker [casino]` (NVForever's poker table, `crate::poker`),
//!   `tcg [radius]` / ToggleCollisionGeometry (the collision shapes drawn in the world,
//!   `crate::collision_view`; not in the catalogue).
//! - **Console-only functions** (no opcode: `sq`, `sqt`, `movetoqt`, `sqs`, `sqv`, `sv`,
//!   `caqs`, `inv`, `getavinfo`, `setgs`, `cam`, `qqq` …) run from
//!   `fnv_game::functions::console`; what they ask of the engine (travel, quit, saving)
//!   comes back as [`ConsoleRequest`]s. `set <var> to <value>` sets a variable or global.
//! - **The world and render toggles** (`tcl`, `tai`, `tdetect`, `tgm`, `tscr`, `tg`, `ts`,
//!   `tws`, `tt`, `ToggleLODLand`, `ToggleNavmesh`) are functions of the table
//!   (`fnv_game::functions::toggles`): the game switches its own and asks the engine for
//!   the rest, which [`replies`] switches (collision: `crate::player::NoClip`; god mode)
//!   or hands to the renderer ([`RenderToggles`]); each prints its new state.
//! - **Click a thing in the world** while it is open: the reference under the pointer
//!   (the collision ray, else the render bounds, as the crosshair picks) is selected and
//!   its details printed and kept over the scrollback, and a box drawn around it: FormID,
//!   Editor ID, base form, cell, position, enabled, script, health of an actor. The
//!   mouse wheel then steps the selection along that click's ray: up to the next
//!   reference further away (behind walls too), down to the next nearer, round to the
//!   other end past either end ([`along_ray`]). Clicking the selected reference again
//!   unselects it.
//! - Keys: Enter runs the line, Up/Down recall earlier lines, Page Up/Down scroll, `` ` ``
//!   or Esc close it.
//! - `editor` closes the console and switches editor mode on or off (`crate::editor`).
//! - **Several statements on a line** (2026-10-19) [design; docs/design/console.md]: `;`
//!   outside quotes ends a statement, so `player.additem f 100; tgm; coc Goodsprings` runs
//!   three, in order, each echoed and answered as a line of its own ([`statements`]); the
//!   whole line is one entry of the history. `close` among them closes the console and
//!   drops the rest.
//!
//! Log: `console: > <line>` and `console: <reply line>` for each line. Test aid
//! `NVF_PLAY_TEST_CONSOLE=<seconds>:<line>[;<seconds>:<line>…]` opens the console and runs
//! the line at that time (a `;` not followed by `<seconds>:` stays in the line, so a line
//! can hold several statements; one line a frame, and none while the script frame has not
//! yet answered the last, so a line never runs ahead of the one before it, #3274) (on the world aids' clock, `crate::pause::WorldAidClock`: with
//! `NVF_PLAY_AIDS_FROM_SCRIPTS=1` the lines wait for the scripts to run); the line `click <x> <y>` clicks at that
//! fraction of the window (0..1 from the top left), `wheel <steps>` turns the wheel (up
//! positive), `close` closes the console.

use crate::activate::pick::{self, RayHit};
use crate::phys::PhysState;
use crate::script::{Runtime, ScriptState};
use crate::sim::SimState;
use crate::{space, PlayData, PlaySet, PlayState, PlayWorld, PlayerCamera, Travel};
use bevy::input::keyboard::{Key, KeyboardFocusLost, KeyboardInput};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::text::{TextBackgroundColor, TextLayoutInfo};
use bevy::ui::{ComputedNode, UiGlobalTransform};
use crate::ui_pointer::PointerState;
use bevy::window::{PrimaryWindow, WindowEvent, WindowFocused};
use fnv_game::functions::console::{ConsoleCtx, ConsoleRequest};
use fnv_phys::{layers, Filter, Owner};
use fnv_script::vm::Value;
use fnv_sim::FormId;
use std::collections::VecDeque;

/// Lines kept in the scrollback.
const SCROLLBACK: usize = 2000;
/// Default visible lines at startup (~18 lines) [design].
const DEFAULT_SHOWN: usize = 18;
/// Logical pixel height of one scrollback line (14px font + leading) [design].
const SCROLL_LINE_PX: f32 = 17.5;
/// Vertical chrome inside `ConsoleRoot` outside the scrollback text (resize handle,
/// selected header, input row, padding, gaps) [design].
const PANEL_CHROME_PX: f32 = 76.0;
/// Default console panel height in logical pixels (fits `DEFAULT_SHOWN` lines) [design].
const DEFAULT_PANEL_HEIGHT_PX: f32 = PANEL_CHROME_PX + DEFAULT_SHOWN as f32 * SCROLL_LINE_PX;
/// Minimum console panel height in logical pixels [design].
const PANEL_MIN_PX: f32 = 120.0;
/// Maximum console panel height as a fraction of window height [design].
const PANEL_MAX_FRAC: f32 = 0.85;
/// Top-edge resize handle thickness in logical pixels [design].
const RESIZE_HANDLE_PX: f32 = 6.0;
/// Scrollback lines moved per mouse-wheel notch when hovering the console panel [design].
const WHEEL_SCROLL_LINES: usize = 3;
/// How far a click picks, game units [design: about a large interior or a town block].
const CLICK_REACH: f32 = 20_000.0;
/// Pixels of a touchpad scroll that make one wheel step [design].
const WHEEL_PX: f32 = 40.0;
/// Most functions `help` lists.
const HELP_FUNCTIONS: usize = 25;
/// Most records `help` lists; the rest are counted.
const HELP_RECORDS: usize = 200;

const TAB_MODIFIERS: [KeyCode; 8] = {
    use KeyCode::*;
    [ControlLeft, ControlRight, AltLeft, AltRight, SuperLeft, SuperRight, ShiftLeft, ShiftRight]
};

type ModifierState = [bool; TAB_MODIFIERS.len()];

#[derive(Resource)]
pub(crate) struct ReadFocusModifiers(fn() -> ModifierState);

impl Default for ReadFocusModifiers {
    fn default() -> Self {
        Self(focus_modifiers)
    }
}

#[cfg(windows)]
fn focus_modifiers() -> ModifierState {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
        VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
    };

    TAB_MODIFIERS.map(|code| {
        let vk = match code {
            KeyCode::ControlLeft => VK_LCONTROL,
            KeyCode::ControlRight => VK_RCONTROL,
            KeyCode::AltLeft => VK_LMENU,
            KeyCode::AltRight => VK_RMENU,
            KeyCode::SuperLeft => VK_LWIN,
            KeyCode::SuperRight => VK_RWIN,
            KeyCode::ShiftLeft => VK_LSHIFT,
            KeyCode::ShiftRight => VK_RSHIFT,
            _ => unreachable!("Tab modifier"),
        };
        // SAFETY: GetAsyncKeyState takes a virtual key by value. Its sign bit
        // reports whether that key is physically down, including across focus changes.
        (unsafe { GetAsyncKeyState(i32::from(vk)) }) < 0
    })
}

#[cfg(not(windows))]
fn focus_modifiers() -> ModifierState {
    ModifierState::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandOrigin {
    Typed,
    Batch,
    Programmatic,
}

impl CommandOrigin {
    fn submitted(self) -> bool {
        matches!(self, Self::Typed | Self::Batch)
    }
}

/// A line for the script frame to run (`crate::script::run_scripts`).
#[derive(Debug, Clone)]
pub struct ConsoleCall {
    pub line: String,
    /// The selected reference: what the call runs on without `reference.`.
    pub selected: Option<u32>,
    /// The Pip-Boy's active quest (`sqt`, `movetoqt`).
    pub active_quest: Option<u32>,
    origin: CommandOrigin,
    /// When true (`REPL>` mode), prefer compiled OBScript/NVSE evaluation over vanilla
    /// word-splitting dispatch while still honoring `eval` and console-only print commands [design].
    pub repl_mode: bool,
}

impl ConsoleCall {
    pub(crate) fn programmatic(line: String, selected: Option<u32>) -> Self {
        Self { line, selected, active_quest: None, origin: CommandOrigin::Programmatic, repl_mode: false }
    }
}

/// What the script frame answers to a [`ConsoleCall`].
#[derive(Debug, Clone, Default)]
pub struct ConsoleReply {
    pub lines: Vec<String>,
    /// `prid`: the reference to select.
    pub select: Option<u32>,
    /// What console-only commands asked of the engine (`fnv_game::functions::console`).
    pub requests: Vec<ConsoleRequest>,
}

/// The console's systems, for systems that must see a frame's lines first (`crate::editor`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConsoleSet;

/// Click streak window (seconds) for double-click (word) and triple-click (line) selection [design].
const MULTI_CLICK_SECS: f64 = 0.4;
/// Maximum pointer travel (logical pixels) between clicks in a multi-click streak [design].
const MULTI_CLICK_PX: f32 = 6.0;
/// Selection highlight background and text color [design].
const SEL_BG: Color = Color::srgba(0.22, 0.52, 0.92, 0.72);
const SEL_FG: Color = Color::WHITE;
const INPUT_FONT_PX: f32 = 16.0;
const SCROLL_FONT_PX: f32 = 14.0;
const PROMPT_TEXT: &str = "> ";
/// Prompt and colors for toggleable OBScript REPL mode [design].
const REPL_PROMPT_TEXT: &str = "REPL> ";
const DEFAULT_PROMPT_COLOR: Color = Color::srgb(0.85, 0.95, 1.0);
const REPL_PROMPT_COLOR: Color = Color::srgb(0.45, 0.95, 1.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Clamp `idx` to a valid UTF-8 character boundary in `0..=s.len()`.
fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Previous UTF-8 character boundary strictly before `idx` (or `0` at start).
fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    s[..cur].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Next UTF-8 character boundary strictly after `idx` (or `s.len()` at end).
fn next_char_boundary(s: &str, idx: usize) -> usize {
    let cur = clamp_char_boundary(s, idx);
    let mut chars = s[cur..].chars();
    match chars.next() {
        Some(ch) => cur + ch.len_utf8(),
        None => s.len(),
    }
}

/// Start of the previous word/punctuation run before `idx` (skipping intervening whitespace).
fn prev_word_boundary(s: &str, idx: usize) -> usize {
    let mut cur = clamp_char_boundary(s, idx);
    let mut iter = s[..cur].char_indices().rev().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if char_class(ch) != CharClass::Space {
            break;
        }
        cur = iter.next().unwrap().0;
    }
    let Some(&(_, ch)) = iter.peek() else {
        return cur;
    };
    let cls = char_class(ch);
    while let Some(&(i, c)) = iter.peek() {
        if char_class(c) != cls {
            break;
        }
        cur = i;
        iter.next();
    }
    cur
}

/// End of the next word/punctuation run after `idx` (skipping leading whitespace).
fn next_word_boundary(s: &str, idx: usize) -> usize {
    let mut cur = clamp_char_boundary(s, idx);
    let mut iter = s[cur..].char_indices().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if char_class(ch) != CharClass::Space {
            break;
        }
        cur += ch.len_utf8();
        iter.next();
    }
    let Some(&(_, ch)) = iter.peek() else {
        return cur;
    };
    let cls = char_class(ch);
    for (_, c) in iter {
        if char_class(c) != cls {
            break;
        }
        cur += c.len_utf8();
    }
    cur
}

/// Byte range `(lo, hi)` of the word/punctuation/space run under `idx` (for double-click).
fn word_bounds_at(s: &str, idx: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let cur = clamp_char_boundary(s, idx);
    let pivot = if cur < s.len() { cur } else { prev_char_boundary(s, cur) };
    let Some(ch) = s[pivot..].chars().next() else {
        return (0, 0);
    };
    let cls = char_class(ch);
    let mut lo = pivot;
    for (i, c) in s[..pivot].char_indices().rev() {
        if char_class(c) != cls {
            break;
        }
        lo = i;
    }
    let mut hi = pivot + ch.len_utf8();
    for (rel, c) in s[hi..].char_indices() {
        if char_class(c) != cls {
            break;
        }
        hi = pivot + ch.len_utf8() + rel + c.len_utf8();
    }
    (lo, hi)
}

/// Byte index in `s` corresponding to the `col`-th Unicode scalar value (clamped to `s.len()`).
fn byte_index_for_char_col(s: &str, col: usize) -> usize {
    s.char_indices().nth(col).map_or(s.len(), |(i, _)| i)
}

/// Position inside `Console::lines` for scrollback text selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OutputPos {
    line: usize,
    col: usize,
}

/// Active selection in `Console::lines`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputSelection {
    anchor: OutputPos,
    head: OutputPos,
}

impl OutputSelection {
    fn ordered(self) -> (OutputPos, OutputPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }
}

/// Active mouse drag inside the console panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragTarget {
    Input,
    Output,
    Resize { start_y_bits: u32, start_height_bits: u32 },
    Scrollbar,
}

impl DragTarget {
    fn resize(start_y: f32, start_height: f32) -> Self {
        Self::Resize { start_y_bits: start_y.to_bits(), start_height_bits: start_height.to_bits() }
    }
}

/// Scrollbar thumb `(top_percent, height_percent)` inside its track, or `None` when all
/// scrollback lines fit on screen.
fn scrollbar_geometry(total_lines: usize, visible_lines: usize, scroll: usize) -> Option<(f32, f32)> {
    if total_lines <= visible_lines || visible_lines == 0 {
        return None;
    }
    let max_scroll = total_lines - visible_lines;
    let thumb_frac = (visible_lines as f32 / total_lines as f32).clamp(0.08, 1.0);
    let scroll_frac = 1.0 - (scroll.min(max_scroll) as f32 / max_scroll as f32);
    let top_frac = scroll_frac * (1.0 - thumb_frac);
    Some((top_frac * 100.0, thumb_frac * 100.0))
}

trait ClipboardIo {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, text: &str) -> bool;
}

struct SystemClipboard;

impl ClipboardIo for SystemClipboard {
    fn read(&mut self) -> Option<String> {
        crate::clipboard::read_text()
    }

    fn write(&mut self, text: &str) -> bool {
        crate::clipboard::write_text(text)
    }
}

/// The console's state.
#[derive(Resource, Default)]
pub struct Console {
    pub open: bool,
    /// Tab is available to the prompt only if the console already owned it when
    /// script input was published, before this frame's toggle.
    tab_owned: bool,
    /// Physical keys that sent Tab while the console was open, through focus changes.
    tab_keys: Vec<KeyCode>,
    /// Holds recovered on focus return until Bevy receives a real key edge.
    refocus_modifiers: ModifierState,
    /// Modifier state at the end of the previous frame (before this frame's events).
    prev_modifiers: ModifierState,
    /// The modifier holds at the start of this frame before any keyboard edges.
    tab_start_modifiers: ModifierState,
    /// Modifier-state resets at keyboard-event boundaries within the current frame
    /// (`Some(restored)` on focus gain, `None` on focus loss).
    tab_focus_resets: Vec<(usize, Option<ModifierState>)>,
    /// The pause menu's Console entry asked for it (the player's Replace Help With Console
    /// tweak): it opens as soon as the world is played again.
    pub open_asked: bool,
    input: String,
    /// Byte offset of the editing caret in `input` (`None` resolves to `input.len()`) [design].
    cursor: Option<usize>,
    /// Byte offset of the active selection anchor in `input` [design].
    anchor: Option<usize>,
    /// Active selection in `lines` (scrollback output) [design].
    output_sel: Option<OutputSelection>,
    /// Whether the last console click focused the scrollback area [design].
    output_focused: bool,
    /// Active drag state inside the console panel [design].
    drag: Option<DragTarget>,
    /// Multi-click tracking (single / double / triple click) [design].
    last_click_secs: f64,
    last_click_pos: Vec2,
    click_streak: u8,
    /// Dynamic console panel height in logical pixels (`0.0` uses `DEFAULT_PANEL_HEIGHT_PX`) [design].
    panel_height_px: f32,
    /// Whether the top-edge resize handle is currently hovered [design].
    resize_hovered: bool,
    /// Whether OBScript REPL mode (`REPL>` prompt; toggled via `repl` or `Ctrl+Space`) is active [design].
    pub repl_mode: bool,
    completion: Option<Completion>,
    history: Vec<String>,
    runs: VecDeque<(String, CommandOrigin)>,
    /// Statements of a line already entered that a change of state (a `SetPos` travel)
    /// closed the console with, held to run when it reopens (#8482). `close_on_exit`
    /// asks the console to open again once the world is played (`open_asked`), so the
    /// line runs to its end with no key pressed; a hand close clears them, and so does a
    /// game load or a new game ([`Console::clear_line`]) [design: the issue's "a line
    /// already entered runs to its end"].
    held: VecDeque<(String, CommandOrigin)>,
    batches: usize,
    /// The history line being shown (Up/Down), counted from the newest.
    recall: Option<usize>,
    lines: Vec<String>,
    /// Lines scrolled back from the newest.
    scroll: usize,
    pub selected: Option<u32>,
    /// The selected reference's details, for the top of the screen.
    selected_text: String,
    /// The references the last click's ray passed through, nearest first: the mouse
    /// wheel steps the selection along them ([`step_along`]).
    along: Vec<u32>,
    /// `rbat`: the statements recorded so far, while it records.
    recording: Option<Vec<String>>,
    /// `SetConsoleOuputFile`: the file every console line is added to.
    out_file: Option<std::path::PathBuf>,
    /// The player's tweaks (`crate::tweaks`): a line said again right after itself
    /// becomes `line -#n`; every line starts with the time since the game started.
    pub compress_repeats: bool,
    pub timestamps: bool,
    /// The last line printed and how many times running, for `compress_repeats`.
    repeat: Option<(String, u32)>,
    /// The player's Remember Console History tweak: the history is read once from
    /// [`HISTORY_FILE`] in NVForever's folder and written back as lines are entered [design: docs/design/tweaks.md].
    pub remember_history: bool,
    history_loaded: bool,
    /// The player's Console Output File tweak has set the file this session.
    pub auto_output_done: bool,
    /// The player's Set Home tweak: `sethome`, `home`, `back` and `delhome` work, the
    /// homes kept for this session [design: docs/design/tweaks.md].
    pub homes_on: bool,
    homes: std::collections::BTreeMap<String, Travel>,
    /// Where the last `home` or `back` left from.
    back: Option<Travel>,
    /// Programmatic console lines queued by external automation (e.g. Live Studio) without
    /// opening the interactive `~` overlay.
    programmatic_pending: VecDeque<String>,
    /// True while a programmatic console command is running or awaiting its script reply.
    programmatic_active: bool,
}

impl Console {
    /// Queue a console line for programmatic execution without opening the interactive overlay.
    pub fn queue_programmatic(&mut self, line: impl Into<String>) {
        let line = line.into();
        if !line.trim().is_empty() {
            self.programmatic_pending.push_back(line);
            self.programmatic_active = true;
        }
    }

    /// True while programmatic commands are queued or still running.
    pub fn has_programmatic(&self) -> bool {
        self.programmatic_active || !self.programmatic_pending.is_empty()
    }

    /// All printed console output lines (oldest first).
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Number of printed console output lines currently stored.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// [design, #2403 / file refs] Local-only editing/navigation fingerprint. Console
    /// text stays in the hash; no command or output is attached to a report.
    pub fn progress(&self) -> Option<impl std::fmt::Debug + '_> {
        self.open.then_some((&self.input, self.recall, self.scroll, self.selected, &self.lines))
    }

    /// A game load or a new game begins: a line still waiting to run, or held from a
    /// change of state, belongs to the game left behind and is dropped with it (#8482).
    pub(crate) fn clear_line(&mut self) {
        self.runs.clear();
        self.held.clear();
        self.open_asked = false;
    }

    fn prompt_text(&self) -> &'static str {
        if self.repl_mode {
            REPL_PROMPT_TEXT
        } else {
            PROMPT_TEXT
        }
    }

    fn toggle_repl_mode(&mut self) {
        self.set_repl_mode(!self.repl_mode);
    }

    fn set_repl_mode(&mut self, on: bool) {
        self.repl_mode = on;
        if on {
            self.print("OBScript REPL mode on (prompt: REPL>; Ctrl+Space or 'repl' to toggle, 'repl vars', 'repl reset')");
        } else {
            self.print("OBScript REPL mode off");
        }
    }

    fn cursor_pos(&self) -> usize {
        self.cursor.map_or(self.input.len(), |c| clamp_char_boundary(&self.input, c))
    }

    fn set_cursor(&mut self, pos: usize) {
        self.cursor = Some(clamp_char_boundary(&self.input, pos));
    }

    fn input_selection(&self) -> Option<(usize, usize)> {
        let a = clamp_char_boundary(&self.input, self.anchor?);
        let c = self.cursor_pos();
        (a != c).then(|| (a.min(c), a.max(c)))
    }

    fn selected_input_text(&self) -> Option<&str> {
        let (lo, hi) = self.input_selection()?;
        Some(&self.input[lo..hi])
    }

    fn delete_input_selection(&mut self) -> bool {
        let Some((lo, hi)) = self.input_selection() else {
            return false;
        };
        self.input.replace_range(lo..hi, "");
        self.cursor = Some(lo);
        self.anchor = None;
        self.recall = None;
        true
    }

    fn move_cursor(&mut self, to: usize, extend: bool) {
        let cur = self.cursor_pos();
        let target = clamp_char_boundary(&self.input, to);
        self.output_sel = None;
        self.output_focused = false;
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(cur);
            }
            self.cursor = Some(target);
            if self.anchor == self.cursor {
                self.anchor = None;
            }
        } else {
            self.anchor = None;
            self.cursor = Some(target);
        }
    }

    fn panel_height(&self) -> f32 {
        if !self.panel_height_px.is_finite() || self.panel_height_px <= 0.0 {
            DEFAULT_PANEL_HEIGHT_PX
        } else {
            self.panel_height_px
        }
    }

    fn set_panel_height(&mut self, height_px: f32, window_height_px: f32) {
        if !height_px.is_finite() {
            return;
        }
        let max_h = if window_height_px.is_finite() {
            (window_height_px * PANEL_MAX_FRAC).max(PANEL_MIN_PX)
        } else {
            DEFAULT_PANEL_HEIGHT_PX.max(PANEL_MIN_PX)
        };
        self.panel_height_px = height_px.clamp(PANEL_MIN_PX, max_h);
        self.scroll = self.scroll.min(self.max_scroll());
    }

    fn visible_lines(&self) -> usize {
        let avail = (self.panel_height() - PANEL_CHROME_PX).max(SCROLL_LINE_PX);
        ((avail / SCROLL_LINE_PX).floor() as usize).max(3)
    }

    fn max_scroll(&self) -> usize {
        self.lines.len().saturating_sub(self.visible_lines())
    }

    fn scroll_by_wheel(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let delta = steps.unsigned_abs() as usize * WHEEL_SCROLL_LINES;
        if steps > 0 {
            self.scroll = self.scroll.saturating_add(delta).min(self.max_scroll());
        } else {
            self.scroll = self.scroll.saturating_sub(delta);
        }
    }

    fn scroll_to_track_fraction(&mut self, frac: f32) {
        let max = self.max_scroll();
        if max == 0 || !frac.is_finite() {
            if max == 0 {
                self.scroll = 0;
            }
            return;
        }
        let clamped = frac.clamp(0.0, 1.0);
        self.scroll = ((1.0 - clamped) * max as f32).round() as usize;
        self.scroll = self.scroll.min(max);
    }

    fn visible_range(&self) -> std::ops::Range<usize> {
        let vis = self.visible_lines();
        let scroll = self.scroll.min(self.lines.len().saturating_sub(vis));
        let end = self.lines.len().saturating_sub(scroll);
        let start = end.saturating_sub(vis);
        start..end
    }

    fn selected_output_text(&self) -> Option<String> {
        let sel = self.output_sel?;
        if self.lines.is_empty() {
            return None;
        }
        let (mut start, mut end) = sel.ordered();
        let max_line = self.lines.len() - 1;
        if start.line > max_line {
            return None;
        }
        end.line = end.line.min(max_line);
        start.col = clamp_char_boundary(&self.lines[start.line], start.col);
        end.col = clamp_char_boundary(&self.lines[end.line], end.col);
        if start >= end {
            return None;
        }
        if start.line == end.line {
            return Some(self.lines[start.line][start.col..end.col].to_string());
        }
        let mut out = String::from(&self.lines[start.line][start.col..]);
        for line in &self.lines[start.line + 1..end.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[end.line][..end.col]);
        Some(out)
    }

    fn input_display_parts(&self) -> (&str, &str, &str, bool) {
        if let Some((lo, hi)) = self.input_selection() {
            (&self.input[..lo], &self.input[lo..hi], &self.input[hi..], false)
        } else {
            let cur = self.cursor_pos();
            (&self.input[..cur], "", &self.input[cur..], true)
        }
    }

    fn scroll_display_parts(&self) -> (String, String, String) {
        let range = self.visible_range();
        if range.is_empty() {
            return (String::new(), String::new(), String::new());
        }
        let Some(sel) = self.output_sel else {
            return (self.lines[range].join("\n"), String::new(), String::new());
        };
        let (s0, e0) = sel.ordered();
        if s0 == e0 || e0.line < range.start || s0.line >= range.end {
            return (self.lines[range].join("\n"), String::new(), String::new());
        }
        let (mut before, mut selected, mut after) = (String::new(), String::new(), String::new());
        let mut cur_bucket = 0u8; // 0 = before, 1 = selected, 2 = after
        for idx in range.clone() {
            let line = &self.lines[idx];
            if idx > range.start {
                match cur_bucket {
                    0 => before.push('\n'),
                    1 => selected.push('\n'),
                    _ => after.push('\n'),
                }
            }
            if idx < s0.line {
                before.push_str(line);
            } else if idx > e0.line {
                cur_bucket = 2;
                after.push_str(line);
            } else {
                let lo = if idx == s0.line { clamp_char_boundary(line, s0.col) } else { 0 };
                let hi = if idx == e0.line { clamp_char_boundary(line, e0.col) } else { line.len() };
                if idx == s0.line {
                    before.push_str(&line[..lo]);
                }
                selected.push_str(&line[lo..hi]);
                if idx == e0.line {
                    after.push_str(&line[hi..]);
                    cur_bucket = 2;
                } else {
                    cur_bucket = 1;
                }
            }
        }
        (before, selected, after)
    }

    fn select_input_click(&mut self, byte_offset: usize, streak: u8, shift: bool) {
        let offset = clamp_char_boundary(&self.input, byte_offset);
        self.output_sel = None;
        self.output_focused = false;
        match streak {
            2 => {
                let (lo, hi) = word_bounds_at(&self.input, offset);
                self.anchor = (lo != hi).then_some(lo);
                self.cursor = Some(hi);
                self.drag = None;
            }
            3.. => {
                self.anchor = (!self.input.is_empty()).then_some(0);
                self.cursor = Some(self.input.len());
                self.drag = None;
            }
            _ => {
                if shift {
                    if self.anchor.is_none() {
                        self.anchor = Some(self.cursor_pos());
                    }
                    self.cursor = Some(offset);
                } else {
                    self.anchor = Some(offset);
                    self.cursor = Some(offset);
                }
                self.drag = Some(DragTarget::Input);
            }
        }
    }

    fn drag_input_to(&mut self, byte_offset: usize) {
        let offset = clamp_char_boundary(&self.input, byte_offset);
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor_pos());
        }
        self.cursor = Some(offset);
    }

    fn select_output_click(&mut self, pos: OutputPos, streak: u8, shift: bool) {
        if pos.line >= self.lines.len() {
            return;
        }
        let col = clamp_char_boundary(&self.lines[pos.line], pos.col);
        let clamped = OutputPos { line: pos.line, col };
        self.anchor = None;
        self.output_focused = true;
        match streak {
            2 => {
                let (lo, hi) = word_bounds_at(&self.lines[clamped.line], clamped.col);
                self.output_sel = (lo != hi).then_some(OutputSelection {
                    anchor: OutputPos { line: clamped.line, col: lo },
                    head: OutputPos { line: clamped.line, col: hi },
                });
                self.drag = None;
            }
            3.. => {
                let len = self.lines[clamped.line].len();
                self.output_sel = (len > 0).then_some(OutputSelection {
                    anchor: OutputPos { line: clamped.line, col: 0 },
                    head: OutputPos { line: clamped.line, col: len },
                });
                self.drag = None;
            }
            _ => {
                if shift {
                    let anchor = self.output_sel.map_or(clamped, |s| s.anchor);
                    self.output_sel = Some(OutputSelection { anchor, head: clamped });
                } else {
                    self.output_sel = Some(OutputSelection { anchor: clamped, head: clamped });
                }
                self.drag = Some(DragTarget::Output);
            }
        }
    }

    fn drag_output_to(&mut self, pos: OutputPos) {
        if pos.line >= self.lines.len() {
            return;
        }
        let col = clamp_char_boundary(&self.lines[pos.line], pos.col);
        let head = OutputPos { line: pos.line, col };
        let anchor = self.output_sel.map_or(head, |s| s.anchor);
        self.output_sel = Some(OutputSelection { anchor, head });
    }

    fn end_drag(&mut self) {
        self.drag = None;
        if self.anchor == Some(self.cursor_pos()) {
            self.anchor = None;
        }
        if let Some(sel) = self.output_sel {
            if sel.anchor == sel.head {
                self.output_sel = None;
            }
        }
    }

    fn type_keys(
        &mut self,
        events: &[&KeyboardInput],
        switching: Option<&crate::pad::SwitchingInput>,
        keys: &ButtonInput<KeyCode>,
        table: Option<&fnv_script::FunctionTable>,
        submit: &mut Vec<(String, CommandOrigin)>,
    ) {
        self.type_keys_inner(events, switching, keys, table, submit, &mut SystemClipboard);
    }

    #[cfg(test)]
    fn type_keys_with_clipboard(
        &mut self,
        events: &[KeyboardInput],
        keys: &ButtonInput<KeyCode>,
        submit: &mut Vec<String>,
        clipboard: &mut dyn ClipboardIo,
    ) {
        let refs: Vec<&KeyboardInput> = events.iter().collect();
        let mut tagged = Vec::new();
        self.type_keys_inner(&refs, None, keys, None, &mut tagged, clipboard);
        submit.extend(tagged.into_iter().map(|(line, _)| line));
    }

    fn type_keys_inner(
        &mut self,
        events: &[&KeyboardInput],
        switching: Option<&crate::pad::SwitchingInput>,
        keys: &ButtonInput<KeyCode>,
        table: Option<&fnv_script::FunctionTable>,
        submit: &mut Vec<(String, CommandOrigin)>,
        clipboard: &mut dyn ClipboardIo,
    ) {
        use KeyCode::*;
        // Bevy has already applied the whole frame to ButtonInput. Recover each
        // modifier's initial state from its first edge before any focus change in
        // this frame, then replay the raw edges and focus-change resets in order
        // so restored physical modifiers apply only at/after focus return [design].
        let first_reset = self.tab_focus_resets.first().map_or(events.len(), |&(at, _)| at.min(events.len()));
        let pre_focus = &events[..first_reset];
        let mut held: ModifierState = std::array::from_fn(|index| {
            let code = TAB_MODIFIERS[index];
            pre_focus.iter().find(|event| event.key_code == code).map_or_else(
                || {
                    self.tab_start_modifiers[index]
                        || (self.tab_focus_resets.is_empty()
                            && (keys.pressed(code) || switching.is_some_and(|s| s.physical_key_pressed(code))))
                },
                |event| !event.state.is_pressed() || event.repeat,
            )
        });
        let mut reset_cursor = 0usize;
        for (event_index, event) in events.iter().enumerate() {
            while let Some(&(at, reset)) = self.tab_focus_resets.get(reset_cursor) {
                if at > event_index {
                    break;
                }
                held = match reset {
                    None => ModifierState::default(),
                    Some(restored) => {
                        let next_reset = self
                            .tab_focus_resets
                            .get(reset_cursor + 1)
                            .map_or(events.len(), |&(next_at, _)| next_at.min(events.len()));
                        let segment = &events[at.min(events.len())..next_reset];
                        std::array::from_fn(|index| {
                            let code = TAB_MODIFIERS[index];
                            segment.iter().find(|event| event.key_code == code).map_or(
                                restored[index],
                                |event| !event.state.is_pressed() || event.repeat,
                            )
                        })
                    }
                };
                reset_cursor += 1;
            }
            let pressed = event.state.is_pressed();
            if let Some(index) = TAB_MODIFIERS.iter().position(|&code| code == event.key_code) {
                held[index] = pressed;
            }
            if !pressed || switching.is_some_and(|s| !s.allows(event)) || event.key_code == Backquote {
                continue;
            }
            let [ctrl_l, ctrl_r, alt_l, alt_r, super_l, super_r, shift_l, shift_r] = held;
            let ctrl = ctrl_l || ctrl_r;
            let shift = shift_l || shift_r;
            let alt_or_super = alt_l || alt_r || super_l || super_r;
            // Windows AltGr reports ControlLeft + AltRight alongside printable text (e.g. `[`, `]`, `{`, `}`).
            let alt_gr = ctrl_l && alt_r && !ctrl_r && !alt_l && !super_l && !super_r;

            if event.key_code == Tab || event.logical_key == Key::Tab {
                if self.tab_owned && !event.repeat && !(ctrl || alt_or_super) {
                    if let Some(table) = table {
                        self.complete(table, shift);
                    }
                }
                continue;
            }

            if ctrl && !alt_or_super {
                match event.key_code {
                    KeyA => {
                        if !self.input.is_empty() || !self.output_focused {
                            self.output_sel = None;
                            self.output_focused = false;
                            self.anchor = (!self.input.is_empty()).then_some(0);
                            self.cursor = Some(self.input.len());
                        } else {
                            let vis = self.visible_range();
                            if !vis.is_empty() {
                                let last = vis.end - 1;
                                self.output_sel = Some(OutputSelection {
                                    anchor: OutputPos { line: vis.start, col: 0 },
                                    head: OutputPos { line: last, col: self.lines[last].len() },
                                });
                            }
                        }
                        continue;
                    }
                    KeyC => {
                        if let Some(sel) = self.selected_input_text().map(str::to_owned).or_else(|| self.selected_output_text()) {
                            clipboard.write(&sel);
                        }
                        continue;
                    }
                    KeyX => {
                        if let Some(sel) = self.selected_input_text().map(str::to_owned) {
                            clipboard.write(&sel);
                            self.completion = None;
                            self.delete_input_selection();
                        }
                        continue;
                    }
                    KeyV => {
                        if let Some(clip) = clipboard.read() {
                            let mut cur = self.cursor_pos();
                            if crate::clipboard::paste_at(&mut self.input, &mut cur, &mut self.anchor, &clip) {
                                self.cursor = Some(cur);
                                self.recall = None;
                                self.completion = None;
                                self.output_sel = None;
                                self.output_focused = false;
                            }
                        }
                        continue;
                    }
                    Space if !event.repeat => {
                        self.toggle_repl_mode();
                        continue;
                    }
                    _ => {}
                }
            }
            submit.extend(
                self.edit_key_with_mods(
                    &event.logical_key,
                    event.text.as_deref(),
                    ctrl && !alt_gr,
                    shift,
                    alt_or_super && !alt_gr,
                )
                .map(|line| (line, CommandOrigin::Typed)),
            );
        }
    }

    /// [design] Complete while the trailing statement (after any unquoted `;`) ends in its
    /// first word, including an optional `reference.` prefix. Bare commands also include
    /// console-only built-ins handled directly by this module.
    fn complete(&mut self, table: &fnv_script::FunctionTable, reverse: bool) {
        const CONSOLE_BUILTINS: &[&str] = &[
            "AdvancePCLevel", "AdvLevel", "back", "bat", "CenterOnWorld",
            "clear", "cls", "clr", "coc", "cow", "delhome", "editor",
            "help", "home", "load", "poker", "prid", "rbat", "repl", "save",
            "saves", "scof", "SetConsoleOuputFile", "sethome", "tcg",
            "tgm", "ToggleCollisionGeometry",
        ];
        let cycle = if let Some(cycle) = &mut self.completion {
            let len = cycle.names.len();
            cycle.index = if reverse { (cycle.index + len - 1) % len } else { (cycle.index + 1) % len };
            cycle
        } else {
            let mut in_quotes = false;
            let mut stmt_start = 0usize;
            for (i, ch) in self.input.char_indices() {
                if ch == '"' {
                    in_quotes = !in_quotes;
                } else if ch == ';' && !in_quotes {
                    stmt_start = i + 1;
                }
            }
            if in_quotes {
                return;
            }
            let word = self.input[stmt_start..].trim_start();
            if word.is_empty() || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
                return;
            }
            // Execution splits on the last dot. Keep the spelling of the reference.
            let (has_target, prefix) = match word.rsplit_once('.') {
                Some((target, command)) if !target.is_empty() => (true, command),
                Some(_) => return,
                None => (false, word),
            };
            if prefix.is_empty() || word.parse::<f64>().is_ok() {
                return;
            }
            let numbered = table.functions.values().flat_map(|function| {
                std::iter::once(function.name.as_str()).chain(function.aliases.iter().map(String::as_str))
            });
            // Commands such as GetNVSEVersion are dispatched by name without an opcode.
            // For their aliases the catalogue stores only the folded spelling.
            let unnumbered = table.unnumbered.iter().map(|(key, function)| {
                if key.eq_ignore_ascii_case(&function.name) { function.name.as_str() } else { key.as_str() }
            });
            let builtins = (!has_target).then_some(CONSOLE_BUILTINS.iter().copied()).into_iter().flatten();
            let mut names = std::collections::BTreeMap::new();
            for name in numbered.chain(unnumbered).chain(builtins) {
                if name.get(..prefix.len()).is_some_and(|part| part.eq_ignore_ascii_case(prefix)) {
                    names.entry(name.to_ascii_lowercase()).or_insert(name);
                }
            }
            if names.is_empty() {
                return;
            }
            let index = if reverse { names.len() - 1 } else { 0 };
            self.completion.insert(Completion {
                start: self.input.len() - prefix.len(),
                names: names.into_values().map(str::to_owned).collect(),
                index,
            })
        };
        self.input.truncate(cycle.start);
        self.input.push_str(&cycle.names[cycle.index]);
        self.cursor = Some(self.input.len());
        self.anchor = None;
    }

    #[cfg(test)]
    fn edit_key(&mut self, key: &Key, text: Option<&str>) -> Option<String> {
        self.edit_key_with_mods(key, text, false, false, false)
    }

    fn edit_key_with_mods(
        &mut self,
        key: &Key,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        alt_or_super: bool,
    ) -> Option<String> {
        match key {
            Key::Enter => {
                self.completion = None;
                self.anchor = None;
                self.cursor = Some(0);
                self.output_sel = None;
                self.output_focused = false;
                return Some(std::mem::take(&mut self.input));
            }
            Key::ArrowLeft => {
                self.completion = None;
                let cur = self.cursor_pos();
                if shift {
                    let target = if ctrl {
                        prev_word_boundary(&self.input, cur)
                    } else {
                        prev_char_boundary(&self.input, cur)
                    };
                    self.move_cursor(target, true);
                } else if ctrl {
                    let target = prev_word_boundary(&self.input, cur);
                    self.move_cursor(target, false);
                } else if let Some((lo, _)) = self.input_selection() {
                    self.move_cursor(lo, false);
                } else {
                    let target = prev_char_boundary(&self.input, cur);
                    self.move_cursor(target, false);
                }
            }
            Key::ArrowRight => {
                self.completion = None;
                let cur = self.cursor_pos();
                if shift {
                    let target = if ctrl {
                        next_word_boundary(&self.input, cur)
                    } else {
                        next_char_boundary(&self.input, cur)
                    };
                    self.move_cursor(target, true);
                } else if ctrl {
                    let target = next_word_boundary(&self.input, cur);
                    self.move_cursor(target, false);
                } else if let Some((_, hi)) = self.input_selection() {
                    self.move_cursor(hi, false);
                } else {
                    let target = next_char_boundary(&self.input, cur);
                    self.move_cursor(target, false);
                }
            }
            Key::Home => {
                self.completion = None;
                self.move_cursor(0, shift);
            }
            Key::End => {
                self.completion = None;
                let end = self.input.len();
                self.move_cursor(end, shift);
            }
            Key::Backspace => {
                self.recall = None;
                self.completion = None;
                self.output_sel = None;
                self.output_focused = false;
                if !self.delete_input_selection() {
                    let cur = self.cursor_pos();
                    let target = if ctrl {
                        prev_word_boundary(&self.input, cur)
                    } else {
                        prev_char_boundary(&self.input, cur)
                    };
                    if target < cur {
                        self.input.replace_range(target..cur, "");
                        self.set_cursor(target);
                    }
                }
            }
            Key::Delete => {
                self.recall = None;
                self.completion = None;
                self.output_sel = None;
                self.output_focused = false;
                if !self.delete_input_selection() {
                    let cur = self.cursor_pos();
                    let target = if ctrl {
                        next_word_boundary(&self.input, cur)
                    } else {
                        next_char_boundary(&self.input, cur)
                    };
                    if target > cur {
                        self.input.replace_range(cur..target, "");
                        self.set_cursor(cur);
                    }
                }
            }
            Key::ArrowUp | Key::ArrowDown => {
                self.completion = None;
                self.anchor = None;
                self.output_sel = None;
                self.output_focused = false;
                let n = self.history.len();
                if n == 0 {
                    return None;
                }
                self.recall = match (self.recall, *key == Key::ArrowUp) {
                    (None, true) => Some(0),
                    (None, false) => None,
                    (Some(i), true) => Some((i + 1).min(n - 1)),
                    (Some(0), false) => None,
                    (Some(i), false) => Some(i - 1),
                };
                self.input = self.recall.map(|i| self.history[n - 1 - i].clone()).unwrap_or_default();
                self.cursor = Some(self.input.len());
            }
            Key::PageUp => {
                let page = (self.visible_lines() / 2).max(1);
                self.scroll = self.scroll.saturating_add(page).min(self.max_scroll());
            }
            Key::PageDown => {
                let page = (self.visible_lines() / 2).max(1);
                self.scroll = self.scroll.saturating_sub(page);
            }
            _ if !ctrl && !alt_or_super => {
                if let Some(t) = text.filter(|t| !t.is_empty() && t.chars().all(|ch| !ch.is_control() && ch != '`') && fnv_util::text::encodable(t)) {
                    self.recall = None;
                    self.completion = None;
                    self.output_sel = None;
                    self.output_focused = false;
                    self.delete_input_selection();
                    let room = crate::clipboard::INPUT_MAX.saturating_sub(self.input.chars().count());
                    let add: String = t.chars().take(room).collect();
                    if !add.is_empty() {
                        let cur = self.cursor_pos();
                        self.input.insert_str(cur, &add);
                        self.cursor = Some(cur + add.len());
                    }
                }
            }
            _ => {}
        }
        None
    }
}

struct Completion {
    start: usize,
    names: Vec<String>,
    index: usize,
}

/// When the console's clock starts: the first line printed (the game's start, near
/// enough) [design: docs/design/tweaks.md].
static CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// `[mm:ss]` since [`CLOCK`] started, `[h:mm:ss]` past an hour.
fn stamp(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("[{h}:{m:02}:{s:02}] ") } else { format!("[{m:02}:{s:02}] ") }
}

/// The text a line said `n` times running shows (`n` from 2) [design: docs/design/tweaks.md].
fn repeated(line: &str, n: u32) -> String {
    format!("{line} -#{n}")
}

/// Render toggles the console asked for, for the renderer (nvforever) to switch and
/// report with [`Console::say`].
#[derive(Resource, Default)]
pub struct RenderToggles(pub Vec<fnv_game::functions::toggles::Toggle>);

/// `Show1stPerson` (`s1st`): the first-person model is shown in third person too, where
/// the player's eye is (nvforever's `player_body` reads it).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShowFirstPerson(pub bool);

/// How long a `SetVel` along the ground carries an actor, seconds: it is a knockback
/// (`crate::combat::Knockback`) starting at the speed asked and slowing evenly to rest,
/// since an actor's walking sets its ground speed every step [design].
pub const SET_VEL_SECS: f32 = 0.5;

/// `SetVel`'s answer: the player's or an actor's character goes up or down at `speed`,
/// or is pushed along the ground ([`SET_VEL_SECS`]); a loose object's physics bodies take
/// the speed on that axis.
pub fn set_vel(id: u32, axis: char, speed: f32, phys: Option<&mut crate::phys::PhysState>, knocks: Option<&mut Messages<crate::combat::Knockback>>) -> String {
    let who = FormId(id);
    let Some(p) = phys else { return "SetVel: no physics in this run".into() };
    let Some(speed) = fnv_phys::clamp_char_axis(speed) else {
        return "SetVel: speed must be finite".into();
    };
    let i = match axis {
        'X' | 'x' => 0,
        'Y' | 'y' => 1,
        _ => 2,
    };
    let ch = if id == FormId::PLAYER_REF.0 { p.player.as_mut() } else { p.npcs.get_mut(&id).map(|n| &mut n.ch) };
    match ch {
        Some(ch) if i == 2 => {
            ch.vertical_speed = speed;
            ch.grounded = false;
            format!("SetVel: {who} {} at {speed:.0} units/s", if speed >= 0.0 { "up" } else { "down" })
        }
        Some(_) => {
            let mut dir = [0.0f32; 2];
            dir[i] = speed.signum();
            match (speed != 0.0, knocks) {
                (false, _) => "SetVel: 0 along the ground pushes nothing".into(),
                (true, None) => "SetVel: no pushes in this run".into(),
                (true, Some(k)) => {
                    k.write(crate::combat::Knockback { form_id: id, dir, speed: speed.abs(), secs: SET_VEL_SECS, attacker: 0, blow: 0, power: false });
                    format!("SetVel: {who} pushed along {axis} at {speed:.0} units/s, slowing to rest over {SET_VEL_SECS} s")
                }
            }
        }
        None => match p.world.set_ref_velocity(id, i, speed) {
            0 => format!("SetVel: {who} has no physics body that moves"),
            n => format!("SetVel: {who} at {speed:.0} units/s along {axis} ({n} bodies)"),
        },
    }
}

impl Console {
    /// Print a reply line (and log it).
    pub fn say(&mut self, line: impl Into<String>) {
        self.print(line);
    }

    fn print(&mut self, line: impl Into<String>) {
        let mut line = line.into();
        let since = CLOCK.get_or_init(std::time::Instant::now).elapsed().as_secs();
        info!("console: {line}");
        // The Compress Repeats tweak: a single line said again replaces itself.
        if self.compress_repeats && !line.contains('\n') {
            if let Some((last, n)) = self.repeat.as_mut().filter(|(last, _)| *last == line) {
                *n += 1;
                let shown = repeated(last, *n);
                if let Some(l) = self.lines.last_mut() {
                    *l = if self.timestamps { format!("{}{shown}", stamp(since)) } else { shown };
                }
                self.scroll = 0;
                return;
            }
            self.repeat = Some((line.clone(), 1));
        } else {
            self.repeat = None;
        }
        if self.timestamps {
            line = format!("{}{line}", stamp(since));
        }
        if let Some(path) = &self.out_file {
            use std::io::Write;
            let added = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{line}"));
            if let Err(e) = added {
                warn!("console: {}: {e}; no longer written", path.display());
                self.out_file = None;
            }
        }
        self.lines.push(line);
        if self.lines.len() > SCROLLBACK {
            let extra = self.lines.len() - SCROLLBACK;
            self.lines.drain(..extra);
            if let Some(sel) = &mut self.output_sel {
                if sel.anchor.line < extra || sel.head.line < extra {
                    self.output_sel = None;
                } else {
                    sel.anchor.line -= extra;
                    sel.head.line -= extra;
                }
            }
        }
        self.scroll = 0;
    }
}

/// `NVF_PLAY_TEST_CONSOLE`: (seconds, line), soonest first.
#[derive(Resource, Default)]
struct ConsoleAid(Vec<(f32, String)>);

/// The console lines an observer job asked for (`crate::observe_job`, test aid
/// `NVF_PLAY_TEST_OBSERVE`) become lines of the console aid, due now and in the job's
/// order, each followed by `close`: the console opens, runs the line and closes, so the
/// world goes on under the observation.
fn feed_observe_job(mut aid: ResMut<ConsoleAid>, script: Option<ResMut<ScriptState>>) {
    let Some(mut script) = script else { return };
    let Some(job) = script.bypass_change_detection().observe_job.as_mut().filter(|j| !j.console_asked.is_empty()) else { return };
    let at = aid.0.iter().take_while(|(t, _)| *t <= 0.0).count();
    let lines: Vec<(f32, String)> = job.console_asked.drain(..).flat_map(|l| [(0.0, l), (0.0, "close".to_string())]).collect();
    for l in &lines {
        info!("observe job: console line {:?}", l.1);
    }
    aid.0.splice(at..at, lines);
}

/// The statements of a console line: split at `;` outside `"…"`, trimmed, empty ones
/// left out.
pub fn statements(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut quoted) = (String::new(), false);
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                cur.push(ch);
            }
            ';' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// Batch files one console line may run, those they run included (a file running itself
/// stops there) [design].
pub const MAX_BATCHES: usize = 16;

/// Where `bat` looks for its file: NVForever's own folder (`Documents\My Games\NVForever`),
/// then the game's folder, which holds the original's batch files ("a text file in game
/// folder" [documented: GECK wiki Bat]); both are only read.
fn batch_roots(data: Option<&nvf_assets::GameData>) -> Vec<std::path::PathBuf> {
    let home = fnv_install::EngineHome::default_root();
    let game = data.and_then(|d| d.vfs.data_dir().parent().map(std::path::Path::to_path_buf));
    home.into_iter().chain(game).collect()
}

/// `bat <file>` (docs/design/console.md): the console lines of a text file, found in the
/// first of `roots` that has it (or at the path given, when it is absolute), `.txt` added
/// to a name without an extension [hypothesis: `bat mybatfile` reads mybatfile.txt, as
/// players use it]. Blank lines are left out.
pub fn batch_lines(name: &str, roots: &[std::path::PathBuf]) -> Result<(std::path::PathBuf, Vec<String>), String> {
    use std::path::{Path, PathBuf};
    let name = name.trim().trim_matches('"');
    if name.is_empty() {
        return Err("bat <file>: runs the console lines of a text file in NVForever's folder or the game's (.txt when no extension is given)".into());
    }
    let file = if Path::new(name).extension().is_some() { name.to_string() } else { format!("{name}.txt") };
    let path = if Path::new(&file).is_absolute() { Some(PathBuf::from(&file)).filter(|p| p.is_file()) } else { roots.iter().map(|r| r.join(&file)).find(|p| p.is_file()) };
    let shown: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
    let path = path.ok_or_else(|| format!("No batch file {file} (looked in {})", shown.join(", ")))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lines = String::from_utf8_lossy(&bytes).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    Ok((path, lines))
}

/// Most statements `rbat` records [documented: GECK wiki Rbat, "up to 20 console
/// commands"]; the ones after are not recorded [hypothesis].
pub const RBAT_MAX: usize = 20;

/// The console history's file in NVForever's folder, and the most lines it keeps
/// (ours) [design: docs/design/tweaks.md].
pub const HISTORY_FILE: &str = "ConsoleHistory.txt";
const HISTORY_KEPT: usize = 100;
/// The file the Console Output File tweak adds console lines to (ours).
pub const AUTO_OUTPUT_FILE: &str = "ConsoleOutput.txt";

impl Console {
    /// The Remember Console History tweak on or off; on, the saved history comes back
    /// the first time.
    pub fn remember(&mut self, on: bool) {
        self.remember_history = on;
        if !on || self.history_loaded {
            return;
        }
        self.history_loaded = true;
        let Ok(path) = own_file(HISTORY_FILE, fnv_install::EngineHome::default_root().as_deref()) else { return };
        if let Ok(text) = std::fs::read_to_string(&path) {
            let saved: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
            info!("console: {} history lines read from {}", saved.len(), path.display());
            let mut both = saved;
            both.append(&mut self.history);
            self.history = both;
        }
    }

    /// Write the history's last lines to [`HISTORY_FILE`].
    fn save_history(&self) {
        let Ok(path) = own_file(HISTORY_FILE, fnv_install::EngineHome::default_root().as_deref()) else { return };
        let from = self.history.len().saturating_sub(HISTORY_KEPT);
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        if let Err(e) = std::fs::write(&path, self.history[from..].join("
")) {
            warn!("console: history not written to {}: {e}", path.display());
        }
    }

    /// The Console Output File tweak: the output file is set once a session, unless one
    /// is set already.
    pub fn auto_output(&mut self) {
        self.auto_output_done = true;
        if self.out_file.is_some() {
            return;
        }
        if let Ok(path) = own_file(AUTO_OUTPUT_FILE, fnv_install::EngineHome::default_root().as_deref()) {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
            info!("console: lines are added to {} (tweak)", path.display());
            self.out_file = Some(path);
        }
    }
}

/// A file `rbat` or `SetConsoleOuputFile` writes: a plain name in NVForever's own folder
/// (`Documents\My Games\NVForever`), never a path, so nothing is written elsewhere (the
/// game's folder least of all; the original writes into its own [documented: GECK wiki
/// SetConsoleOuputFile]); `.txt` added to a name without an extension, as `bat` reads it.
pub fn own_file(name: &str, home: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    let name = name.trim().trim_matches('"');
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return Err(format!("{name:?}: a plain file name, written in NVForever's folder"));
    }
    let home = home.ok_or("No NVForever folder to write in")?;
    let file = if std::path::Path::new(name).extension().is_some() { name.to_string() } else { format!("{name}.txt") };
    Ok(home.join(file))
}

/// Whether an aid part starts with `<seconds>:` (else it belongs to the line before).
fn timed_part(p: &str) -> bool {
    p.split_once(':').is_some_and(|(t, _)| t.trim().parse::<f32>().is_ok())
}

fn parse_aid(v: &str) -> Result<Vec<(f32, String)>, String> {
    let mut out = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for part in v.split(';') {
        match parts.last_mut() {
            Some(last) if !timed_part(part) => {
                last.push(';');
                last.push_str(part);
            }
            _ => parts.push(part.to_string()),
        }
    }
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let (t, line) = part.split_once(':').ok_or_else(|| format!("{part:?}: expected <seconds>:<line>"))?;
        let t: f32 = t.trim().parse().map_err(|_| format!("{part:?}: bad seconds"))?;
        out.push((t, line.trim().to_string()));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
}

#[derive(Component)]
struct ConsoleRoot;
#[derive(Component)]
struct ResizeHandle;
#[derive(Component)]
struct ScrollbarTrack;
#[derive(Component)]
struct ScrollbarThumb;
/// A text of the console: the scrollback, the line being typed, the selected reference.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Part {
    Scroll,
    Input,
    Selected,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum InputSpan {
    Prompt,
    Before,
    Selected,
    Caret,
    After,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum ScrollSpan {
    Before,
    Selected,
    After,
}

pub struct ConsolePlugin;

impl Plugin for ConsolePlugin {
    fn build(&self, app: &mut App) {
        let aid = match std::env::var("NVF_PLAY_TEST_CONSOLE") {
            Ok(v) => parse_aid(&v).unwrap_or_else(|e| {
                warn!("NVF_PLAY_TEST_CONSOLE: {e}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        app.init_resource::<Console>()
            .init_resource::<ReadFocusModifiers>()
            .add_message::<WindowFocused>()
            .add_message::<WindowEvent>()
            .insert_resource(ConsoleAid(aid))
            .init_resource::<SearchIndex>()
            .init_resource::<RenderToggles>()
            .init_resource::<ShowFirstPerson>()
            .add_systems(PreUpdate, capture_tab
                .after(bevy::input::InputSystems)
                .after(crate::pad::PlatformInputSystems::Remember)
                .before(crate::script_input::ScriptInputSet))
            .add_systems(
                Update,
                (
                    feed_observe_job,
                    toggle,
                    (typing, search_ready, replies, script_lines)
                        .chain()
                        .run_if(|c: Res<Console>| c.open || c.has_programmatic()),
                    (panel_pointer, click, draw, outline)
                        .chain()
                        .run_if(|c: Res<Console>| c.open),
                )
                    .chain()
                    .in_set(PlaySet::Ui)
                    .in_set(ConsoleSet),
            )
            .add_systems(OnExit(PlayState::Menu), close_on_exit);
    }
}

fn push_focus_reset(
    resets: &mut Vec<(usize, Option<ModifierState>)>,
    at: usize,
    modifiers: Option<ModifierState>,
) {
    if let Some(last) = resets.last_mut().filter(|(index, _)| *index == at) {
        last.1 = modifiers;
    } else {
        resets.push((at, modifiers));
    }
}

pub(crate) fn capture_tab(
    mut c: ResMut<Console>,
    mut keyboard: MessageReader<KeyboardInput>,
    mut focus: MessageReader<KeyboardFocusLost>,
    keys: Res<ButtonInput<KeyCode>>,
    switching: Option<Res<crate::pad::SwitchingInput>>,
    mut window_events: Option<MessageReader<WindowEvent>>,
    (mut window_focus, primary, read_modifiers): (
        MessageReader<WindowFocused>, Query<(), With<PrimaryWindow>>, Res<ReadFocusModifiers>,
    ),
) {
    c.tab_owned = c.open;
    let focus_lost = !focus.is_empty();
    focus.clear();
    c.tab_start_modifiers = c.prev_modifiers;
    c.tab_focus_resets.clear();

    let mut saw_window_stream = false;
    let mut kbd_idx = 0usize;
    if let Some(reader) = window_events.as_mut() {
        for event in reader.read() {
            match event {
                WindowEvent::WindowFocused(event) if primary.contains(event.window) => {
                    saw_window_stream = true;
                    // Winit reports modifier groups on Windows. Bevy cannot restore a held
                    // key from a group with unknown sides, and drops winit's synthetic keydowns.
                    let restored = if event.focused { (read_modifiers.0)() } else { ModifierState::default() };
                    c.refocus_modifiers = restored;
                    push_focus_reset(&mut c.tab_focus_resets, kbd_idx, event.focused.then_some(restored));
                }
                WindowEvent::KeyboardFocusLost(_) => {
                    saw_window_stream = true;
                    c.refocus_modifiers = ModifierState::default();
                    push_focus_reset(&mut c.tab_focus_resets, kbd_idx, None);
                }
                WindowEvent::KeyboardInput(event) => {
                    saw_window_stream = true;
                    if let Some(index) = TAB_MODIFIERS.iter().position(|&modifier| modifier == event.key_code) {
                        c.refocus_modifiers[index] = false;
                    }
                    kbd_idx += 1;
                }
                _ => {}
            }
        }
    }

    let primary_focus = window_focus.read().filter(|event| primary.contains(event.window)).last();
    if !saw_window_stream {
        if let Some(event) = primary_focus {
            let restored = if event.focused { (read_modifiers.0)() } else { ModifierState::default() };
            c.refocus_modifiers = restored;
            push_focus_reset(&mut c.tab_focus_resets, 0, event.focused.then_some(restored));
        } else if focus_lost {
            c.refocus_modifiers = ModifierState::default();
            push_focus_reset(&mut c.tab_focus_resets, 0, None);
        }
    }

    let mut end_modifiers = c.tab_focus_resets.last().map(|&(_, reset)| reset.unwrap_or_default());
    let last_reset_at = c.tab_focus_resets.last().map_or(0, |&(at, _)| at);
    for (index_in_frame, event) in keyboard.read().enumerate() {
        let code = event.key_code;
        let pressed = event.state.is_pressed();
        if let Some(index) = TAB_MODIFIERS.iter().position(|&modifier| modifier == code) {
            if !saw_window_stream || index_in_frame >= kbd_idx {
                c.refocus_modifiers[index] = false;
            }
            if index_in_frame >= last_reset_at {
                if let Some(end) = end_modifiers.as_mut() {
                    end[index] = pressed;
                }
            }
        }
        if c.tab_owned && pressed && (code == KeyCode::Tab || event.logical_key == Key::Tab) {
            if !c.tab_keys.contains(&code) {
                c.tab_keys.push(code);
            }
        } else if !focus_lost && (!pressed || !event.repeat) {
            // Focus loss can synthesize releases for still-held keys. A subsequent
            // repeat is the same hold, but a fresh press can follow a release that
            // happened in another window.
            c.tab_keys.retain(|&held| held != code);
        }
    }
    if c.tab_owned {
        let code = KeyCode::Tab;
        let pressed = switching.as_ref().map_or_else(|| keys.pressed(code), |s| s.physical_key_pressed(code));
        if pressed && !c.tab_keys.contains(&code) {
            c.tab_keys.push(code);
        }
    }
    c.prev_modifiers = end_modifiers.unwrap_or_else(|| {
        std::array::from_fn(|index| {
            let code = TAB_MODIFIERS[index];
            c.refocus_modifiers[index]
                || keys.pressed(code)
                || switching.as_ref().is_some_and(|s| s.physical_key_pressed(code))
        })
    });
}

impl Console {
    pub(crate) fn captures_key(&self, key: KeyCode) -> bool {
        (self.tab_owned && key == KeyCode::Tab) || self.tab_keys.contains(&key)
    }
}

/// Run condition: the console is open.
pub fn console_open(c: Res<Console>) -> bool {
    c.open
}

/// The console takes the keys the world would: whether it is open (for systems that
/// read keys in `PlayState::Menu`).
pub fn no_console(c: Option<Res<Console>>) -> bool {
    !c.is_some_and(|c| c.open)
}

#[allow(clippy::too_many_arguments)]
fn toggle(
    keys: crate::pad::ActionButtons<KeyCode>,
    time: crate::pause::AidTime,
    aid: Res<ConsoleAid>,
    mut c: ResMut<Console>,
    state: Res<State<PlayState>>,
    active: Res<crate::menu::ActiveMenu>,
    loading: Res<crate::loading::Loading>,
    mut next: ResMut<NextState<PlayState>>,
    mut commands: Commands,
    roots: Query<Entity, With<ConsoleRoot>>,
    free_cam: Res<crate::free_cam::FreeCam>,
    (mut script, mut sim): (Option<ResMut<ScriptState>>, Option<ResMut<SimState>>),
    (tweaks, bindings, mouse): (Option<Res<crate::tweaks::TweakSettings>>, Option<Res<crate::bindings::Bindings>>, crate::pad::ActionButtons<MouseButton>),
    (capture, live_tool): (Option<Res<crate::bindings::KeyboardCapture>>, Option<Res<crate::live_tool::LiveTool>>),
    mut reach: crate::script::ScriptReach,
) {
    let keys = keys.snapshot();
    let mouse = mouse.snapshot();
    // The Console binding (Controls > Additional Features), ` unless the player rebinds it;
    // not while a text field has the keys or a live tool holds the controls
    // (`crate::live_tool`).
    let held = capture.is_some_and(|c| c.0) || live_tool.is_some_and(|t| t.holds());
    let pressed = !held && crate::bindings::binding_just_pressed(bindings.as_deref(), crate::bindings::Control::Console, |k| keys.just_pressed(k), |m| mouse.just_pressed(m));
    let by_aid = aid.0.first().is_some_and(|(t, _)| time.world_secs().is_some_and(|now| *t <= now));
    if !c.open {
        // The free camera's mode 1 holds the world in `Menu` with no menu open (`crate::free_cam`).
        let world = *state.get() == PlayState::Playing || (free_cam.holds_world() && *state.get() == PlayState::Menu);
        let free = world && active.0.is_none() && !loading.active();
        if free && (pressed || by_aid || c.open_asked) {
            set_console_open(&mut c, true, false, script.as_deref_mut(), sim.as_deref_mut(), reach.get());
            c.open_asked = false;
            // Already `Menu` under the free camera: no change of state, which would close it.
            NextState::set_if_different(&mut *next, PlayState::Menu);
            spawn(&mut commands, tweaks.as_ref().is_some_and(|t| t.console_text_shadow), c.panel_height(), c.repl_mode);
            info!("console: open");
        }
        return;
    }
    if pressed || keys.just_pressed(KeyCode::Escape) {
        close(&mut c, &mut next, &mut commands, &roots, (script.as_deref_mut(), sim.as_deref_mut(), reach.get()));
    }
}

fn set_console_open(c: &mut Console, open: bool, held: bool, script: Option<&mut ScriptState>, sim: Option<&mut SimState>, reach: Option<crate::script::WorldReach<'_>>) {
    if c.open == open {
        return;
    }
    c.open = open;
    if !open {
        c.completion = None;
        // A change of state holds what is waiting so the line runs to its end (#8482);
        // a hand close drops it.
        if held {
            c.held = std::mem::take(&mut c.runs);
        } else {
            c.runs.clear();
        }
        c.batches = 0;
    } else if !c.held.is_empty() {
        c.runs.append(&mut c.held);
    }
    let (key, event) = if open { ("itr:onconsoleopen", "ITR:OnConsoleOpen") } else { ("itr:onconsoleclose", "ITR:OnConsoleClose") };
    if let (Some(rt), Some(sim)) = (script.and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.handled(key)), sim) {
        crate::script::with_script_world(rt, sim, reach, |rt| rt.game.dispatch_event(event, Vec::new(), None));
    }
}

fn close(
    c: &mut Console,
    next: &mut NextState<PlayState>,
    commands: &mut Commands,
    roots: &Query<Entity, With<ConsoleRoot>>,
    (script, sim, reach): (Option<&mut ScriptState>, Option<&mut SimState>, Option<crate::script::WorldReach<'_>>),
) {
    set_console_open(c, false, false, script, sim, reach);
    c.input.clear();
    c.cursor = None;
    c.anchor = None;
    c.output_sel = None;
    c.output_focused = false;
    c.drag = None;
    c.resize_hovered = false;
    c.click_streak = 0;
    c.recall = None;
    next.set(PlayState::Playing);
    for e in roots {
        commands.entity(e).despawn();
    }
    info!("console: close");
}

/// Something else left the menu state (a travel, a dialogue): the console goes too.
/// What scripts printed and the script errors of this frame, on the console as in the
/// original (PrintC writes there) [documented: PrintToConsole].
fn script_lines(mut c: ResMut<Console>, mut script: Option<ResMut<crate::script::ScriptState>>) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    for line in std::mem::take(&mut rt.game.console_out) {
        c.print(line);
    }
}

fn close_on_exit(
    mut c: ResMut<Console>,
    mut commands: Commands,
    roots: Query<Entity, With<ConsoleRoot>>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
    mut reach: crate::script::ScriptReach,
) {
    if c.open {
        set_console_open(&mut c, false, true, script.as_deref_mut(), sim.as_deref_mut(), reach.get());
        // A line with statements still waiting reopens the console by itself once the
        // world is played again (`toggle`), so the line runs to its end with no key
        // pressed; the last statement leaves `held` empty and the console stays shut.
        if !c.held.is_empty() {
            c.open_asked = true;
        }
        c.anchor = None;
        c.output_sel = None;
        c.output_focused = false;
        c.drag = None;
        c.resize_hovered = false;
        c.click_streak = 0;
        info!("console: closed by a change of state");
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn typing(
    (mut typed, switching, keys): (MessageReader<KeyboardInput>, Option<Res<crate::pad::SwitchingInput>>, Res<ButtonInput<KeyCode>>),
    time: crate::pause::AidTime,
    mut aid: ResMut<ConsoleAid>,
    mut c: ResMut<Console>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    mut travel: MessageWriter<crate::loading::TravelRequest>,
    mut next: ResMut<NextState<PlayState>>,
    mut commands: Commands,
    roots: Query<Entity, With<ConsoleRoot>>,
    mut clicks: Local<Vec<Vec2>>,
    (mut index, play, mut poker, location): (ResMut<SearchIndex>, Res<PlayWorld>, MessageWriter<crate::poker::OpenPoker>, Option<Res<crate::Location>>),
    (mut saves, mut loads, save_cfg, mut save_log): (MessageWriter<crate::save::SaveRequest>, MessageWriter<crate::save::LoadRequest>, Res<crate::save::SaveConfig>, ResMut<crate::save::SaveLog>),
    (pipboy, data, player): (Option<Res<crate::pipboy::data::DataState>>, Option<Res<nvf_assets::GameData>>, Option<Res<crate::player::Player>>),
    (mut view, mut editor, mut phys): (ResMut<crate::collision_view::CollisionView>, ResMut<crate::editor::Editor>, Option<ResMut<PhysState>>),
) {
    let typed: Vec<_> = typed.read().collect();
    // Where the scripts this system runs reach the world (`crate::script::with_script_world`).
    let place = location.as_deref().map(|l| crate::script::Place { play: play.0, worldspace: l.world });
    if !c.open && !c.has_programmatic() {
        return;
    }
    if c.open {
        index.start(&play.0, sim.refs);
    }
    for l in std::mem::take(&mut save_log.0) {
        c.print(l);
    }
    let mut submit = Vec::new();
    let mut wheel_steps = 0i32;
    // A world aid (`crate::pause::WorldAidClock`): with NVF_PLAY_AIDS_FROM_SCRIPTS it
    // waits for the scripts, which most lines need.
    // One line a frame, and only once the script frame has answered the last one sent
    // (#3274: `prid` then `damageobject` 0.2 s later ran the second before the first had
    // selected its reference when that frame was slow).
    let now = time.world_secs();
    let answering = script.as_deref().is_some_and(|st| !st.console.is_empty() || !st.console_out.is_empty());
    if !answering && c.runs.is_empty() {
        if let Some(line) = c.programmatic_pending.pop_front() {
            submit.push((line, CommandOrigin::Programmatic));
        } else {
            c.programmatic_active = false;
            if c.open && aid.0.first().is_some_and(|(t, _)| now.is_some_and(|now| *t <= now)) {
                let (t, line) = aid.0.remove(0);
                let late = now.map_or(0.0, |now| now - t);
                if late > 0.1 {
                    info!("test aid NVF_PLAY_TEST_CONSOLE: {line} ({late:.2} s late: the last line was still being answered)");
                } else {
                    info!("test aid NVF_PLAY_TEST_CONSOLE: {line}");
                }
                submit.push((line, CommandOrigin::Programmatic));
            }
        }
    }
    if c.open {
        let table = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game.data.table);
        c.type_keys(&typed, switching.as_deref(), &keys, table, &mut submit);
    }
    // Each line once in the history, then its statements one by one.
    for (line, origin) in submit {
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        c.recall = None;
        if c.history.last() != Some(&line) {
            c.history.push(line.clone());
            if c.remember_history {
                c.save_history();
            }
        }
        let parts = statements(&line);
        if parts.len() > 1 {
            info!("console: {} statements on the line", parts.len());
        }
        c.runs.extend(parts.into_iter().map(|part| (part, origin)));
    }
    // A script reply can change the selected reference, close the console, or print
    // to it. Let the script frame and replies finish before starting the next line.
    if answering {
        return;
    }
    while let Some((line, origin)) = c.runs.pop_front() {
        let prompt = c.prompt_text();
        c.print(format!("{prompt}{line}"));
        let (head, rest) = line.split_once(char::is_whitespace).map_or((line.as_str(), ""), |(h, r)| (h, r.trim()));
        let lower = head.to_ascii_lowercase();
        if lower != "rbat" {
            if let Some(rec) = c.recording.as_mut().filter(|r| r.len() < RBAT_MAX) {
                rec.push(line.clone());
            }
        }
        // Where the player stands now, as a travel back to it (the Set Home tweak).
        let here = match (location.as_deref(), player.as_deref()) {
            (Some(l), Some(p)) => Some(Travel { world: l.interior.is_none().then_some(l.world), interior: l.interior, feet: p.feet, heading_deg: p.heading.to_degrees(), pitch_deg: None }),
            _ => None,
        };
        let name = if rest.is_empty() { "home".to_string() } else { rest.to_ascii_lowercase() };
        // Script-frame lines dispatch in run_call, immediately before execution.
        // Dispatch here only for the words handled by the overlay itself.
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut())
            .filter(|rt| origin.submitted() && rt.game.handled("itr:onconsolecommand") && overlay_command(&lower, c.homes_on))
        {
            crate::script::with_script_world(rt, &mut sim, crate::script::WorldReach::new(phys.as_deref_mut(), place), |rt| {
                fnv_game::functions::console::itr_console_command(&mut rt.game, &line, c.selected.map(FormId), false);
            });
        }
        match lower.as_str() {
            "cls" | "clear" | "clr" => {
                c.lines.clear();
                c.output_sel = None;
                c.scroll = 0;
            }
            // Toggleable OBScript REPL mode and session variable inspection/reset [design].
            "repl" => match rest.to_ascii_lowercase().as_str() {
                "" | "toggle" => c.toggle_repl_mode(),
                "on" => c.set_repl_mode(true),
                "off" => c.set_repl_mode(false),
                "vars" | "list" => match script.as_deref().and_then(|s| s.rt.as_ref()) {
                    None => c.print("repl vars: scripts are not running"),
                    Some(rt) => {
                        let vars = rt.game.console_repl_vars();
                        if vars.is_empty() {
                            c.print("No REPL variables set");
                        } else {
                            for entry in vars {
                                c.print(entry);
                            }
                        }
                    }
                },
                "reset" | "clear" => match script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    None => c.print("repl reset: scripts are not running"),
                    Some(rt) => {
                        let n = rt.game.reset_console_repl();
                        c.print(format!("Cleared {n} REPL variable(s)"));
                    }
                },
                _ => c.print("repl [on|off|vars|reset]: toggle OBScript REPL mode (or Ctrl+Space), list, or reset session variables"),
            },
            // Joint progression's debug words (`fnv_game::coop_joint`, coop-shared-progress.md §3.2).
            "coop.presence" | "coop.ledger" => match script.as_deref().and_then(|s| s.rt.as_ref()) {
                None => c.print(format!("{head}: scripts are not running")),
                Some(rt) if lower == "coop.ledger" => rt.game.coop_ledger_lines().into_iter().for_each(|l| c.print(l)),
                Some(rt) => match fnv_game::functions::console::form(&rt.game, rest) {
                    Ok(q) => rt.game.coop_presence_lines(q).into_iter().for_each(|l| c.print(l)),
                    Err(e) => c.print(format!("coop.presence <quest>: {e}")),
                },
            },
            "sethome" if c.homes_on => match here {
                Some(t) => {
                    c.print(format!("Home \"{name}\" set here"));
                    c.homes.insert(name, t);
                }
                None => c.print("sethome: the player is not in the world"),
            },
            "delhome" if c.homes_on => match c.homes.remove(&name) {
                Some(_) => c.print(format!("Home \"{name}\" removed")),
                None => c.print(format!("No home \"{name}\"")),
            },
            "home" if c.homes_on => match c.homes.get(&name).copied() {
                Some(t) => {
                    c.back = here;
                    c.print(format!("Travelling to home \"{name}\""));
                    travel.write(crate::loading::TravelRequest(t));
                }
                None if c.homes.is_empty() => c.print("No homes yet: sethome [name] sets one here"),
                None => {
                    let names: Vec<String> = c.homes.keys().cloned().collect();
                    c.print(format!("No home \"{name}\"; homes: {}", names.join(", ")));
                }
            },
            "back" if c.homes_on => match c.back.take() {
                Some(t) => {
                    c.back = here;
                    c.print("Travelling back");
                    travel.write(crate::loading::TravelRequest(t));
                }
                None => c.print("back: no home or back travel yet"),
            },
            // `rbat`: start or cancel recording; `rbat <file>`: the recording written for
            // `bat` (docs/design/console.md).
            "rbat" => match (rest.is_empty(), c.recording.take()) {
                (true, None) => {
                    c.recording = Some(Vec::new());
                    c.print(format!("Recording console lines (up to {RBAT_MAX}); rbat <file> saves them, rbat cancels"));
                }
                (true, Some(_)) => c.print("Recording cancelled"),
                (false, None) => c.print("rbat first starts a recording"),
                (false, Some(rec)) => match own_file(rest, fnv_install::EngineHome::default_root().as_deref()) {
                    Ok(path) => {
                        let text: String = rec.iter().map(|l| format!("{l}\n")).collect();
                        match std::fs::create_dir_all(path.parent().unwrap_or(&path)).and_then(|_| std::fs::write(&path, text)) {
                            Ok(()) => c.print(format!("{} lines saved to {}", rec.len(), path.display())),
                            Err(e) => c.print(format!("{}: {e}", path.display())),
                        }
                    }
                    Err(e) => {
                        c.print(e);
                        c.recording = Some(rec);
                    }
                },
            },
            // `SetConsoleOuputFile <file>` (`scof`, the catalogue's spelling): every console
            // line from now on is added to the file; without a name, no longer.
            "setconsoleouputfile" | "scof" => {
                if rest.is_empty() {
                    c.out_file = None;
                    c.print("Console lines no longer written to a file");
                } else {
                    match own_file(rest, fnv_install::EngineHome::default_root().as_deref()) {
                        Ok(path) => {
                            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                            c.print(format!("Console lines are added to {}", path.display()));
                            c.out_file = Some(path);
                        }
                        Err(e) => c.print(e),
                    }
                }
            }
            "help" => {
                let terms = query_terms(rest);
                if terms.is_empty() {
                    c.print("A line is a script function, declaration, or expression: [reference.]Function argument ..., int x = 5, player.GetAV Health + 10");
                    c.print("eval <script expression>: print a number, form, quoted string, or array preview (bare expressions print results directly too)");
                    c.print("repl [on|off|vars|reset] (or Ctrl+Space): toggle OBScript REPL mode (REPL> prompt), list, or reset persistent session variables");
                    c.print("help <text>: records and functions whose name or Editor ID contains it (not case sensitive); \"two words\" for a phrase, several words must all match");
                    c.print("prid <ref>, coc <cell>, cow <world> <x> <y>, coe <x> <y>, tgm, cls, save <name>, load [name], saves, set <var> to <value>, editor (editor mode on/off), editor select|move|turn|place|delete|undo, editor save <Name.esp>, editor why [topic] (why the selected actor says what it says). Click something to select it; calls without a reference run on it.");
                    c.print("Quests and info: sq, sqt, movetoqt [n], sqs <quest>, sqv <quest>, sv, caqs, inv, getavinfo <av>, setgs <setting> <value>, cam, qqq, advlevel (level up), poker [casino] (a poker table)");
                    c.print("Toggles: tcl (collision), tai (actors' AI), tdetect, tgm, tscr (scripts), tg (grass), ts (sky), tws (water), tt (trees), tlv (leaves), ToggleLODLand, ToggleNavmesh, tlik (head tracking), temo (emotions), tcg [radius] (collision shapes)");
                    c.print("bat <file> (console lines from a text file), rbat [file] (record lines for bat), scof [file] (write the console to a file), slpm [1-5] (a practice lock), [ref.]mfg expression|phoneme|modifier <id> <0-100>, mfg reset");
                    c.print("plm <x> <y> <z> [name] [0-9] (a marker seen through walls), clm (clear them), s1st (first-person model in third person), [ref.]setvel x|y|z <speed>, tst <global>, prc, tlv (tree leaves), ClearScreenBlood");
                } else {
                    let funcs = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| matching_functions(&rt.game.data.table, &terms)).unwrap_or_default();
                    if !funcs.is_empty() {
                        let more = funcs.len().saturating_sub(HELP_FUNCTIONS);
                        c.print(format!("Functions: {}{}", funcs[..funcs.len().min(HELP_FUNCTIONS)].join(", "), if more > 0 { format!(" (+{more})") } else { String::new() }));
                    }
                    match index.ready.as_ref() {
                        Some(ix) => print_records(&mut c, ix, &terms, rest),
                        None => {
                            c.print("Reading every record for the search (the first time only)...");
                            index.waiting.push(rest.to_string());
                        }
                    }
                }
            }
            "close" => {
                close(&mut c, &mut next, &mut commands, &roots, (script.as_deref_mut(), Some(&mut sim), crate::script::WorldReach::new(phys.as_deref_mut(), place)));
                return;
            }
            // `editor save [<name>]`: the moved references into a plugin (the target when
            // no name is given); `editor open [<name>]`: list the plugins or pick the
            // target (`crate::editor`).
            "editor" if crate::editor::verb_is(rest, "save") => editor.save_asked = Some(rest[4..].trim().to_string()),
            "editor" if crate::editor::verb_is(rest, "open") => editor.open_asked = Some(rest[4..].trim().to_string()),
            // `editor why [<topic>]`: the dialogue debugger, read-only (`crate::editor::why`).
            "editor" if crate::editor::verb_is(rest, "why") => match script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                _ if !editor.on => c.print("Editor mode is off: type editor first"),
                Some(rt) => match crate::editor::why(&mut rt.game, editor.selected.or(c.selected), &rest[3..]) {
                    Ok(lines) => lines.into_iter().for_each(|l| c.print(l)),
                    Err(e) => c.print(e),
                },
                None => c.print("editor why: scripts are not running"),
            },
            "editor" if crate::editor::verb_is(rest, "find") => match rest[4..].trim() {
                "" => c.print("editor find <words>: the placeable records named like that"),
                q => editor.find_asked = Some(q.to_string()),
            },
            "editor" if crate::editor::Op::parse(rest).is_some() => match crate::editor::Op::parse(rest) {
                Some(Ok(op)) if editor.on => editor.ops.push(op),
                Some(Ok(_)) => c.print("Editor mode is off: type editor first"),
                Some(Err(e)) => c.print(e),
                None => {}
            },
            // `editor place <#n | Editor ID>` (a FormID is an `Op::Place`).
            "editor" if crate::editor::verb_is(rest, "place") && editor.on => editor.place_named = Some(rest[5..].trim().to_string()),
            // Editor mode (`crate::editor`) takes the screen: the console closes.
            "editor" => {
                editor.asked = true;
                c.print(if editor.on { "Leaving editor mode" } else { "Editor mode: type editor in the console again to leave" });
                close(&mut c, &mut next, &mut commands, &roots, (script.as_deref_mut(), Some(&mut sim), crate::script::WorldReach::new(phys.as_deref_mut(), place)));
                return;
            }
            // `bat <file>`: the file's lines run next, in order, as if typed.
            "bat" => {
                c.batches += 1;
                let found = if c.batches > MAX_BATCHES { Err(format!("bat: more than {MAX_BATCHES} batch files on one line")) } else { batch_lines(rest, &batch_roots(data.as_deref())) };
                match found {
                    Ok((path, lines)) => {
                        c.print(format!("Running {} ({} lines)", path.display(), lines.len()));
                        prepend_batch(&mut c.runs, &lines, origin);
                    }
                    Err(e) => c.print(e),
                }
            }
            "save" => match fnv_save::check_manual_name(rest) {
                Ok(n) => {
                    saves.write(crate::save::SaveRequest { name: n.to_string(), kind: fnv_save::SaveKind::Manual });
                }
                Err(e) => c.print(e.to_string()),
            },
            "load" => match save_cfg.path_of(if rest.is_empty() { fnv_save::QUICK_NAME } else { rest }) {
                Ok(p) if p.exists() => {
                    c.print(format!("Loading {}", p.display()));
                    loads.write(crate::save::LoadRequest { path: p });
                }
                Ok(p) => c.print(format!("No save {}", p.display())),
                Err(e) => c.print(e),
            },
            "saves" => {
                let list = save_cfg.dir.as_deref().map(fnv_save::list).unwrap_or_default();
                if list.is_empty() {
                    c.print("No saves yet");
                }
                for (p, h) in list.iter().take(30) {
                    let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    c.print(format!("{name}: {} level {}, {}, {} ({:?})", h.player_name, h.level, h.location, crate::save::game_date(h), h.kind));
                }
            }
            // With scripts running, `tgm` is ToggleGodMode of the table (below).
            "tgm" if !script.as_deref().is_some_and(|s| s.rt.is_some()) => {
                let on = !crate::combat::god_mode();
                crate::combat::set_god_mode(on);
                c.print(format!("God mode {}", if on { "on" } else { "off" }));
            }
            // ToggleCollisionGeometry: the collision view (`crate::collision_view`); with a
            // radius, on within that many units of the camera.
            "tcg" | "togglecollisiongeometry" => match rest.split_whitespace().next().map(str::parse::<f32>) {
                None => {
                    let on = !view.on;
                    view.set(on, None);
                    c.print(view.state());
                }
                Some(Ok(r)) if r.is_finite() && r > 0.0 => {
                    view.set(true, Some(r));
                    c.print(view.state());
                }
                Some(_) => c.print("tcg [radius]: the collision shapes within radius game units of the camera"),
            },
            "click" => {
                let xy: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                match xy[..] {
                    [x, y] => clicks.push(Vec2::new(x, y)),
                    _ => c.print("click <x> <y>: fractions of the window"),
                }
            }
            "wheel" => match rest.trim().parse::<i32>() {
                Ok(n) => wheel_steps += n,
                Err(_) => c.print("wheel <steps>: up (further) is positive"),
            },
            // NVForever's own poker table (docs/design/poker.md §6); the console closes so
            // the table opens on the world.
            "poker" => match crate::poker::Casino::from_letter(rest) {
                Some(casino) => {
                    c.print(format!("Opening the poker table at {}", casino.title()));
                    poker.write(crate::poker::OpenPoker { casino, table: None });
                    close(&mut c, &mut next, &mut commands, &roots, (script.as_deref_mut(), Some(&mut sim), crate::script::WorldReach::new(phys.as_deref_mut(), place)));
                    return;
                }
                None => c.print("poker [t|g|u|l|b]: The Tops, Gomorrah, Ultra-Luxe, Lucky 38 or a plain deck"),
            },
            "coc" => match coc(&sim, &play.0, rest) {
                Ok((t, name)) => {
                    c.print(format!("Travelling to {name}"));
                    travel.write(crate::loading::TravelRequest(t));
                }
                Err(e) => c.print(e),
            },
            "cow" | "centeronworld" | "coe" | "centeronexterior" => {
                let words: Vec<&str> = rest.split_whitespace().collect();
                let here = location.as_deref().map_or(play.0.world, |l| l.world);
                let asked = match (matches!(head.to_ascii_lowercase().as_str(), "cow" | "centeronworld"), &words[..]) {
                    (true, [w, x, y]) => world_word(&play.0, w).map(|w| (w, *x, *y)),
                    (true, _) => Err("cow <worldspace> <x> <y>: an exterior cell by its grid square".to_string()),
                    (false, [x, y]) => Ok((here, *x, *y)),
                    (false, _) => Err("coe <x> <y>: an exterior cell of the current worldspace by its grid square".to_string()),
                };
                match asked.and_then(|(w, x, y)| center_on(&play.0, w, x, y)) {
                    Ok((t, name)) => {
                        c.print(format!("Travelling to {name}"));
                        travel.write(crate::loading::TravelRequest(t));
                    }
                    Err(e) => c.print(e),
                }
            }
            _ => match script.as_deref_mut() {
                Some(st) if st.rt.is_some() => {
                    let active_quest = pipboy.as_ref().and_then(|p| p.active_quest(st.rt.as_ref().map(|rt| &rt.game)));
                    st.console.push(ConsoleCall { line, selected: c.selected, active_quest, origin, repl_mode: c.repl_mode });
                    break;
                }
                _ => c.print("Scripts are not running: only cls, tgm and coc work"),
            },
        }
    }
    if c.runs.is_empty() {
        c.batches = 0;
    }
    // Clicks asked by the aid go to [`click`] through the console's queue.
    if !clicks.is_empty() || wheel_steps != 0 {
        commands.insert_resource(AidClicks(std::mem::take(&mut *clicks), wheel_steps));
    }
}

fn overlay_command(word: &str, homes_on: bool) -> bool {
    match word {
        "sethome" | "delhome" | "home" | "back" => homes_on,
        "cls" | "clear" | "clr" | "repl" | "coop.presence" | "coop.ledger" | "rbat" | "setconsoleouputfile"
        | "scof" | "help" | "close" | "editor" | "bat" | "save" | "load" | "saves" | "tcg"
        | "togglecollisiongeometry" | "click" | "wheel" | "poker" | "coc" | "cow" | "centeronworld"
        | "coe" | "centeronexterior" => true,
        _ => false,
    }
}

fn prepend_batch(runs: &mut VecDeque<(String, CommandOrigin)>, lines: &[String], caller: CommandOrigin) {
    let origin = if caller.submitted() { CommandOrigin::Batch } else { CommandOrigin::Programmatic };
    for line in lines.iter().rev() {
        for statement in statements(line).into_iter().rev() {
            runs.push_front((statement, origin));
        }
    }
}

#[cfg(test)]
#[path = "console/itr_console_tests.rs"]
mod itr_console_tests;

/// Clicks the test aid asked for, as window fractions, and wheel steps (up positive).
#[derive(Resource)]
struct AidClicks(Vec<Vec2>, i32);

/// The script frame's answers, and what console-only commands asked of the engine.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn replies(
    mut c: ResMut<Console>,
    script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    play: Res<PlayWorld>,
    (mut travel, mut saves, mut loads, save_cfg, mut exit): (
        MessageWriter<crate::loading::TravelRequest>,
        MessageWriter<crate::save::SaveRequest>,
        MessageWriter<crate::save::LoadRequest>,
        Res<crate::save::SaveConfig>,
        MessageWriter<AppExit>,
    ),
    (mut next, mut commands, roots): (ResMut<NextState<PlayState>>, Commands, Query<Entity, With<ConsoleRoot>>),
    (mut noclip, mut render, mut practice): (ResMut<crate::player::NoClip>, ResMut<RenderToggles>, Option<ResMut<crate::lockpick::PracticeLock>>),
    (mut markers, location, mut phys, mut knocks, mut first): (
        ResMut<crate::location_markers::LocationMarkers>,
        Option<Res<crate::Location>>,
        Option<ResMut<crate::phys::PhysState>>,
        Option<ResMut<Messages<crate::combat::Knockback>>>,
        ResMut<ShowFirstPerson>,
    ),
) {
    let Some(mut st) = script else { return };
    let place = location.as_deref().map(|l| crate::script::Place { play: play.0, worldspace: l.world });
    if let Some(rt) = st.rt.as_mut() {
        use fnv_game::functions::toggles::Toggle;
        let state = |off: bool| if off { "off" } else { "on" };
        for t in std::mem::take(&mut rt.game.toggles.asked) {
            match t {
                Toggle::Collision => {
                    noclip.0 = !noclip.0;
                    c.print(format!("Collision {}", state(noclip.0)));
                }
                Toggle::GodMode => {
                    let on = !crate::combat::god_mode();
                    crate::combat::set_god_mode(on);
                    c.print(format!("God mode {}", state(!on)));
                }
                Toggle::ActorsAI => c.print(format!("Actors' AI {}", state(rt.game.toggles.actors_ai_off))),
                Toggle::Detection => c.print(format!("Detection of the player {}", state(rt.game.toggles.detection_off))),
                Toggle::Scripts => c.print(format!("Scripts {}", state(rt.game.toggles.scripts_off))),
                t => render.0.push(t),
            }
        }
        // The game sees the engine's god mode (tgm, the settings page, `--god`): effects
        // that would damage the player do nothing in it (aid-items.md §3).
        rt.game.toggles.god_mode = crate::combat::god_mode();
    }
    let mut out = std::mem::take(&mut st.console_out);
    // What scripts asked of the engine through console commands (xNVSE's con_QuitGame,
    // con_Save, … in `fnv_extender::nvse_console`), taken as a console line's are.
    if let Some(rt) = st.rt.as_mut().filter(|rt| !rt.game.console_requests.is_empty()) {
        out.push(ConsoleReply { requests: std::mem::take(&mut rt.game.console_requests), ..Default::default() });
    }
    for r in out {
        for l in r.lines {
            c.print(l);
        }
        if let Some(id) = r.select {
            select(&mut c, id, &play.0, &sim, st.rt.as_mut());
        }
        for q in r.requests {
            match q {
                ConsoleRequest::Select(id) => select(&mut c, id.0, &play.0, &sim, st.rt.as_mut()),
                ConsoleRequest::Travel { world, interior, feet, heading_deg, label } => {
                    info!("console: travelling to {label}{}", interior.map_or(String::new(), |i| format!(" (interior {:08X})", i.0)));
                    travel.write(crate::loading::TravelRequest(Travel { world: world.map(|w| w.0), interior: interior.map(|i| i.0), feet, heading_deg, pitch_deg: None }));
                }
                ConsoleRequest::Quit => {
                    info!("console: quit");
                    exit.write(AppExit::Success);
                }
                // The console opens only when no other menu is open, so closing every
                // menu is closing the console [hypothesis: as the original's CloseAllMenus
                // typed into its console].
                ConsoleRequest::CloseMenus => {
                    if c.open {
                        close(&mut c, &mut next, &mut commands, &roots, (Some(&mut st), Some(&mut sim), crate::script::WorldReach::new(phys.as_deref_mut(), place)));
                    }
                }
                ConsoleRequest::Save(name) => match fnv_save::check_manual_name(&name) {
                    Ok(n) => {
                        saves.write(crate::save::SaveRequest { name: n.to_string(), kind: fnv_save::SaveKind::Manual });
                    }
                    Err(e) => c.print(e.to_string()),
                },
                ConsoleRequest::Load(name) => match save_cfg.path_of(if name.is_empty() { fnv_save::QUICK_NAME } else { &name }) {
                    Ok(p) if p.exists() => {
                        c.print(format!("Loading {}", p.display()));
                        loads.write(crate::save::LoadRequest { path: p });
                    }
                    Ok(p) => c.print(format!("No save {}", p.display())),
                    Err(e) => c.print(e),
                },
                // ShowLockPickMenu: the console closes, then the menu opens on the
                // practice lock (`crate::lockpick::PracticeLock`).
                ConsoleRequest::Lockpick(level) => match practice.as_deref_mut() {
                    Some(p) => {
                        p.0 = Some(level);
                        if c.open {
                            close(&mut c, &mut next, &mut commands, &roots, (Some(&mut st), Some(&mut sim), crate::script::WorldReach::new(phys.as_deref_mut(), place)));
                        }
                    }
                    None => c.print("No lockpicking in this run"),
                },
                ConsoleRequest::PlaceMarker { pos, name, color } => {
                    let (world, interior) = location.as_deref().map_or((play.0.world, None), |l| (l.world, l.interior));
                    markers.0.push(crate::location_markers::LocationMarker { pos, name, color, world, interior });
                }
                ConsoleRequest::ClearMarkers => {
                    let n = markers.clear_here(location.as_deref());
                    c.print(format!("{n} location markers cleared"));
                }
                ConsoleRequest::Show1stPerson => {
                    first.0 = !first.0;
                    c.print(format!("First-person model in third person {}", if first.0 { "shown" } else { "hidden" }));
                }
                ConsoleRequest::SetVel { on, axis, speed } => {
                    let line = set_vel(on.0, axis, speed, phys.as_deref_mut(), knocks.as_deref_mut());
                    c.print(line);
                }
            }
        }
    }
    // Keep the details at the top current (health, position change).
    if let (true, Some(id)) = (c.open, c.selected) {
        let text = describe(id, &play.0, &sim, st.rt.as_mut()).join("   ");
        if c.selected_text != text {
            c.selected_text = text;
        }
    }
}

fn select(c: &mut Console, id: u32, d: &PlayData, sim: &SimState, rt: Option<&mut Runtime>) {
    c.selected = Some(id);
    let lines = describe(id, d, sim, rt);
    c.selected_text = lines.join("   ");
    for l in lines {
        c.print(l);
    }
}

/// A record's signature, Editor ID and name (FULL) from the load order's winning copy.
fn record_names(d: &PlayData, id: FormId) -> (String, Option<String>, Option<String>) {
    let Some((_, rec)) = d.lo.winner(id.0) else { return (String::new(), None, None) };
    let sig = String::from_utf8_lossy(&rec.header.sig).to_string();
    let text = fnv_util::text::decode_z;
    let subs = rec.subrecords().unwrap_or_default();
    let get = |want: &[u8; 4]| subs.iter().find(|s| &s.sig == want).map(|s| text(&s.data)).filter(|t| !t.is_empty());
    (sig, get(b"EDID"), get(b"FULL"))
}

/// A cell's name for a save's header: its Editor ID, else its worldspace and grid.
pub fn place_name(d: &PlayData, cell: u32) -> String {
    let (_, e, n) = record_names(d, FormId(cell));
    n.or(e).unwrap_or_else(|| {
        d.index.cells.get(&cell).and_then(|i| Some((i.world?, i.grid?))).map_or_else(
            || FormId(cell).to_string(),
            |(w, (x, y))| format!("{} ({x}, {y})", record_names(d, FormId(w)).1.unwrap_or_else(|| FormId(w).to_string())),
        )
    })
}

/// The player's Extra Console Details tweak: a selected reference's details add its
/// base's model [design: docs/design/tweaks.md].
static MODEL_DETAILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by the Tweaks tab.
pub fn set_model_details(on: bool) {
    MODEL_DETAILS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// A record's model path (MODL), from the load order's winning copy.
fn model_path(d: &PlayData, id: FormId) -> Option<String> {
    let (_, rec) = d.lo.winner(id.0)?;
    let subs = rec.subrecords().unwrap_or_default();
    subs.iter().find(|s| &s.sig == b"MODL").map(|s| fnv_util::text::decode_z(&s.data)).filter(|t| !t.is_empty())
}

/// A reference's details, a line each.
pub fn describe(id: u32, d: &PlayData, sim: &SimState, rt: Option<&mut Runtime>) -> Vec<String> {
    let r = FormId(id);
    if r == FormId::PLAYER_REF {
        return vec![format!("{r} player")];
    }
    let placed = sim.refs.get(r);
    let state = sim.world.peek(r);
    let (rsig, redid, _) = record_names(d, r);
    let edid = redid.or_else(|| placed.and_then(|p| p.edid.clone()));
    let mut out = vec![format!("{r} {rsig}{}", edid.map(|e| format!(" {e}")).unwrap_or_default())];
    let base = state.map(|s| s.base).or(placed.map(|p| p.base));
    if let Some(b) = base {
        let (sig, bedid, name) = record_names(d, b);
        let name = name.map(|n| format!(" \"{n}\"")).unwrap_or_default();
        out.push(format!("base {b} {sig} {}{name}", bedid.unwrap_or_default()));
        if let Some(m) = model_path(d, b).filter(|_| MODEL_DETAILS.load(std::sync::atomic::Ordering::Relaxed)) {
            out.push(format!("model {m}"));
        }
    }
    let cell = state.and_then(|s| s.cell).or(placed.and_then(|p| p.cell));
    let pos = state.map(|s| s.pos).or(placed.map(|p| p.pos));
    if let Some(p) = pos {
        let cell = cell.map(|c| {
            let (_, e, n) = record_names(d, c);
            // An exterior cell rarely has an Editor ID: its worldspace and grid square.
            let grid = d.index.cells.get(&c.0).and_then(|i| Some((i.world?, i.grid?))).map(|(w, (x, y))| {
                let (_, we, _) = record_names(d, FormId(w));
                format!(" {} ({x}, {y})", we.unwrap_or_else(|| FormId(w).to_string()))
            });
            let named = e.map(|e| format!(" {e}")).or(grid).unwrap_or_default();
            format!("{c}{named}{}", n.map(|n| format!(" \"{n}\"")).unwrap_or_default())
        });
        out.push(format!("cell {}  pos {:.0} {:.0} {:.0}", cell.unwrap_or_else(|| "-".into()), p[0], p[1], p[2]));
    }
    if let Some(s) = state {
        out.push(format!("{}{}{}", if s.enabled() { "enabled" } else { "disabled" }, if s.deleted() { ", removed" } else { "" }, if s.count != 1 { format!(", count {}", s.count) } else { String::new() }));
    } else if let Some(p) = placed.filter(|p| sim.forms.item(p.base).is_some()) {
        // Not touched yet: the stack it was placed with.
        let n = sim.forms.placed_count(p.base, p.count);
        if n != 1 {
            out.push(format!("count {n} (as placed)"));
        }
    }
    if let Some(rt) = rt {
        let g = &mut rt.game;
        if let Some(sc) = base.and_then(|b| g.data.script_of_base(b)) {
            out.push(format!("script {sc} {}", g.data.name(sc)));
        }
        let actor = placed.is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE")) || r == FormId::PLAYER_REF;
        if actor {
            let health = fnv_game::functions::actor_value(g, r, fnv_game::actor_values::HEALTH).unwrap_or(0.0);
            let dead = if g.is_dead(r) { ", dead" } else { "" };
            out.push(format!("health {health:.0}{dead}"));
        }
    }
    out
}

/// Where `coc <cell>` goes: the cell's COC spot (interiors and exterior cells alike); an
/// exterior cell with no COCMarkerHeading, XMarker or door into it (FalloutNV's Novac,
/// 0x0008434B [observed: `FalloutNV.esm`, #9268]) goes to its centre on the land or water
/// there, as `cow` does ([`center_on`]; where the original puts the player then is
/// [hypothesis]). A spot outdoors far under the land is taken up to it ([`on_the_land`],
/// #9615). Public for test aids that travel as the console would (nvforever's rtgi live
/// updates).
pub fn coc(sim: &SimState, d: &PlayData, name: &str) -> Result<(Travel, String), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("coc <cell>".into());
    }
    let refs = sim.refs;
    let cell = refs.cell_edids.get(&name.to_ascii_lowercase()).copied().or_else(|| parse_form_id(name).filter(|c| refs.by_cell.contains_key(c))).ok_or_else(|| format!("No cell named {name}"))?;
    let world = refs.cell_world.get(&cell).map(|w| w.0);
    let (feet, heading_deg) = match crate::player::safe::cell_spot(refs, cell.0) {
        Some(spot) => (world.map_or(spot.feet, |w| on_the_land(d, w, spot.feet, name)), spot.heading.to_degrees()),
        None => {
            let centre = world.and_then(|w| {
                let g = refs.world_grid.get(&FormId(w))?.iter().find(|(_, &c)| c == cell).map(|(&g, _)| g)?;
                Some(grid_centre(g, surface_z(d, w, g, [CELL_CENTRE; 2])?))
            });
            (centre.ok_or_else(|| format!("{name} has no marker or door to arrive at"))?, 0.0)
        }
    };
    let t = Travel { world, interior: if world.is_some() { None } else { Some(cell.0) }, feet, heading_deg, pitch_deg: None };
    Ok((t, name.to_string()))
}

/// `feet`, a cell's own spot in `world`, taken straight up to the land or water there when
/// it lies so far under the land that the fall-through rule would take the player standing
/// on it for one who fell (`crate::player::FELL_THROUGH`). A cell's first XMarker need not
/// be a place to stand: players were put at z -26000 in Goodsprings and Mojave Outpost, and
/// the rule lifted them to the land at the same x, y [observed: player reports, #9615; that
/// they came by `coc` is hypothesis]. They arrive there at once instead [design; where the
/// original puts the player then is hypothesis].
fn on_the_land(d: &PlayData, world: u32, feet: [f32; 3], name: &str) -> [f32; 3] {
    let g = [feet[0], feet[1]].map(|v| (v / fnv_world::CELL_SIZE).floor());
    let local = [feet[0] - g[0] * fnv_world::CELL_SIZE, feet[1] - g[1] * fnv_world::CELL_SIZE];
    match surface_z(d, world, (g[0] as i32, g[1] as i32), local) {
        Some(z) if feet[2] < z - crate::player::FELL_THROUGH => {
            info!("console: coc {name}: the cell's spot ({:.0}, {:.0}, {:.0}) is far under the land: arriving on it, z {z:.0}", feet[0], feet[1], feet[2]);
            [feet[0], feet[1], z]
        }
        _ => feet,
    }
}

/// A worldspace by Editor ID (not case sensitive) or FormID.
fn world_word(d: &PlayData, word: &str) -> Result<u32, String> {
    let worlds = &d.index.worldspaces;
    worlds
        .iter()
        .find(|(_, w)| w.edid.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(word)))
        .map(|(&id, _)| id)
        .or_else(|| parse_form_id(word).map(|f| f.0).filter(|f| worlds.contains_key(f)))
        .ok_or_else(|| format!("No worldspace named {word}"))
}

/// `cow <world> <x> <y>` (CenterOnWorld) and `coe <x> <y>` (CenterOnExterior, the current
/// worldspace, the one last walked in from an interior): the player goes to the exterior
/// cell at grid square (x, y) ("moves the player to given exterior grid coordinates"
/// [documented: GECK wiki CenterOnWorld, CenterOnExterior]). Where in the cell is not
/// documented: its centre, on the landscape there [hypothesis] (the run's surface,
/// `crate::smooth_terrain::spec`, as the collision has it), which the arrival rule
/// (physics.md §6.2) then settles as for any travel.
fn center_on(d: &PlayData, world: u32, x: &str, y: &str) -> Result<(Travel, String), String> {
    let grid = |w: &str| w.parse::<i32>().map_err(|_| format!("{w:?} is not a grid number"));
    let g = (grid(x)?, grid(y)?);
    let ws = d.index.worldspaces.get(&world).ok_or_else(|| format!("No worldspace {}", FormId(world)))?;
    let name = format!("{} ({}, {})", ws.edid.clone().unwrap_or_else(|| FormId(world).to_string()), g.0, g.1);
    let z = surface_z(d, world, g, [CELL_CENTRE; 2]).ok_or_else(|| format!("No exterior cell at {name}"))?;
    Ok((Travel { world: Some(world), interior: None, feet: grid_centre(g, z), heading_deg: 0.0, pitch_deg: None }, name))
}

/// The height the player arrives at in `world`'s exterior cell at grid square `g`, `local`
/// units (x, y) from its corner: the landscape there (the run's surface,
/// `crate::smooth_terrain::spec`, as the collision has it), else the worldspace's default
/// land height, raised to the water surface where the cell has water [hypothesis: where the
/// original puts the player is undocumented]. None when the worldspace itself has no cell there.
fn surface_z(d: &PlayData, world: u32, g: (i32, i32), local: [f32; 2]) -> Option<f32> {
    let ws = d.index.worldspaces.get(&world)?;
    // Only a cell the worldspace itself has: physics stands on a worldspace's own land,
    // not its parent's (`PhysState::set_world`).
    let cell = ws.grid.get(&g).and_then(|c| d.index.cells.get(c))?;
    let land = cell.land.and_then(|_| {
        let ids = fnv_world::land_surface::land_ids(g, |n| ws.grid.get(&n).and_then(|c| d.index.cells.get(c)).and_then(|c| c.land));
        fnv_world::land_surface::load_surface(d.lo, d.schema, &ids, crate::smooth_terrain::spec())?.height_at(local[0], local[1])
    });
    // A cell without landscape: the worldspace's default land height.
    let land = land.or(ws.default_land_height).unwrap_or(0.0);
    // Water over the land there: on its surface, not on the bed.
    let water = cell.has_water().then(|| cell.water_height.or(ws.default_water_height)).flatten().filter(|w| w.abs() < 1.0e6);
    Some(water.map_or(land, |w| land.max(w)))
}

/// Half a cell's width: an exterior cell's centre from its corner.
const CELL_CENTRE: f32 = fnv_world::CELL_SIZE / 2.0;

/// The centre of exterior grid square `g` at height `z`, game space.
fn grid_centre(g: (i32, i32), z: f32) -> [f32; 3] {
    [g.0 as f32 * fnv_world::CELL_SIZE + CELL_CENTRE, g.1 as f32 * fnv_world::CELL_SIZE + CELL_CENTRE, z]
}

/// A FormID as the console takes it: hex with or without `0x`, up to eight digits.
pub fn parse_form_id(s: &str) -> Option<FormId> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    (!h.is_empty() && h.len() <= 8 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok().map(FormId)).flatten()
}

fn input_metrics(prompt: &str, layout: Option<&TextLayoutInfo>, inv_scale: f32) -> (f32, f32) {
    if let Some(run) = layout.and_then(|l| l.run_geometry.iter().find(|r| r.section_index == 1)) {
        let chars = prompt.chars().count().max(1) as f32;
        let char_w = (run.bounds.width() / chars).max(1.0);
        return (run.bounds.max.x, char_w);
    }
    let scale = if inv_scale > 0.0 { 1.0 / inv_scale } else { 1.0 };
    let char_w = (INPUT_FONT_PX * 0.6 * scale).max(1.0);
    (prompt.chars().count() as f32 * char_w, char_w)
}

fn input_byte_at_x(local_x_phys: f32, prompt: &str, input: &str, layout: Option<&TextLayoutInfo>, inv_scale: f32) -> usize {
    if input.is_empty() {
        return 0;
    }
    let (prompt_w, char_w) = input_metrics(prompt, layout, inv_scale);
    if local_x_phys <= prompt_w {
        return 0;
    }
    let col = ((local_x_phys - prompt_w) / char_w).round().max(0.0) as usize;
    byte_index_for_char_col(input, col)
}

fn output_pos_at_xy(
    local_phys: Vec2,
    lines: &[String],
    visible: std::ops::Range<usize>,
    layout: Option<&TextLayoutInfo>,
    scroll_char_w: f32,
    inv_scale: f32,
) -> Option<OutputPos> {
    if visible.is_empty() {
        return None;
    }
    let scale = if inv_scale > 0.0 { 1.0 / inv_scale } else { 1.0 };
    let line_h = layout
        .and_then(|l| l.run_geometry.first().map(|r| r.bounds.height()))
        .filter(|&h| h > 1.0)
        .unwrap_or(SCROLL_FONT_PX * 1.25 * scale);
    let row = if local_phys.y <= 0.0 {
        0
    } else {
        (local_phys.y / line_h).floor() as usize
    }
    .min(visible.len() - 1);
    let line_idx = visible.start + row;
    let col_chars = (local_phys.x.max(0.0) / scroll_char_w.max(1.0)).round() as usize;
    let col = byte_index_for_char_col(&lines[line_idx], col_chars);
    Some(OutputPos { line: line_idx, col })
}

fn local_in_node(cursor_phys: Vec2, node: &ComputedNode, tf: &UiGlobalTransform) -> Vec2 {
    let top_left = tf.translation - node.size() * 0.5;
    cursor_phys - top_left
}

/// Resize handle colors (idle vs hovered/dragging) [design].
const RESIZE_IDLE_BG: Color = Color::srgba(1.0, 1.0, 1.0, 0.14);
const RESIZE_ACTIVE_BG: Color = Color::srgba(0.55, 0.85, 1.0, 0.55);

/// Mouse click, double-click, triple-click, drag selection, top-edge resize, and
/// scrollbar drag inside the console panel [design]. Runs before [`click`] so panel
/// interactions never fall through to 3D world picking.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn panel_pointer(
    mouse: crate::pad::ActionButtons<MouseButton>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
    mut c: ResMut<Console>,
    windows: Query<&Window, With<PrimaryWindow>>,
    parts: Query<(&Part, &ComputedNode, &UiGlobalTransform, Option<&TextLayoutInfo>)>,
    resize_bar: Query<(&ComputedNode, &UiGlobalTransform), (With<ResizeHandle>, Without<Part>, Without<ScrollbarTrack>)>,
    scrollbar: Query<(&ComputedNode, &UiGlobalTransform), (With<ScrollbarTrack>, Without<Part>, Without<ResizeHandle>)>,
) {
    if !c.open {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let cursor_phys = window.physical_cursor_position();
    let over_resize = cursor_phys.is_some_and(|p| resize_bar.iter().any(|(n, tf)| n.contains_point(*tf, p)));
    c.resize_hovered = over_resize || matches!(c.drag, Some(DragTarget::Resize { .. }));

    let mouse = mouse.snapshot();
    if !mouse.pressed(MouseButton::Left) && !mouse.just_pressed(MouseButton::Left) {
        if c.drag.is_some() {
            c.end_drag();
        }
        return;
    }
    let Some(cursor_phys) = cursor_phys else { return };
    let pos_logical = window.cursor_position().unwrap_or(cursor_phys / window.scale_factor().max(1.0));

    let mut input_node = None;
    let mut scroll_node = None;
    for (part, node, tf, layout) in &parts {
        match part {
            Part::Input => input_node = Some((node, tf, layout)),
            Part::Scroll => scroll_node = Some((node, tf, layout)),
            Part::Selected => {}
        }
    }
    let prompt = c.prompt_text();
    let scroll_char_w = input_node
        .map(|(n, _, l)| {
            let (_, cw) = input_metrics(prompt, l, n.inverse_scale_factor());
            cw * (SCROLL_FONT_PX / INPUT_FONT_PX)
        })
        .unwrap_or_else(|| {
            let scale = window.scale_factor().max(1.0);
            (SCROLL_FONT_PX * 0.6 * scale).max(1.0)
        });

    if mouse.just_pressed(MouseButton::Left) {
        if over_resize {
            c.drag = Some(DragTarget::resize(pos_logical.y, c.panel_height()));
            return;
        }
        if let Some((node, tf)) = scrollbar.iter().find(|(n, tf)| n.contains_point(**tf, cursor_phys)) {
            let local = local_in_node(cursor_phys, node, tf);
            let frac = local.y / node.size().y.max(1.0);
            c.scroll_to_track_fraction(frac);
            c.drag = Some(DragTarget::Scrollbar);
            return;
        }

        let now = time.elapsed_secs_f64();
        let same_spot = (pos_logical - c.last_click_pos).length() <= MULTI_CLICK_PX;
        let in_window = now - c.last_click_secs <= MULTI_CLICK_SECS;
        c.click_streak = if in_window && same_spot { (c.click_streak % 3) + 1 } else { 1 };
        c.last_click_secs = now;
        c.last_click_pos = pos_logical;
        let streak = c.click_streak;
        let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

        if let Some((node, tf, layout)) = input_node.filter(|(n, tf, _)| n.contains_point(**tf, cursor_phys)) {
            let local = local_in_node(cursor_phys, node, tf);
            let offset = input_byte_at_x(local.x, prompt, &c.input, layout, node.inverse_scale_factor());
            c.select_input_click(offset, streak, shift);
            return;
        }
        if let Some((node, tf, layout)) = scroll_node.filter(|(n, tf, _)| n.contains_point(**tf, cursor_phys)) {
            let local = local_in_node(cursor_phys, node, tf);
            let vis = c.visible_range();
            if let Some(pos) = output_pos_at_xy(local, &c.lines, vis, layout, scroll_char_w, node.inverse_scale_factor()) {
                c.select_output_click(pos, streak, shift);
            } else {
                c.output_sel = None;
                c.output_focused = true;
            }
        }
    } else if mouse.pressed(MouseButton::Left) {
        match c.drag {
            Some(DragTarget::Resize { start_y_bits, start_height_bits }) => {
                let start_y = f32::from_bits(start_y_bits);
                let start_height = f32::from_bits(start_height_bits);
                let desired = start_height + (start_y - pos_logical.y);
                c.set_panel_height(desired, window.height());
            }
            Some(DragTarget::Scrollbar) => {
                if let Some((node, tf)) = scrollbar.iter().next() {
                    let local = local_in_node(cursor_phys, node, tf);
                    let frac = local.y / node.size().y.max(1.0);
                    c.scroll_to_track_fraction(frac);
                }
            }
            Some(DragTarget::Input) => {
                if let Some((node, tf, layout)) = input_node {
                    let local = local_in_node(cursor_phys, node, tf);
                    let offset = input_byte_at_x(local.x, prompt, &c.input, layout, node.inverse_scale_factor());
                    c.drag_input_to(offset);
                }
            }
            Some(DragTarget::Output) => {
                if let Some((node, tf, layout)) = scroll_node {
                    let local = local_in_node(cursor_phys, node, tf);
                    let vis = c.visible_range();
                    if let Some(pos) = output_pos_at_xy(local, &c.lines, vis, layout, scroll_char_w, node.inverse_scale_factor()) {
                        c.drag_output_to(pos);
                    }
                }
            }
            None => {}
        }
    }
}

/// A click in the world picks what is under the pointer.
#[allow(clippy::too_many_arguments)]
fn click(
    mouse: crate::pad::ActionButtons<MouseButton>,
    aid: Option<Res<AidClicks>>,
    mut commands: Commands,
    mut c: ResMut<Console>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    phys: Option<ResMut<PhysState>>,
    visuals: crate::PickVisuals,
    sim: Res<SimState>,
    play: Res<PlayWorld>,
    mut script: Option<ResMut<ScriptState>>,
    panel: Query<(&PointerState, &ComputedNode, &UiGlobalTransform), With<ConsoleRoot>>,
    free_cam: Res<crate::free_cam::FreeCam>,
    (mut wheel, mut wheel_px): (MessageReader<MouseWheel>, Local<f32>),
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    place: crate::activate::PickPlace,
) {
    let mouse = mouse.snapshot();
    // The player's tweak: a click never picks the player [design: docs/design/tweaks.md].
    let skip_player = tweaks.is_some_and(|t| t.console_skips_player);
    let pickable = move |id: u32| !(skip_player && id == FormId::PLAYER_REF.0);
    // Read every frame so a turn made while the console is shut does not count later.
    let mut user_wheel = 0i32;
    for w in wheel.read() {
        match w.unit {
            MouseScrollUnit::Line => user_wheel += w.y.round() as i32,
            MouseScrollUnit::Pixel => {
                *wheel_px += w.y;
                let n = (*wheel_px / WHEEL_PX).trunc();
                *wheel_px -= n * WHEEL_PX;
                user_wheel += n as i32;
            }
        }
    }
    if !c.open {
        return;
    }
    let Ok(window) = windows.single() else { return };
    // A click on the console's own panel (or an active console drag) is never a 3D pick.
    // Over the panel, mouse wheel scrolls the console buffer; above it, wheel steps 3D refs.
    let cursor_phys = window.physical_cursor_position();
    let over_panel = c.drag.is_some()
        || panel.iter().any(|(ps, node, tf)| {
            *ps != PointerState::None || cursor_phys.is_some_and(|p| node.contains_point(*tf, p))
        });
    let mut steps = if over_panel {
        if user_wheel != 0 {
            c.scroll_by_wheel(user_wheel);
        }
        0
    } else {
        user_wheel
    };
    let mut at: Vec<Vec2> = Vec::new();
    if let Some(a) = aid {
        at.extend(a.0.iter().map(|f| Vec2::new(f.x * window.width(), f.y * window.height())));
        steps += a.1;
        commands.remove_resource::<AidClicks>();
    }
    if mouse.just_pressed(MouseButton::Left) && !over_panel {
        at.extend(window.cursor_position());
    }
    let Some(at) = at.last().copied() else {
        // The wheel: up selects the next reference further along the last click's ray,
        // down the next nearer, round to the other end past the last.
        if let Some(id) = c.selected.filter(|_| steps != 0).and_then(|cur| step_along(&c.along, cur, steps)) {
            let n = c.along.len();
            let i = c.along.iter().position(|&a| a == id).unwrap_or(0);
            info!("console: wheel {steps:+} selects {} ({} of {n} along the click)", FormId(id), i + 1);
            select(&mut c, id, &play.0, &sim, script.as_deref_mut().and_then(|s| s.rt.as_mut()));
            c.print(format!("{} of {n} along the click (wheel up: further, down: nearer)", i + 1));
        }
        return;
    };
    let Ok((cam, cam_t)) = camera.single() else { return };
    let Ok(ray) = cam.viewport_to_world(cam_t, at) else { return };
    let (o, d) = (ray.origin, *ray.direction);
    if free_cam.on {
        // The camera is the free camera (`crate::free_cam`): the ray starts there.
        let g = space::to_game(o);
        info!("console: the ray from the free camera at ({:.0}, {:.0}, {:.0})", g[0], g[1], g[2]);
    }
    let Under { hits, bounds, choice, .. } = pick_under(o, d, CLICK_REACH, phys.map(|p| p.into_inner()), &visuals, pickable, place.get(&sim));
    match choice {
        // Clicking the selected reference again unselects it.
        Some(p) if c.selected == Some(p.form_id) => {
            info!("console: unselected {}", FormId(p.form_id));
            c.selected = None;
            c.selected_text.clear();
            c.along.clear();
            c.print(format!("Unselected {}", FormId(p.form_id)));
        }
        Some(p) => {
            let refs = hits.iter().filter_map(|&(id, d)| Some((id?, d)));
            c.along = along_ray(p.form_id, refs, bounds.iter().copied().filter(|&(_, d)| d <= CLICK_REACH));
            info!("console: picked {} at {:.0} by {:?}; {} along the ray", FormId(p.form_id), p.distance, p.source, c.along.len());
            select(&mut c, p.form_id, &play.0, &sim, script.as_deref_mut().and_then(|s| s.rt.as_mut()));
            let n = c.along.len();
            if n > 1 {
                c.print(format!("{n} references along the click: the mouse wheel selects the next further (up) or nearer (down)"));
            }
        }
        None => {
            c.along.clear();
            c.print("Nothing there to select");
        }
    }
}

/// What a click's ray met ([`pick_under`]).
pub struct Under {
    /// The reference picked: the crosshair's rule (`activate::pick::choose`).
    pub picked: Option<u32>,
    choice: Option<pick::Pick>,
    /// Every collision hit along the ray, walls too (reference, distance), nearest first.
    hits: Vec<(Option<u32>, f32)>,
    /// The drawn references whose render bounds the ray enters (reference, distance).
    bounds: Vec<(u32, f32)>,
}

/// The reference a ray from `o` along `d` (Bevy space) picks within `reach` game units:
/// the first collision hit, else the render bounds it enters, as the console's click and
/// the crosshair pick. With `place` (a seamless door holds a second place live,
/// [`crate::activate::PickPlace`]) only the current place's render bounds count, as for
/// the crosshair; the collision hits are the current place's physics world's alone.
pub fn pick_under(o: Vec3, d: Vec3, reach: f32, phys: Option<&mut PhysState>, visuals: &crate::PickVisuals, pickable: impl Fn(u32) -> bool + Copy, place: Option<crate::activate::InPlace>) -> Under {
    let (eye, dir) = (space::to_game(o), {
        let p = space::to_game(o + d);
        let e = space::to_game(o);
        [p[0] - e[0], p[1] - e[1], p[2] - e[2]]
    });
    // Every collision hit along the ray, walls too: the first is the crosshair's hit, the
    // rest what the wheel steps to behind it.
    let hits: Vec<(Option<u32>, f32)> = phys
        .map(|p| {
            let mut filter = Filter::default();
            filter.exclude_layers.insert(layers::TRIGGER);
            p.ray_all(eye, dir, reach, filter)
        })
        .unwrap_or_default()
        .into_iter()
        .map(|h| {
            let form_id = match h.owner {
                Owner::Ref { form_id, .. } | Owner::Actor { form_id, .. } => Some(form_id),
                _ => None,
            };
            (form_id, h.distance)
        })
        .collect();
    let hit = hits.iter().find(|(f, _)| f.is_none_or(pickable)).map(|&(form_id, distance)| RayHit { form_id, distance });
    let bounds: Vec<(u32, f32)> = visuals
        .iter()
        .filter(|(r, _, _, v)| v.get() && place.is_none_or(|p| p.holds(r.0)))
        .filter_map(|(r, aabb, gt, _)| {
            let t = gt.affine();
            let (ce, he) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
            Some((r.0, pick::ray_box(o, d, &t, ce, he)?))
        })
        .collect();
    let choice = pick::choose(hit, bounds.iter().copied(), reach, pickable);
    Under { picked: choice.as_ref().map(|p| p.form_id), choice, hits, bounds }
}

/// The references a click's ray passes through, nearest first: those its collision
/// hits (at the hit) and those whose render bounds it enters (at the entry, for one with
/// no collision hit; a box is looser than the shape in it). `picked`, the clicked one,
/// is always among them.
fn along_ray(picked: u32, collision: impl IntoIterator<Item = (u32, f32)>, bounds: impl IntoIterator<Item = (u32, f32)>) -> Vec<u32> {
    let mut at: Vec<(u32, f32)> = Vec::new();
    let put = |list: &mut Vec<(u32, f32)>, id: u32, d: f32, replace: bool| match list.iter_mut().find(|e| e.0 == id) {
        Some(e) if replace => e.1 = e.1.min(d),
        Some(_) => {}
        None => list.push((id, d)),
    };
    for (id, d) in collision {
        put(&mut at, id, d, true);
    }
    let hit_by_collision = at.len();
    for (id, d) in bounds {
        let replace = !at[..hit_by_collision].iter().any(|e| e.0 == id);
        put(&mut at, id, d, replace);
    }
    at.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let mut ids: Vec<u32> = at.into_iter().map(|e| e.0).collect();
    if !ids.contains(&picked) {
        ids.insert(0, picked);
    }
    ids
}

/// The reference `by` steps from `current` along `along` (positive: further), round to
/// the other end past either end; `None` when `current` is not on it.
fn step_along(along: &[u32], current: u32, by: i32) -> Option<u32> {
    let i = along.iter().position(|&id| id == current)?;
    let n = along.len() as i64;
    Some(along[(i as i64 + by as i64).rem_euclid(n) as usize])
}

fn console_root_node(soft_keyboard: bool, panel_height_px: f32) -> Node {
    let mut node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        padding: UiRect {
            top: Val::Px(0.0),
            left: Val::Px(8.0),
            right: Val::Px(8.0),
            bottom: Val::Px(8.0),
        },
        row_gap: Val::Px(4.0),
        overflow: Overflow::clip(),
        ..default()
    };
    if soft_keyboard {
        // Keep the console input clear of the bottom ~50% on-screen keyboard on Android.
        node.top = Val::Percent(4.0);
        node.max_height = Val::Percent(42.0);
    } else {
        node.bottom = Val::Px(0.0);
        node.height = Val::Px(panel_height_px);
    }
    node
}

fn spawn(commands: &mut Commands, shadow: bool, panel_height_px: f32, repl_mode: bool) {
    let font = |size: f32| TextFont { font_size: FontSize::Px(size), ..default() };
    // The player's tweak: the scrollback a darker green over a faint shadow [design: docs/design/tweaks.md].
    let green = if shadow { Color::srgb(0.6, 0.85, 0.6) } else { Color::srgb(0.75, 1.0, 0.75) };
    let shade = TextShadow { offset: Vec2::splat(1.5), color: Color::srgba(0.0, 0.0, 0.0, if shadow { 0.8 } else { 0.0 }) };
    let fixed_row = || Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..default() };
    let initial_prompt = if repl_mode { REPL_PROMPT_TEXT } else { PROMPT_TEXT };
    let initial_prompt_color = if repl_mode { REPL_PROMPT_COLOR } else { DEFAULT_PROMPT_COLOR };
    commands.spawn((
        ConsoleRoot,
        PointerState::None,
        console_root_node(cfg!(target_os = "android"), panel_height_px),
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.72)),
        GlobalZIndex(120),
        children![
            // Top-edge drag handle to resize the console panel smoothly.
            (
                ResizeHandle,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(RESIZE_HANDLE_PX),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(RESIZE_IDLE_BG),
            ),
            // The details of the selected reference, over the scrollback.
            (Part::Selected, fixed_row(), Text::new(""), font(15.0), TextColor(Color::srgb(1.0, 0.95, 0.6))),
            // Scrollback buffer alongside its right-edge scroll indicator / scrollbar.
            (
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(6.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                children![
                    (
                        Part::Scroll,
                        Node {
                            flex_grow: 1.0,
                            flex_shrink: 1.0,
                            min_width: Val::Px(0.0),
                            ..default()
                        },
                        Text::new(""),
                        font(SCROLL_FONT_PX),
                        TextColor(green),
                        shade,
                        children![
                            (ScrollSpan::Before, TextSpan::new(""), font(SCROLL_FONT_PX), TextColor(green), shade),
                            (ScrollSpan::Selected, TextSpan::new(""), font(SCROLL_FONT_PX), TextColor(SEL_FG), TextBackgroundColor(SEL_BG)),
                            (ScrollSpan::After, TextSpan::new(""), font(SCROLL_FONT_PX), TextColor(green), shade),
                        ],
                    ),
                    (
                        ScrollbarTrack,
                        Node {
                            width: Val::Px(8.0),
                            height: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.08)),
                        children![(
                            ScrollbarThumb,
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                width: Val::Percent(100.0),
                                top: Val::Percent(0.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.75, 0.9, 0.75, 0.45)),
                            Visibility::Hidden,
                        )],
                    ),
                ],
            ),
            (
                Part::Input,
                fixed_row(),
                Text::new(""),
                font(INPUT_FONT_PX),
                TextColor(Color::WHITE),
                children![
                    (InputSpan::Prompt, TextSpan::new(initial_prompt), font(INPUT_FONT_PX), TextColor(initial_prompt_color)),
                    (InputSpan::Before, TextSpan::new(""), font(INPUT_FONT_PX), TextColor(Color::WHITE)),
                    (InputSpan::Selected, TextSpan::new(""), font(INPUT_FONT_PX), TextColor(SEL_FG), TextBackgroundColor(SEL_BG)),
                    (InputSpan::Caret, TextSpan::new("|"), font(INPUT_FONT_PX), TextColor(Color::WHITE)),
                    (InputSpan::After, TextSpan::new(""), font(INPUT_FONT_PX), TextColor(Color::WHITE)),
                ],
            ),
        ],
    ));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    c: Res<Console>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut roots: Query<&mut Node, (With<ConsoleRoot>, Without<ScrollbarThumb>)>,
    mut resize_bars: Query<&mut BackgroundColor, With<ResizeHandle>>,
    mut thumbs: Query<(&mut Node, &mut Visibility), (With<ScrollbarThumb>, Without<ConsoleRoot>)>,
    mut selected_texts: Query<(&Part, &mut Text)>,
    mut input_spans: Query<(&InputSpan, &mut TextSpan, &mut TextColor), Without<ScrollSpan>>,
    mut scroll_spans: Query<(&ScrollSpan, &mut TextSpan), Without<InputSpan>>,
    time: Res<Time<Real>>,
) {
    if !c.open {
        return;
    }
    if !cfg!(target_os = "android") {
        let mut h = c.panel_height();
        if let Ok(w) = windows.single() {
            if w.height().is_finite() {
                let max_h = (w.height() * PANEL_MAX_FRAC).max(PANEL_MIN_PX);
                h = h.clamp(PANEL_MIN_PX, max_h);
            }
        }
        for mut node in &mut roots {
            let want = Val::Px(h);
            if node.height != want {
                node.height = want;
            }
        }
    }
    let handle_color = if c.resize_hovered { RESIZE_ACTIVE_BG } else { RESIZE_IDLE_BG };
    for mut bg in &mut resize_bars {
        if bg.0 != handle_color {
            bg.0 = handle_color;
        }
    }
    let geom = scrollbar_geometry(c.lines.len(), c.visible_lines(), c.scroll);
    for (mut node, mut vis) in &mut thumbs {
        match geom {
            Some((top_pct, height_pct)) => {
                if *vis != Visibility::Inherited {
                    *vis = Visibility::Inherited;
                }
                let want_top = Val::Percent(top_pct);
                let want_h = Val::Percent(height_pct);
                if node.top != want_top {
                    node.top = want_top;
                }
                if node.height != want_h {
                    node.height = want_h;
                }
            }
            None => {
                if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }

    let blink_on = time.elapsed_secs().fract() < 0.5;
    for (part, mut t) in &mut selected_texts {
        if *part == Part::Selected {
            let want = if c.selected.is_some() {
                c.selected_text.as_str()
            } else {
                "Click something to select it"
            };
            if t.0 != want {
                t.0 = want.to_string();
            }
        }
    }

    let (scroll_before, scroll_sel, scroll_after) = c.scroll_display_parts();
    for (span, mut t) in &mut scroll_spans {
        let want = match span {
            ScrollSpan::Before => scroll_before.as_str(),
            ScrollSpan::Selected => scroll_sel.as_str(),
            ScrollSpan::After => scroll_after.as_str(),
        };
        if t.0 != want {
            t.0 = want.to_string();
        }
    }

    let prompt = c.prompt_text();
    let prompt_color = if c.repl_mode { REPL_PROMPT_COLOR } else { DEFAULT_PROMPT_COLOR };
    let (in_before, in_sel, in_after, show_caret) = c.input_display_parts();
    for (span, mut t, mut color) in &mut input_spans {
        match span {
            InputSpan::Prompt => {
                if t.0 != prompt {
                    t.0 = prompt.to_string();
                }
                if color.0 != prompt_color {
                    color.0 = prompt_color;
                }
            }
            InputSpan::Before => {
                if t.0 != in_before {
                    t.0 = in_before.to_string();
                }
            }
            InputSpan::Selected => {
                if t.0 != in_sel {
                    t.0 = in_sel.to_string();
                }
            }
            InputSpan::Caret => {
                let want = if show_caret { "|" } else { "" };
                if t.0 != want {
                    t.0 = want.to_string();
                }
                let want_color = Color::srgba(1.0, 1.0, 1.0, if blink_on { 1.0 } else { 0.0 });
                if color.0 != want_color {
                    color.0 = want_color;
                }
            }
            InputSpan::After => {
                if t.0 != in_after {
                    t.0 = in_after.to_string();
                }
            }
        }
    }
}

/// A box around the selected reference's drawn parts while the console is open.
fn outline(c: Res<Console>, visuals: crate::PickVisuals, mut gizmos: Gizmos) {
    let (true, Some(id)) = (c.open, c.selected) else { return };
    for (r, aabb, gt, v) in &visuals {
        if r.0 != id || !v.get() {
            continue;
        }
        let local = Transform::from_translation(Vec3::from(aabb.center)).with_scale(Vec3::from(aabb.half_extents) * 2.0);
        gizmos.cube(gt.mul_transform(local), Color::srgb(1.0, 0.85, 0.2));
    }
}

// ---- `help <text>`: every record by Editor ID and name ----

/// One record for the search.
#[derive(Debug, Clone)]
pub struct Found {
    pub id: FormId,
    pub sig: [u8; 4],
    pub edid: Option<String>,
    pub name: Option<String>,
}

/// Placed records: searched only when they have an Editor ID (from the reference table),
/// so the search does not read a million references.
const PLACED: [&[u8; 4]; 14] = [b"REFR", b"ACHR", b"ACRE", b"PGRE", b"PMIS", b"PBEA", b"PFLA", b"PCBE", b"PARW", b"PBAR", b"PHZD", b"NAVM", b"NAVI", b"LAND"];

/// Every record's Editor ID and name, read once on a thread when the console first opens.
#[derive(Resource, Default)]
pub struct SearchIndex {
    building: Option<std::sync::Mutex<std::sync::mpsc::Receiver<Vec<Found>>>>,
    pub ready: Option<Vec<Found>>,
    /// Searches asked for before it was ready.
    waiting: Vec<String>,
}

impl SearchIndex {
    fn start(&mut self, d: &PlayData, refs: &'static fnv_sim::RefTable) {
        if self.ready.is_some() || self.building.is_some() {
            return;
        }
        let lo = d.lo;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let all = read_records(lo, refs);
            info!("console: search index of {} records in {:.2} s", all.len(), t0.elapsed().as_secs_f64());
            let _ = tx.send(all);
        });
        self.building = Some(std::sync::Mutex::new(rx));
    }
}

fn read_records(lo: &fnv_esm::LoadOrder<'_>, refs: &fnv_sim::RefTable) -> Vec<Found> {
    let text = |b: &[u8]| fnv_util::text::decode_z(b).trim().to_string();
    let mut out: Vec<Found> = lo
        .index
        .keys()
        .filter_map(|&id| {
            let (_, rec) = lo.winner(id)?;
            let sig = rec.header.sig;
            if PLACED.contains(&&sig) {
                return None;
            }
            let subs = rec.subrecords().ok()?;
            let get = |want: &[u8; 4]| subs.iter().find(|s| &s.sig == want).map(|s| text(&s.data)).filter(|t| !t.is_empty());
            Some(Found { id: FormId(id), sig, edid: get(b"EDID"), name: get(b"FULL") })
        })
        .collect();
    out.extend(refs.edids.values().filter_map(|&r| {
        let p = refs.get(r)?;
        Some(Found { id: r, sig: p.sig, edid: p.edid.clone(), name: None })
    }));
    out.sort_by(|a, b| a.sig.cmp(&b.sig).then_with(|| a.name.cmp(&b.name)).then(a.id.cmp(&b.id)));
    out
}

/// The search terms of `help`: a `"quoted phrase"` is one term, other words one each.
/// Lower case: the search is not case sensitive.
pub fn query_terms(text: &str) -> Vec<String> {
    words(text).into_iter().map(|w| w.trim_matches('"').to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// Whether every term is in the record's name or Editor ID. An Editor ID has no spaces, so
/// a phrase matches it with its spaces left out (`varmint rifle` finds `WeapNVVarmintRifle`).
pub fn matches(f: &Found, terms: &[String]) -> bool {
    let name = f.name.as_deref().map(str::to_lowercase).unwrap_or_default();
    let edid = f.edid.as_deref().map(str::to_lowercase).unwrap_or_default();
    terms.iter().all(|t| name.contains(t.as_str()) || edid.contains(&t.replace(' ', "")))
}

fn matching_functions(table: &fnv_script::FunctionTable, terms: &[String]) -> Vec<String> {
    let has = |n: &str, t: &str| n.to_lowercase().contains(&t.replace(' ', ""));
    let mut v: Vec<String> = table.functions.values().filter(|f| terms.iter().all(|t| has(&f.name, t) || f.aliases.iter().any(|a| has(a, t)))).map(|f| f.name.clone()).collect();
    v.sort_unstable();
    v
}

fn print_records(c: &mut Console, ix: &[Found], terms: &[String], asked: &str) {
    let hits: Vec<&Found> = ix.iter().filter(|f| matches(f, terms)).collect();
    if hits.is_empty() {
        c.print(format!("No record named like {asked}"));
        return;
    }
    c.print(format!("{} record(s) match {asked}:", hits.len()));
    for f in hits.iter().take(HELP_RECORDS) {
        let name = f.name.as_deref().map(|n| format!(" \"{n}\"")).unwrap_or_default();
        c.print(format!("{} {} {}{name}", f.id, String::from_utf8_lossy(&f.sig), f.edid.as_deref().unwrap_or("-")));
    }
    if hits.len() > HELP_RECORDS {
        c.print(format!("... {} more: narrow the search (\"a phrase\", or more words)", hits.len() - HELP_RECORDS));
    }
}

/// The index came in: answer the searches that waited for it.
fn search_ready(mut index: ResMut<SearchIndex>, mut c: ResMut<Console>) {
    let got = index.building.as_ref().and_then(|rx| rx.lock().ok().and_then(|r| r.try_recv().ok()));
    let Some(all) = got else { return };
    index.building = None;
    for q in std::mem::take(&mut index.waiting) {
        print_records(&mut c, &all, &query_terms(&q), &q);
    }
    index.ready = Some(all);
}

// ---- the script side: run in the script frame (`crate::script::run_scripts`) ----

/// Split a line into words; `"…"` keeps spaces, commas separate as spaces do.
pub fn words(line: &str) -> Vec<String> {
    fnv_game::functions::console::words(line)
}

/// A form by name as the console takes it: `player`, an Editor ID (a reference's first),
/// a FormID with or without `0x`.
fn form(rt: &Runtime, s: &str) -> Result<FormId, String> {
    let g = &rt.game;
    fnv_game::runner::resolve(g, s).or_else(|e| parse_form_id(s).ok_or(e))
}

/// Run one console line in the script frame.
pub(crate) fn run_call(rt: &mut Runtime, call: &ConsoleCall) -> ConsoleReply {
    if call.origin.submitted() {
        fnv_game::functions::console::itr_console_command(&mut rt.game, &call.line, call.selected.map(FormId), true);
    }
    match run_line(rt, call) {
        Ok(r) => r,
        Err(e) => ConsoleReply { lines: vec![e], ..Default::default() },
    }
}

fn run_line(rt: &mut Runtime, call: &ConsoleCall) -> Result<ConsoleReply, String> {
    let line = call.line.trim();
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    let (word, expression) = line.split_at(end);
    if word.eq_ignore_ascii_case("eval") {
        let expression = expression.trim();
        let ctx = fnv_game::game::RunCtx { self_ref: call.selected.map(FormId), ..Default::default() };
        let value = rt.game.eval_console_expression(expression, ctx)?;
        return Ok(ConsoleReply { lines: vec![format!("{expression} >> {value}")], ..Default::default() });
    }
    let w = words(line);
    let Some(first) = w.first() else { return Ok(ConsoleReply::default()) };
    let (on_name, func) = if first.parse::<f64>().is_ok() {
        (None, first.clone())
    } else {
        match first.rsplit_once('.') {
            Some((r, f)) if !r.is_empty() && !f.is_empty() => (Some(r.to_string()), f.to_string()),
            _ => (None, first.clone()),
        }
    };
    let args = &w[1..];
    // Words of the console's own for functions the catalogue gives no alias
    // [hypothesis: `tai` is the word players type for the AI toggle; not in the catalogue].
    let func = match func.to_ascii_lowercase().as_str() {
        "tai" => "ToggleActorsAI".to_string(),
        _ => func,
    };
    let selected = call.selected.map(FormId);
    // Persistent console declarations, `let` statements, and lines starting with a
    // console local go directly to the script compiler so locals persist across lines
    // and print their results transparently (docs/design/console.md).
    if on_name.is_none()
        && (fnv_script::compile::parse::DeclType::from_word(&func).is_some()
            || func.eq_ignore_ascii_case("let")
            || rt.game.has_console_local(&func))
    {
        return compiled(&mut rt.game, call, selected);
    }
    if on_name.is_none() {
        if let Some(lines) = crate::codemods::console_command(rt, &func, args) {
            return Ok(ConsoleReply { lines, ..Default::default() });
        }
    }
    if let Some(n) = &on_name {
        if rt.game.has_console_local(n) {
            if let Some((name, run)) = fnv_game::functions::console::lookup_word(&rt.game.data.table, &func) {
                let on = rt.game.console_local_ref(n).ok_or_else(|| format!("{name}: console local {n} holds no reference"))?;
                let g = &mut rt.game;
                let console_ctx = ConsoleCtx { on: Some(on), active_quest: call.active_quest.map(FormId) };
                let r = run(g, &console_ctx, args);
                let requests = std::mem::take(&mut g.console_requests);
                let lines = r.map_err(|e| format!("{name}: {e}"))?;
                return Ok(ConsoleReply { lines, requests, ..Default::default() });
            }
            return compiled(&mut rt.game, call, selected);
        }
    }
    let on = match &on_name {
        Some(n) => match form(rt, n) {
            Ok(id) => Some(id),
            Err(_) => return compiled(&mut rt.game, call, selected),
        },
        None => selected,
    };
    let g = &mut rt.game;
    let console_ctx = ConsoleCtx { on, active_quest: call.active_quest.map(FormId) };
    // `AdvancePCLevel` (`AdvLevel`): the catalogue gives it neither an opcode nor the
    // console category, so the console knows it by name; the console closes so the
    // level-up menu it opens is on top [design].
    if on_name.is_none() && (func.eq_ignore_ascii_case("AdvancePCLevel") || func.eq_ignore_ascii_case("AdvLevel")) {
        let level = fnv_game::levelup::advance(g);
        return Ok(ConsoleReply { lines: vec![format!("AdvancePCLevel >> level {level}")], requests: vec![ConsoleRequest::CloseMenus], ..Default::default() });
    }
    // `SetGameDifficulty` / `GetGameDifficulty` (JIP: the catalogue gives them no
    // opcode, so the console knows them by name): the settings page's level
    // (`crate::difficulty`, docs/spec-notes/difficulty.md §4).
    if on_name.is_none() && func.eq_ignore_ascii_case("SetGameDifficulty") {
        let code = args.first().and_then(|a| a.parse::<f64>().ok()).ok_or("SetGameDifficulty <0-4>")?;
        let d = fnv_game::difficulty::Difficulty::from_code(code as i64).ok_or("SetGameDifficulty: 0 (Very Easy) to 4 (Very Hard)")?;
        crate::difficulty::set_level(d);
        let line = g.set_difficulty(d);
        info!("{line}");
        return Ok(ConsoleReply { lines: vec![format!("SetGameDifficulty >> {} ({})", d.name(), d.code())], ..Default::default() });
    }
    if on_name.is_none() && func.eq_ignore_ascii_case("GetGameDifficulty") {
        return Ok(ConsoleReply { lines: vec![format!("GetGameDifficulty >> {:.2}", g.difficulty.code() as f64)], ..Default::default() });
    }
    // The `set <variable> to <value>` statement: keep plain literal assignments to
    // globals or selected-reference script variables on the direct path; route console
    // locals and expressions through the compiler.
    if on_name.is_none() && func.eq_ignore_ascii_case("set") {
        let literal = args.len() == 3
            && args[1].eq_ignore_ascii_case("to")
            && !g.has_console_local(&args[0])
            && !g.has_console_local(&args[2])
            && (args[2].parse::<f64>().is_ok() || !fnv_game::functions::console::has_expression_operator(&args[2]));
        if !literal {
            return compiled(g, call, on);
        }
        let lines = fnv_game::functions::console::set_statement(g, &console_ctx, args)?;
        return Ok(ConsoleReply { lines, ..Default::default() });
    }
    // A console-only command (numbered from `CONSOLE_OPCODE_BASE`) that prints lines,
    // registered by name in `fnv_game::functions::console`; the others go through
    // `Game::call_function` as every function does.
    let console_fn = fnv_game::functions::console::lookup_word(&g.data.table, &func);
    if let Some((name, run)) = console_fn {
        if !call.repl_mode || !fnv_game::functions::console::has_expression_operator(line) {
            let r = run(g, &console_ctx, args);
            let requests = std::mem::take(&mut g.console_requests);
            let lines = r.map_err(|e| format!("{name}: {e}"))?;
            return Ok(ConsoleReply { lines, requests, ..Default::default() });
        }
    }
    let tai_alias = on_name.is_none() && args.is_empty() && func.eq_ignore_ascii_case("ToggleActorsAI");
    if call.repl_mode && !tai_alias {
        return compiled(g, call, on);
    }
    if let Some(result) = rt.codemods.as_deref().and_then(|mods| mods.call(g, &func, args, on)) {
        return result.map(|line| ConsoleReply { lines: vec![line], ..Default::default() });
    }
    // Decide before calling any host function so a runtime failure never retries a side effect.
    let explicit_compiler = fnv_game::functions::console::call_has_expression(g, line, &func, args)
        || args.iter().any(|a| g.has_console_local(a))
        || g.data.table.unnumbered.contains_key(&func.to_ascii_lowercase());
    let unknown_command = g.data.table.by_name(&func).is_none();
    if explicit_compiler || unknown_command {
        return match compiled(g, call, on) {
            Err(err)
                if !explicit_compiler
                    && err
                        .strip_prefix("unknown function: ")
                        .is_some_and(|name| name.eq_ignore_ascii_case(first) || name.eq_ignore_ascii_case(&func)) =>
            {
                Err(format!("Script command \"{func}\" not found."))
            }
            other => other,
        };
    }
    let asked = g.toggles.asked.len();
    let called = fnv_game::functions::console::call_words(g, on, &func, args, "console")?;
    let (fname, v) = (called.name, called.value);
    // A function of a system not built says so instead of its 0.
    if let Some(why) = called.stub {
        return Ok(ConsoleReply { lines: vec![format!("{fname}: not built ({why})")], ..Default::default() });
    }
    // A toggle: [`replies`] prints its new state.
    if g.toggles.asked.len() > asked {
        return Ok(ConsoleReply::default());
    }
    let name = |r: FormId| if r == FormId::PLAYER_REF { "player".to_string() } else { g.data.name(r) };
    let shown = match v {
        Value::Num(n) => format!("{n:.2}"),
        Value::Ref(0) => "none".to_string(),
        Value::Ref(r) => format!("{} {}", FormId(r), name(FormId(r))),
    };
    let on_text = on.map(|r| format!(" on {}", name(r))).unwrap_or_default();
    Ok(ConsoleReply { lines: vec![format!("{fname}{on_text} >> {shown}")], ..Default::default() })
}

/// Run a statement, declaration, or expression through the script compiler with
/// persistent console locals and transparent result printing
/// (`Game::run_console_line`, docs/design/console.md).
fn compiled(g: &mut fnv_game::Game, call: &ConsoleCall, on: Option<FormId>) -> Result<ConsoleReply, String> {
    let asked = g.toggles.asked.len();
    let ctx = fnv_game::game::RunCtx { self_ref: on, ..Default::default() };
    let res = g.run_console_line_with_repl(&call.line, ctx, call.repl_mode)?;
    if g.toggles.asked.len() > asked {
        return Ok(ConsoleReply::default());
    }
    let reply = match res.value {
        Some(v) => format!("{} >> {v}", call.line.trim()),
        None => format!("{} >> ran", call.line.trim()),
    };
    let mut lines = vec![reply];
    lines.extend(res.warnings);
    Ok(ConsoleReply { lines, ..Default::default() })
}

/// [design, #2403] Synthetic logical/ineffective states for detector regressions.
#[cfg(feature = "report-test-support")]
#[doc(hidden)]
pub fn report_progress_fixture(step: usize) -> Console {
    let mut c = Console { open: true, ..Default::default() };
    if step >= 1 {
        c.input = "synthetic".into();
    }
    if step >= 2 {
        c.recall = Some(0);
    }
    if step >= 3 {
        c.scroll = 1;
    }
    if step >= 4 {
        c.selected = Some(42);
    }
    if step >= 5 {
        c.lines.push("Synthetic result".into());
    }
    c.auto_output_done = step >= 6;
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tweaks_count_repeats_and_stamp_lines() {
        let mut c = Console { compress_repeats: true, ..Default::default() };
        for _ in 0..3 {
            c.print("same");
        }
        c.print("other");
        c.print("same");
        assert_eq!(c.lines, ["same -#3", "other", "same"]);
        assert_eq!(stamp(75), "[01:15] ");
        assert_eq!(stamp(3725), "[1:02:05] ");
        let mut c = Console { timestamps: true, ..Default::default() };
        c.print("x");
        assert!(c.lines[0].starts_with('[') && c.lines[0].ends_with("] x"));
    }

    #[test]
    fn rbat_and_scof_write_plain_names_in_nvforevers_folder_only() {
        let home = std::path::Path::new("home");
        assert_eq!(own_file("mine", Some(home)), Ok(home.join("mine.txt")));
        assert_eq!(own_file("\"log.log\"", Some(home)), Ok(home.join("log.log")));
        for bad in ["", "..\\up", "a/b", "C:x", ".hidden"] {
            assert!(own_file(bad, Some(home)).is_err(), "{bad}");
        }
        assert!(own_file("mine", None).is_err());
    }

    #[test]
    fn set_vel_without_physics_says_so() {
        assert_eq!(set_vel(0x14, 'Z', 300.0, None, None), "SetVel: no physics in this run");
    }

    #[test]
    fn set_vel_rejects_non_finite_and_clamps_finite_knockback() {
        let mut phys = PhysState::default();
        let mut ch = phys.world.add_character(0x14, fnv_phys::CharacterParams::default(), [0.0; 3]);
        ch.grounded = true;
        phys.player = Some(ch);
        let mut knocks = Messages::<crate::combat::Knockback>::default();

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let reply = set_vel(0x14, 'X', bad, Some(&mut phys), Some(&mut knocks));
            assert_eq!(reply, "SetVel: speed must be finite");
            let reply_z = set_vel(0x14, 'Z', bad, Some(&mut phys), Some(&mut knocks));
            assert_eq!(reply_z, "SetVel: speed must be finite");
        }
        assert!(knocks.drain().next().is_none(), "non-finite SetVel must emit no knockback");
        assert_eq!(phys.player.as_ref().unwrap().vertical_speed, 0.0);
        assert!(phys.player.as_ref().unwrap().grounded);

        // Huge finite X push is clamped to MAX_CHAR_SPEED and retains SET_VEL_SECS knockback.
        let reply_x = set_vel(0x14, 'X', 90_000.0, Some(&mut phys), Some(&mut knocks));
        assert!(reply_x.contains("5000 units/s"), "{reply_x}");
        let pushed: Vec<_> = knocks.drain().collect();
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0].dir, [1.0, 0.0]);
        assert_eq!(pushed[0].speed, fnv_phys::MAX_CHAR_SPEED);
        assert_eq!(pushed[0].secs, SET_VEL_SECS);

        // Huge finite Z is clamped to MAX_CHAR_SPEED and lifts off ground.
        let reply_z = set_vel(0x14, 'Z', 90_000.0, Some(&mut phys), Some(&mut knocks));
        assert!(reply_z.contains("5000 units/s"), "{reply_z}");
        assert_eq!(phys.player.as_ref().unwrap().vertical_speed, fnv_phys::MAX_CHAR_SPEED);
        assert!(!phys.player.as_ref().unwrap().grounded);
    }

    #[test]
    fn batch_files_are_found_in_the_first_folder_that_has_them() {
        let base = std::env::temp_dir().join(format!("nvf-bat-{}", std::process::id()));
        let (home, game) = (base.join("home"), base.join("game"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("setup.txt"), "tgm\r\n\r\n  player.additem f 100 \nbat more\n").unwrap();
        std::fs::write(home.join("other.bat"), "tcl").unwrap();
        let roots = [home.clone(), game.clone()];
        let (path, lines) = batch_lines("setup", &roots).unwrap();
        assert_eq!(path, game.join("setup.txt"));
        assert_eq!(lines, ["tgm", "player.additem f 100", "bat more"]);
        assert_eq!(batch_lines("\"other.bat\"", &roots).unwrap().1, ["tcl"]);
        assert!(batch_lines("missing", &roots).unwrap_err().starts_with("No batch file missing.txt"));
        assert!(batch_lines("", &roots).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn operators_outside_quotes_send_a_line_to_the_compiler() {
        use fnv_game::functions::console::has_expression_operator;
        assert!(has_expression_operator("set x to GetAV Luck + 1"));
        assert!(has_expression_operator("player.SetAV Luck (5)"));
        assert!(!has_expression_operator("player.additem f 100"));
        assert!(!has_expression_operator("ShowMessage \"a-b\""));
    }

    #[test]
    fn along_ray_orders_by_distance_and_steps_round() {
        // An actor in front (capsule hit at 100) and one behind (at 180); a lamp seen only
        // by its bounds at 140; the front actor's loose box enters at 80 but its hit counts.
        let along = along_ray(1, [(1, 100.0), (1, 105.0), (2, 180.0)], [(1, 80.0), (3, 140.0), (3, 150.0)]);
        assert_eq!(along, vec![1, 3, 2]);
        assert_eq!(step_along(&along, 1, 1), Some(3));
        assert_eq!(step_along(&along, 3, 1), Some(2));
        assert_eq!(step_along(&along, 2, 1), Some(1), "past the last goes round to the first");
        assert_eq!(step_along(&along, 1, -1), Some(2), "before the first goes round to the last");
        assert_eq!(step_along(&along, 1, 4), Some(3));
        assert_eq!(step_along(&along, 9, 1), None);
        // The picked one is always on it.
        assert_eq!(along_ray(7, [], []), vec![7]);
        assert_eq!(step_along(&[7], 7, 1), Some(7));
    }

    #[test]
    fn a_line_holds_several_statements() {
        assert_eq!(statements("player.additem f 100; tgm;coc Goodsprings"), ["player.additem f 100", "tgm", "coc Goodsprings"]);
        assert_eq!(statements(r#"help "a;b"; cls"#), [r#"help "a;b""#, "cls"]);
        assert_eq!(statements(" ; tgm ;; "), ["tgm"]);
        // The aid keeps a line's own statements together.
        let aid = parse_aid("12:player.setav luck 9; tgm;12.5:close").unwrap();
        assert_eq!(aid, vec![(12.0, "player.setav luck 9; tgm".to_string()), (12.5, "close".to_string())]);
    }

    #[test]
    fn words_split_on_spaces_and_commas_and_keep_quotes() {
        assert_eq!(words("player.additem 0000000F, 100"), ["player.additem", "0000000F", "100"]);
        assert_eq!(words("ShowMessage \"two words\" 3"), ["ShowMessage", "\"two words\"", "3"]);
        assert!(words("   ").is_empty());
    }

    #[test]
    fn help_matches_names_and_editor_ids_without_case_and_phrases_narrow() {
        let rifle = Found { id: FormId(1), sig: *b"WEAP", edid: Some("WeapNVVarmintRifle".into()), name: Some("Varmint Rifle".into()) };
        let ammo = Found { id: FormId(2), sig: *b"AMMO", edid: Some("Ammo556mm".into()), name: Some("5.56mm Round (Varmint)".into()) };
        assert_eq!(query_terms("VARMINT"), ["varmint"]);
        assert_eq!(query_terms("\"varmint rifle\""), ["varmint rifle"]);
        assert!(matches(&rifle, &query_terms("varmint")) && matches(&ammo, &query_terms("Varmint")));
        assert!(matches(&rifle, &query_terms("\"varmint rifle\"")));
        assert!(!matches(&ammo, &query_terms("\"varmint rifle\"")));
        // By Editor ID: the phrase without its spaces.
        let by_edid = Found { name: None, ..rifle.clone() };
        assert!(matches(&by_edid, &query_terms("\"Varmint Rifle\"")));
        // Several words: all must be there, in any order.
        assert!(matches(&ammo, &query_terms("round varmint")));
        assert!(!matches(&rifle, &query_terms("round varmint")));
    }

    #[test]
    fn form_ids_are_read_with_or_without_0x() {
        assert_eq!(parse_form_id("0000000F"), Some(FormId(0xF)));
        assert_eq!(parse_form_id("0x00104C0C"), Some(FormId(0x0010_4C0C)));
        assert_eq!(parse_form_id("f"), Some(FormId(0xF)));
        assert_eq!(parse_form_id("player"), None);
        assert_eq!(parse_form_id("123456789"), None);
    }

    #[test]
    fn cow_goes_to_the_middle_of_the_grid_square() {
        assert_eq!(grid_centre((0, 0), 5.0), [2048.0, 2048.0, 5.0]);
        assert_eq!(grid_centre((-17, 1), 0.0), [-17.0 * 4096.0 + 2048.0, 4096.0 + 2048.0, 0.0]);
    }

    /// #9268: an exterior cell with no COCMarkerHeading, XMarker or door into it (FalloutNV's
    /// Novac, 0x0008434B at (5, -9) [observed: `FalloutNV.esm`]) is arrived at in its centre,
    /// on the water surface over the land there; an interior with none of them still has
    /// nowhere to go.
    #[test]
    fn coc_falls_back_to_an_exterior_cells_centre() {
        use fnv_world::{Cell, WorldIndex, Worldspace};
        use std::sync::LazyLock;

        const WORLD: u32 = 0x000D_A726;
        const NOVAC: u32 = 0x0008_434B;
        const DRY: u32 = 0x0008_434C;
        const ROOM: u32 = 0x0000_9100;
        /// #9615: cells whose one XMarker lies far under the land, a little under it, over it.
        const BURIED: u32 = 0x0008_434D;
        const LOW: u32 = 0x0008_434E;
        const HIGH: u32 = 0x0008_434F;
        const BURIED_WET: u32 = 0x0008_4350;
        /// An interior with a marker as deep.
        const PIT: u32 = 0x0000_9101;
        static SCHEMA: LazyLock<fnv_esm::Schema> = LazyLock::new(|| {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv");
            fnv_esm::Schema::load_dir(root).unwrap()
        });
        static LO: LazyLock<fnv_esm::LoadOrder<'static>> = LazyLock::new(|| fnv_esm::LoadOrder::new(&[]).unwrap());
        static INDEX: LazyLock<WorldIndex> = LazyLock::new(|| {
            let mut ix = WorldIndex::default();
            let grid = [((5, -9), NOVAC), ((5, -10), DRY), ((-18, 0), BURIED), ((-17, 0), LOW), ((-16, 0), HIGH), ((-15, 0), BURIED_WET)].into();
            ix.worldspaces.insert(WORLD, Worldspace { form_id: WORLD, default_land_height: Some(-2048.0), default_water_height: Some(-100.0), grid, ..Default::default() });
            // Water over the default land (CELL DATA bit 1), at the cell's own height.
            ix.cells.insert(NOVAC, Cell { form_id: NOVAC, world: Some(WORLD), data_flags: 2, water_height: Some(-50.0), ..Default::default() });
            ix.cells.insert(DRY, Cell { form_id: DRY, world: Some(WORLD), ..Default::default() });
            for id in [BURIED, LOW, HIGH] {
                ix.cells.insert(id, Cell { form_id: id, world: Some(WORLD), ..Default::default() });
            }
            ix.cells.insert(BURIED_WET, Cell { form_id: BURIED_WET, world: Some(WORLD), data_flags: 2, water_height: Some(-50.0), ..Default::default() });
            ix.cells.insert(ROOM, Cell { form_id: ROOM, ..Default::default() });
            ix
        });
        let play = crate::PlayData {
            lo: &LO,
            schema: &SCHEMA,
            index: &INDEX,
            world: WORLD,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        };
        let mut refs = fnv_sim::RefTable::default();
        for (edid, cell) in [("novac", NOVAC), ("dry", DRY), ("room", ROOM), ("buried", BURIED), ("low", LOW), ("high", HIGH), ("buriedwet", BURIED_WET), ("pit", PIT)] {
            refs.cell_edids.insert(edid.into(), FormId(cell));
        }
        refs.cell_world.insert(FormId(NOVAC), FormId(WORLD));
        refs.cell_world.insert(FormId(DRY), FormId(WORLD));
        refs.world_grid.insert(FormId(WORLD), [((5, -9), FormId(NOVAC)), ((5, -10), FormId(DRY))].into());
        let markers = [
            (0x9201, BURIED, [-69_798.0, 4024.0, -26_000.0]),
            (0x9202, LOW, [-69_000.0, 4024.0, -2500.0]),
            (0x9203, HIGH, [-65_000.0, 4024.0, 9000.0]),
            (0x9204, BURIED_WET, [-61_000.0, 4024.0, -26_000.0]),
            (0x9205, PIT, [1.0, 2.0, -26_000.0]),
        ];
        for (id, cell, pos) in markers {
            if cell != PIT {
                refs.cell_world.insert(FormId(cell), FormId(WORLD));
            }
            refs.by_cell.insert(FormId(cell), vec![FormId(id)]);
            refs.refs.insert(FormId(id), fnv_sim::refs::PlacedRef { base: FormId(crate::player::safe::X_MARKER), cell: Some(FormId(cell)), pos, ..crate::sim::placed_ref(id) });
        }
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(refs));
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };

        let (t, name) = coc(&sim, &play, "Novac").unwrap();
        assert_eq!(name, "Novac");
        assert_eq!((t.world, t.interior), (Some(WORLD), None));
        assert_eq!(t.feet, grid_centre((5, -9), -50.0));
        assert_eq!(t.heading_deg, 0.0);
        // No water: the worldspace's default land height.
        assert_eq!(coc(&sim, &play, "dry").unwrap().0.feet, grid_centre((5, -10), -2048.0));
        // The fallback is the same spot `cow` picks.
        assert_eq!(center_on(&play, WORLD, "5", "-9").unwrap().0.feet, t.feet);
        assert_eq!(coc(&sim, &play, "room").unwrap_err(), "room has no marker or door to arrive at");

        // #9615: a marker far under the land: on the land straight above it, where the
        // fall-through rule leaves the player alone; one near the land or over it, and one
        // indoors, is arrived at as it stands.
        let feet = |name: &str| coc(&sim, &play, name).unwrap().0.feet;
        assert_eq!(feet("buried"), [-69_798.0, 4024.0, -2048.0]);
        assert_eq!(crate::player::fall_rule(feet("buried"), Some(-2048.0), Some(feet("buried"))), crate::player::FallRule::Stay);
        assert_eq!(feet("buriedwet"), [-61_000.0, 4024.0, -50.0], "on the water over it");
        assert_eq!(feet("low"), [-69_000.0, 4024.0, -2500.0]);
        assert_eq!(feet("high"), [-65_000.0, 4024.0, 9000.0]);
        assert_eq!(feet("pit"), [1.0, 2.0, -26_000.0]);
    }

    #[test]
    fn the_aid_is_read_soonest_first() {
        let a = parse_aid("12:player.additem f 5; 10:help stim").unwrap();
        assert_eq!(a, vec![(10.0, "help stim".to_string()), (12.0, "player.additem f 5".to_string())]);
        assert!(parse_aid("nonsense").is_err());
    }

    #[test]
    fn console_completion_uses_catalogue_names_and_aliases() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        for (input, expected) in [
            ("getnvsev", "GetNVSEVersion"),
            ("getnvseversionf", "GetNVSEVersionFull"),
            ("GETNVSEV", "GetNVSEVersion"),
            ("player.getav", "player.GetAV"),
            ("  PLAYER.getactorval", "  PLAYER.GetActorValue"),
        ] {
            let mut c = Console { input: input.into(), ..Default::default() };
            c.complete(table, false);
            assert_eq!(c.input, expected);
        }
    }

    #[test]
    fn console_completion_includes_builtins_trailing_statements_and_utf8_safety() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        for (input, expected) in [
            ("advlev", "advlevel"),
            ("advancepcl", "AdvancePCLevel"),
            ("sethom", "sethome"),
            ("togglecollisiongeo", "ToggleCollisionGeometry"),
            ("tgm; getnvsev", "tgm; GetNVSEVersion"),
            ("help \"a;b\"; getnvsev", "help \"a;b\"; GetNVSEVersion"),
            // Console-only built-ins are excluded after a reference prefix, and empty/unknown/non-ASCII stay unchanged.
            ("player.sethom", "player.sethom"),
            ("", ""),
            ("zzzznotacmd", "zzzznotacmd"),
            ("caf\u{00e9}", "caf\u{00e9}"),
            ("player.caf\u{00e9}", "player.caf\u{00e9}"),
        ] {
            let mut c = Console { input: input.into(), ..Default::default() };
            c.complete(table, false);
            assert_eq!(c.input, expected, "{input}");
        }
    }

    #[test]
    fn console_tab_ignores_ctrl_alt_and_super_held_at_press_time() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        let tab = KeyboardInput {
            key_code: KeyCode::Tab, logical_key: Key::Tab,
            state: bevy::input::ButtonState::Pressed, text: None, repeat: false, window: Entity::PLACEHOLDER,
        };
        for (key_code, logical_key) in [
            (KeyCode::ControlLeft, Key::Control),
            (KeyCode::AltRight, Key::Alt),
            (KeyCode::SuperLeft, Key::Super),
        ] {
            let modifier = KeyboardInput { key_code, logical_key, ..tab.clone() };
            let release = KeyboardInput { state: bevy::input::ButtonState::Released, ..modifier.clone() };
            let mut c = Console { tab_owned: true, input: "getnvsev".into(), ..Default::default() };
            c.type_keys(&[&modifier, &tab, &release], None, &ButtonInput::default(), Some(table), &mut Vec::new());
            assert_eq!(c.input, "getnvsev", "{key_code:?}");
            assert!(c.completion.is_none());
        }
    }

    #[test]
    fn console_tab_recovers_physical_modifiers_with_an_empty_bevy_snapshot() {
        use bevy::input::{ButtonState, InputPlugin};

        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        fn held(code: KeyCode) -> ModifierState {
            TAB_MODIFIERS.map(|modifier| modifier == code)
        }
        let sources: [fn() -> ModifierState; 8] = [
            || held(KeyCode::ControlLeft), || held(KeyCode::ControlRight),
            || held(KeyCode::AltLeft), || held(KeyCode::AltRight),
            || held(KeyCode::SuperLeft), || held(KeyCode::SuperRight),
            || held(KeyCode::ShiftLeft), || held(KeyCode::ShiftRight),
        ];
        for (index, source) in sources.into_iter().enumerate() {
            let code = TAB_MODIFIERS[index];
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .insert_resource(ReadFocusModifiers(source))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let logical_key = match code {
                KeyCode::ControlLeft | KeyCode::ControlRight => Key::Control,
                KeyCode::AltLeft | KeyCode::AltRight => Key::Alt,
                KeyCode::SuperLeft | KeyCode::SuperRight => Key::Super,
                _ => Key::Shift,
            };
            let modifier = KeyboardInput { key_code: code, logical_key, ..tab.clone() };
            app.world_mut().write_message(modifier.clone());
            app.update();
            assert!(app.world().resource::<ButtonInput<KeyCode>>().pressed(code));

            app.world_mut().write_message(WindowFocused { window, focused: false });
            app.world_mut().write_message(KeyboardFocusLost);
            app.update();
            assert_eq!(app.world().resource::<ButtonInput<KeyCode>>().get_pressed().count(), 0);

            // Bevy receives the focus event but no individual modifier keydown.
            app.world_mut().write_message(WindowFocused { window, focused: true });
            app.update();
            assert_eq!(app.world().resource::<ButtonInput<KeyCode>>().get_pressed().count(), 0);

            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            reader.clear(app.world().resource::<Messages<KeyboardInput>>());
            let mut type_frame = |app: &mut App, events: &[KeyboardInput], expected: &str| {
                for event in events {
                    app.world_mut().write_message(event.clone());
                }
                app.update();
                app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                    let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                    c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                    assert_eq!(c.input, expected, "{code:?}");
                });
            };
            let shift = matches!(code, KeyCode::ShiftLeft | KeyCode::ShiftRight);
            let while_held = if shift { "GetNVSEVersionFull" } else { "getnvsev" };
            type_frame(&mut app, std::slice::from_ref(&tab), while_held);
            type_frame(&mut app, &[
                KeyboardInput { state: ButtonState::Released, ..modifier },
                KeyboardInput { state: ButtonState::Released, ..tab.clone() },
            ], while_held);
            type_frame(&mut app, &[tab], "GetNVSEVersion");
        }
    }

    #[test]
    fn console_tab_applies_refocus_modifiers_only_at_or_after_focus_return() {
        use bevy::input::{ButtonState, InputPlugin};

        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        fn held(code: KeyCode) -> ModifierState {
            TAB_MODIFIERS.map(|modifier| modifier == code)
        }
        let emit = |app: &mut App, events: &[WindowEvent]| {
            for event in events {
                match event.clone() {
                    WindowEvent::KeyboardInput(e) => { app.world_mut().write_message(e); }
                    WindowEvent::WindowFocused(e) => { app.world_mut().write_message(e); }
                    WindowEvent::KeyboardFocusLost(e) => { app.world_mut().write_message(e); }
                    _ => {}
                }
                app.world_mut().write_message(event.clone());
            }
        };

        // 1. Pre-focus plain Tab + focus loss + focus return (CtrlLeft held) + post-focus Tab:
        //    pre-focus Tab must complete forward; post-focus Tab must be ignored as Ctrl+Tab.
        {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .add_message::<WindowEvent>()
                .insert_resource(ReadFocusModifiers(|| held(KeyCode::ControlLeft)))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            emit(&mut app, &[
                WindowEvent::KeyboardInput(tab.clone()),
                WindowEvent::WindowFocused(WindowFocused { window, focused: false }),
                WindowEvent::KeyboardFocusLost(KeyboardFocusLost),
                WindowEvent::WindowFocused(WindowFocused { window, focused: true }),
                WindowEvent::KeyboardInput(tab),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersion");
            });
        }

        // 2. Pre-focus plain Tab + focus return (ShiftLeft held) + post-focus Tab + Shift release + Tab:
        //    pre-focus Tab completes forward, first post-focus Tab reverses, second post-focus Tab goes forward.
        {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .add_message::<WindowEvent>()
                .insert_resource(ReadFocusModifiers(|| held(KeyCode::ShiftLeft)))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let shift_up = KeyboardInput {
                key_code: KeyCode::ShiftLeft, logical_key: Key::Shift,
                state: ButtonState::Released, text: None, repeat: false, window,
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            emit(&mut app, &[
                WindowEvent::KeyboardInput(tab.clone()),
                WindowEvent::WindowFocused(WindowFocused { window, focused: true }),
                WindowEvent::KeyboardInput(tab.clone()),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersionFull");
            });
            emit(&mut app, &[
                WindowEvent::KeyboardInput(shift_up),
                WindowEvent::KeyboardInput(tab),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersion");
            });
        }

        // 3. ShiftLeft held from previous frame + pre-focus Tab + focus loss/return (no modifiers) + post-focus Tab:
        //    pre-focus Tab must keep previous-frame ShiftLeft (reverse), post-focus Tab must use cleared modifiers (forward).
        {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .add_message::<WindowEvent>()
                .insert_resource(ReadFocusModifiers(ModifierState::default))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let shift_down = KeyboardInput {
                key_code: KeyCode::ShiftLeft, logical_key: Key::Shift,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            emit(&mut app, &[WindowEvent::KeyboardInput(shift_down)]);
            app.update();
            reader.clear(app.world().resource::<Messages<KeyboardInput>>());

            emit(&mut app, &[
                WindowEvent::KeyboardInput(tab.clone()),
                WindowEvent::WindowFocused(WindowFocused { window, focused: false }),
                WindowEvent::KeyboardFocusLost(KeyboardFocusLost),
                WindowEvent::WindowFocused(WindowFocused { window, focused: true }),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersionFull");
            });

            emit(&mut app, &[WindowEvent::KeyboardInput(tab)]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersion");
            });
        }

        // 4. [WindowFocused(true), Tab, ControlLeft/ShiftLeft Pressed] with ReadFocusModifiers reporting held:
        //    the later Pressed edge proves the modifier was NOT held at Tab time.
        for (code, logical_key, source) in [
            (KeyCode::ControlLeft, Key::Control, (|| held(KeyCode::ControlLeft)) as fn() -> ModifierState),
            (KeyCode::ShiftLeft, Key::Shift, (|| held(KeyCode::ShiftLeft)) as fn() -> ModifierState),
        ] {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .add_message::<WindowEvent>()
                .insert_resource(ReadFocusModifiers(source))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mod_down = KeyboardInput { key_code: code, logical_key, ..tab.clone() };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            emit(&mut app, &[
                WindowEvent::WindowFocused(WindowFocused { window, focused: true }),
                WindowEvent::KeyboardInput(tab),
                WindowEvent::KeyboardInput(mod_down),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersion", "{code:?} pressed after Tab must not apply retroactively");
            });
        }

        // 5. [WindowFocused(true), Tab, ControlLeft/ShiftLeft Released] with ReadFocusModifiers reporting empty:
        //    the later Released edge proves the modifier WAS held at Tab time.
        for (code, logical_key, expected) in [
            (KeyCode::ControlLeft, Key::Control, "getnvsev"),
            (KeyCode::ShiftLeft, Key::Shift, "GetNVSEVersionFull"),
        ] {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .add_message::<WindowEvent>()
                .insert_resource(ReadFocusModifiers(ModifierState::default))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mod_up = KeyboardInput {
                key_code: code, logical_key, state: ButtonState::Released, ..tab.clone()
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            emit(&mut app, &[
                WindowEvent::WindowFocused(WindowFocused { window, focused: true }),
                WindowEvent::KeyboardInput(tab),
                WindowEvent::KeyboardInput(mod_up),
            ]);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, expected, "{code:?} released after Tab must count as held at Tab time");
            });
        }
    }

    #[test]
    fn console_tab_same_frame_focus_fallback_without_window_event() {
        use bevy::input::{ButtonState, InputPlugin};

        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        fn held(code: KeyCode) -> ModifierState {
            TAB_MODIFIERS.map(|modifier| modifier == code)
        }

        // Same-frame WindowFocused(true) + Tab without WindowEvent applies restored modifiers.
        {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .insert_resource(ReadFocusModifiers(|| held(KeyCode::ShiftLeft)))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            app.world_mut().write_message(WindowFocused { window, focused: true });
            app.world_mut().write_message(tab);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersionFull");
            });
        }

        // Same-frame WindowFocused(false) + Tab without WindowEvent clears previous-frame modifiers.
        {
            let mut app = App::new();
            app.add_plugins(InputPlugin)
                .add_message::<WindowFocused>()
                .insert_resource(ReadFocusModifiers(|| held(KeyCode::ShiftLeft)))
                .insert_resource(Console { open: true, input: "getnvsev".into(), ..Default::default() })
                .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems));
            let window = app.world_mut().spawn(PrimaryWindow).id();
            let shift_down = KeyboardInput {
                key_code: KeyCode::ShiftLeft, logical_key: Key::Shift,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let tab = KeyboardInput {
                key_code: KeyCode::Tab, logical_key: Key::Tab,
                state: ButtonState::Pressed, text: None, repeat: false, window,
            };
            let mut reader = bevy::ecs::message::MessageCursor::<KeyboardInput>::default();
            app.world_mut().write_message(shift_down);
            app.update();
            reader.clear(app.world().resource::<Messages<KeyboardInput>>());

            app.world_mut().write_message(WindowFocused { window, focused: false });
            app.world_mut().write_message(tab);
            app.update();
            app.world_mut().resource_scope(|world, mut c: Mut<Console>| {
                let events: Vec<_> = reader.read(world.resource::<Messages<KeyboardInput>>()).collect();
                c.type_keys(&events, None, world.resource::<ButtonInput<KeyCode>>(), Some(table), &mut Vec::new());
                assert_eq!(c.input, "GetNVSEVersion");
            });
        }
    }

    #[test]
    fn console_shift_tab_uses_modifier_order_within_the_frame() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        let tab = KeyboardInput {
            key_code: KeyCode::Tab, logical_key: Key::Tab,
            state: bevy::input::ButtonState::Pressed, text: None, repeat: false, window: Entity::PLACEHOLDER,
        };
        let shift = KeyboardInput { key_code: KeyCode::ShiftLeft, logical_key: Key::Shift, ..tab.clone() };
        let release = KeyboardInput { state: bevy::input::ButtonState::Released, ..shift.clone() };
        let mut c = Console { tab_owned: true, input: "getnvse".into(), ..Default::default() };
        let keys = ButtonInput::default(); // Shift is no longer pressed at the end of either frame.
        c.complete(table, false);
        let first = c.input.clone();
        c.complete(table, false);
        let second = c.input.clone();
        c.type_keys(&[&shift, &tab, &release], None, &keys, Some(table), &mut Vec::new());
        assert_eq!(c.input, first);
        c.type_keys(&[&shift, &release, &tab], None, &keys, Some(table), &mut Vec::new());
        assert_eq!(c.input, second);
    }

    #[test]
    fn console_tab_repeat_after_focus_return_cannot_reach_gameplay_scripts() {
        use bevy::input::{ButtonState, InputPlugin};
        use bevy::window::WindowFocused;
        use crate::script_input::{ScriptInputPlugin, ScriptInputSet};
        use fnv_game::game::RunCtx;
        use fnv_script::vm::XVal;

        let mut app = App::new();
        app.add_plugins((InputPlugin, bevy::state::app::StatesPlugin, ScriptInputPlugin))
            .insert_state(PlayState::Menu)
            .add_message::<WindowFocused>()
            .init_resource::<ReadFocusModifiers>()
            .init_resource::<Time>()
            .init_resource::<crate::pause::PlayClock>()
            .init_resource::<crate::menu::ActiveMenu>()
            .init_resource::<crate::loading::Loading>()
            .init_resource::<crate::free_cam::FreeCam>()
            .insert_resource(ConsoleAid(Vec::new()))
            .insert_resource(Console { open: true, ..Default::default() })
            .insert_resource(ScriptState::over_no_plugins())
            .add_systems(PreUpdate, capture_tab.after(bevy::input::InputSystems).before(ScriptInputSet))
            .add_systems(Update, (|mut state: ResMut<ScriptState>| state.rt.as_mut().unwrap().game.tick(), toggle).chain());
        let code = 0x0f;
        {
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let files = fnv_ui::MemSource::default().with("keys.xml", r#"<menu name="HUDMainMenu"><_Downs>0</_Downs></menu>"#);
            game.ui_tree.load_menu(&files, "keys.xml").unwrap();
            let setup = format!(
                "Begin Function {{}}\nSetFunctionValue (SetOnKeyDownEventHandler (Begin Function {{int key}}\n\
                 SetUIFloat \"HUDMainMenu/_Downs\" ((GetUIFloat \"HUDMainMenu/_Downs\") + 1)\nEnd) 1 {code})\nEnd"
            );
            assert_eq!(game.run_query(&setup, RunCtx::default()).unwrap(), XVal::Num(1.0));
        }
        let tab = KeyboardInput {
            key_code: KeyCode::Tab, logical_key: Key::Tab, state: ButtonState::Pressed,
            text: None, repeat: false, window: Entity::PLACEHOLDER,
        };
        let check = |app: &mut App, pressed, downs| {
            app.update();
            let mut state = app.world_mut().resource_mut::<ScriptState>();
            let game = &mut state.rt.as_mut().unwrap().game;
            let value = fnv_extender::nvse::call(game, &RunCtx::default(), "iskeypressed", None, &[XVal::Num(f64::from(code))]).unwrap().unwrap();
            assert_eq!(value, XVal::Num(pressed));
            assert_eq!(game.ui_tree.get_float("HUDMainMenu/_Downs"), Some(downs));
        };

        app.world_mut().write_message(tab.clone());
        check(&mut app, 0.0, 0.0);
        app.world_mut().write_message(KeyboardInput { key_code: KeyCode::Escape, logical_key: Key::Escape, ..tab.clone() });
        check(&mut app, 0.0, 0.0);
        assert!(!app.world().resource::<Console>().open);

        let release = KeyboardInput { state: ButtonState::Released, ..tab.clone() };
        app.world_mut().write_message(WindowFocused { window: tab.window, focused: false });
        app.world_mut().write_message(KeyboardFocusLost);
        // Bevy's focus-loss system can also emit an artificial key-up.
        app.world_mut().write_message(release.clone());
        check(&mut app, 0.0, 0.0);
        assert!(!app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyCode::Tab));

        app.world_mut().write_message(WindowFocused { window: tab.window, focused: true });
        for _ in 0..2 {
            app.world_mut().write_message(KeyboardInput { repeat: true, ..tab.clone() });
            check(&mut app, 0.0, 0.0);
        }
        app.world_mut().write_message(release);
        check(&mut app, 0.0, 0.0);
        app.world_mut().write_message(tab);
        check(&mut app, 1.0, 1.0);
        check(&mut app, 1.0, 1.0);
    }

    #[test]
    fn console_completion_cycles_in_order_and_resets_after_edits() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        let mut c = Console { input: "getnvse".into(), history: vec!["getnvse".into()], ..Default::default() };
        c.complete(table, false);
        let first = c.input.clone();
        c.complete(table, false);
        let second = c.input.clone();
        assert_ne!(first, second);
        assert!(first.to_ascii_lowercase() < second.to_ascii_lowercase());
        c.complete(table, true);
        assert_eq!(c.input, first);
        c.complete(table, true);
        let last = c.input.clone();
        assert!(last.to_ascii_lowercase() >= second.to_ascii_lowercase());
        c.complete(table, false);
        assert_eq!(c.input, first);

        c.edit_key(&Key::Backspace, None);
        assert!(c.completion.is_none());
        let edited = c.input.clone();
        let tail = &first[edited.len()..];
        c.edit_key(&Key::Character(tail.into()), Some(tail));
        assert_eq!(c.input, first);
        c.complete(table, false);
        assert_eq!(c.input, first);
        c.edit_key(&Key::Character("x".into()), Some("x"));
        assert!(c.completion.is_none());
        c.edit_key(&Key::ArrowUp, None);
        assert_eq!(c.input, "getnvse");
        c.complete(table, false);
        c.edit_key(&Key::ArrowDown, None);
        assert!(c.input.is_empty());
        assert!(c.completion.is_none());
        assert_eq!(c.history, ["getnvse"]);
    }

    #[test]
    fn console_completion_ignores_arguments_empty_input_and_unknown_commands() {
        let st = ScriptState::over_no_plugins();
        let table = &st.rt.as_ref().unwrap().game.data.table;
        for input in ["", "   ", "getav ", "getav strength", "getav,strength", "unknown999", "player.", "2.5", "getav;other"] {
            let mut c = Console { input: input.into(), ..Default::default() };
            c.complete(table, false);
            assert_eq!(c.input, input);
            assert!(c.completion.is_none());
        }
    }

    #[test]
    fn console_completion_executes_only_on_enter_and_leaves_history_intact() {
        let mut st = ScriptState::over_no_plugins();
        let rt = st.rt.as_mut().unwrap();
        let mut c = Console {
            input: "getnvsev".into(),
            history: vec!["tgm".into()],
            selected: Some(0x14),
            scroll: 2,
            ..Default::default()
        };
        c.complete(&rt.game.data.table, false);
        assert_eq!(c.history, ["tgm"]);
        assert_eq!(c.selected, Some(0x14));
        assert_eq!(c.scroll, 2);
        let enter = KeyboardInput {
            key_code: KeyCode::Enter, logical_key: Key::Enter, state: bevy::input::ButtonState::Pressed,
            text: None, repeat: false, window: Entity::PLACEHOLDER,
        };
        let mut submit = Vec::new();
        c.type_keys(&[&enter], None, &ButtonInput::default(), Some(&rt.game.data.table), &mut submit);
        let [(line, origin)] = submit.try_into().expect("Enter submits exactly one line");
        assert_eq!(origin, CommandOrigin::Typed);
        assert_eq!(line, "GetNVSEVersion");
        assert!(c.input.is_empty() && c.completion.is_none());
        assert_eq!(c.history, ["tgm"]);
        let reply = run_call(rt, &ConsoleCall { line, selected: None, active_quest: None, origin, repl_mode: false });
        assert_eq!(reply.lines.len(), 1);
        let (name, value) = reply.lines[0].split_once(" >> ").unwrap();
        assert_eq!(name, "GetNVSEVersion");
        assert_eq!(value.parse::<f64>().unwrap(), 6.0);
    }

    #[test]
    fn improved_console_persists_locals_prints_results_and_keeps_vanilla_dispatch() {
        let mut st = ScriptState::over_no_plugins();
        let rt = st.rt.as_mut().unwrap();
        let call = |rt: &mut Runtime, line: &str| {
            run_call(rt, &ConsoleCall::programmatic(line.into(), None)).lines
        };

        assert_eq!(call(rt, "int x"), ["int x >> ran"]);
        assert_eq!(call(rt, "set x to 10"), ["set x to 10 >> 10"]);
        assert_eq!(call(rt, "x + 2"), ["x + 2 >> 12"]);
        assert_eq!(call(rt, "1.5 + 2.5"), ["1.5 + 2.5 >> 4"]);
        assert_eq!(call(rt, "eval x * 2"), ["x * 2 >> 20"]);

        assert_eq!(call(rt, "string_var s = \"hi\""), ["string_var s = \"hi\" >> \"hi\""]);
        assert_eq!(call(rt, "let s += \"!\""), ["let s += \"!\" >> \"hi!\""]);
        assert_eq!(call(rt, "s"), ["s >> \"hi!\""]);

        assert_eq!(call(rt, "array_var a = ar_List 1, 9"), ["array_var a = ar_List 1, 9 >> [0: 1, 1: 9]"]);
        assert_eq!(call(rt, "a[0]"), ["a[0] >> 1"]);

        assert_eq!(call(rt, "IsPluginInstalled \"Improved Console\""), ["IsPluginInstalled \"Improved Console\" >> 1"]);
        assert_eq!(call(rt, "GetPluginVersion \"Improved Console\""), ["GetPluginVersion \"Improved Console\" >> 3"]);

        assert_eq!(call(rt, "ref r = player"), ["ref r = player >> 0x00000014 0x00000014"]);
        assert_eq!(call(rt, "player.SetAV Health 70"), ["SetActorValue on player >> 0.00"]);
        assert_eq!(call(rt, "player.GetAV Health"), ["GetActorValue on player >> 70.00"]);
        assert_eq!(call(rt, "r.GetAV Health"), ["r.GetAV Health >> 70"]);
        assert_eq!(call(rt, "player.GetAV Health + x"), ["player.GetAV Health + x >> 80"]);
    }

    #[test]
    fn unknown_plain_console_command_reports_script_command_not_found() {
        let mut st = ScriptState::over_no_plugins();
        let rt = st.rt.as_mut().unwrap();
        let call = |rt: &mut Runtime, line: &str, repl_mode: bool| {
            run_call(rt, &ConsoleCall { line: line.into(), selected: None, active_quest: None, origin: CommandOrigin::Programmatic, repl_mode }).lines
        };

        assert_eq!(call(rt, "frobnicate 3", false), ["Script command \"frobnicate\" not found."]);
        assert_eq!(call(rt, "player.frobnicate 3", false), ["Script command \"frobnicate\" not found."]);
        assert_eq!(call(rt, "if 1\nfrobnicate\nendif", false), ["unknown function: frobnicate"]);
        assert_eq!(call(rt, "int x", false), ["int x >> ran"]);
        assert_eq!(call(rt, "set x to 10", false), ["set x to 10 >> 10"]);
        assert_eq!(call(rt, "eval x * 2", false), ["x * 2 >> 20"]);
        assert_eq!(call(rt, "1.5 + 2.5", false), ["1.5 + 2.5 >> 4"]);
        assert_eq!(call(rt, "let y := 5", true), ["let y := 5 >> 5"]);
    }

    #[derive(Default)]
    struct MockClipboard(Option<String>);

    impl ClipboardIo for MockClipboard {
        fn read(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn write(&mut self, text: &str) -> bool {
            self.0 = Some(text.to_string());
            true
        }
    }

    fn key_press(key_code: KeyCode, logical_key: Key, text: Option<&str>) -> KeyboardInput {
        KeyboardInput {
            key_code,
            logical_key,
            state: bevy::input::ButtonState::Pressed,
            text: text.map(Into::into),
            repeat: false,
            window: Entity::PLACEHOLDER,
        }
    }

    #[test]
    fn text_field_cursor_navigation_word_jumps_and_utf8_safety() {
        let mut c = Console { input: "echo.cmd caf\u{00e9}".into(), ..Default::default() };
        assert_eq!(c.cursor_pos(), c.input.len());

        // Single-char left across multibyte UTF-8 'é'
        c.edit_key_with_mods(&Key::ArrowLeft, None, false, false, false);
        assert_eq!(&c.input[c.cursor_pos()..], "\u{00e9}");
        c.edit_key_with_mods(&Key::ArrowRight, None, false, false, false);
        assert_eq!(c.cursor_pos(), c.input.len());

        // Ctrl+Left jumps word-by-word across words and punctuation
        c.edit_key_with_mods(&Key::ArrowLeft, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo.cmd ");
        c.edit_key_with_mods(&Key::ArrowLeft, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo.");
        c.edit_key_with_mods(&Key::ArrowLeft, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo");
        c.edit_key_with_mods(&Key::ArrowLeft, None, true, false, false);
        assert_eq!(c.cursor_pos(), 0);

        // Ctrl+Right jumps forward across words and punctuation
        c.edit_key_with_mods(&Key::ArrowRight, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo");
        c.edit_key_with_mods(&Key::ArrowRight, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo.");
        c.edit_key_with_mods(&Key::ArrowRight, None, true, false, false);
        assert_eq!(&c.input[..c.cursor_pos()], "echo.cmd");
        c.edit_key_with_mods(&Key::End, None, false, false, false);
        assert_eq!(c.cursor_pos(), c.input.len());
        c.edit_key_with_mods(&Key::Home, None, false, false, false);
        assert_eq!(c.cursor_pos(), 0);

        // Mid-line typing inserts at cursor
        c.edit_key_with_mods(&Key::ArrowRight, None, true, false, false); // after "echo"
        c.edit_key_with_mods(&Key::Character("1".into()), Some("1"), false, false, false);
        assert_eq!(c.input, "echo1.cmd caf\u{00e9}");
        assert_eq!(c.cursor_pos(), 5);
    }

    #[test]
    fn text_field_shift_selection_delete_and_ctrl_word_deletes() {
        let mut c = Console { input: "setstage demo alpha".into(), ..Default::default() };

        // Shift+Ctrl+Left selects "alpha"
        c.edit_key_with_mods(&Key::ArrowLeft, None, true, true, false);
        assert_eq!(c.selected_input_text(), Some("alpha"));
        assert_eq!(c.input_display_parts(), ("setstage demo ", "alpha", "", false));

        // Plain ArrowLeft collapses to left edge of selection
        c.edit_key_with_mods(&Key::ArrowLeft, None, false, false, false);
        assert_eq!(c.selected_input_text(), None);
        assert_eq!(&c.input[..c.cursor_pos()], "setstage demo ");

        // Shift+End selects to end, then typing replaces selection
        c.edit_key_with_mods(&Key::End, None, false, true, false);
        assert_eq!(c.selected_input_text(), Some("alpha"));
        c.edit_key_with_mods(&Key::Character("beta".into()), Some("beta"), false, false, false);
        assert_eq!(c.input, "setstage demo beta");
        assert_eq!(c.selected_input_text(), None);

        // Shift+Home selects all, plain ArrowRight collapses to end
        c.edit_key_with_mods(&Key::Home, None, false, true, false);
        assert_eq!(c.selected_input_text(), Some("setstage demo beta"));
        c.edit_key_with_mods(&Key::ArrowRight, None, false, false, false);
        assert_eq!(c.cursor_pos(), c.input.len());

        // Ctrl+Backspace deletes previous word ("beta"), then regular Delete forward-deletes
        c.edit_key_with_mods(&Key::Backspace, None, true, false, false);
        assert_eq!(c.input, "setstage demo ");
        c.edit_key_with_mods(&Key::Home, None, false, false, false);
        c.edit_key_with_mods(&Key::Delete, None, false, false, false);
        assert_eq!(c.input, "etstage demo ");
        c.edit_key_with_mods(&Key::Delete, None, true, false, false);
        assert_eq!(c.input, " demo ");
    }

    #[test]
    fn ctrl_a_c_x_v_work_with_input_and_output_selection() {
        let mut c = Console {
            input: "echo hello world 100".into(),
            lines: vec!["line zero".into(), "line one".into(), "line two".into()],
            ..Default::default()
        };
        let mut clip = MockClipboard::default();
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::ControlLeft);

        let a = key_press(KeyCode::KeyA, Key::Character("a".into()), Some("a"));
        let cp = key_press(KeyCode::KeyC, Key::Character("c".into()), Some("c"));
        let cut = key_press(KeyCode::KeyX, Key::Character("x".into()), Some("x"));
        let paste = key_press(KeyCode::KeyV, Key::Character("v".into()), Some("v"));

        // Ctrl+A selects all input, Ctrl+C copies it
        c.type_keys_with_clipboard(&[a.clone(), cp.clone()], &keys, &mut Vec::new(), &mut clip);
        assert_eq!(c.selected_input_text(), Some("echo hello world 100"));
        assert_eq!(clip.0.as_deref(), Some("echo hello world 100"));

        // Ctrl+X cuts selection to clipboard and empties input
        c.type_keys_with_clipboard(&[cut], &keys, &mut Vec::new(), &mut clip);
        assert_eq!(c.input, "");
        assert_eq!(c.cursor_pos(), 0);
        assert_eq!(clip.0.as_deref(), Some("echo hello world 100"));

        // Ctrl+V pastes back at cursor
        c.type_keys_with_clipboard(std::slice::from_ref(&paste), &keys, &mut Vec::new(), &mut clip);
        assert_eq!(c.input, "echo hello world 100");

        // Replace middle word via Ctrl+V
        c.select_input_click(6, 2, false); // double-click on "hello"
        assert_eq!(c.selected_input_text(), Some("hello"));
        clip.0 = Some("goodbye".into());
        c.type_keys_with_clipboard(&[paste], &keys, &mut Vec::new(), &mut clip);
        assert_eq!(c.input, "echo goodbye world 100");

        // Empty input + output focused: Ctrl+A selects visible output, Ctrl+C copies it
        c.input.clear();
        c.cursor = Some(0);
        c.output_focused = true;
        c.type_keys_with_clipboard(&[a, cp], &keys, &mut Vec::new(), &mut clip);
        assert_eq!(clip.0.as_deref(), Some("line zero\nline one\nline two"));
    }

    #[test]
    fn mouse_clicks_double_triple_and_multiline_output_selection() {
        let mut c = Console {
            input: "echo.cmd value".into(),
            lines: vec!["first line".into(), "second word here".into(), "third line".into()],
            ..Default::default()
        };

        // Single click places caret, double click selects word, triple click selects full line
        c.select_input_click(6, 1, false);
        c.end_drag();
        assert_eq!(c.cursor_pos(), 6);
        assert_eq!(c.selected_input_text(), None);

        c.select_input_click(6, 2, false);
        assert_eq!(c.selected_input_text(), Some("cmd"));

        c.select_input_click(6, 3, false);
        assert_eq!(c.selected_input_text(), Some("echo.cmd value"));

        // Output double-click (word) and triple-click (line)
        c.select_output_click(OutputPos { line: 1, col: 8 }, 2, false);
        assert_eq!(c.selected_output_text().as_deref(), Some("word"));

        c.select_output_click(OutputPos { line: 1, col: 8 }, 3, false);
        assert_eq!(c.selected_output_text().as_deref(), Some("second word here"));

        // Drag across multiple lines (backwards too) and verify display split
        c.select_output_click(OutputPos { line: 2, col: 5 }, 1, false);
        c.drag_output_to(OutputPos { line: 0, col: 6 });
        c.end_drag();
        assert_eq!(c.selected_output_text().as_deref(), Some("line\nsecond word here\nthird"));
        let (before, sel, after) = c.scroll_display_parts();
        assert_eq!(before, "first ");
        assert_eq!(sel, "line\nsecond word here\nthird");
        assert_eq!(after, " line");

        // Hit-testing helper clamps gracefully
        assert_eq!(input_byte_at_x(0.0, PROMPT_TEXT, &c.input, None, 1.0), 0);
        assert_eq!(input_byte_at_x(10_000.0, PROMPT_TEXT, &c.input, None, 1.0), c.input.len());

        // AltGr (ControlLeft + AltRight) inserts printable punctuation on international layouts
        let mut altgr_console = Console { input: "a".into(), ..Default::default() };
        let mut altgr_keys = ButtonInput::<KeyCode>::default();
        altgr_keys.press(KeyCode::ControlLeft);
        altgr_keys.press(KeyCode::AltRight);
        let lbracket = key_press(KeyCode::Digit8, Key::Character("[".into()), Some("["));
        let mut clip = MockClipboard::default();
        altgr_console.type_keys_with_clipboard(&[lbracket], &altgr_keys, &mut Vec::new(), &mut clip);
        assert_eq!(altgr_console.input, "a[");
    }

    #[test]
    fn scrollback_2000_dynamic_panel_height_wheel_and_scrollbar_geometry() {
        let mut c = Console::default();
        assert_eq!(c.visible_lines(), DEFAULT_SHOWN);
        assert_eq!(scrollbar_geometry(10, c.visible_lines(), 0), None);

        // Buffer retains up to SCROLLBACK (2000) newest lines and adjusts/clears output_sel cleanly.
        for i in 0..(SCROLLBACK + 50) {
            c.print(format!("line {i}"));
        }
        assert_eq!(c.lines.len(), SCROLLBACK);
        assert_eq!(c.lines.first().map(String::as_str), Some("line 50"));
        assert_eq!(c.lines.last().map(String::as_str), Some("line 2049"));

        // Wheel scroll moves 3 lines per notch and clamps to max_scroll.
        c.scroll_by_wheel(2);
        assert_eq!(c.scroll, 6);
        c.scroll_by_wheel(-1);
        assert_eq!(c.scroll, 3);
        c.scroll_by_wheel(10_000);
        assert_eq!(c.scroll, c.max_scroll());
        let (top_at_oldest, thumb_h) = scrollbar_geometry(c.lines.len(), c.visible_lines(), c.scroll).unwrap();
        assert!(top_at_oldest.abs() < 0.01);
        assert!(thumb_h >= 8.0);

        // Scrollbar track click/drag maps 1.0 -> bottom (scroll 0) and 0.0 -> top (max_scroll).
        c.scroll_to_track_fraction(1.0);
        assert_eq!(c.scroll, 0);
        let (top_at_newest, thumb_h2) = scrollbar_geometry(c.lines.len(), c.visible_lines(), c.scroll).unwrap();
        assert!(((top_at_newest + thumb_h2) - 100.0).abs() < 0.01);
        c.scroll_to_track_fraction(0.0);
        assert_eq!(c.scroll, c.max_scroll());

        // Dynamic resize clamps to [120, 0.85 * window_height], recomputes visible_lines, and clamps scroll.
        c.set_panel_height(50.0, 1000.0);
        assert_eq!(c.panel_height(), PANEL_MIN_PX);
        assert_eq!(c.visible_lines(), 3);

        c.set_panel_height(2000.0, 1000.0);
        assert_eq!(c.panel_height(), 850.0);
        assert!(c.visible_lines() > DEFAULT_SHOWN);
        assert!(c.scroll <= c.max_scroll());

        // Non-finite or zero heights never poison panel_height_px or scroll.
        c.set_panel_height(f32::NAN, 1000.0);
        assert_eq!(c.panel_height(), 850.0);
        c.set_panel_height(f32::INFINITY, f32::INFINITY);
        assert_eq!(c.panel_height(), 850.0);
        c.set_panel_height(300.0, 0.0);
        assert_eq!(c.panel_height(), PANEL_MIN_PX);
        c.panel_height_px = f32::NAN;
        assert_eq!(c.panel_height(), DEFAULT_PANEL_HEIGHT_PX);
        c.scroll = 5;
        c.scroll_to_track_fraction(f32::NAN);
        assert_eq!(c.scroll, 5);
    }

    #[test]
    fn repl_mode_ctrl_space_commands_and_vanilla_dispatch_coexist() {
        // Ctrl+Space toggles REPL mode and prompt without typing a space.
        let mut c = Console::default();
        assert!(!c.repl_mode);
        assert_eq!(c.prompt_text(), "> ");
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::ControlLeft);
        let space = key_press(KeyCode::Space, Key::Space, Some(" "));
        let mut clip = MockClipboard::default();
        c.type_keys_with_clipboard(std::slice::from_ref(&space), &keys, &mut Vec::new(), &mut clip);
        assert!(c.repl_mode);
        assert_eq!(c.prompt_text(), "REPL> ");
        assert!(c.input.is_empty());
        c.type_keys_with_clipboard(std::slice::from_ref(&space), &keys, &mut Vec::new(), &mut clip);
        assert!(!c.repl_mode);
        assert_eq!(c.prompt_text(), "> ");

        // REPL evaluation + persistent implicit locals + vanilla commands coexist cleanly.
        let mut st = ScriptState::over_no_plugins();
        let rt = st.rt.as_mut().unwrap();
        let call_repl = |rt: &mut Runtime, line: &str, repl_mode: bool| {
            run_call(
                rt,
                &ConsoleCall {
                    line: line.into(),
                    selected: Some(FormId::PLAYER_REF.0),
                    active_quest: None,
                    origin: CommandOrigin::Programmatic,
                    repl_mode,
                },
            )
            .lines
        };

        // Undeclared `let` does NOT implicitly bind outside REPL mode (`repl_mode == false`).
        let non_repl_err = call_repl(rt, "let count := 10", false);
        assert_ne!(non_repl_err, ["let count := 10 >> 10"]);
        assert!(!rt.game.has_console_local("count"));

        // Implicit `let`, `sv_Construct`, `ar_Construct` + indexing bind and persist in REPL mode.
        assert_eq!(call_repl(rt, "let count := 10", true), ["let count := 10 >> 10"]);
        assert!(rt.game.has_console_local("count"));
        assert_eq!(call_repl(rt, r#"let tag := sv_Construct "v%g" count"#, true), [r#"let tag := sv_Construct "v%g" count >> "v10""#]);
        assert_eq!(call_repl(rt, r#"let bag := ar_Construct "array""#, true), [r#"let bag := ar_Construct "array" >> []"#]);
        assert_eq!(call_repl(rt, "ar_Append bag 42", true), ["ar_Append bag 42 >> 0"]);
        assert_eq!(call_repl(rt, "bag[0] + count", true), ["bag[0] + count >> 52"]);
        assert_eq!(call_repl(rt, "player.SetAV Health 65", false), ["SetActorValue on player >> 0.00"]);
        assert_eq!(call_repl(rt, "player.GetAV Health + count", true), ["player.GetAV Health + count >> 75"]);
        assert_eq!(call_repl(rt, "eval count * 3", true), ["count * 3 >> 30"]);
        // Console-only command `prid` and rewritten alias `tai` still work in REPL mode.
        let prid = run_call(
            rt,
            &ConsoleCall {
                line: "prid player".into(),
                selected: None,
                active_quest: None,
                origin: CommandOrigin::Programmatic,
                repl_mode: true,
            },
        );
        assert!(prid.requests.contains(&ConsoleRequest::Select(FormId::PLAYER_REF)));
        let tai = run_call(
            rt,
            &ConsoleCall {
                line: "tai".into(),
                selected: None,
                active_quest: None,
                origin: CommandOrigin::Programmatic,
                repl_mode: true,
            },
        );
        assert!(tai.lines.is_empty());
        assert!(rt.game.toggles.actors_ai_off);

        // `repl`, `repl vars`, `repl reset` through the full `typing` overlay system.
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(crate::script_draw::tests::play_over(&[]))
            .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) })
            .insert_resource(st)
            .insert_resource(Console { open: true, ..Default::default() })
            .insert_resource(crate::save::SaveConfig::with_dir(None))
            .init_resource::<NextState<PlayState>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::pause::PlayClock>()
            .init_resource::<ConsoleAid>()
            .init_resource::<SearchIndex>()
            .init_resource::<crate::save::SaveLog>()
            .init_resource::<crate::collision_view::CollisionView>()
            .init_resource::<crate::editor::Editor>()
            .add_message::<KeyboardInput>()
            .add_message::<crate::loading::TravelRequest>()
            .add_message::<crate::poker::OpenPoker>()
            .add_message::<crate::save::SaveRequest>()
            .add_message::<crate::save::LoadRequest>()
            .add_systems(Update, typing);

        let submit_line = |app: &mut App, line: &str| {
            {
                let mut console = app.world_mut().resource_mut::<Console>();
                console.input = line.into();
                console.cursor = Some(line.len());
            }
            app.world_mut().write_message(key_press(KeyCode::Enter, Key::Enter, None));
            app.update();
        };

        submit_line(&mut app, "repl on");
        assert!(app.world().resource::<Console>().repl_mode);

        submit_line(&mut app, "repl vars");
        let lines = &app.world().resource::<Console>().lines;
        assert!(lines.iter().any(|l| l == "float count = 10"), "{lines:?}");
        assert!(lines.iter().any(|l| l == "string_var tag = \"v10\""), "{lines:?}");
        assert!(lines.iter().any(|l| l == "array_var bag = [0: 42]"), "{lines:?}");

        submit_line(&mut app, "repl reset");
        assert!(app.world().resource::<Console>().lines.iter().any(|l| l.contains("Cleared 3 REPL variable(s)")));
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.console_repl_count(), 0);

        submit_line(&mut app, "repl vars");
        assert!(app.world().resource::<Console>().lines.iter().any(|l| l == "No REPL variables set"));

        submit_line(&mut app, "repl off");
        assert!(!app.world().resource::<Console>().repl_mode);
    }

    /// #8482: a hand close drops the statements of a line already entered still waiting.
    #[test]
    fn a_hand_close_drops_the_waiting_statements() {
        let mut c = Console { open: true, ..Default::default() };
        c.runs.push_back(("player.setpos z 3".into(), CommandOrigin::Typed));
        set_console_open(&mut c, false, false, None, None, None);
        assert!(!c.open);
        assert!(c.runs.is_empty() && c.held.is_empty(), "a hand close drops the waiting statements");
    }

    /// #8482: a game load or a new game drops a line held across a change of state, so it
    /// cannot run against the game that comes next.
    #[test]
    fn a_game_load_or_new_game_drops_a_held_line() {
        let mut c = Console { open: false, open_asked: true, ..Default::default() };
        c.held.push_back(("player.setpos y 2".into(), CommandOrigin::Typed));
        c.runs.push_back(("player.setpos z 3".into(), CommandOrigin::Typed));
        c.clear_line();
        assert!(c.held.is_empty() && c.runs.is_empty() && !c.open_asked, "the line of the old game is dropped");
    }

    /// #8482, end to end through the real systems: `player.setpos x; player.setpos y;
    /// player.setpos z` on the player, entered as one console line, applies all three in
    /// order. The first statement's travel changes the state (`Menu` -> `Loading`),
    /// `close_on_exit` holds `y` and `z`, the console opens again by itself (`open_asked`)
    /// once the loading screen is down, and the line runs to its end with no key pressed.
    /// The travel goes through the real `set_pos` -> `Moved` -> `Travel` -> `LoadingPlugin`
    /// pipeline; no state is set by hand after the `Console` key's own `Menu`.
    #[test]
    fn setpos_line_runs_to_its_end_across_the_travel_with_no_key_press() {
        use crate::script::{run_scripts, ScriptState};
        use crate::sim::SimState;
        use fnv_world::{Cell, WorldIndex};
        use std::sync::LazyLock;

        const CELL: u32 = 0x9100;
        const WORLD: u32 = 0xDA726;
        static SCHEMA: LazyLock<fnv_esm::Schema> = LazyLock::new(|| {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv");
            fnv_esm::Schema::load_dir(root).unwrap()
        });
        static LO: LazyLock<fnv_esm::LoadOrder<'static>> = LazyLock::new(|| fnv_esm::LoadOrder::new(&[]).unwrap());
        static INDEX: LazyLock<WorldIndex> = LazyLock::new(|| {
            let mut ix = WorldIndex::default();
            // The player's interior cell, as `outcome::destination` reads it (`world: None`).
            ix.cells.insert(CELL, Cell { form_id: CELL, world: None, ..Default::default() });
            ix
        });

        let script_state = ScriptState::over_no_plugins();
        let (forms, refs) = {
            let rt = script_state.rt.as_ref().unwrap();
            (rt.game.world.forms, rt.game.world.placed)
        };
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<PlayState>()
            .configure_sets(Update, (PlaySet::Input, PlaySet::Physics, PlaySet::Activation, PlaySet::Scripts, PlaySet::Ui, PlaySet::Sync).chain())
            .insert_resource(crate::PlayWorld(crate::PlayData {
                lo: &LO,
                schema: &SCHEMA,
                index: &INDEX,
                world: WORLD,
                interior: None,
                eye: [0.0; 3],
                heading_deg: 0.0,
                pitch_deg: 0.0,
                auto_walk: 0.0,
                start_at_cell_spot: false,
                packages: false,
            }))
            .insert_resource(crate::Location { world: WORLD, interior: None })
            .insert_resource(sim)
            .insert_resource(script_state)
            .init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<crate::message_menu::MessagePanel>()
            .init_resource::<crate::pause::PlayClock>()
            .init_resource::<crate::pause::Paused>()
            .init_resource::<crate::pause::Page>()
            .init_resource::<crate::tiles::mods::ModsPage>()
            .init_resource::<crate::phys::PhysState>()
            .init_resource::<crate::script_hud::ScriptHud>()
            .init_resource::<crate::corner_messages::CornerMessages>()
            .init_resource::<crate::quest_messages::QuestMessages>()
            .insert_resource(Console { open: true, ..Default::default() })
            .init_resource::<ConsoleAid>()
            .init_resource::<crate::menu::ActiveMenu>()
            .init_resource::<crate::free_cam::FreeCam>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<SearchIndex>()
            .init_resource::<crate::save::SaveLog>()
            .insert_resource(crate::save::SaveConfig::with_dir(None))
            .init_resource::<crate::collision_view::CollisionView>()
            .init_resource::<crate::editor::Editor>()
            .init_resource::<crate::player::NoClip>()
            .init_resource::<RenderToggles>()
            .init_resource::<crate::location_markers::LocationMarkers>()
            .init_resource::<ShowFirstPerson>()
            .add_message::<KeyboardInput>()
            .add_message::<crate::Travel>()
            .add_message::<crate::poker::OpenPoker>()
            .add_message::<crate::save::SaveRequest>()
            .add_message::<crate::save::LoadRequest>()
            .add_message::<crate::RefChanged>()
            .add_message::<crate::fade::RefFade>()
            .add_message::<crate::RefRepose>()
            .add_message::<crate::OpenContainer>()
            .add_message::<crate::ItemUsed>()
            .add_message::<crate::furniture::UseFurniture>()
            .add_message::<crate::terminal::OpenTerminal>()
            .add_message::<crate::lockpick::OpenLockpick>()
            .add_message::<crate::save::LoadRefused>()
            .add_message::<AppExit>()
            .add_plugins(crate::loading::LoadingPlugin)
            .add_systems(Update, run_scripts.in_set(PlaySet::Scripts))
            .add_systems(Update, (toggle, typing, replies).chain().in_set(PlaySet::Ui))
            .add_systems(OnExit(PlayState::Menu), close_on_exit);

        // The player stands in `CELL`; physics has that cell loaded, so the travel's
        // screen settles at once (a headless world streams no cells).
        {
            app.world_mut().resource_mut::<SimState>().world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(CELL));
            let mut phys = app.world_mut().resource_mut::<crate::phys::PhysState>();
            phys.place_player([0.0; 3], 60.0, 1000.0);
            phys.space = crate::phys::cells::Space::Interior(CELL);
            phys.cells.insert(crate::phys::cells::PhysCell::Interior(CELL), crate::phys::LoadedCell::default());
        }

        // As the Console key leaves it: `Menu` with the console open. One line is typed
        // and sent with Enter; after that no key is pressed.
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Menu);
        app.update();
        let line = "player.setpos x 22010.1;player.setpos y 1834.8;player.setpos z 5632";
        {
            let mut c = app.world_mut().resource_mut::<Console>();
            c.input = line.into();
            c.cursor = Some(line.len());
        }
        app.world_mut().write_message(key_press(KeyCode::Enter, Key::Enter, None));
        app.update();

        let pos = |app: &App| app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().pos;
        let arrived = |p: [f32; 3]| (p[0] - 22010.1).abs() < 0.05 && (p[1] - 1834.8).abs() < 0.05 && (p[2] - 5632.0).abs() < 0.05;
        let t0 = std::time::Instant::now();
        while !arrived(pos(&app))
            || app.world().resource::<crate::loading::Loading>().active()
            || *app.world().resource::<State<PlayState>>().get() != PlayState::Playing
        {
            assert!(
                t0.elapsed().as_secs_f64() < 30.0,
                "the line did not finish: pos {:?}, state {:?}, console open {}",
                pos(&app),
                app.world().resource::<State<PlayState>>().get(),
                app.world().resource::<Console>().open
            );
            app.update();
        }
        // Give any frame that would reopen the console time to run.
        for _ in 0..8 {
            app.update();
        }
        let c = app.world().resource::<Console>();
        assert!(!c.open, "the console stays closed after the last statement");
        assert!(c.runs.is_empty() && c.held.is_empty(), "nothing of the line is left waiting");
        assert!(arrived(pos(&app)), "all three statements applied in order: {:?}", pos(&app));
    }
}
