//! Co-op screens (the network side is nvforever `coop.rs`). The pause menu's Co-op entry
//! opens the host's screen: the Co-op switch, Create Lobby, then the code to read out to
//! friends and who has joined. The main menu's Join Lobby entry opens the guest's: the code
//! typed in, Join, and once the host answers, who is in the lobby.
//!
//! **The Co-op switch** ([`CoopSwitch`]): off by default, so a single-player game shows
//! nothing of co-op but this switch [design]. While it is off the Co-op screen shows Create
//! Lobby greyed, the main menu hides Join Lobby (`crate::main_menu`) and the pause menu hides
//! its Co-op entry. The switch is a row of the settings page, `coop` (Gameplay, Co-op), so it
//! is kept in the settings file with the rest; the Co-op screen's switch flips that row.
//! It cannot be turned off while a lobby is open or this game is a guest: the lobby is
//! closed or left first [design].
//!
//! A guest in a session opens the same pause-menu entry and sees who is in the lobby, the
//! host marked, with Leave Lobby instead of Create Lobby. A guest also has Quest Sync (its
//! quest progression sync, on or off) and Questlines (the lines it sits out), with a
//! confirm box when that would leave shared quests part way through
//! (docs/design/coop-quest-sync.md; the choices live in `crate::coop_progress`, which
//! fills [`QuestSyncView`]).
//!
//! **The Lobby menu** ([`Mode::Options`]): the pause menu's Lobby entry, between Co-op and
//! Photo Mode (shown while the Co-op switch is on), opens it; Back closes it to the pause menu. It has three tabs, Gameplay, Progression and Social
//! (`crate::lobby_settings` holds the rows and says which tab each is on). The host edits
//! Gameplay and Progression; a guest sees the host's values there, greyed with "Set by the
//! host." A guest changes exactly two things: its own progression switch (Quest Sync, and
//! the Questlines it sits out, on Progression) and its emotes (the Emotes button on Social,
//! which also holds the host's games options). Every change is kept at once, the host's and
//! the player's own alike, in that player's own files.
//!
//! The host's screen also lists the players asking to join by online code (Let In, Turn
//! Away: the "Ask before players join" setting) and, for each guest, Kick (removed now) and
//! Ban (removed, and kept out while the lobby lasts) [design: docs/design/coop-networking.md
//! §10]. Each guest's line says how it is connected and its ping.
//!
//! **The lobby browser** (docs/design/coop-lobby-browser.md): before Create Lobby the host
//! chooses Private (the default) or Public, and may give a title and a password
//! ([`HostOptions`]). The Join screen has two tabs: Code (the code or address, and the
//! password when the lobby has one) and Browse, the public lobbies as a table (favourites
//! first, then by the heading chosen: Ping by default) with Refresh, Hide empty, Hide full,
//! All versions and a search. A row opens to Join (a password box when it is locked),
//! Favourite and Report.
//!
//! The screen is drawn over the menu that opened it and takes the keys while it is up
//! ([`LobbyScreen::holds_input`]); it asks the network side for things with
//! [`LobbyRequest`] and shows what [`LobbyState`] says.
//!
//! Test aid `NVF_PLAY_TEST_LOBBY="<seconds>:<action>,..."` (real seconds from the start):
//! `code=<code>` types a code, `join`, `open` (the lobby as the pause menu opens it),
//! `create`, `close`, `leave`, `back`, `shot=<file>` (a screenshot), `coop=on` /
//! `coop=off` (the switch, for this run only: not kept), `extra-games=on` / `extra-games=off`
//! (the host's Extra Co-op Games row set to that, kept as the row keeps it); for a guest's quest sync,
//! `quest-sync` (the toggle), `questlines` (the menu), `line=<key>` (a line of
//! `fnv_game::coop_questlines::LINES`, by key), `confirm`, `cancel`; for the lobby browser,
//! `public` (the host's lobby listed), `title=<text>`, `password=<text>` (the host's, or the
//! join's on the Join screen), `browse` (the Browse tab), `refresh`, `search=<text>`,
//! `sort=<column>` (Name, Location, Players, Ping or Region; again: the other way),
//! `row=<n>` (open the n-th row shown, from 0), `join-row`, `favourite`, `report`,
//! `report-yes`, `report-no`, `last` (the last button chosen: a page taller than the view
//! scrolls to it); `lobby` (the pause menu's Lobby entry, which opens the Lobby
//! menu), `tab=gameplay|progression|social` (a tab of that menu) and `setting=<key>=<value>`
//! (a row of the Lobby menu set as a press sets it, kept in `coop-lobby.ini`); for the host,
//! `admit` / `turn-away` (the first player asking to join; nothing when none asks) and
//! `kick` / `ban` (its first guest).

use crate::interface::{amber, bc_supported, u};
use crate::start_menu::{color, highlight, text, wrapped, Faces, Shade, ITEM, LINE};
use crate::ui_pointer::{Button, PointerState};
use crate::PlaySet;
use bevy::image::CompressedImageFormatSupport;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use nvf_assets::GameData;

/// The screen's width and top, interface units.
/// 1040: 81% of a 4:3 screen, 68% of 16:10, 61% of 16:9 (the browser's table needs the room).
const WIDTH: f32 = 1040.0;
const TOP: f32 = 150.0;
const PAD: f32 = 24.0;
/// The room kept under the panel when the screen is taller than the view [design].
const BOTTOM: f32 = 24.0;
/// Small print's line step.
const STEP: f32 = 30.0;
/// Players a lobby takes: the host and `nvf_coop::net::MAX_GUESTS` guests (nvforever's
/// co-op tests check the two agree).
pub const LOBBY_PLAYERS: usize = 6;
/// The longest code or address typed.
const MAX_TYPED: usize = 64;
/// The Co-op screen's title (the pause menu's entry's name), shown through `tr`.
const TITLE: &str = "Co-op";
/// The Questlines menu's rows shown at once; Up and Down scroll the rest [design].
const LINE_ROWS: usize = 12;
/// The Emotes menu's rows shown at once, headings included.
/// [design: ten rows fit the menu's panel under its title and the Back button.]
const EMOTE_ROWS: usize = 10;
/// The code box's place among the Code tab's buttons ([`join_acts`]): chosen as the
/// Join screen opens.
const CODE_AT: usize = 2;
/// Public lobbies shown at once on the Browse tab; Up and Down scroll the rest [design].
const BROWSE_ROWS: usize = 8;
/// The longest title, password or search typed (the service cuts titles at 40
/// [documented: docs/design/coop-lobby-browser.md §1]).
const MAX_TEXT: usize = 40;
/// The Browse table's columns: the favourite mark, Name, Location, Players, Ping, Region and
/// the lock, and each one's left edge across the panel's inner width (interface units).
const COLUMNS: [&str; 7] = ["", "Name", "Location", "Players", "Ping", "Region", ""];
const COLUMN_AT: [f32; 7] = [0.0, 24.0, 280.0, 530.0, 650.0, 780.0, 900.0];

/// The host's choices for its lobby (docs/design/coop-lobby-browser.md §4, §7): listed or
/// not, its title in the browser (empty: "<name>'s game"), and its password (empty: none).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostOptions {
    pub public: bool,
    pub title: String,
    pub password: String,
}

/// What the Browse tab asks the service for: the search, and lobbies of every version
/// (off: only this game's protocol).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowseQuery {
    pub search: String,
    pub all_versions: bool,
}

/// A public lobby as the Browse tab shows it (nvforever `coop/browse.rs` makes them from
/// the service's answer).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublicLobby {
    /// What a join takes (`K7Q-M2X`).
    pub code: String,
    pub title: String,
    pub host_name: String,
    pub place: String,
    pub players: u8,
    pub max_players: u8,
    pub locked: bool,
    pub friendly_fire: bool,
    /// "continent/country", or empty.
    pub region: String,
    /// The round trip estimated from the distance, once the service knows it.
    pub ping_ms: Option<u32>,
    /// The host's key fingerprint: what a favourite is kept by.
    pub host_fp: String,
    pub favourite: bool,
    /// Why this game cannot join it (another version, another load order), if it cannot.
    pub cannot: Option<String>,
    /// The host's build origin when it is not the main repository's (#4939; self-reported).
    pub unofficial: Option<String>,
}

/// The Browse tab's list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Browse {
    #[default]
    Idle,
    Loading,
    Ready(Vec<PublicLobby>),
    Failed(String),
}

/// The Browse table's sort: a column (its heading chosen), by Ping by default
/// [documented: docs/design/coop-lobby-browser.md §7].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    Name,
    Location,
    Players,
    #[default]
    Ping,
    Region,
}

impl Sort {
    const ALL: [Sort; 5] = [Sort::Name, Sort::Location, Sort::Players, Sort::Ping, Sort::Region];

    /// Its column in [`COLUMNS`].
    fn column(self) -> usize {
        match self {
            Sort::Name => 1,
            Sort::Location => 2,
            Sort::Players => 3,
            Sort::Ping => 4,
            Sort::Region => 5,
        }
    }

    fn by_name(n: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|s| COLUMNS[s.column()].eq_ignore_ascii_case(n.trim()))
    }

    /// A heading chosen first sorts this way: the fullest first for Players, A to Z and the
    /// nearest first otherwise.
    fn starts_descending(self) -> bool {
        self == Sort::Players
    }
}

/// Which tab of the Join screen is up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Code,
    Browse,
}

/// The Browse tab's filters kept on this side (All versions goes to the service).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Filters {
    hide_empty: bool,
    hide_full: bool,
    all_versions: bool,
}

/// Where typed text goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sink {
    Code,
    Title,
    Password,
    JoinPassword,
    Search,
    /// A text row of the Lobby menu (its place in [`crate::lobby_settings::ROWS`]): the
    /// Username.
    Row(usize),
}

/// Which screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Host,
    Join,
    /// The Lobby menu, opened by the pause menu's Lobby entry: the session's options on
    /// three tabs ([`LobbyTab`]) [design].
    Options,
}

/// The Lobby menu's tabs; each is a section of `crate::lobby_settings`' table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LobbyTab {
    #[default]
    Gameplay,
    Progression,
    Social,
}

impl LobbyTab {
    pub const ALL: [LobbyTab; 3] = [LobbyTab::Gameplay, LobbyTab::Progression, LobbyTab::Social];

    /// The table's section for the tab (and its key for the test aid).
    pub fn section(self) -> &'static str {
        match self {
            LobbyTab::Gameplay => "Gameplay",
            LobbyTab::Progression => "Progression",
            LobbyTab::Social => "Social",
        }
    }

    fn by_name(n: &str) -> Option<LobbyTab> {
        LobbyTab::ALL.into_iter().find(|t| t.section().eq_ignore_ascii_case(n.trim()))
    }
}

/// What the screen asks of the network side.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub enum LobbyRequest {
    /// Open a lobby on this game, with the host's choices for it.
    Create(HostOptions),
    /// Close it (guests are told the game ended).
    Close,
    /// Split screen's lobby (for player 2 only) opened to online players: a code is asked for.
    OpenOnline(HostOptions),
    /// Split screen's lobby closed to online players again; player 2 stays.
    CloseOnline,
    /// A guest leaves its host's lobby.
    Leave,
    /// Look for the host of this code or address, with the lobby's password (empty: none).
    Find { code: String, password: String },
    /// The Browse tab's list, asked of the service again.
    Browse(BrowseQuery),
    /// Report public lobby `code` to the service (docs/design/coop-lobby-browser.md §6).
    Report { code: String },
    /// A host made a favourite (by its key fingerprint), or no longer one.
    Favourite { host_fp: String, on: bool },
    /// Stop looking (or leave the host found).
    Cancel,
    /// The host removes guest `id`; with `ban`, keeps it out while the lobby lasts.
    Kick { id: u8, ban: bool },
    /// The host's answer to player `peer` asking to join (its number in the service's lobby).
    Admit { peer: u32, yes: bool },
    /// A guest turns its quest progression sync on or off (docs/design/coop-quest-sync.md §1).
    QuestSync(bool),
    /// A guest sits out questline `line` (a row of `fnv_game::coop_questlines::LINES`), or
    /// takes it again.
    SitOut { line: usize, out: bool },
}

/// A guest's quest progression sync as the lobby shows it (written by
/// `crate::coop_progress` while the screen is open; docs/design/coop-quest-sync.md).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestSyncView {
    /// This game is a guest with a character (the rows show).
    pub guest: bool,
    pub on: Option<bool>,
    /// The lines sat out (`fnv_game::coop_questlines::Mask`).
    pub sat_out: u64,
    /// The shown names of the shared quests part way through, and those of each line.
    pub busy: Vec<String>,
    pub busy_by_line: Vec<(usize, Vec<String>)>,
}

/// What the confirm box asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    SyncOff,
    SitOut(usize),
}

/// The host's lobby.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Hosting {
    #[default]
    Off,
    /// Split screen's lobby for player 2 on this PC only: no online code is asked for until
    /// the host opens it to online players ([`LobbyRequest::OpenOnline`]).
    Local {
        /// Why the last try to open it failed, if it did.
        note: Option<String>,
    },
    Open {
        code: String,
        /// Anything friends should know to get in, if anything.
        note: Option<String>,
    },
}

/// A guest's search for its host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Joining {
    #[default]
    Idle,
    Finding,
    /// The host answered and keeps a place.
    Found,
    Failed(String),
}

/// What the network side says (written by nvforever `coop.rs`).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct LobbyState {
    pub hosting: Hosting,
    /// The players in the lobby, this game's first.
    pub players: Vec<String>,
    pub joining: Joining,
    /// This game is a guest in another player's lobby.
    pub guest: bool,
    /// The host's guests, by id, as the list names them (for Kick and Ban).
    pub guests: Vec<(u8, String)>,
    /// The host's: players asking to join (their number, name).
    pub asks: Vec<(u32, String)>,
    /// The host's lobby is listed in the browser, and has a password.
    pub public: bool,
    pub locked: bool,
    /// The Browse tab's list.
    pub browse: Browse,
    /// The last report: the lobby's code, and what the service said.
    pub report_note: Option<(String, String)>,
    /// Split screen is on in this game (`crate::split_screen::SplitScreen::on`).
    pub split: bool,
}

/// The Co-op switch (see the module notes): off by default; its row of the settings page
/// is [`COOP_KEY`], kept in the settings file.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct CoopSwitch {
    pub on: bool,
}

/// The settings row that is the switch.
pub const COOP_KEY: &str = "coop";

impl CoopSwitch {
    /// A test aid's state: `on` (any case); anything else is off.
    pub fn read_line(line: &str) -> bool {
        line.trim().eq_ignore_ascii_case("on")
    }
}

/// The switch's row of the settings page.
fn coop_row() -> crate::settings::Setting {
    crate::settings::Setting {
        key: COOP_KEY,
        group: crate::pause::GROUP_MENUS,
        label: "Co-op",
        note: "On: the main menu shows Join Lobby and the pause menu a Co-op screen to open a lobby. It stays on while a lobby is open or joined.",
        switches: "",
        get: |w| w.get_resource::<CoopSwitch>().is_some_and(|s| s.on),
        set: |w, on| {
            if let Some(mut s) = w.get_resource_mut::<CoopSwitch>() {
                s.on = on;
                info!("co-op: switched {}", on_off(on).to_ascii_lowercase());
            }
        },
        slider: None,
    }
}

/// `NVF_PLAY_TEST_COOP=on|off` for a test run, after the settings file was read: its state
/// wins, and is not kept.
pub fn load_switch(mut switch: ResMut<CoopSwitch>) {
    if let Ok(aid) = std::env::var("NVF_PLAY_TEST_COOP") {
        switch.on = CoopSwitch::read_line(&aid);
        info!("test aid NVF_PLAY_TEST_COOP: co-op {}", on_off(switch.on).to_ascii_lowercase());
    }
}

/// The Co-op screen's switch: the switch's settings row flipped, and kept in the
/// settings file.
pub fn toggle_coop(world: &mut World) {
    let row = world.get_resource::<crate::settings::Settings>().and_then(|s| s.index(COOP_KEY));
    match row {
        Some(i) => {
            crate::settings::flip(world, i);
        }
        None => {
            if let Some(mut s) = world.get_resource_mut::<CoopSwitch>() {
                s.on = !s.on;
            }
        }
    }
}

/// The screen: which is up, what is typed.
#[derive(Resource, Default)]
pub struct LobbyScreen {
    mode: Option<Mode>,
    typed: String,
    selected: usize,
    /// The frame count as of the screen's last run, and when it opened and closed: the
    /// keys of those frames were the menu's (or are the menu's again).
    frame: u32,
    opened: u32,
    closed: Option<u32>,
    /// The Co-op switch as of this frame.
    coop: bool,
    /// The Co-op switch's button was taken: turned over by [`input`].
    coop_ask: bool,
    /// Split screen's entry while the Co-op switch is on (`crate::split_screen::SplitScreen::entry`):
    /// whether it is on (End Split Screen) or off (Add Player 2); `None`: no entry.
    split: Option<bool>,
    /// Split screen asked for by its button: started or ended by [`input`].
    split_ask: Option<bool>,
    /// A guest's quest sync as of this frame ([`QuestSyncView`]), the Questlines menu up,
    /// and the confirm box up.
    sync: QuestSyncView,
    lines: bool,
    confirm: Option<Confirm>,
    /// The Lobby page's Emotes menu: `Some(None)` the slots, `Some(Some(n))` the emotes for
    /// slot `n`; the wheel's loadout and the emotes the load order has, as of this frame.
    emotes: Option<Option<usize>>,
    loadout: [Option<usize>; crate::emotes::SLOTS],
    installed: Vec<usize>,
    /// The Lobby menu's tab, its rows as of this frame (`crate::lobby_settings::views`), and a
    /// row's new value asked for by a press (key, text): kept by [`input`] next frame.
    lobby_tab: LobbyTab,
    rows: Vec<crate::lobby_settings::RowView>,
    set_ask: Option<(String, String)>,
    /// The text row being typed into (its place in the table) and its text as typed: kept
    /// at every change ([`Self::set_ask`]), shown as typed until the box is left.
    field_row: Option<usize>,
    field: String,
    /// A change of the wheel's loadout asked for (slot, the emote put in it or None to
    /// empty it), made by [`input`] next frame.
    edit: Option<(usize, Option<usize>)>,
    /// The other players as voice chat shows them (co-op id, name, muted by this player) while
    /// Voice chat is on, as of this frame, and a Mute pressed (the id), made by [`input`] next
    /// frame. A mute is this game's own (nothing goes over the wire).
    mutes: Vec<(u8, String, bool)>,
    mute_ask: Option<u8>,
    /// The lobby browser: the host's choices, the password shown as typed, the password
    /// typed to join, the Join screen's tab, its search, filters and sort, the row opened
    /// (its code) and its Report asked.
    host: HostOptions,
    show_password: bool,
    join_password: String,
    tab: Tab,
    search: String,
    filters: Filters,
    sort: Sort,
    descending: bool,
    row: Option<String>,
    reporting: bool,
    /// The first piece shown when the screen is taller than the view (the title stays), moved
    /// by the wheel and by choosing a button out of sight, and the button the window last
    /// followed.
    scroll: usize,
    followed: Option<Act>,
    /// The long list on the screen (the Emotes, Questlines or Browse list) and its first row
    /// shown: moved by the wheel, and by keys to keep the chosen row in sight, never by the
    /// pointer resting on a row. `None` (or another list's): round the chosen row.
    list_first: Option<(ListKind, usize)>,
    /// The cursor was last moved by the pointer: the page's window does not follow it.
    hovered: bool,
    /// The Custom multipliers the lobby's difficulty lock plays at while it is Custom
    /// ([`lock_custom`]), as of this frame.
    custom: Option<fnv_game::difficulty::CustomDifficulty>,
}

/// Which long list a [`List`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    Emotes(usize),
    Lines,
    Browse,
}

/// The long list on the screen now: which, its rows (headings too), the row of the one
/// chosen (none: a button outside the list), the row shown round when the list opens with
/// none chosen, and the rows shown at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct List {
    kind: ListKind,
    total: usize,
    at: Option<usize>,
    home: usize,
    shown: usize,
}

impl LobbyScreen {
    /// Open `mode`'s screen (from a menu's entry).
    pub fn open(&mut self, mode: Mode) {
        info!("lobby: {mode:?} screen");
        self.mode = Some(mode);
        self.selected = 0;
        self.lines = false;
        self.confirm = None;
        self.emotes = None;
        self.tab = Tab::Code;
        self.row = None;
        self.reporting = false;
        self.scroll = 0;
        self.followed = None;
        self.list_first = None;
        self.hovered = false;
        if mode == Mode::Join {
            self.selected = CODE_AT;
        }
        self.opened = self.frame;
    }

    /// The pause menu's Lobby entry: the Lobby menu, on the tab it was left on.
    pub fn open_lobby_settings(&mut self) {
        let tab = self.lobby_tab;
        self.open(Mode::Options);
        self.lobby_tab = tab;
    }

    pub fn is_open(&self) -> bool {
        self.mode.is_some()
    }

    /// Whether the menus under it should leave the keys and the pointer alone this frame.
    pub fn holds_input(&self) -> bool {
        self.mode.is_some() || self.closed.is_some_and(|f| self.frame <= f + 1)
    }

    fn close(&mut self) {
        self.mode = None;
        self.field_row = None;
        self.closed = Some(self.frame);
    }
}

/// `NVF_PLAY_TEST_LOBBY`: (seconds, action), soonest first.
#[derive(Resource, Default)]
struct LobbyAid(Vec<(f32, String)>);

#[derive(Resource)]
struct LobbyLook(Faces);

#[derive(Component)]
struct LobbyRoot;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// The host's Visibility (Private or Public), Title and Password boxes, and the
    /// password's Show.
    Public,
    TitleBox,
    PasswordBox,
    ShowPassword,
    /// The Join screen's tabs, its password box, and the Browse tab's toolbar, search,
    /// headings and rows (the n-th shown, [`shown_rows`]).
    TabCode,
    TabBrowse,
    CodeBox,
    JoinPasswordBox,
    Refresh,
    HideEmpty,
    HideFull,
    AllVersions,
    SearchBox,
    SortBy(Sort),
    Row(usize),
    /// The row opened: Join, Favourite, Report, and Report's yes and no.
    JoinRow,
    Favourite,
    Report,
    ReportYes,
    ReportNo,
    Create,
    Close,
    OpenOnline,
    CloseOnline,
    Leave,
    Join,
    Back,
    /// The Co-op switch.
    Coop,
    /// Split screen: Add Player 2, or End Split Screen while it is on (`crate::split_screen`).
    Split,
    Kick(u8),
    Ban(u8),
    LetIn(u32),
    TurnAway(u32),
    /// A guest's Quest Sync toggle.
    QuestSync,
    /// Open the Questlines menu.
    Questlines,
    /// Sit this line (a row of `fnv_game::coop_questlines::LINES`) out, or take it again.
    Line(usize),
    /// The confirm box's yes and no.
    Confirm,
    Cancel,
    /// The Lobby page's Emotes menu: a slot of the wheel, the emote put in the slot chosen,
    /// and emptying that slot.
    Emotes,
    Slot(usize),
    Equip(usize),
    EmptySlot,
    /// The pause menu's Lobby entry, the Lobby menu's tabs and its rows (the n-th of
    /// `crate::lobby_settings::ROWS`).
    Lobby,
    Pane(LobbyTab),
    Setting(usize),
    /// The Social tab's Mute for the player with this co-op id (voice chat, this game only).
    Mute(u8),
}

pub struct LobbyPlugin;

impl Plugin for LobbyPlugin {
    fn build(&self, app: &mut App) {
        let mut aid = Vec::new();
        if let Ok(v) = std::env::var("NVF_PLAY_TEST_LOBBY") {
            for part in v.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                match part.split_once(':').and_then(|(t, a)| Some((t.trim().parse::<f32>().ok()?, a.trim().to_string()))) {
                    Some(x) => aid.push(x),
                    None => warn!("NVF_PLAY_TEST_LOBBY: {part:?}: expected <seconds>:<action>"),
                }
            }
            aid.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        app.init_resource::<LobbyScreen>()
            .init_resource::<LobbyState>()
            .init_resource::<CoopSwitch>()
            .init_resource::<QuestSyncView>()
            .insert_resource(LobbyAid(aid))
            .add_message::<LobbyRequest>()
            .add_systems(PostStartup, load_switch.after(crate::settings::apply_stored))
            .add_systems(
                Update,
                (input.after(crate::menu::WheelHoldSet), draw)
                    .chain()
                    .in_set(PlaySet::Ui)
                    .run_if(|s: Res<LobbyScreen>| s.mode.is_some() || s.is_changed()),
            );
        crate::settings::add_setting(app, coop_row());
        // Greyed while a lobby is open or joined: it stays on (module notes).
        crate::settings::set_disabled_status(app, COOP_KEY, |w| w.get_resource::<LobbyState>().and_then(coop_held));
    }
}

/// Whether the guest's quest sync menus (Questlines, the confirm box) are where the screen is:
/// a guest's Co-op screen, or the Lobby page.
fn guest_menus(screen: &LobbyScreen, state: &LobbyState) -> bool {
    state.guest && matches!(screen.mode, Some(Mode::Host | Mode::Options))
}

/// The rows on the Lobby menu's tab `tab`: their place in [`crate::lobby_settings::ROWS`]
/// and view. A guest in a session with a character has Quest Sync in place of the progression
/// row (the same answer).
fn tab_rows<'a>(screen: &'a LobbyScreen, state: &LobbyState, tab: LobbyTab) -> Vec<&'a crate::lobby_settings::RowView> {
    let sync_button = tab == LobbyTab::Progression && state.guest && screen.sync.guest;
    screen.rows.iter().filter(|v| crate::lobby_settings::ROWS[v.row].section == tab.section()).filter(|v| !(sync_button && crate::lobby_settings::ROWS[v.row].personal)).collect()
}

/// The Lobby menu's buttons: the tabs, then the tab's own: its rows that can be changed
/// (greyed ones are not buttons), a guest's Quest Sync and Questlines on Progression, Emotes
/// on Social, then Back.
fn option_acts(screen: &LobbyScreen, state: &LobbyState) -> Vec<Act> {
    let mut v: Vec<Act> = LobbyTab::ALL.map(Act::Pane).to_vec();
    let tab = screen.lobby_tab;
    if tab == LobbyTab::Progression && state.guest && screen.sync.guest {
        v.extend([Act::QuestSync, Act::Questlines]);
    }
    if tab == LobbyTab::Social {
        v.push(Act::Emotes);
        v.extend(screen.mutes.iter().map(|(id, _, _)| Act::Mute(*id)));
    }
    v.extend(tab_rows(screen, state, tab).into_iter().filter(|r| r.locked.is_none()).map(|r| Act::Setting(r.row)));
    v.push(Act::Back);
    v
}

/// The buttons that can be chosen, in order.
fn acts(screen: &LobbyScreen, state: &LobbyState) -> Vec<Act> {
    if screen.mode == Some(Mode::Options) {
        match screen.emotes {
            Some(None) => return (0..crate::emotes::SLOTS).map(Act::Slot).chain([Act::Back]).collect(),
            Some(Some(_)) => return screen.installed.iter().map(|&e| Act::Equip(e)).chain([Act::EmptySlot, Act::Back]).collect(),
            None => {}
        }
    }
    if guest_menus(screen, state) {
        if screen.confirm.is_some() {
            return vec![Act::Confirm, Act::Cancel];
        }
        if screen.lines {
            return (0..fnv_game::coop_questlines::LINES.len()).map(Act::Line).chain([Act::Back]).collect();
        }
    }
    match screen.mode {
        None => Vec::new(),
        Some(Mode::Options) => option_acts(screen, state),
        Some(Mode::Host) if state.guest => vec![Act::Leave, Act::Back],
        Some(Mode::Host) if !screen.coop && coop_held(state).is_none() => vec![Act::Coop, Act::Back],
        Some(Mode::Host) => {
            let switch = coop_held(state).is_none().then_some(Act::Coop);
            let split = screen.split.map(|_| Act::Split);
            match state.hosting {
                Hosting::Off => switch.into_iter().chain([Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword, Act::Create]).chain(split).chain([Act::Back]).collect(),
                Hosting::Local { .. } => [Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword].into_iter().chain(host_acts(state)).chain([Act::OpenOnline]).chain(split).chain([Act::Back]).collect(),
                // Split screen's lobby ends with split screen: only its online side closes.
                Hosting::Open { .. } if state.split => switch.into_iter().chain(host_acts(state)).chain([Act::CloseOnline]).chain(split).chain([Act::Back]).collect(),
                Hosting::Open { .. } => switch.into_iter().chain(host_acts(state)).chain([Act::Close]).chain(split).chain([Act::Back]).collect(),
            }
        }
        Some(Mode::Join) => match &state.joining {
            Joining::Found => vec![Act::Leave, Act::Back],
            Joining::Finding => vec![Act::Back],
            Joining::Idle | Joining::Failed(_) => join_acts(screen, state),
        },
    }
}

/// The Join screen's buttons before a join: the Code tab's, the Browse tab's list, or the
/// row opened.
fn join_acts(screen: &LobbyScreen, state: &LobbyState) -> Vec<Act> {
    if screen.tab == Tab::Code {
        return vec![Act::TabCode, Act::TabBrowse, Act::CodeBox, Act::JoinPasswordBox, Act::Join, Act::Back];
    }
    match opened_row(screen, state) {
        Some(_) if screen.reporting => vec![Act::ReportYes, Act::ReportNo],
        Some(r) => {
            let mut v = Vec::new();
            if r.locked && r.cannot.is_none() {
                v.push(Act::JoinPasswordBox);
            }
            if r.cannot.is_none() {
                v.push(Act::JoinRow);
            }
            v.push(Act::Favourite);
            if !reported(state, &r.code) {
                v.push(Act::Report);
            }
            v.push(Act::Back);
            v
        }
        None => {
            let mut v = vec![Act::TabCode, Act::TabBrowse, Act::Refresh, Act::HideEmpty, Act::HideFull, Act::AllVersions, Act::SearchBox];
            v.extend(Sort::ALL.map(Act::SortBy));
            v.extend((0..shown_rows(screen, state).len()).map(Act::Row));
            v.push(Act::Back);
            v
        }
    }
}

/// The row opened on the Browse tab, while the list still has it.
fn opened_row(screen: &LobbyScreen, state: &LobbyState) -> Option<PublicLobby> {
    let code = screen.row.as_deref()?;
    match &state.browse {
        Browse::Ready(rows) => rows.iter().find(|r| r.code == code).cloned(),
        _ => None,
    }
}

/// This game reported lobby `code` (a game reports a lobby once, docs/design/coop-lobby-browser.md §6).
fn reported(state: &LobbyState, code: &str) -> bool {
    state.report_note.as_ref().is_some_and(|(c, _)| c == code)
}

/// The Browse tab's rows as shown: the filters kept here, favourites first, then by the
/// sort (docs/design/coop-lobby-browser.md §7).
fn shown_rows(screen: &LobbyScreen, state: &LobbyState) -> Vec<PublicLobby> {
    let Browse::Ready(rows) = &state.browse else { return Vec::new() };
    let f = screen.filters;
    let mut v: Vec<PublicLobby> = rows.iter().filter(|r| !(f.hide_empty && r.players <= 1) && !(f.hide_full && r.players >= r.max_players) && (f.all_versions || r.cannot.is_none())).cloned().collect();
    v.sort_by(|a, b| {
        let o = match screen.sort {
            Sort::Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            Sort::Location => a.place.to_lowercase().cmp(&b.place.to_lowercase()),
            Sort::Players => a.players.cmp(&b.players),
            Sort::Ping => a.ping_ms.unwrap_or(u32::MAX).cmp(&b.ping_ms.unwrap_or(u32::MAX)),
            Sort::Region => a.region.cmp(&b.region),
        };
        b.favourite.cmp(&a.favourite).then(if screen.descending { o.reverse() } else { o })
    });
    v
}

/// What the Browse tab asks the service for now.
fn query(screen: &LobbyScreen) -> BrowseQuery {
    BrowseQuery { search: screen.search.trim().to_string(), all_versions: screen.filters.all_versions }
}

/// The host's buttons for the players asking and the guests, in the screen's order.
fn host_acts(state: &LobbyState) -> Vec<Act> {
    let asks = state.asks.iter().flat_map(|(p, _)| [Act::LetIn(*p), Act::TurnAway(*p)]);
    let guests = state.guests.iter().flat_map(|(id, _)| [Act::Kick(*id), Act::Ban(*id)]);
    asks.chain(guests).collect()
}

/// Why the Co-op switch cannot be turned off now, if it cannot: a lobby is open or this
/// game is a guest (see the module notes).
fn coop_held(state: &LobbyState) -> Option<&'static str> {
    if state.guest {
        Some(tr("leave the lobby to turn it off"))
    } else if state.split {
        Some(tr("end split screen to turn it off"))
    } else if state.hosting != Hosting::Off {
        Some(tr("close the lobby to turn it off"))
    } else {
        None
    }
}

/// The code-typing step of the join screen.
fn typing(screen: &LobbyScreen, state: &LobbyState) -> bool {
    screen.mode == Some(Mode::Join) && screen.tab == Tab::Code && matches!(state.joining, Joining::Idle | Joining::Failed(_))
}

/// Where typed text goes now: the box chosen (the code's also while Join is chosen).
fn sink(screen: &LobbyScreen, state: &LobbyState) -> Option<Sink> {
    match acts(screen, state).get(screen.selected).copied()? {
        Act::TitleBox => Some(Sink::Title),
        Act::PasswordBox => Some(Sink::Password),
        Act::JoinPasswordBox => Some(Sink::JoinPassword),
        Act::SearchBox => Some(Sink::Search),
        Act::CodeBox | Act::Join if typing(screen, state) => Some(Sink::Code),
        Act::Setting(i) if text_row(i).is_some() => Some(Sink::Row(i)),
        _ => None,
    }
}

/// The most bytes text row `i` of the Lobby menu holds; `None`: it is not a text row.
fn text_row(i: usize) -> Option<usize> {
    match crate::lobby_settings::ROWS.get(i)?.kind {
        crate::lobby_settings::Kind::Text { max } => Some(max),
        _ => None,
    }
}

/// The text a sink types into.
fn text_of(screen: &mut LobbyScreen, to: Sink) -> &mut String {
    match to {
        Sink::Code => &mut screen.typed,
        Sink::Title => &mut screen.host.title,
        Sink::Password => &mut screen.host.password,
        Sink::JoinPassword => &mut screen.join_password,
        Sink::Search => &mut screen.search,
        Sink::Row(_) => &mut screen.field,
    }
}

/// Typed characters into `to`: a code or an address (`ip:port`, an IPv6 address in
/// brackets) in capitals, else any printable text, at most [`MAX_TEXT`] characters.
fn type_into(screen: &mut LobbyScreen, to: Sink, t: &str) {
    let row_max = match to {
        Sink::Row(i) => text_row(i),
        _ => None,
    };
    let text = text_of(screen, to);
    for c in t.chars() {
        if let Some(max) = row_max {
            if c.is_control() {
                continue;
            }
            if text.len() + c.len_utf8() > max {
                break;
            }
            text.push(c);
        } else if to == Sink::Code {
            if (c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '[' | ']')) && text.len() < MAX_TYPED {
                text.push(c.to_ascii_uppercase());
            }
        } else if !c.is_control() && text.chars().count() < MAX_TEXT {
            text.push(c);
        }
    }
}

/// Enter in a box: Join for the code and the join password, Refresh for the search, the
/// next button for the host's boxes.
fn enter_in(screen: &LobbyScreen, to: Sink) -> Option<Act> {
    match to {
        Sink::Code => Some(Act::Join),
        Sink::JoinPassword if screen.tab == Tab::Code => Some(Act::Join),
        Sink::JoinPassword => Some(Act::JoinRow),
        Sink::Search => Some(Act::Refresh),
        Sink::Title | Sink::Password | Sink::Row(_) => None,
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn input(
    mut commands: Commands,
    real: Res<Time<Real>>,
    frames: Option<Res<bevy::diagnostic::FrameCount>>,
    mut aid: ResMut<LobbyAid>,
    mut screen: ResMut<LobbyScreen>,
    state: Res<LobbyState>,
    keys: Res<ButtonInput<KeyCode>>,
    mut typed: MessageReader<KeyboardInput>,
    buttons: Query<(&PointerState, &Act), Changed<PointerState>>,
    mut asks: MessageWriter<LobbyRequest>,
    mut switch: ResMut<CoopSwitch>,
    sync: Option<Res<QuestSyncView>>,
    lobby: Option<Res<crate::lobby_settings::LobbySettings>>,
    mut split: Option<ResMut<crate::split_screen::SplitScreen>>,
    (mut loadout, book, mut chat, mates): (Option<ResMut<crate::emotes::EmoteSlots>>, Option<Res<crate::emotes::EmoteBook>>, Option<ResMut<crate::coop_voice::VoiceChat>>, Option<Res<crate::coop_mates::SocialMates>>),
    (mut wheel, mut moved, hold, mut wheel_px, form_over): (MessageReader<bevy::input::mouse::MouseWheel>, MessageReader<bevy::window::CursorMoved>, Option<Res<crate::menu::WheelHold>>, Local<f32>, Option<Res<crate::pause::FormOver>>),
) {
    let wheel_steps = wheel_steps(&mut wheel_px, wheel.read().map(|w| if w.unit == bevy::input::mouse::MouseScrollUnit::Line { w.y } else { w.y / 40.0 }).sum());
    let pointer_moved = moved.read().count() > 0;
    let wheel_held = hold.as_deref().is_some_and(|h| h.held());
    screen.frame = frames.map_or(screen.frame.wrapping_add(1), |f| f.0);
    if let Some(l) = loadout.as_deref() {
        if screen.loadout != l.slots {
            screen.loadout = l.slots;
        }
    }
    if let Some(b) = book.as_deref() {
        // In the order the menu draws them: by category, then the catalogue's.
        let mut installed: Vec<usize> = (0..crate::emotes::CATALOG.len()).filter(|&i| b.available(i)).collect();
        installed.sort_by_key(|&i| crate::emotes::Category::ALL.iter().position(|c| *c == crate::emotes::CATALOG[i].category));
        if screen.installed != installed {
            screen.installed = installed;
        }
    }
    if let Some((slot, e)) = screen.edit.take() {
        if let Some(l) = loadout.as_deref_mut() {
            match e {
                Some(e) => {
                    l.equip(slot, e);
                    info!("emotes: slot {} is now {} ({})", slot + 1, crate::emotes::CATALOG[e].key, l.line());
                }
                None => {
                    l.empty(slot);
                    info!("emotes: slot {} emptied ({})", slot + 1, l.line());
                }
            }
            l.save();
        }
    }
    // A Mute pressed last frame (voice chat's own state, this game only), and the players as
    // the Social tab lists them: the others, while Voice chat is on.
    if let (Some(id), Some(c)) = (screen.mute_ask.take(), chat.as_deref_mut()) {
        let now = c.toggle_mute(id);
        info!("lobby: voice mute of player {id} {}", if now { "on" } else { "off" });
    }
    let mutes = mutes_of(chat.as_deref(), mates.as_deref());
    if screen.mutes != mutes {
        screen.mutes = mutes;
    }
    // A row pressed last frame: kept at once (`crate::lobby_settings::set_text`).
    if let Some((k, v)) = screen.set_ask.take() {
        commands.queue(move |world: &mut World| {
            crate::lobby_settings::set_text(world, &k, &v);
        });
    }
    // The rows as the menu shows them.
    let hosting = matches!(state.hosting, Hosting::Open { .. });
    let rows = lobby.as_deref().map(|l| crate::lobby_settings::views(l, hosting)).unwrap_or_default();
    if screen.rows != rows {
        screen.rows = rows;
    }
    let custom = lobby.as_deref().and_then(lock_custom);
    if screen.custom != custom {
        screen.custom = custom;
    }
    let sync = sync.as_deref().cloned().unwrap_or_default();
    if screen.sync != sync {
        screen.sync = sync;
    }
    // Not a guest any more: its menus go.
    if !state.guest && (screen.lines || screen.confirm.is_some()) {
        screen.lines = false;
        screen.confirm = None;
    }
    // The switch turned over last frame.
    if std::mem::take(&mut screen.coop_ask) {
        commands.queue(toggle_coop);
    }
    if screen.coop != switch.on {
        screen.coop = switch.on;
    }
    // Split screen's button, asked for last frame: it starts or ends with the game going on
    // (nvforever `split.rs`), and the screen closes for the game.
    if let Some(start) = screen.split_ask.take() {
        if let Some(s) = split.as_mut() {
            info!("lobby: {}", if start { crate::split_screen::ADD_LABEL } else { crate::split_screen::END_LABEL });
            s.ask = Some(start);
            screen.close();
            commands.queue(crate::pause::resume_game);
        }
    }
    // Split screen is offered while the switch is on, and shown as it stands.
    let entry = if switch.on { crate::split_screen::SplitScreen::entry(split.as_deref()) } else { None };
    if screen.split != entry {
        screen.split = entry;
    }
    let typed: Vec<KeyboardInput> = typed.read().cloned().collect();
    let now = real.elapsed_secs();
    let mut aids = Vec::new();
    while aid.0.first().is_some_and(|(t, _)| *t <= now) {
        let (_, a) = aid.0.remove(0);
        info!("test aid NVF_PLAY_TEST_LOBBY: {a}");
        aids.push(a);
    }
    for a in aids {
        if let Some(file) = a.strip_prefix("shot=") {
            // A bare name goes where the other shots go (`NVF_PLAY_TEST_SHOT_DIR`).
            let mut path = std::path::PathBuf::from(file);
            if path.is_relative() {
                if let Some(dir) = std::env::var_os("NVF_PLAY_TEST_SHOT_DIR").filter(|d| !d.is_empty()) {
                    path = std::path::PathBuf::from(dir).join(path);
                }
            }
            commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(bevy::render::view::screenshot::save_to_disk(path));
        } else if let Some(code) = a.strip_prefix("code=") {
            if screen.mode.is_none() {
                screen.open(Mode::Join);
            }
            screen.typed = code.to_string();
        } else if let Some(v) = a.strip_prefix("coop=") {
            switch.on = CoopSwitch::read_line(v);
            screen.coop = switch.on;
            info!("test aid NVF_PLAY_TEST_LOBBY: co-op {} (not kept)", on_off(switch.on).to_ascii_lowercase());
        } else if let Some(row) = a.strip_prefix("setting=") {
            match row.split_once('=') {
                Some((k, v)) => {
                    let (k, v) = (k.trim().to_string(), v.trim().to_string());
                    commands.queue(move |world: &mut World| {
                        crate::lobby_settings::set_text(world, &k, &v);
                    });
                }
                None => warn!("NVF_PLAY_TEST_LOBBY: setting={row:?}: expected <row key>=<value>"),
            }
        } else if let Some(t) = a.strip_prefix("tab=") {
            match LobbyTab::by_name(t) {
                Some(tab) => {
                    if screen.mode != Some(Mode::Options) {
                        screen.open(Mode::Options);
                    }
                    take(&mut screen, &state, Act::Pane(tab), &mut asks);
                }
                None => warn!("NVF_PLAY_TEST_LOBBY: tab={t:?}: expected gameplay, progression or social"),
            }
        } else if let Some(v) = a.strip_prefix("extra-games=") {
            // The host's extra-games row set to a state, whatever the settings file held.
            let want = if CoopSwitch::read_line(v) { "1" } else { "0" };
            commands.queue(move |world: &mut World| {
                crate::lobby_settings::set_text(world, crate::extra_games::KEY, want);
            });
        } else if let Some(t) = a.strip_prefix("title=") {
            screen.host.title = t.to_string();
        } else if let Some(t) = a.strip_prefix("password=") {
            if screen.mode == Some(Mode::Join) {
                screen.join_password = t.to_string();
            } else {
                screen.host.password = t.to_string();
            }
        } else if let Some(t) = a.strip_prefix("search=") {
            screen.search = t.to_string();
            take(&mut screen, &state, Act::Refresh, &mut asks);
        } else if let Some(t) = a.strip_prefix("sort=") {
            match Sort::by_name(t) {
                Some(by) => take(&mut screen, &state, Act::SortBy(by), &mut asks),
                None => warn!("NVF_PLAY_TEST_LOBBY: no column {t:?}"),
            }
        } else if let Some(n) = a.strip_prefix("row=") {
            match n.trim().parse::<usize>() {
                Ok(i) => take(&mut screen, &state, Act::Row(i), &mut asks),
                Err(_) => warn!("NVF_PLAY_TEST_LOBBY: row={n:?}: expected a number"),
            }
        } else if let Some(n) = a.strip_prefix("slot=") {
            match n.trim().parse::<usize>() {
                Ok(i) if (1..=crate::emotes::SLOTS).contains(&i) => {
                    if screen.mode != Some(Mode::Options) {
                        screen.open(Mode::Options);
                    }
                    screen.emotes = Some(None);
                    take(&mut screen, &state, Act::Slot(i - 1), &mut asks);
                }
                _ => warn!("NVF_PLAY_TEST_LOBBY: slot={n:?}: expected 1 to {}", crate::emotes::SLOTS),
            }
        } else if let Some(k) = a.strip_prefix("equip=") {
            match crate::emotes::by_key(k.trim()) {
                Some(e) => take(&mut screen, &state, Act::Equip(e), &mut asks),
                None => warn!("NVF_PLAY_TEST_LOBBY: no emote {k:?}"),
            }
        } else if let Some(k) = a.strip_prefix("line=") {
            match fnv_game::coop_questlines::index(k) {
                Some(i) => take(&mut screen, &state, Act::Line(i), &mut asks),
                None => warn!("NVF_PLAY_TEST_LOBBY: no questline {k:?}"),
            }
        } else {
            let act = match a.as_str() {
                "join" => Some(Act::Join),
                // The pause menu's Co-op entry: the lobby as it stands.
                "open" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Host);
                    }
                    None
                }
                "create" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Host);
                    }
                    Some(Act::Create)
                }
                "public" => {
                    screen.host.public = true;
                    None
                }
                "browse" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Join);
                    }
                    Some(Act::TabBrowse)
                }
                // The host's first player asking, or first guest.
                "admit" => state.asks.first().map(|(p, _)| Act::LetIn(*p)),
                "turn-away" => state.asks.first().map(|(p, _)| Act::TurnAway(*p)),
                "kick" => state.guests.first().map(|(id, _)| Act::Kick(*id)),
                "ban" => state.guests.first().map(|(id, _)| Act::Ban(*id)),
                "refresh" => Some(Act::Refresh),
                "join-row" => Some(Act::JoinRow),
                "favourite" => Some(Act::Favourite),
                "report" => Some(Act::Report),
                "report-yes" => Some(Act::ReportYes),
                "report-no" => Some(Act::ReportNo),
                "close" => Some(Act::Close),
                "open-online" => Some(Act::OpenOnline),
                "close-online" => Some(Act::CloseOnline),
                // The Lobby menu itself, opened without the Co-op screen.
                "options" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Options);
                    }
                    None
                }
                "emotes" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Options);
                    }
                    Some(Act::Emotes)
                }
                "empty-slot" => Some(Act::EmptySlot),
                // The pause menu's Lobby entry (the Lobby menu opened first, if none is).
                "lobby" | "lobby-settings" => {
                    if screen.mode.is_none() {
                        screen.open(Mode::Options);
                    }
                    Some(Act::Lobby)
                }
                // Split screen's button (Add Player 2, or End Split Screen while it is on).
                "split" => Some(Act::Split),
                // The last button chosen: a page taller than the view scrolls to it.
                "last" => {
                    screen.selected = usize::MAX;
                    None
                }
                "leave" => Some(Act::Leave),
                "back" => Some(Act::Back),
                "quest-sync" => Some(Act::QuestSync),
                "questlines" => Some(Act::Questlines),
                "confirm" => Some(Act::Confirm),
                "cancel" => Some(Act::Cancel),
                other => {
                    warn!("NVF_PLAY_TEST_LOBBY: no action {other:?}");
                    None
                }
            };
            if let Some(act) = act {
                take(&mut screen, &state, act, &mut asks);
            }
        }
    }
    if screen.mode.is_none() || form_over.as_deref().is_some_and(|f| f.0) {
        return;
    }
    // The frame it opened in, the keys were the menu's.
    if screen.frame <= screen.opened + 1 {
        return;
    }
    // A long list keeps the rows it shows until the wheel or a key moves them: pinned here,
    // so the pointer taking another row never scrolls it [design].
    let open_list = list_now(&screen, &state);
    screen.list_first = open_list.map(|l| (l.kind, shown_first(&screen, &l)));
    // The wheel scrolls the long list, or else a screen taller than the view (drawn by
    // [`window`]); it never moves the cursor. (Whole rows, kept by [`wheel_steps`]; up is
    // positive.)
    if wheel_steps != 0 {
        match open_list {
            Some(l) => screen.list_first = Some((l.kind, list_wheel(shown_first(&screen, &l), l.total, l.shown, -wheel_steps))),
            None => screen.scroll = screen.scroll.saturating_add_signed(-(wheel_steps as isize)),
        }
    }
    let list = acts(&screen, &state);
    if list.is_empty() {
        return;
    }
    screen.selected = screen.selected.min(list.len() - 1);
    let mut chosen = None;
    for (p, act) in &buttons {
        if let Some(i) = list.iter().position(|a| a == act) {
            match p {
                PointerState::Hovered if hover_takes(pointer_moved, wheel_held) => {
                    screen.selected = i;
                    screen.hovered = true;
                }
                PointerState::Hovered => {}
                PointerState::Pressed if matches!(*act, Act::Setting(row) if text_row(row).is_some()) => {
                    screen.selected = i;
                }
                PointerState::Pressed => chosen = Some(*act),
                PointerState::None => {}
            }
        }
    }
    let to = sink(&screen, &state);
    // A text row chosen: typed from its kept text; left: shown from the store again.
    match to {
        Some(Sink::Row(i)) if screen.field_row != Some(i) => {
            screen.field = screen.rows.iter().find(|r| r.row == i).map(|r| r.text.clone()).unwrap_or_default();
            screen.field_row = Some(i);
        }
        Some(Sink::Row(_)) => {}
        _ if screen.field_row.is_some() => screen.field_row = None,
        _ => {}
    }
    let field_before = screen.field.clone();
    let before = screen.selected;
    if let Some(to) = to {
        for k in typed.iter().filter(|k| k.state.is_pressed()) {
            match &k.logical_key {
                Key::Backspace => {
                    text_of(&mut screen, to).pop();
                }
                Key::Enter => match enter_in(&screen, to) {
                    Some(act) => chosen = Some(act),
                    None => screen.selected = (screen.selected + 1) % list.len(),
                },
                _ => {
                    if let Some(t) = k.text.as_deref() {
                        type_into(&mut screen, to, t);
                    }
                }
            }
        }
    } else if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
        chosen = list.get(screen.selected).copied();
    }
    // A text row typed into: kept at once, as a press keeps a switch.
    if let Some(Sink::Row(i)) = to {
        if screen.field != field_before {
            screen.set_ask = Some((crate::lobby_settings::ROWS[i].key.to_string(), screen.field.clone()));
        }
    }
    if keys.any_just_pressed([KeyCode::ArrowUp, KeyCode::ArrowLeft]) {
        screen.selected = (screen.selected + list.len() - 1) % list.len();
    }
    if keys.any_just_pressed([KeyCode::ArrowDown, KeyCode::ArrowRight]) {
        screen.selected = (screen.selected + 1) % list.len();
    }
    // The Emotes menu's long lists: Page Up and Down, Home and End move the cursor too
    // [design].
    let mut jumped = false;
    if screen.mode == Some(Mode::Options) && screen.emotes.is_some() {
        // The last button (Back) is not on the way: jumps stop at the row before.
        let reach = emote_reach(list.len());
        for (key, jump) in [(KeyCode::PageUp, EmoteJump::PageUp), (KeyCode::PageDown, EmoteJump::PageDown), (KeyCode::Home, EmoteJump::Home), (KeyCode::End, EmoteJump::End)] {
            if keys.just_pressed(key) {
                screen.selected = emote_jump(screen.selected, reach, jump);
                jumped = true;
            }
        }
    }
    // A key moved the cursor: the page's window and a long list follow it into sight.
    if screen.selected != before || jumped {
        screen.hovered = false;
        if let Some(l) = list_now(&screen, &state) {
            screen.list_first = Some((l.kind, list_follow(shown_first(&screen, &l), l.at, l.total, l.shown)));
        }
    }
    if keys.just_pressed(KeyCode::Escape) {
        chosen = Some(Act::Back);
    }
    if let Some(act) = chosen {
        take(&mut screen, &state, act, &mut asks);
    }
}

fn take(screen: &mut LobbyScreen, state: &LobbyState, act: Act, asks: &mut MessageWriter<LobbyRequest>) {
    info!("lobby: {act:?}");
    if let Some(ask) = sync_press(screen, state, act) {
        if let Some(ask) = ask {
            info!("lobby: {ask:?}");
            asks.write(ask);
        }
        return;
    }
    match act {
        // Taken by `sync_press`.
        Act::QuestSync | Act::Questlines | Act::Line(_) | Act::Confirm | Act::Cancel => {}
        Act::Mute(id) => screen.mute_ask = Some(id),
        Act::Emotes => {
            screen.emotes = Some(None);
            screen.selected = 0;
        }
        Act::Slot(n) => {
            screen.emotes = Some(Some(n));
            screen.selected = screen.loadout.get(n).copied().flatten().and_then(|e| screen.installed.iter().position(|&i| i == e)).unwrap_or(0);
        }
        Act::Equip(e) => {
            if let Some(Some(n)) = screen.emotes {
                screen.edit = Some((n, Some(e)));
                screen.emotes = Some(None);
                screen.selected = n;
            }
        }
        Act::EmptySlot => {
            if let Some(Some(n)) = screen.emotes {
                screen.edit = Some((n, None));
                screen.emotes = Some(None);
                screen.selected = n;
            }
        }
        // The pause menu's Lobby entry: the Lobby menu, on the tab it was left on.
        Act::Lobby => screen.open_lobby_settings(),
        Act::Pane(t) => {
            screen.lobby_tab = t;
            screen.selected = LobbyTab::ALL.iter().position(|x| *x == t).unwrap_or(0);
        }
        // A click can reach a box without a preceding hover taking the selection.
        Act::Setting(i) if text_row(i).is_some() => {
            if let Some(selected) = acts(screen, state).iter().position(|a| *a == act) {
                screen.selected = selected;
            }
        }
        Act::Setting(i) => match screen.rows.iter().find(|r| r.row == i).filter(|r| r.locked.is_none()).and_then(crate::lobby_settings::pressed) {
            Some(text) => screen.set_ask = Some((crate::lobby_settings::ROWS[i].key.to_string(), text)),
            None => info!("lobby: row {i} cannot be changed here"),
        },
        // Back from the Emotes menu: slot list, then the page.
        Act::Back if screen.mode == Some(Mode::Options) && screen.emotes.is_some() => {
            let slot = screen.emotes.flatten();
            screen.emotes = slot.map(|_| None);
            screen.selected = slot.unwrap_or(0);
        }
        // Boxes: chosen, then typed into.
        Act::TitleBox | Act::PasswordBox | Act::CodeBox | Act::JoinPasswordBox | Act::SearchBox => {}
        Act::Public => screen.host.public = !screen.host.public,
        Act::ShowPassword => screen.show_password = !screen.show_password,
        Act::TabCode => {
            screen.tab = Tab::Code;
            screen.row = None;
            screen.selected = CODE_AT;
        }
        Act::TabBrowse => {
            if screen.tab != Tab::Browse {
                screen.tab = Tab::Browse;
                screen.row = None;
                screen.selected = 1;
                asks.write(LobbyRequest::Browse(query(screen)));
            }
        }
        Act::Refresh => {
            asks.write(LobbyRequest::Browse(query(screen)));
        }
        Act::HideEmpty => screen.filters.hide_empty = !screen.filters.hide_empty,
        Act::HideFull => screen.filters.hide_full = !screen.filters.hide_full,
        Act::AllVersions => {
            screen.filters.all_versions = !screen.filters.all_versions;
            asks.write(LobbyRequest::Browse(query(screen)));
        }
        Act::SortBy(by) => {
            if screen.sort == by {
                screen.descending = !screen.descending;
            } else {
                screen.sort = by;
                screen.descending = by.starts_descending();
            }
            info!("lobby: Browse sorted by {by:?}{}", if screen.descending { ", descending" } else { "" });
        }
        Act::Row(i) => match shown_rows(screen, state).get(i) {
            Some(r) => {
                info!("lobby: Browse row {i}: {} ({})", r.title, r.code);
                screen.row = Some(r.code.clone());
                screen.reporting = false;
                screen.selected = 0;
            }
            None => info!("lobby: Browse has no row {i}"),
        },
        Act::JoinRow => {
            if let Some(r) = opened_row(screen, state).filter(|r| r.cannot.is_none()) {
                let password = if r.locked { screen.join_password.clone() } else { String::new() };
                asks.write(LobbyRequest::Find { code: r.code, password });
            }
        }
        Act::Favourite => {
            if let Some(r) = opened_row(screen, state) {
                asks.write(LobbyRequest::Favourite { host_fp: r.host_fp, on: !r.favourite });
            }
        }
        // Report asks first, Cancel chosen.
        Act::Report => {
            screen.reporting = true;
            screen.selected = 1;
        }
        Act::ReportYes | Act::ReportNo => {
            screen.reporting = false;
            if let Some(r) = opened_row(screen, state).filter(|_| act == Act::ReportYes) {
                asks.write(LobbyRequest::Report { code: r.code });
            }
            screen.selected = 0;
        }
        Act::Create => {
            asks.write(LobbyRequest::Create(screen.host.clone()));
        }
        Act::Close => {
            asks.write(LobbyRequest::Close);
        }
        Act::OpenOnline => {
            asks.write(LobbyRequest::OpenOnline(screen.host.clone()));
        }
        Act::CloseOnline => {
            asks.write(LobbyRequest::CloseOnline);
        }
        Act::Leave => {
            asks.write(LobbyRequest::Leave);
        }
        Act::Kick(id) => {
            asks.write(LobbyRequest::Kick { id, ban: false });
        }
        Act::Ban(id) => {
            asks.write(LobbyRequest::Kick { id, ban: true });
        }
        Act::LetIn(peer) => {
            asks.write(LobbyRequest::Admit { peer, yes: true });
        }
        Act::TurnAway(peer) => {
            asks.write(LobbyRequest::Admit { peer, yes: false });
        }
        Act::Coop => match coop_held(state) {
            Some(why) => info!("lobby: co-op stays on: {why}"),
            None => screen.coop_ask = true,
        },
        Act::Split => match screen.split {
            Some(on) => screen.split_ask = Some(!on),
            None => info!("lobby: split screen cannot start here"),
        },
        Act::Join => {
            let code = screen.typed.trim().to_string();
            if !code.is_empty() {
                asks.write(LobbyRequest::Find { code, password: screen.join_password.clone() });
            }
        }
        // Back from Report's question, or from a row opened: the row, or the list.
        Act::Back if screen.reporting => screen.reporting = false,
        Act::Back if screen.mode == Some(Mode::Join) && screen.row.is_some() && matches!(state.joining, Joining::Idle | Joining::Failed(_)) => {
            let code = screen.row.take();
            screen.selected = shown_rows(screen, state).iter().position(|r| Some(&r.code) == code.as_ref()).map_or(0, |i| join_acts(screen, state).iter().position(|a| *a == Act::Row(i)).unwrap_or(0));
        }
        Act::Back => match (screen.mode, &state.joining) {
            // Back from the search: to the code again.
            (Some(Mode::Join), Joining::Finding) => {
                asks.write(LobbyRequest::Cancel);
                screen.selected = 0;
            }
            // Back from a lobby joined: the screen closes, the guest stays in.
            (Some(Mode::Join), Joining::Found) => screen.close(),
            (Some(Mode::Join), _) => {
                asks.write(LobbyRequest::Cancel);
                screen.close();
            }
            // Back from the Lobby menu: the screen closes, to the pause menu it was opened from.
            _ => screen.close(),
        },
    }
}

/// A guest's Quest Sync toggle, Questlines menu and confirm box (docs/design/coop-quest-sync.md
/// §1, §4): `Some` when `act` was one of theirs (with what to ask, if anything), `None` for
/// every other act. Turning sync off, or sitting a line out, while shared quests are part way
/// through opens the confirm box first, Cancel chosen.
fn sync_press(screen: &mut LobbyScreen, state: &LobbyState, act: Act) -> Option<Option<LobbyRequest>> {
    use fnv_game::coop_questlines::bit;
    if !guest_menus(screen, state) {
        return None;
    }
    let back_to = |screen: &mut LobbyScreen, to: Act| {
        screen.selected = acts(screen, state).iter().position(|a| *a == to).unwrap_or(0);
    };
    let ask = match act {
        Act::QuestSync if screen.sync.on == Some(true) && !screen.sync.busy.is_empty() => {
            screen.confirm = Some(Confirm::SyncOff);
            screen.selected = 1;
            None
        }
        Act::QuestSync => Some(LobbyRequest::QuestSync(screen.sync.on != Some(true))),
        Act::Questlines => {
            screen.lines = true;
            screen.selected = 0;
            None
        }
        Act::Line(i) if screen.sync.sat_out & bit(i) != 0 => Some(LobbyRequest::SitOut { line: i, out: false }),
        Act::Line(i) if screen.sync.on == Some(true) && screen.sync.busy_by_line.iter().any(|(l, _)| *l == i) => {
            screen.confirm = Some(Confirm::SitOut(i));
            screen.selected = 1;
            None
        }
        Act::Line(i) => Some(LobbyRequest::SitOut { line: i, out: true }),
        Act::Confirm | Act::Cancel | Act::Back if screen.confirm.is_some() => {
            let c = screen.confirm.take();
            let yes = act == Act::Confirm;
            match c {
                Some(Confirm::SitOut(i)) => {
                    back_to(screen, Act::Line(i));
                    yes.then_some(LobbyRequest::SitOut { line: i, out: true })
                }
                _ => {
                    back_to(screen, Act::QuestSync);
                    yes.then_some(LobbyRequest::QuestSync(false))
                }
            }
        }
        Act::Confirm | Act::Cancel => None,
        Act::Back if screen.lines => {
            screen.lines = false;
            back_to(screen, Act::Questlines);
            None
        }
        _ => return None,
    };
    Some(ask)
}

/// The Quest Sync button [design: our own words; the original has no such option].
fn quest_sync_label(on: Option<bool>) -> String {
    trf("Quest Sync: {state}", &[("state", &on_off(on == Some(true)))])
}

/// What the screen shows, kept to see when it changes.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Title(String),
    Line(String, Shade),
    Big(String),
    Button(Act, String),
    /// A row of a list, as wide as the panel, in small print (the Questlines menu).
    Row(Act, String),
    /// A button that cannot be taken now: greyed, no pointer.
    Off(String),
    /// A box typed into, as wide as the panel: its label and text (the code's in large
    /// print).
    Input(Act, String),
    /// Buttons side by side (the Join screen's tabs, the Browse tab's toolbar): each one's
    /// words, and whether it is on (a tab shown, a filter set).
    Bar(Vec<(Act, String, bool)>),
    /// The Browse table's headings, each at its column ([`COLUMN_AT`]), the sorted one
    /// marked.
    Heads(Vec<(Act, String, usize)>),
    /// A row of the Browse table: its cells, one a column.
    Cells(Act, Vec<String>, Shade),
    /// A note in dim small print (empty: none now), as tall as the tallest of the notes it
    /// may show, so what is under it never moves.
    Note(String, Vec<String>),
}

/// The other players voice chat lists on the Social tab: (co-op id, name, muted by this
/// player), while Voice chat is on; none otherwise.
fn mutes_of(chat: Option<&crate::coop_voice::VoiceChat>, mates: Option<&crate::coop_mates::SocialMates>) -> Vec<(u8, String, bool)> {
    match (chat, mates) {
        (Some(c), Some(m)) if c.enabled => m.mates.iter().filter(|p| Some(p.id) != m.me).map(|p| (p.id, p.name.clone(), c.muted.contains(&p.id))).collect(),
        _ => Vec::new(),
    }
}

fn on_off(on: bool) -> &'static str {
    if on {
        tr("On")
    } else {
        tr("Off")
    }
}

/// The Co-op switch's button.
fn coop_label(on: bool) -> String {
    trf("Co-op: {state}", &[("state", &on_off(on))])
}

/// Whether a button the pointer rests on takes the selection: only when the pointer moved
/// and no wheel step holds it, so a redraw under a resting pointer or the wheel's own scroll
/// leaves the cursor alone (as `menu_mouse` does with `WheelHold`) [design].
fn hover_takes(pointer_moved: bool, wheel_held: bool) -> bool {
    pointer_moved && !wheel_held
}

/// Whole wheel steps out of `delta` (in rows), the remainder kept in `left` for the next
/// frames so a trackpad's small pixel deltas add up.
fn wheel_steps(left: &mut f32, delta: f32) -> i32 {
    *left += delta;
    let n = left.trunc();
    *left -= n;
    n as i32
}

/// The rows jumps and the wheel may reach in a list of `len` buttons whose last is Back.
fn emote_reach(len: usize) -> usize {
    len.saturating_sub(1).max(1)
}

/// How far a jump key moves the cursor in the Emotes menu's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmoteJump {
    PageUp,
    PageDown,
    Home,
    End,
}

/// The cursor after a jump key in a list of `len` rows: a page is the rows shown less two
/// kept for context, and the ends stop the cursor (no wrap) [design].
fn emote_jump(selected: usize, len: usize, jump: EmoteJump) -> usize {
    let last = len.saturating_sub(1);
    let page = EMOTE_ROWS - 2;
    match jump {
        EmoteJump::PageUp => selected.saturating_sub(page),
        EmoteJump::PageDown => (selected + page).min(last),
        EmoteJump::Home => 0,
        EmoteJump::End => last,
    }
}

/// The long list on the screen, if one is: the Emotes list for a slot, the Questlines menu,
/// or the Browse tab's table (the same screens [`pieces`] draws them on).
fn list_now(screen: &LobbyScreen, state: &LobbyState) -> Option<List> {
    if screen.mode == Some(Mode::Options) {
        if let Some(slot) = screen.emotes {
            let n = slot?;
            let (rows, at) = emote_rows(screen, n);
            return Some(List { kind: ListKind::Emotes(n), total: rows.len(), at, home: rows.len().saturating_sub(1), shown: EMOTE_ROWS });
        }
    }
    if guest_menus(screen, state) {
        if screen.confirm.is_some() || !screen.lines {
            return None;
        }
        let (rows, at) = line_rows(screen);
        return Some(List { kind: ListKind::Lines, total: rows.len(), at, home: 0, shown: LINE_ROWS });
    }
    let browsing = screen.mode == Some(Mode::Join) && screen.tab == Tab::Browse && matches!(state.joining, Joining::Idle | Joining::Failed(_)) && opened_row(screen, state).is_none();
    browsing.then(|| {
        let at = match join_acts(screen, state).get(screen.selected) {
            Some(Act::Row(i)) => Some(*i),
            _ => None,
        };
        List { kind: ListKind::Browse, total: shown_rows(screen, state).len(), at, home: 0, shown: BROWSE_ROWS }
    })
}

/// The first row `l` shows: where the wheel or a key left it, or (just opened) a window round
/// the chosen row, always within the list's ends.
fn shown_first(screen: &LobbyScreen, l: &List) -> usize {
    let last = l.total.saturating_sub(l.shown);
    match screen.list_first {
        Some((k, f)) if k == l.kind => f.min(last),
        _ => l.at.unwrap_or(l.home).saturating_sub(l.shown / 2).min(last),
    }
}

/// The first row after the wheel turned `down` rows (negative: up), stopping at the ends.
fn list_wheel(first: usize, total: usize, shown: usize, down: i32) -> usize {
    (first as i64 + i64::from(down)).clamp(0, total.saturating_sub(shown) as i64) as usize
}

/// The first row after a key chose row `at` (none: a button outside the list): the least move
/// that brings it into sight; a row already in sight leaves the list still.
fn list_follow(first: usize, at: Option<usize>, total: usize, shown: usize) -> usize {
    let f = match at {
        Some(a) if a < first => a,
        Some(a) if a >= first + shown => a + 1 - shown,
        _ => first,
    };
    f.min(total.saturating_sub(shown))
}

/// What the emote list says of an emote in the loadout: the slot being set, or another slot
/// that has it (choosing it there swaps the two).
fn emote_held(loadout: &[Option<usize>], e: usize, slot: usize) -> String {
    match loadout.iter().position(|s| *s == Some(e)) {
        Some(k) if k == slot => format!("   ({})", tr("this slot")),
        Some(k) => format!("   ({} {})", tr("slot"), k + 1),
        None => String::new(),
    }
}

/// The Emotes menu: the wheel's slots, or (`slot` chosen) the emotes for it by category, a
/// window of [`EMOTE_ROWS`] round the one chosen.
fn emote_pieces(v: &mut Vec<Piece>, screen: &LobbyScreen, slot: Option<usize>) {
    use crate::emotes::CATALOG;
    let name = |e: Option<usize>| e.map_or(tr("Empty").to_string(), |e| CATALOG[e].name.to_string());
    v.push(Piece::Title(tr("Emotes").into()));
    let Some(n) = slot else {
        v.push(Piece::Line(tr("The emote wheel's slots. Choose a slot, then the emote to put in it.").into(), Shade::Bright));
        for (i, e) in screen.loadout.iter().enumerate() {
            v.push(Piece::Row(Act::Slot(i), format!("{}   {}", i + 1, name(*e))));
        }
        return;
    };
    v.push(Piece::Line(trf("Slot {n}: {name}. Choose its emote:", &[("n", &(n + 1)), ("name", &name(screen.loadout[n]))]), Shade::Bright));
    let (rows, at) = emote_rows(screen, n);
    let total = rows.len();
    let first = shown_first(screen, &List { kind: ListKind::Emotes(n), total, at, home: total.saturating_sub(1), shown: EMOTE_ROWS });
    window_rows(v, rows, first, EMOTE_ROWS);
}

/// The Emotes list for slot `n`, by category under their headings, then Empty this slot; and
/// the row of the one chosen.
fn emote_rows(screen: &LobbyScreen, n: usize) -> (Vec<Piece>, Option<usize>) {
    use crate::emotes::{Category, CATALOG};
    let mut rows: Vec<Piece> = Vec::new();
    for c in Category::ALL {
        let mut first = true;
        for &e in screen.installed.iter().filter(|&&e| CATALOG[e].category == c) {
            if std::mem::take(&mut first) {
                rows.push(Piece::Line(c.label().to_string(), Shade::Dim));
            }
            let held = emote_held(&screen.loadout, e, n);
            rows.push(Piece::Row(Act::Equip(e), format!("  {}{held}", CATALOG[e].name)));
        }
    }
    rows.push(Piece::Row(Act::EmptySlot, format!("  {}", tr("Empty this slot"))));
    let chosen = screen.installed.get(screen.selected).map(|&e| Act::Equip(e)).or((screen.selected == screen.installed.len()).then_some(Act::EmptySlot));
    let at = rows.iter().position(|r| matches!(r, Piece::Row(a, _) if Some(*a) == chosen));
    (rows, at)
}

/// `shown` of `rows` from `first`, with a dim line above and below saying how many are out of
/// sight.
fn window_rows(v: &mut Vec<Piece>, rows: Vec<Piece>, first: usize, shown: usize) {
    let total = rows.len();
    if first > 0 {
        v.push(Piece::Line(trf("  ({n} more above: Up and Down scroll)", &[("n", &first)]), Shade::Dim));
    }
    v.extend(rows.into_iter().skip(first).take(shown));
    if first + shown < total {
        v.push(Piece::Line(trf("  ({n} more below: Up and Down scroll)", &[("n", &(total - first - shown))]), Shade::Dim));
    }
}

/// A row's button: its label and value.
fn row_text(v: &crate::lobby_settings::RowView) -> String {
    let r = &crate::lobby_settings::ROWS[v.row];
    let value = match r.kind {
        crate::lobby_settings::Kind::Switch { .. } => on_off(v.text == "1").to_string(),
        crate::lobby_settings::Kind::Choice { .. } => tr_name(&v.text),
        crate::lobby_settings::Kind::Text { .. } if v.text.trim().is_empty() => tr("(Courier / character name)").to_string(),
        crate::lobby_settings::Kind::Text { .. } => v.text.clone(),
        crate::lobby_settings::Kind::Number { .. } => v.text.clone(),
    };
    format!("{}: {}", tr(r.label), value)
}

/// A choice's name as shown: the table's English name, through `tr`.
fn tr_name(name: &str) -> String {
    crate::lobby_settings::ROWS.iter().find_map(|r| match r.kind {
        crate::lobby_settings::Kind::Choice { names, .. } => names.iter().find(|n| n.eq_ignore_ascii_case(name)).map(|n| tr(n).to_string()),
        _ => None,
    }).unwrap_or_else(|| name.to_string())
}

/// The Lobby menu: the tabs, and the chosen tab's rows. A row that cannot be changed now is
/// greyed, and the tab says why once ("Set by the host." for a guest). The chosen row's note
/// stands under the rows.
fn option_pieces(v: &mut Vec<Piece>, screen: &LobbyScreen, state: &LobbyState) {
    use Piece::*;
    let tab = screen.lobby_tab;
    v.push(Title(tr("Lobby").into()));
    v.push(Bar(LobbyTab::ALL.iter().map(|&t| (Act::Pane(t), tr(t.section()).to_string(), t == tab)).collect()));
    let rows = tab_rows(screen, state, tab);
    let mut why: Vec<&'static str> = Vec::new();
    for r in rows.iter().filter_map(|r| r.locked) {
        if !why.contains(&r) {
            why.push(r);
        }
    }
    for w in &why {
        v.push(Line(tr(w).into(), Shade::Dim));
    }
    if tab == LobbyTab::Progression && state.guest {
        if screen.sync.guest {
            v.push(Line(tr("Quest progression sync: whether the host's quest progress also counts in your own save.").into(), Shade::Dim));
            v.push(Button(Act::QuestSync, quest_sync_label(screen.sync.on)));
            let n = screen.sync.sat_out.count_ones();
            v.push(Button(Act::Questlines, if n == 0 { tr("Questlines").into() } else { trf("Questlines ({n} out)", &[("n", &n)]) }));
        } else {
            v.push(Line(tr("Quest sync is for a guest with a character.").into(), Shade::Dim));
        }
    }
    if tab == LobbyTab::Social {
        v.push(Button(Act::Emotes, tr("Emotes").into()));
        for (id, name, muted) in &screen.mutes {
            v.push(Button(Act::Mute(*id), trf("Mute {name}: {state}", &[("name", name), ("state", &on_off(*muted))])));
        }
    }
    for r in &rows {
        if r.locked.is_none() && text_row(r.row).is_some() {
            // A text row is a box; while typed into it shows the text as typed.
            let typed = (screen.field_row == Some(r.row)).then(|| crate::lobby_settings::RowView { text: screen.field.clone(), ..(*r).clone() });
            v.push(Input(Act::Setting(r.row), row_text(typed.as_ref().unwrap_or(*r))));
        } else if r.locked.is_none() {
            v.push(Button(Act::Setting(r.row), row_text(r)));
        } else {
            v.push(Off(row_text(r)));
        }
    }
}

/// The Custom multipliers the lobby's difficulty lock plays at, while the lock is Custom: the
/// host's as this guest received them, or this game's own (its Settings, live) while it hosts
/// or sets the lobby up; `None` for any other lock, or a host's numbers that do not read.
fn lock_custom(l: &crate::lobby_settings::LobbySettings) -> Option<fnv_game::difficulty::CustomDifficulty> {
    if l.choice("difficulty-lock") != "Custom" {
        return None;
    }
    match l.host() {
        Some(_) => l.difficulty_lock().map(|(_, c)| c),
        None => Some(crate::difficulty::custom()),
    }
}

/// The Custom lock's numbers as the Lobby menu shows them, by the Settings page's own names
/// for its three Custom rows [design: our own words].
fn custom_text(c: fnv_game::difficulty::CustomDifficulty) -> String {
    let pct = |m: f64| format!("{:.0}%", m * 100.0);
    trf(
        "Custom difficulty, from the host's Settings (Gameplay): {dealt_label} {dealt}, {taken_label} {taken}, {xp_label} {xp}.",
        &[("dealt_label", &tr("Player damage")), ("dealt", &pct(c.dealt)), ("taken_label", &tr("NPC damage")), ("taken", &pct(c.taken)), ("xp_label", &tr("Kill XP")), ("xp", &pct(c.kill_xp))],
    )
}

/// What a Lobby menu button does, said in the note under the buttons while it is chosen.
fn act_note(act: Act) -> Option<&'static str> {
    match act {
        Act::Setting(i) => crate::lobby_settings::ROWS.get(i).map(|r| r.note),
        Act::Emotes => Some("Emotes: yours alone, kept in your settings."),
        _ => None,
    }
}

/// The Lobby menu's note, under the buttons and Back: the chosen button's words, in a slot as
/// tall as the longest note of the page's buttons, kept when none is chosen, so no button
/// moves as the cursor does [design].
fn option_note(screen: &LobbyScreen, state: &LobbyState) -> Piece {
    let list = acts(screen, state);
    let room = list.iter().filter_map(|&a| act_note(a)).map(|n| tr(n).to_string()).collect();
    let now = list.get(screen.selected).and_then(|&a| act_note(a)).map_or_else(String::new, |n| tr(n).to_string());
    Piece::Note(now, room)
}

fn pieces(screen: &LobbyScreen, state: &LobbyState) -> Vec<Piece> {
    use Piece::*;
    let mut v = Vec::new();
    if screen.mode == Some(Mode::Options) {
        if let Some(slot) = screen.emotes {
            emote_pieces(&mut v, screen, slot);
            v.push(Button(Act::Back, tr("Back").into()));
            return v;
        }
    }
    if guest_menus(screen, state) {
        if let Some(c) = screen.confirm {
            confirm_pieces(&mut v, screen, c);
            return v;
        }
        if screen.lines {
            line_pieces(&mut v, screen);
            v.push(Button(Act::Back, tr("Back").into()));
            return v;
        }
    }
    match screen.mode {
        None => {}
        Some(Mode::Options) => option_pieces(&mut v, screen, state),
        Some(Mode::Host) if state.guest => {
            v.push(Title(tr(TITLE).into()));
            v.push(Line(format!("{} ({})", coop_label(true), coop_held(state).unwrap_or_default()), Shade::Dim));
            in_lobby(&mut v, state);
        }
        Some(Mode::Host) => {
            v.push(Title(tr(TITLE).into()));
            let held = coop_held(state);
            match held {
                Some(why) => v.push(Line(format!("{} ({})", coop_label(true), why), Shade::Dim)),
                None => v.push(Button(Act::Coop, coop_label(screen.coop))),
            }
            match &state.hosting {
                Hosting::Off if !screen.coop && held.is_none() => {
                    v.push(Line(tr("Turn co-op on to open a lobby.").into(), Shade::Bright));
                    v.push(Off(tr("Create Lobby").into()));
                }
                Hosting::Off => {
                    v.push(Line(tr("Open a lobby on this game: friends join with its code, from their main menu's Join Lobby.").into(), Shade::Bright));
                    host_options(&mut v, screen);
                    v.push(Button(Act::Create, tr("Create Lobby").into()));
                    split_piece(&mut v, screen);
                }
                Hosting::Local { note } => {
                    v.push(Line(tr("This lobby is for player 2 on this PC only. Open it to online players and friends can join with a code.").into(), Shade::Bright));
                    if let Some(n) = note {
                        v.push(Line(n.clone(), Shade::Bright));
                    }
                    host_options(&mut v, screen);
                    players(&mut v, state);
                    for (peer, name) in &state.asks {
                        v.push(Line(trf("{name} asks to join:", &[("name", name)]), Shade::Bright));
                        v.push(Button(Act::LetIn(*peer), trf("Let {name} In", &[("name", name)])));
                        v.push(Button(Act::TurnAway(*peer), trf("Turn {name} Away", &[("name", name)])));
                    }
                    for (id, name) in &state.guests {
                        v.push(Button(Act::Kick(*id), trf("Kick {name}", &[("name", name)])));
                        v.push(Button(Act::Ban(*id), trf("Ban {name}", &[("name", name)])));
                    }
                    v.push(Button(Act::OpenOnline, tr("Open to online players").into()));
                    split_piece(&mut v, screen);
                }
                Hosting::Open { code, note } => {
                    v.push(Line(tr("Lobby code:").into(), Shade::Dim));
                    v.push(Big(code.clone()));
                    v.push(Line(tr("Tell your friends this code. It is also in lobby-code.txt in the NVForever folder.").into(), Shade::Dim));
                    if let Some(n) = note {
                        v.push(Line(n.clone(), Shade::Bright));
                    }
                    match (state.public, state.locked) {
                        (true, true) => v.push(Line(tr("Listed in the lobby browser, with a password.").into(), Shade::Dim)),
                        (true, false) => v.push(Line(tr("Listed in the lobby browser.").into(), Shade::Dim)),
                        (false, true) => v.push(Line(tr("Players need the password to join.").into(), Shade::Dim)),
                        (false, false) => {}
                    }
                    players(&mut v, state);
                    for (peer, name) in &state.asks {
                        v.push(Line(trf("{name} asks to join:", &[("name", name)]), Shade::Bright));
                        v.push(Button(Act::LetIn(*peer), trf("Let {name} In", &[("name", name)])));
                        v.push(Button(Act::TurnAway(*peer), trf("Turn {name} Away", &[("name", name)])));
                    }
                    for (id, name) in &state.guests {
                        v.push(Button(Act::Kick(*id), trf("Kick {name}", &[("name", name)])));
                        v.push(Button(Act::Ban(*id), trf("Ban {name}", &[("name", name)])));
                    }
                    if state.split {
                        v.push(Button(Act::CloseOnline, tr("Close to online players").into()));
                    } else {
                        v.push(Button(Act::Close, tr("Close Lobby").into()));
                    }
                    split_piece(&mut v, screen);
                }
            }
        }
        Some(Mode::Join) => {
            v.push(Title(tr("Join Lobby").into()));
            match &state.joining {
                Joining::Idle | Joining::Failed(_) if screen.tab == Tab::Browse => {
                    if browse_pieces(&mut v, screen, state) {
                        return v;
                    }
                }
                Joining::Idle | Joining::Failed(_) => {
                    v.push(tabs(screen));
                    v.push(Line(tr("Type the host's lobby code, or its address (ip:port):").into(), Shade::Bright));
                    v.push(Input(Act::CodeBox, screen.typed.clone()));
                    v.push(Input(Act::JoinPasswordBox, trf("Password (if the lobby has one): {password}", &[("password", &shown_password(&screen.join_password, screen.show_password))])));
                    if let Joining::Failed(why) = &state.joining {
                        v.push(Line(why.clone(), Shade::Bright));
                    }
                    v.push(Button(Act::Join, tr("Join").into()));
                }
                Joining::Finding => v.push(Line(tr("Looking for the host...").into(), Shade::Bright)),
                Joining::Found => in_lobby(&mut v, state),
            }
        }
    }
    if screen.mode.is_some() {
        v.push(Button(Act::Back, tr("Back").into()));
    }
    // (The Emotes, Questlines and confirm screens returned above: this is the Lobby menu.)
    if screen.mode == Some(Mode::Options) {
        v.push(option_note(screen, state));
        // The Custom lock's numbers, under everything (no button moves when they come or go).
        if let Some(c) = screen.custom.filter(|_| screen.lobby_tab == LobbyTab::Gameplay) {
            v.push(Line(custom_text(c), Shade::Dim));
        }
    }
    v
}

/// Split screen's button: Add Player 2, or End Split Screen while it is on.
fn split_label(on: bool) -> &'static str {
    if on {
        crate::split_screen::END_LABEL
    } else {
        crate::split_screen::ADD_LABEL
    }
}

/// Split screen's button where the screen has one.
fn split_piece(v: &mut Vec<Piece>, screen: &LobbyScreen) {
    if let Some(on) = screen.split {
        v.push(Piece::Button(Act::Split, fnv_util::words::tr(split_label(on)).into()));
    }
}

/// The host's choices before Create Lobby (docs/design/coop-lobby-browser.md §7):
/// Visibility, Title and Password (typed characters hidden unless shown).
fn host_options(v: &mut Vec<Piece>, screen: &LobbyScreen) {
    let o = &screen.host;
    v.push(Piece::Button(Act::Public, trf("Visibility: {state}", &[("state", &if o.public { tr("Public") } else { tr("Private") })])));
    v.push(Piece::Line(if o.public { tr("Public: listed in the lobby browser for anyone to ask to join.") } else { tr("Private: only players with the code can join.") }.into(), Shade::Dim));
    let title = if o.title.trim().is_empty() { tr("(your name's game)").to_string() } else { o.title.clone() };
    v.push(Piece::Input(Act::TitleBox, trf("Title: {title}", &[("title", &title)])));
    let pw = if o.password.is_empty() { tr("(none)").to_string() } else { shown_password(&o.password, screen.show_password) };
    v.push(Piece::Input(Act::PasswordBox, trf("Password: {password}", &[("password", &pw)])));
    v.push(Piece::Button(Act::ShowPassword, if screen.show_password { tr("Hide Password") } else { tr("Show Password") }.into()));
}

/// A password as the box shows it: as typed when shown, else a star a character.
fn shown_password(p: &str, show: bool) -> String {
    if show {
        p.to_string()
    } else {
        "*".repeat(p.chars().count())
    }
}

/// The Join screen's tabs.
fn tabs(screen: &LobbyScreen) -> Piece {
    Piece::Bar(vec![(Act::TabCode, tr("Code").into(), screen.tab == Tab::Code), (Act::TabBrowse, tr("Browse").into(), screen.tab == Tab::Browse)])
}

/// A Browse heading's words.
fn heading(by: Sort) -> &'static str {
    match by {
        Sort::Name => tr("Name"),
        Sort::Location => tr("Location"),
        Sort::Players => tr("Players"),
        Sort::Ping => tr("Ping"),
        Sort::Region => tr("Region"),
    }
}

/// The Browse tab: the list, or the row opened. True when the pieces are whole (Report's
/// question, which has no Back).
fn browse_pieces(v: &mut Vec<Piece>, screen: &LobbyScreen, state: &LobbyState) -> bool {
    use Piece::*;
    let failed = match &state.joining {
        Joining::Failed(why) => Some(why.clone()),
        _ => None,
    };
    if let Some(r) = opened_row(screen, state) {
        v.push(Title(r.title.clone()));
        if screen.reporting {
            v.push(Line(tr("Report this lobby to the service? Enough reports from different players hide it from the browser.").into(), Shade::Bright));
            v.push(Button(Act::ReportYes, tr("Report").into()));
            v.push(Button(Act::ReportNo, tr("Cancel").into()));
            return true;
        }
        let ping = r.ping_ms.map_or_else(|| tr("unknown").to_string(), |p| trf("about {ms} ms (estimated)", &[("ms", &p)]));
        v.push(Line(trf("Host: {host}. Location: {place}. Players: {n} of {max}.", &[("host", &r.host_name), ("place", &r.place), ("n", &r.players), ("max", &r.max_players)]), Shade::Bright));
        let region = if r.region.is_empty() { tr("unknown").to_string() } else { r.region.clone() };
        let about = trf("Region: {region}. Ping: {ping}. Friendly fire: {state}.", &[("region", &region), ("ping", &ping), ("state", &on_off(r.friendly_fire))]);
        v.push(Line(if r.locked { format!("{about}{}", tr(" It has a password.")) } else { about }, Shade::Dim));
        if let Some(origin) = &r.unofficial {
            v.push(Line(trf("The host runs a build from {origin}, not the main NVForever project's. Join only if you trust the host.", &[("origin", origin)]), Shade::Dim));
        }
        if let Some(why) = &r.cannot {
            v.push(Line(why.clone(), Shade::Bright));
        }
        if let Some((_, said)) = state.report_note.as_ref().filter(|(c, _)| *c == r.code) {
            v.push(Line(said.clone(), Shade::Dim));
        }
        if let Some(why) = failed {
            v.push(Line(why, Shade::Bright));
        }
        if r.cannot.is_none() {
            if r.locked {
                v.push(Input(Act::JoinPasswordBox, trf("Password: {password}", &[("password", &shown_password(&screen.join_password, screen.show_password))])));
            }
            v.push(Button(Act::JoinRow, tr("Join").into()));
        }
        v.push(Button(Act::Favourite, if r.favourite { tr("Remove from Favourites") } else { tr("Add to Favourites") }.into()));
        if !reported(state, &r.code) {
            v.push(Button(Act::Report, tr("Report").into()));
        }
        return false;
    }
    v.push(tabs(screen));
    let f = screen.filters;
    v.push(Bar(vec![
        (Act::Refresh, tr("Refresh").into(), false),
        (Act::HideEmpty, trf("Hide empty: {state}", &[("state", &on_off(f.hide_empty))]), f.hide_empty),
        (Act::HideFull, trf("Hide full: {state}", &[("state", &on_off(f.hide_full))]), f.hide_full),
        (Act::AllVersions, trf("All versions: {state}", &[("state", &on_off(f.all_versions))]), f.all_versions),
    ]));
    v.push(Input(Act::SearchBox, trf("Search: {text}", &[("text", &screen.search)])));
    v.push(Heads(
        Sort::ALL
            .iter()
            .map(|&by| {
                let mark = if by != screen.sort {
                    ""
                } else if screen.descending {
                    " v"
                } else {
                    " ^"
                };
                (Act::SortBy(by), format!("{}{mark}", heading(by)), by.column())
            })
            .collect(),
    ));
    let rows = shown_rows(screen, state);
    match &state.browse {
        Browse::Idle => {}
        Browse::Loading => v.push(Line(tr("Asking for the public lobbies...").into(), Shade::Dim)),
        Browse::Failed(why) => v.push(Line(why.clone(), Shade::Bright)),
        Browse::Ready(all) if rows.is_empty() && !all.is_empty() => v.push(Line(tr("No public lobby here passes the filters.").into(), Shade::Dim)),
        Browse::Ready(_) if rows.is_empty() => v.push(Line(tr("No public lobbies right now. Host one, or join a friend's by code.").into(), Shade::Dim)),
        Browse::Ready(_) => {}
    }
    if let Some(why) = failed {
        v.push(Line(why, Shade::Bright));
    }
    // A window of the rows: where the wheel or a key left it.
    let first = list_now(screen, state).map_or(0, |l| shown_first(screen, &l));
    if first > 0 {
        v.push(Line(trf("  ({n} more above: Up and Down scroll)", &[("n", &first)]), Shade::Dim));
    }
    for (i, r) in rows.iter().enumerate().skip(first).take(BROWSE_ROWS) {
        let ping = r.ping_ms.map_or_else(|| "?".to_string(), |p| trf("~{ms} ms", &[("ms", &p)]));
        let cells = vec![
            if r.favourite { "*".into() } else { String::new() },
            r.title.clone(),
            r.place.clone(),
            format!("{}/{}", r.players, r.max_players),
            ping,
            r.region.clone(),
            if r.locked { tr("Lock").into() } else { String::new() },
        ];
        v.push(Cells(Act::Row(i), cells, if r.cannot.is_some() { Shade::Dim } else { Shade::Bright }));
    }
    if first + BROWSE_ROWS < rows.len() {
        v.push(Line(trf("  ({n} more below: Up and Down scroll)", &[("n", &(rows.len() - first - BROWSE_ROWS))]), Shade::Dim));
    }
    false
}

/// A guest's view of the lobby it is in: whose it is, who is there, and Leave Lobby.
fn in_lobby(v: &mut Vec<Piece>, state: &LobbyState) {
    let host = state.players.iter().find_map(|p| p.strip_suffix(tr(" (host)")));
    v.push(Piece::Line(host.map_or_else(|| tr("You are in another player's lobby.").to_string(), |h| trf("You are in {host}'s lobby.", &[("host", &h)])), Shade::Bright));
    players(v, state);
    v.push(Piece::Button(Act::Leave, tr("Leave Lobby").into()));
}

/// The Questlines menu (docs/design/coop-quest-sync.md §1-2): every line under its kind's
/// heading, Synced or Sitting out, a window of [`LINE_ROWS`] round the one chosen
/// [design: our own words].
fn line_pieces(v: &mut Vec<Piece>, screen: &LobbyScreen) {
    v.push(Piece::Title(tr("Questlines").into()));
    v.push(Piece::Line(tr("Sit out a questline and its quests stay as your own save has them. The story before it splits off stays shared.").into(), Shade::Bright));
    if screen.sync.on != Some(true) {
        v.push(Piece::Line(tr("Quest sync is off: these apply once it is on.").into(), Shade::Dim));
    }
    let (rows, at) = line_rows(screen);
    let total = rows.len();
    let first = shown_first(screen, &List { kind: ListKind::Lines, total, at, home: 0, shown: LINE_ROWS });
    window_rows(v, rows, first, LINE_ROWS);
}

/// The Questlines list: every line under its kind's heading; and the row of the one chosen.
fn line_rows(screen: &LobbyScreen) -> (Vec<Piece>, Option<usize>) {
    use fnv_game::coop_questlines::{bit, Kind, LINES};
    let mut rows = Vec::new();
    for k in Kind::ALL {
        let mut first = true;
        for (i, l) in LINES.iter().enumerate().filter(|(_, l)| l.kind == k) {
            if std::mem::take(&mut first) {
                rows.push(Piece::Line(k.label().to_string(), Shade::Dim));
            }
            let out = screen.sync.sat_out & bit(i) != 0;
            rows.push(Piece::Row(Act::Line(i), format!("  {}   {}", tr(l.name), if out { tr("Sitting out") } else { tr("Synced") })));
        }
    }
    let chosen = (screen.selected < LINES.len()).then_some(Act::Line(screen.selected));
    let at = rows.iter().position(|r| matches!(r, Piece::Row(a, _) if Some(*a) == chosen));
    (rows, at)
}

/// The confirm box: the shared quests part way through, what happens to them, Confirm or
/// Cancel (docs/design/coop-quest-sync.md §4).
fn confirm_pieces(v: &mut Vec<Piece>, screen: &LobbyScreen, c: Confirm) {
    use fnv_game::coop_questlines::{warning, LINES};
    let (title, text, yes) = match c {
        Confirm::SyncOff => (tr("Turn Off Quest Sync?").to_string(), warning(&screen.sync.busy, None), tr("Turn Off")),
        Confirm::SitOut(i) => {
            let name = LINES.get(i).map_or(tr("this questline"), |l| tr(l.name));
            let names = screen.sync.busy_by_line.iter().find(|(l, _)| *l == i).map(|(_, n)| n.clone()).unwrap_or_default();
            (trf("Sit Out {name}?", &[("name", &name)]), warning(&names, Some(name)), tr("Sit Out"))
        }
    };
    v.push(Piece::Title(title));
    v.push(Piece::Line(text, Shade::Bright));
    v.push(Piece::Button(Act::Confirm, yes.into()));
    v.push(Piece::Button(Act::Cancel, tr("Cancel").into()));
}

/// Who is in the lobby, one a line (the host and this player marked by the network side).
fn players(v: &mut Vec<Piece>, state: &LobbyState) {
    v.push(Piece::Line(trf("Players ({n} of {max}):", &[("n", &state.players.len()), ("max", &LOBBY_PLAYERS)]), Shade::Dim));
    for p in &state.players {
        v.push(Piece::Line(format!("  {p}"), Shade::Bright));
    }
}

/// The panel's outline, as bright as the report form's (`reports/form.rs`) [design].
const PANEL_LINE: f32 = 170.0;
/// Buttons side by side at most, across the panel [design].
const BUTTONS_ACROSS: usize = 3;
/// The room between buttons side by side, and round a button's words (interface units).
const BUTTON_GAP: f32 = 10.0;
const BUTTON_PAD: f32 = 16.0;
/// An unchosen button's outline, as bright as the toolbar's boxes when off [design].
const BUTTON_LINE: f32 = 90.0;

/// Where a piece goes in the panel's inner box: its left, top, width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Every piece's slot and the pieces' height in all. A run of buttons (taken or greyed) is
/// laid out in a grid across the inner width, up to [`BUTTONS_ACROSS`] a row (fewer when a
/// button's words need more room), the rows evened out (four: two and two); a button alone
/// takes half the width. Every other piece is a row of its own. `height` measures a piece,
/// `width` a button's words.
fn place(pieces: &[Piece], inner: f32, height: impl Fn(&Piece) -> f32, width: impl Fn(&str) -> f32) -> (Vec<Slot>, f32) {
    let mut out = Vec::with_capacity(pieces.len());
    let mut y = 0.0;
    let mut i = 0;
    while i < pieces.len() {
        let run = pieces[i..].iter().take_while(|p| matches!(p, Piece::Button(..) | Piece::Off(_))).count();
        if run == 0 {
            let h = height(&pieces[i]);
            out.push(Slot { x: 0.0, y, w: inner, h });
            y += h;
            i += 1;
            continue;
        }
        let need = pieces[i..i + run]
            .iter()
            .map(|p| match p {
                Piece::Button(_, t) | Piece::Off(t) => width(t) + 2.0 * BUTTON_PAD,
                _ => 0.0,
            })
            .fold(0.0, f32::max);
        let column = |k: usize| (inner - (k - 1) as f32 * BUTTON_GAP) / k as f32;
        let most = (1..=BUTTONS_ACROSS).rev().find(|&k| column(k) >= need).unwrap_or(1);
        let rows = run.div_ceil(most);
        let across = run.div_ceil(rows).max(most.min(2));
        let w = column(across);
        let h = height(&pieces[i]);
        for j in 0..run {
            out.push(Slot { x: (j % across) as f32 * (w + BUTTON_GAP), y: y + (j / across) as f32 * h, w, h });
        }
        y += rows as f32 * h;
        i += run;
    }
    (out, y)
}

/// What was drawn last: the pieces, the button chosen and the window's first row.
type Drawn = (Vec<Piece>, Option<Act>, usize);

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    mut screen: ResMut<LobbyScreen>,
    state: Res<LobbyState>,
    look: Option<Res<LobbyLook>>,
    data: Option<Res<GameData>>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    roots: Query<Entity, With<LobbyRoot>>,
    mut last: Local<Option<Drawn>>,
) {
    let now = pieces(&screen, &state);
    let list = acts(&screen, &state);
    let chosen = list.get(screen.selected).copied();
    if last.as_ref().is_some_and(|(p, c, s)| *p == now && *c == chosen && *s == screen.scroll) {
        return;
    }
    *last = Some((now.clone(), chosen, screen.scroll));
    for e in &roots {
        commands.entity(e).despawn();
    }
    if now.is_empty() {
        return;
    }
    let Some(look) = look else {
        let faces = Faces::load(data.as_deref(), &mut images, bc_supported(formats.as_deref()));
        commands.insert_resource(LobbyLook(faces));
        // Drawn next frame, with the fonts.
        *last = None;
        return;
    };
    let f = &look.0;
    let inner = WIDTH - 2.0 * PAD;
    let measure = |v: &[Piece]| place(v, inner, |p| height(p, |t| f.small.font.lines(t, Some(inner)).len()), |t| f.entry.font.width(t)).1;
    // Taller than the view: a window of the pieces, the rest scrolled.
    // (A cursor the pointer moved is under the pointer already: the window keeps still.)
    let follow = screen.followed != chosen && !screen.hovered;
    let room = 960.0 / crate::interface::unit_scale() - TOP - BOTTOM - 2.0 * PAD - 2.0 * LINE;
    let (now, first, marker) = window(now, room, &measure, chosen, follow, screen.scroll);
    if screen.scroll != first {
        if marker.is_some() {
            info!("lobby: the page is taller than the view: showing from row {first}");
        }
        screen.scroll = first;
    }
    screen.followed = chosen;
    if let Some(l) = last.as_mut() {
        l.2 = first;
    }
    let (slots, used) = place(&now, inner, |p| height(p, |t| f.small.font.lines(t, Some(inner)).len()), |t| f.entry.font.width(t));
    let total = used + 2.0 * PAD;
    commands.spawn((LobbyRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(120))).with_children(|root| {
        // The menus under it keep still (and take no pointer).
        root.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::BLACK.with_alpha(0.55)), Button));
        let panel = Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            margin: UiRect::left(u(-WIDTH / 2.0)),
            top: u(TOP),
            width: u(WIDTH),
            height: u(total + 2.0 * LINE),
            border: UiRect::all(u(LINE)),
            ..default()
        };
        root.spawn((panel, // Opaque, the report form's fill: black of 0.92 blended in linear light let a
        // third of the menu's logo through.
        crate::pause::form_panel(), BorderColor::all(amber(PANEL_LINE)))).with_children(|p| {
            for (piece, slot) in now.iter().zip(&slots) {
                let (y, h) = (PAD + slot.y, slot.h);
                let at = |w: f32, h: f32| Node { position_type: PositionType::Absolute, left: u(PAD), top: u(y), width: u(w), height: u(h), ..default() };
                // A button in its grid cell, outlined; its words in the middle.
                let cell = Node { position_type: PositionType::Absolute, left: u(PAD + slot.x), top: u(y), width: u(slot.w), height: u(ITEM), border: UiRect::all(u(LINE)), ..default() };
                let middle = |t: &str| ((slot.w - f.entry.font.width(t)) / 2.0 - LINE).max(BUTTON_PAD / 2.0);
                match piece {
                    Piece::Title(t) => {
                        p.spawn(at(inner, ITEM)).with_children(|n| text(n, &f.entry, t, 0.0, ITEM * 0.72, color(Shade::Bright)));
                    }
                    Piece::Line(t, shade) => {
                        p.spawn(at(inner, h)).with_children(|n| wrapped(n, &f.small, t, inner, STEP, color(*shade)));
                    }
                    Piece::Note(t, _) => {
                        p.spawn(at(inner, h)).with_children(|n| wrapped(n, &f.small, t, inner, STEP, color(Shade::Dim)));
                    }
                    Piece::Big(t) => {
                        let w = f.entry.font.width(t);
                        p.spawn(at(inner, ITEM + 8.0)).with_children(|n| text(n, &f.entry, t, ((inner - w) / 2.0).max(0.0), ITEM * 0.8, color(Shade::Bright)));
                    }
                    Piece::Off(t) => {
                        p.spawn((cell, BorderColor::all(amber(BUTTON_LINE * 0.5)))).with_children(|n| text(n, &f.entry, t, middle(t), ITEM * 0.72, color(Shade::Dim)));
                    }
                    Piece::Button(act, t) => {
                        let mut e = if Some(*act) == chosen { p.spawn(highlight(cell)) } else { p.spawn((cell, BorderColor::all(amber(BUTTON_LINE)))) };
                        e.insert((Button, *act));
                        e.with_children(|n| text(n, &f.entry, t, middle(t), ITEM * 0.72, color(Shade::Bright)));
                    }
                    Piece::Row(act, t) => {
                        let node = at(inner, h);
                        let mut e = if Some(*act) == chosen { p.spawn(highlight(node)) } else { p.spawn(node) };
                        e.insert((Button, *act));
                        e.with_children(|n| text(n, &f.small, t, 12.0, STEP * 0.8, color(Shade::Bright)));
                    }
                    Piece::Input(act, t) => {
                        let node = Node { border: UiRect::all(u(LINE)), ..at(inner, ITEM) };
                        let typing_here = Some(*act) == chosen;
                        let mut e = if typing_here { p.spawn(highlight(node)) } else { p.spawn((node, BorderColor::all(amber(120.0)))) };
                        e.insert((Button, *act));
                        let shown = if typing_here { format!("{t}_") } else { t.clone() };
                        if *act == Act::CodeBox {
                            e.with_children(|n| text(n, &f.entry, &shown, 12.0, ITEM * 0.72, color(Shade::Bright)));
                        } else {
                            e.with_children(|n| text(n, &f.small, &shown, 12.0, ITEM * 0.62, color(Shade::Bright)));
                        }
                    }
                    Piece::Bar(items) => {
                        let mut x = PAD;
                        let natural: Vec<f32> = items.iter().map(|(_, t, _)| f.small.font.width(t) + 2.0 * BUTTON_PAD).collect();
                        let room = inner - (items.len() as f32 - 1.0) * BUTTON_GAP;
                        // The tabs keep their size; a toolbar fills the width (and never runs past it).
                        let sum: f32 = natural.iter().sum();
                        let scale = if items.len() > 2 || sum > room { room / sum } else { 1.0 };
                        for ((act, t, on), w) in items.iter().zip(natural) {
                            let w = w * scale;
                            let inset = ((w - f.small.font.width(t)) / 2.0 - LINE).max(2.0);
                            let node = Node { position_type: PositionType::Absolute, left: u(x), top: u(y), width: u(w), height: u(ITEM), border: UiRect::all(u(LINE)), ..default() };
                            let mut e = if Some(*act) == chosen { p.spawn(highlight(node)) } else { p.spawn((node, BorderColor::all(amber(if *on { 255.0 } else { 90.0 })))) };
                            e.insert((Button, *act));
                            e.with_children(|n| text(n, &f.small, t, inset, ITEM * 0.62, color(if *on { Shade::Bright } else { Shade::Dim })));
                            x += w + BUTTON_GAP;
                        }
                    }
                    Piece::Heads(items) => {
                        for (act, t, col) in items {
                            let left = COLUMN_AT[*col];
                            let w = COLUMN_AT.get(col + 1).map_or(inner - left, |next| next - left) - 6.0;
                            let node = Node { position_type: PositionType::Absolute, left: u(PAD + left), top: u(y), width: u(w), height: u(h - 6.0), ..default() };
                            let mut e = if Some(*act) == chosen { p.spawn(highlight(node)) } else { p.spawn(node) };
                            e.insert((Button, *act));
                            e.with_children(|n| text(n, &f.small, t, 4.0, STEP * 0.8, color(Shade::Dim)));
                        }
                    }
                    Piece::Cells(act, cells, shade) => {
                        let node = at(inner, h);
                        let mut e = if Some(*act) == chosen { p.spawn(highlight(node)) } else { p.spawn(node) };
                        e.insert((Button, *act));
                        e.with_children(|n| {
                            for (i, c) in cells.iter().enumerate() {
                                // Cut to its column, so a long title does not run into the next.
                                let room = COLUMN_AT.get(i + 1).map_or(inner - COLUMN_AT[i], |next| next - COLUMN_AT[i]) - 18.0;
                                let mut c = c.clone();
                                while !c.is_empty() && f.small.font.width(&c) > room {
                                    c.pop();
                                }
                                text(n, &f.small, &c, COLUMN_AT[i] + 4.0, STEP * 0.8, color(*shade));
                            }
                        });
                    }
                }
            }
            // A thin marker down the panel's right edge when the pieces are windowed: where the
            // window stands among the screen's rows [design].
            if let Some((at, len)) = marker {
                let track = used;
                p.spawn(Node { position_type: PositionType::Absolute, left: u(WIDTH - 2.0 * LINE - 14.0), top: u(PAD), width: u(4.0), height: u(track), ..default() }).with_children(|t| {
                    t.spawn((Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(color(Shade::Bright).with_alpha(0.2))));
                    t.spawn((Node { position_type: PositionType::Absolute, top: Val::Percent(at * 100.0), width: Val::Percent(100.0), height: Val::Percent(len * 100.0), ..default() }, BackgroundColor(color(Shade::Bright))));
                });
            }
        });
    });
}

/// Whether `p` is the button (row, box) for `act`.
fn is_for(p: &Piece, act: Act) -> bool {
    match p {
        Piece::Button(a, _) | Piece::Row(a, _) | Piece::Input(a, _) | Piece::Cells(a, ..) => *a == act,
        Piece::Bar(items) => items.iter().any(|(a, ..)| *a == act),
        Piece::Heads(items) => items.iter().any(|(a, ..)| *a == act),
        _ => false,
    }
}

/// The pieces that fit in `room` interface units when the screen is taller [design]: the title
/// stays, then a window of the rest from `first`, with a dim line above and below saying
/// how many are out of sight (the Browse list's and the Questlines menu's). `follow` moves the
/// window to keep `chosen` in it; otherwise it stays where the wheel put it. Returns the
/// pieces, the first one shown, and the marker's start and length as parts of its track
/// (none when everything fits). `measure` is the height of a run of pieces.
fn window(pieces: Vec<Piece>, room: f32, measure: &dyn Fn(&[Piece]) -> f32, chosen: Option<Act>, follow: bool, first: usize) -> (Vec<Piece>, usize, Option<(f32, f32)>) {
    if measure(&pieces) <= room {
        return (pieces, 0, None);
    }
    let head = pieces.iter().take(1).filter(|p| matches!(p, Piece::Title(_))).count();
    let (title, body) = pieces.split_at(head);
    let n = body.len();
    let build = |f: usize, l: usize| {
        let mut v = title.to_vec();
        if f > 0 {
            v.push(Piece::Line(trf("  ({n} more above: Up and Down scroll)", &[("n", &f)]), Shade::Dim));
        }
        v.extend_from_slice(&body[f..l]);
        if l < n {
            v.push(Piece::Line(trf("  ({n} more below: Up and Down scroll)", &[("n", &(n - l))]), Shade::Dim));
        }
        v
    };
    // The end of the window from `f`: as many pieces as fit, at least one.
    let end = |f: usize| {
        let mut l = f + 1;
        while l < n && measure(&build(f, l + 1)) <= room {
            l += 1;
        }
        // Reaching the end needs no "more below" line (and a button grid's rows depend on where
        // the window starts), so everything to the end may fit when one piece fewer did not.
        if l < n && measure(&build(f, n)) <= room {
            l = n;
        }
        l
    };
    let mut f = first.min(n - 1);
    if follow {
        // Back has no piece of its own on a page: chosen, it shows the bottom.
        let at = chosen.and_then(|a| body.iter().position(|p| is_for(p, a)).or((a == Act::Back).then_some(n - 1)));
        if let Some(w) = at {
            if w < f {
                f = w;
            }
            while f < w && end(f) <= w {
                f += 1;
            }
        }
    }
    // No empty room at the end: a window that reaches the last piece takes more above.
    while f > 0 && end(f) == n && measure(&build(f - 1, n)) <= room {
        f -= 1;
    }
    let l = end(f);
    (build(f, l), f, Some((f as f32 / n as f32, (l - f) as f32 / n as f32)))
}

/// A piece's height, interface units; `lines` counts a text's lines of small print.
fn height(p: &Piece, lines: impl Fn(&str) -> usize) -> f32 {
    match p {
        Piece::Title(_) => ITEM + 8.0,
        Piece::Line(t, _) => lines(t).max(1) as f32 * STEP + 6.0,
        Piece::Note(t, room) => room.iter().chain([t]).map(|t| lines(t)).max().unwrap_or(0).max(1) as f32 * STEP + 6.0,
        Piece::Big(_) => ITEM + 16.0,
        Piece::Button(..) | Piece::Off(_) | Piece::Input(..) | Piece::Bar(_) => ITEM + 6.0,
        Piece::Row(..) | Piece::Heads(_) | Piece::Cells(..) => STEP + 6.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(mode: Mode) -> LobbyScreen {
        let mut s = LobbyScreen::default();
        s.open(mode);
        s.coop = true;
        s
    }

    /// Co-op is off by default: the screen offers the switch, with Create Lobby greyed; on,
    /// it can be taken, and the switch stays.
    #[test]
    fn co_op_is_off_by_default_and_greys_the_lobby() {
        assert!(!CoopSwitch::default().on, "off by default");
        assert!(CoopSwitch::read_line("on") && CoopSwitch::read_line(" ON ") && !CoopSwitch::read_line("off") && !CoopSwitch::read_line(""));
        let mut screen = LobbyScreen::default();
        screen.open(Mode::Host);
        let state = LobbyState::default();
        assert_eq!(acts(&screen, &state), vec![Act::Coop, Act::Back]);
        let p = pieces(&screen, &state);
        assert_eq!(p[0], Piece::Title("Co-op".into()));
        assert!(p.contains(&Piece::Button(Act::Coop, "Co-op: Off".into())));
        assert!(p.contains(&Piece::Off("Create Lobby".into())), "{p:?}");
        assert!(!p.iter().any(|x| matches!(x, Piece::Button(Act::Create, _))), "nothing greyed can be taken");
        // On: the lobby can be taken.
        screen.coop = true;
        assert_eq!(acts(&screen, &state), vec![Act::Coop, Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword, Act::Create, Act::Back]);
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Button(Act::Coop, "Co-op: On".into())));
        assert!(!p.iter().any(|x| matches!(x, Piece::Off(_))));
    }

    /// Split screen's button is on the Co-op screen once the switch is on: Add Player 2, or
    /// End Split Screen while it is on, and while it is on the switch cannot be turned off.
    /// With the switch off the screen has nothing of split screen.
    #[test]
    fn the_co_op_screen_offers_add_player_2_and_end_split_screen() {
        let mut screen = opened(Mode::Host);
        let state = LobbyState::default();
        // Off: the switch and Back only, whatever split screen's own state is.
        screen.coop = false;
        screen.split = None;
        assert_eq!(acts(&screen, &state), vec![Act::Coop, Act::Back]);
        assert!(!pieces(&screen, &state).iter().any(|x| matches!(x, Piece::Button(Act::Split, _))));
        // On: Add Player 2 after the lobby's choices and its button.
        screen.coop = true;
        screen.split = Some(false);
        assert_eq!(acts(&screen, &state), vec![Act::Coop, Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword, Act::Create, Act::Split, Act::Back]);
        assert!(pieces(&screen, &state).contains(&Piece::Button(Act::Split, "Add Player 2".into())));
        // Split screen on: End Split Screen, and the switch is held.
        screen.split = Some(true);
        let on = LobbyState { split: true, ..default() };
        assert!(pieces(&screen, &on).contains(&Piece::Button(Act::Split, "End Split Screen".into())));
        assert!(!acts(&screen, &on).contains(&Act::Coop), "the switch cannot be turned off while split screen is on");
        assert_eq!(coop_held(&on), Some("end split screen to turn it off"));
        // The button asks for the other state.
        let mut app = App::new();
        app.add_message::<LobbyRequest>();
        let mut s = LobbyScreen::default();
        s.open(Mode::Host);
        s.split = Some(false);
        let mut writer_state = bevy::ecs::system::SystemState::<MessageWriter<LobbyRequest>>::new(app.world_mut());
        let mut w = writer_state.get_mut(app.world_mut()).expect("a writer");
        take(&mut s, &LobbyState::default(), Act::Split, &mut w);
        assert_eq!(s.split_ask, Some(true), "Add Player 2 asks for split screen on");
        s.split = Some(true);
        take(&mut s, &LobbyState::default(), Act::Split, &mut w);
        assert_eq!(s.split_ask, Some(false), "End Split Screen asks for it off");
    }

    /// Split screen's lobby (for player 2 on this PC) shows no code and no "asking": its page
    /// has the host's choices and one action, Open to online players; once opened it shows
    /// the code and the matching Close to online players, never Close Lobby (that would end
    /// player 2's lobby too). Single player and an ordinary lobby keep Create and Close Lobby.
    #[test]
    fn split_screens_lobby_has_a_separate_open_to_online_players_action() {
        let mut screen = opened(Mode::Host);
        screen.coop = true;
        screen.split = Some(true);
        let local = LobbyState { hosting: Hosting::Local { note: None }, split: true, guests: vec![(1, "Bruiser".into())], ..default() };
        let p = pieces(&screen, &local);
        assert!(p.contains(&Piece::Button(Act::OpenOnline, "Open to online players".into())), "{p:?}");
        assert!(!p.iter().any(|x| matches!(x, Piece::Big(_) | Piece::Button(Act::Close | Act::Create | Act::CloseOnline, _))), "no code, nothing to close: {p:?}");
        assert!(!format!("{p:?}").contains("asking"));
        assert_eq!(acts(&screen, &local), vec![Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword, Act::Kick(1), Act::Ban(1), Act::OpenOnline, Act::Split, Act::Back]);
        // The action asks with the host's choices, as Create Lobby does.
        screen.host.title = "Vegas run".into();
        let asked = run_take(&mut screen, &local, &[Act::OpenOnline]);
        assert_eq!(asked, vec![LobbyRequest::OpenOnline(HostOptions { public: false, title: "Vegas run".into(), password: String::new() })]);
        // Opened: the code, and the matching action.
        let open = LobbyState { hosting: Hosting::Open { code: "K7Q-M2X".into(), note: None }, split: true, ..default() };
        let p = pieces(&screen, &open);
        assert!(p.contains(&Piece::Big("K7Q-M2X".into())));
        assert!(p.contains(&Piece::Button(Act::CloseOnline, "Close to online players".into())));
        assert!(!p.iter().any(|x| matches!(x, Piece::Button(Act::Close, _))));
        assert_eq!(acts(&screen, &open), vec![Act::CloseOnline, Act::Split, Act::Back]);
        assert_eq!(run_take(&mut screen, &open, &[Act::CloseOnline]), vec![LobbyRequest::CloseOnline]);
        // An ordinary lobby (no split screen) is as it was.
        let plain = LobbyState { hosting: Hosting::Open { code: "K7Q-M2X".into(), note: None }, ..default() };
        assert!(acts(&screen, &plain).contains(&Act::Close) && !acts(&screen, &plain).contains(&Act::CloseOnline));
        assert!(coop_held(&local).is_some());
    }

    /// The switch cannot go off while a lobby is open or this game is a guest: its row
    /// says why and cannot be taken.
    #[test]
    fn co_op_stays_on_while_a_lobby_is_up() {
        let screen = opened(Mode::Host);
        let open = LobbyState { hosting: Hosting::Open { code: "ABCD-EFGH".into(), note: None }, ..default() };
        assert!(!acts(&screen, &open).contains(&Act::Coop));
        assert!(pieces(&screen, &open).contains(&Piece::Line("Co-op: On (close the lobby to turn it off)".into(), Shade::Dim)));
        let guest = LobbyState { guest: true, ..default() };
        assert!(!acts(&screen, &guest).contains(&Act::Coop));
    }

    #[test]
    fn a_guest_sees_the_players_and_can_leave_not_create() {
        let screen = opened(Mode::Host);
        let state = LobbyState { players: vec!["Cass (you)".into(), "Veronica (host)".into()], guest: true, ..default() };
        assert_eq!(acts(&screen, &state), vec![Act::Leave, Act::Back]);
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Line("You are in Veronica's lobby.".into(), Shade::Bright)));
        assert!(p.contains(&Piece::Line("  Cass (you)".into(), Shade::Bright)) && p.contains(&Piece::Line("  Veronica (host)".into(), Shade::Bright)));
        assert!(p.contains(&Piece::Button(Act::Leave, "Leave Lobby".into())));
        assert!(!p.iter().any(|x| matches!(x, Piece::Button(Act::Create | Act::Close, _))), "nothing of the host's");
        // Left: the normal choice again.
        let alone = LobbyState::default();
        assert_eq!(acts(&screen, &alone), vec![Act::Coop, Act::Public, Act::TitleBox, Act::PasswordBox, Act::ShowPassword, Act::Create, Act::Back]);
    }

    /// The join screen: the code, then the search, then the lobby joined.
    #[test]
    fn the_join_screen_types_a_code_then_shows_the_lobby() {
        let mut screen = opened(Mode::Join);
        screen.typed = "192.168.1.20:47960".into();
        let idle = LobbyState::default();
        assert!(typing(&screen, &idle));
        assert_eq!(acts(&screen, &idle), vec![Act::TabCode, Act::TabBrowse, Act::CodeBox, Act::JoinPasswordBox, Act::Join, Act::Back]);
        assert_eq!(acts(&screen, &idle)[screen.selected], Act::CodeBox, "the code box is chosen as the screen opens");
        assert_eq!(sink(&screen, &idle), Some(Sink::Code));
        assert!(pieces(&screen, &idle).contains(&Piece::Input(Act::CodeBox, "192.168.1.20:47960".into())));
        let finding = LobbyState { joining: Joining::Finding, ..default() };
        assert!(!typing(&screen, &finding));
        assert_eq!(acts(&screen, &finding), vec![Act::Back]);
        let found = LobbyState { joining: Joining::Found, guest: true, players: vec!["Cass (you)".into(), "Veronica (host)".into()], ..default() };
        assert_eq!(acts(&screen, &found), vec![Act::Leave, Act::Back]);
        assert!(pieces(&screen, &found).contains(&Piece::Line("You are in Veronica's lobby.".into(), Shade::Bright)));
        let failed = LobbyState { joining: Joining::Failed("No answer.".into()), ..default() };
        assert!(pieces(&screen, &failed).contains(&Piece::Line("No answer.".into(), Shade::Bright)));
    }

    #[test]
    fn the_host_lets_players_in_and_kicks_or_bans_guests() {
        let screen = opened(Mode::Host);
        let state = LobbyState { hosting: Hosting::Open { code: "K7Q-M2X".into(), note: None }, guests: vec![(1, "Cass".into())], asks: vec![(7, "Boone".into())], ..default() };
        let list = acts(&screen, &state);
        assert_eq!(list, vec![Act::LetIn(7), Act::TurnAway(7), Act::Kick(1), Act::Ban(1), Act::Close, Act::Back]);
        let buttons: Vec<Act> = pieces(&screen, &state).into_iter().filter_map(|p| if let Piece::Button(a, _) = p { Some(a) } else { None }).collect();
        assert_eq!(buttons, list, "the buttons in the order the keys go through them");
    }

    #[test]
    fn a_full_lobby_of_six_lists_every_player_and_fits_the_screen() {
        // The lobby takes the host and `nvf_coop::net::MAX_GUESTS` (5) guests.
        let screen = opened(Mode::Host);
        let names = ["Veronica (host, you)", "Cass", "Boone", "Arcade", "Lily", "Raul"];
        let state = LobbyState { hosting: Hosting::Open { code: "ABCD-EFGH".into(), note: None }, players: names.iter().map(|n| n.to_string()).collect(), ..default() };
        let p = pieces(&screen, &state);
        for n in names {
            assert!(p.contains(&Piece::Line(format!("  {n}"), Shade::Bright)), "{n} listed");
        }
        assert!(p.contains(&Piece::Line("Players (6 of 6):".into(), Shade::Dim)));
        // The panel's height as `draw` measures it, a long line taken as three lines of
        // small print (the font is not loaded here): it stays inside the 960-unit screen.
        let total = measured(&p);
        assert!(TOP + total <= 960.0, "the six-player lobby reaches {}", TOP + total);
    }

    /// The host's choices (docs/design/coop-lobby-browser.md §4, §7): Private by default,
    /// Public and a title and a password typed in, the password shown as stars until Show;
    /// Create Lobby takes them.
    #[test]
    fn the_host_chooses_visibility_title_and_password() {
        let mut screen = opened(Mode::Host);
        let state = LobbyState::default();
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Button(Act::Public, "Visibility: Private".into())), "{p:?}");
        assert!(p.contains(&Piece::Input(Act::PasswordBox, "Password: (none)".into())));
        // The title box chosen: typing goes there; Enter moves on.
        screen.selected = acts(&screen, &state).iter().position(|a| *a == Act::TitleBox).unwrap();
        assert_eq!(sink(&screen, &state), Some(Sink::Title));
        type_into(&mut screen, Sink::Title, "Vegas run");
        type_into(&mut screen, Sink::Password, "s3cret pw");
        assert_eq!(enter_in(&screen, Sink::Title), None);
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Input(Act::TitleBox, "Title: Vegas run".into())));
        assert!(p.contains(&Piece::Input(Act::PasswordBox, "Password: *********".into())));
        let asked = run_take(&mut screen, &state, &[Act::Public, Act::ShowPassword, Act::Create]);
        assert!(pieces(&screen, &state).contains(&Piece::Input(Act::PasswordBox, "Password: s3cret pw".into())));
        assert_eq!(asked, vec![LobbyRequest::Create(HostOptions { public: true, title: "Vegas run".into(), password: "s3cret pw".into() })]);
        // A title is cut at 40 characters.
        type_into(&mut screen, Sink::Title, &"x".repeat(60));
        assert_eq!(screen.host.title.chars().count(), MAX_TEXT);
        // Open: the screen says how it is listed.
        let open = LobbyState { hosting: Hosting::Open { code: "K7Q-M2X".into(), note: None }, public: true, locked: true, ..default() };
        assert!(pieces(&screen, &open).contains(&Piece::Line("Listed in the lobby browser, with a password.".into(), Shade::Dim)));
    }

    /// Take `acts` on `screen` and return what they asked.
    fn run_take(screen: &mut LobbyScreen, state: &LobbyState, list: &[Act]) -> Vec<LobbyRequest> {
        let mut app = App::new();
        app.add_message::<LobbyRequest>();
        let s = std::mem::take(screen);
        app.insert_resource(s);
        let state = state.clone();
        let list = list.to_vec();
        app.add_systems(Update, move |mut screen: ResMut<LobbyScreen>, mut asks: MessageWriter<LobbyRequest>| {
            for a in &list {
                take(&mut screen, &state, *a, &mut asks);
            }
        });
        app.update();
        *screen = app.world_mut().remove_resource::<LobbyScreen>().unwrap();
        let msgs = app.world().resource::<Messages<LobbyRequest>>();
        msgs.iter_current_update_messages().cloned().collect()
    }

    fn lobby_row(code: &str, title: &str, players: u8, ping: Option<u32>) -> PublicLobby {
        PublicLobby { code: code.into(), title: title.into(), host_name: "Host".into(), place: "Goodsprings".into(), players, max_players: 6, ping_ms: ping, host_fp: format!("fp{code}"), region: "OC/AU".into(), ..default() }
    }

    /// The Browse tab (docs/design/coop-lobby-browser.md §7): favourites first, then by
    /// Ping; a heading sorts by it and again the other way; the filters hide empty, full and
    /// cannot-join rows; a row opens to Join (with the password when locked), Favourite and
    /// Report (asked first); Back returns to the row.
    #[test]
    fn the_browse_tab_sorts_filters_and_opens_a_row() {
        let mut screen = opened(Mode::Join);
        screen.tab = Tab::Browse;
        let mut locked = lobby_row("AAA-AAA", "Locked", 3, Some(40));
        locked.locked = true;
        let mut fav = lobby_row("FAV-FAV", "Fav", 2, Some(90));
        fav.favourite = true;
        let mut old = lobby_row("OLD-OLD", "Old", 2, Some(5));
        old.cannot = Some("The host runs another version of NVForever (0.8.0): both games need the same one.".into());
        let rows = vec![lobby_row("NEA-RRR", "Near", 1, Some(15)), locked, fav, lobby_row("FUL-LLL", "Full", 6, None), old];
        let state = LobbyState { browse: Browse::Ready(rows), ..default() };
        let titles = |screen: &LobbyScreen| shown_rows(screen, &state).into_iter().map(|r| r.title).collect::<Vec<_>>();
        assert_eq!(titles(&screen), ["Fav", "Near", "Locked", "Full"], "favourites first, then by ping; the old version hidden");
        run_take(&mut screen, &state, &[Act::SortBy(Sort::Players)]);
        assert_eq!(titles(&screen), ["Fav", "Full", "Locked", "Near"], "Players: the fullest first");
        run_take(&mut screen, &state, &[Act::SortBy(Sort::Players)]);
        assert_eq!(titles(&screen), ["Fav", "Near", "Locked", "Full"], "again: the other way");
        let p = pieces(&screen, &state);
        assert!(p.iter().any(|x| matches!(x, Piece::Heads(h) if h.iter().any(|(a, t, _)| *a == Act::SortBy(Sort::Players) && t == "Players ^"))), "{p:?}");
        run_take(&mut screen, &state, &[Act::HideEmpty, Act::HideFull, Act::AllVersions]);
        assert_eq!(titles(&screen), ["Fav", "Old", "Locked"]);
        assert!(pieces(&screen, &state).iter().any(|x| matches!(x, Piece::Cells(Act::Row(1), c, Shade::Dim) if c[1] == "Old")), "a row this game cannot join is greyed");
        // Open the locked row: its password box, Join, Favourite, Report.
        let asked = run_take(&mut screen, &state, &[Act::Row(2)]);
        assert!(asked.is_empty());
        assert_eq!(join_acts(&screen, &state), vec![Act::JoinPasswordBox, Act::JoinRow, Act::Favourite, Act::Report, Act::Back]);
        assert_eq!(sink(&screen, &state), Some(Sink::JoinPassword));
        type_into(&mut screen, Sink::JoinPassword, "pw");
        let asked = run_take(&mut screen, &state, &[Act::JoinRow, Act::Favourite, Act::Report]);
        assert_eq!(asked, vec![LobbyRequest::Find { code: "AAA-AAA".into(), password: "pw".into() }, LobbyRequest::Favourite { host_fp: "fpAAA-AAA".into(), on: true }]);
        // Report asks first, Cancel chosen; yes sends it.
        assert_eq!(join_acts(&screen, &state), vec![Act::ReportYes, Act::ReportNo]);
        assert_eq!(screen.selected, 1);
        let asked = run_take(&mut screen, &state, &[Act::ReportYes]);
        assert_eq!(asked, vec![LobbyRequest::Report { code: "AAA-AAA".into() }]);
        // Reported: no Report again.
        let reported = LobbyState { report_note: Some(("AAA-AAA".into(), "Lobby reported. Thank you.".into())), ..state.clone() };
        assert!(!join_acts(&screen, &reported).contains(&Act::Report));
        // Back: the list again, on the row.
        run_take(&mut screen, &state, &[Act::Back]);
        assert_eq!(screen.row, None);
        assert_eq!(join_acts(&screen, &state)[screen.selected], Act::Row(2));
        // A row that cannot be joined has no Join.
        run_take(&mut screen, &state, &[Act::Row(1)]);
        assert_eq!(join_acts(&screen, &state), vec![Act::Favourite, Act::Report, Act::Back]);
    }

    /// The Browse tab asks the service as it opens and on Refresh, with the search; its
    /// list and many rows fit the screen, scrolling past [`BROWSE_ROWS`].
    /// The panel's height as `draw` lays it out: a long line taken as three lines of small
    /// print, a button's words as 14 units a character (wider than font 7's).
    fn measured(p: &[Piece]) -> f32 {
        place(p, WIDTH - 2.0 * PAD, |x| height(x, |t| if t.len() > 50 { 3 } else { 1 }), |t| t.chars().count() as f32 * 14.0).1 + 2.0 * PAD + 2.0 * LINE
    }

    #[test]
    fn buttons_spread_across_the_panel_in_even_rows() {
        let inner = WIDTH - 2.0 * PAD;
        let b = |t: &str| Piece::Button(Act::Back, t.into());
        let h = |p: &Piece| height(p, |_| 1);
        let w = |t: &str| t.chars().count() as f32 * 14.0;
        // Four short buttons: two rows of two, each half the width, the second row under the first.
        let four = [b("Kick"), b("Ban"), b("Close Lobby"), b("Back")];
        let (s, total) = place(&four, inner, h, w);
        let half = (inner - BUTTON_GAP) / 2.0;
        assert_eq!((s[0].x, s[1].x, s[2].x), (0.0, half + BUTTON_GAP, 0.0));
        assert_eq!((s[0].w, s[0].y, s[2].y), (half, 0.0, ITEM + 6.0));
        assert_eq!(total, 2.0 * (ITEM + 6.0));
        // Five: three and two, a third of the width each; the last reaches the right edge.
        let five = [b("A"), b("B"), b("C"), b("D"), b("E")];
        let (s, _) = place(&five, inner, h, w);
        assert!((s[2].x + s[2].w - inner).abs() < 0.01 && s[3].y > s[2].y && s[3].x == 0.0);
        // A button alone: half the width, not the whole.
        let (s, _) = place(&[b("Back")], inner, h, w);
        assert_eq!(s[0].w, half);
        // Words too long for three across: two.
        let long = [b("Remove from Favourites"), b("Report"), b("Back")];
        let (s, _) = place(&long, inner, h, w);
        assert!(s[2].y > s[0].y && s.iter().all(|x| x.w >= w("Remove from Favourites") + 2.0 * BUTTON_PAD));
        // Other pieces keep a row of their own, the full width, between the runs.
        let mixed = [b("Join"), Piece::Line("x".into(), Shade::Dim), b("Back")];
        let (s, _) = place(&mixed, inner, h, w);
        assert_eq!((s[1].x, s[1].w, s[1].y), (0.0, inner, ITEM + 6.0));
    }

    #[test]
    fn the_browse_tab_asks_the_service_and_fits_the_screen() {
        let mut screen = opened(Mode::Join);
        screen.search = "vegas".into();
        let asked = run_take(&mut screen, &LobbyState::default(), &[Act::TabBrowse]);
        assert_eq!(asked, vec![LobbyRequest::Browse(BrowseQuery { search: "vegas".into(), all_versions: false })]);
        let empty = LobbyState { browse: Browse::Ready(Vec::new()), ..default() };
        assert!(pieces(&screen, &empty).contains(&Piece::Line("No public lobbies right now. Host one, or join a friend's by code.".into(), Shade::Dim)));
        let many = LobbyState { browse: Browse::Ready((0..30).map(|i| lobby_row(&format!("C{i:02}-XYZ"), &format!("Game {i}"), 2, Some(i))).collect()), ..default() };
        let p = pieces(&screen, &many);
        assert_eq!(p.iter().filter(|x| matches!(x, Piece::Cells(..))).count(), BROWSE_ROWS);
        assert!(p.iter().any(|x| matches!(x, Piece::Line(t, _) if t.contains("more below"))));
        let total = measured(&p);
        assert!(TOP + total <= 960.0, "the Browse tab reaches {}", TOP + total);
        // Failed: why.
        let failed = LobbyState { browse: Browse::Failed("No service.".into()), ..default() };
        assert!(pieces(&screen, &failed).contains(&Piece::Line("No service.".into(), Shade::Bright)));
    }

    fn guest_state() -> LobbyState {
        LobbyState { players: vec!["Cass (you)".into(), "Veronica (host)".into()], guest: true, ..default() }
    }

    fn guest_screen(on: Option<bool>, busy: &[&str]) -> LobbyScreen {
        let mut s = opened(Mode::Options);
        s.lobby_tab = LobbyTab::Progression;
        s.sync = QuestSyncView { guest: true, on, busy: busy.iter().map(|b| b.to_string()).collect(), ..default() };
        s
    }

    /// The toggle (docs/design/coop-quest-sync.md §1, §4): off and on with nothing part way
    /// through asks at once; off with shared quests part way through opens the confirm box,
    /// Cancel chosen, naming them; Confirm turns it off, Cancel and Back leave it on.
    #[test]
    fn a_guests_quest_sync_toggle_warns_before_leaving_quests_part_way() {
        let state = guest_state();
        // No character yet (the view says nothing): no rows.
        assert_eq!(acts(&opened(Mode::Host), &state), vec![Act::Leave, Act::Back]);
        let mut screen = guest_screen(Some(true), &[]);
        assert_eq!(acts(&screen, &state), [LobbyTab::ALL.map(Act::Pane).to_vec(), vec![Act::QuestSync, Act::Questlines, Act::Back]].concat());
        assert!(pieces(&screen, &state).contains(&Piece::Button(Act::QuestSync, "Quest Sync: On".into())));
        assert_eq!(sync_press(&mut screen, &state, Act::QuestSync), Some(Some(LobbyRequest::QuestSync(false))));
        let mut off = guest_screen(Some(false), &[]);
        assert!(pieces(&off, &state).contains(&Piece::Button(Act::QuestSync, "Quest Sync: Off".into())));
        assert_eq!(sync_press(&mut off, &state, Act::QuestSync), Some(Some(LobbyRequest::QuestSync(true))));
        // Never chosen: turning it on.
        let mut unset = guest_screen(None, &[]);
        assert_eq!(sync_press(&mut unset, &state, Act::QuestSync), Some(Some(LobbyRequest::QuestSync(true))));
        // Part way through: the box first.
        let mut busy = guest_screen(Some(true), &["Heartache by the Number", "Ring-a-Ding-Ding!"]);
        assert_eq!(sync_press(&mut busy, &state, Act::QuestSync), Some(None));
        assert_eq!(busy.confirm, Some(Confirm::SyncOff));
        assert_eq!(acts(&busy, &state), vec![Act::Confirm, Act::Cancel]);
        assert_eq!(busy.selected, 1, "Cancel chosen");
        let p = pieces(&busy, &state);
        assert!(p.contains(&Piece::Title("Turn Off Quest Sync?".into())));
        assert!(p.iter().any(|x| matches!(x, Piece::Line(t, _) if t.contains("Heartache by the Number, Ring-a-Ding-Ding!") && t.contains("stay at their current stage"))), "{p:?}");
        assert!(p.contains(&Piece::Button(Act::Confirm, "Turn Off".into())) && p.contains(&Piece::Button(Act::Cancel, "Cancel".into())));
        assert_eq!(sync_press(&mut busy, &state, Act::Cancel), Some(None));
        assert_eq!(busy.confirm, None);
        assert_eq!(acts(&busy, &state)[busy.selected], Act::QuestSync, "back on the toggle");
        sync_press(&mut busy, &state, Act::QuestSync);
        assert_eq!(sync_press(&mut busy, &state, Act::Back), Some(None), "Escape cancels");
        sync_press(&mut busy, &state, Act::QuestSync);
        assert_eq!(sync_press(&mut busy, &state, Act::Confirm), Some(Some(LobbyRequest::QuestSync(false))));
        // Not a guest's act: left to `take`.
        assert_eq!(sync_press(&mut busy, &state, Act::Leave), None);
        // A host's screen: none of it.
        let mut host = opened(Mode::Host);
        assert_eq!(sync_press(&mut host, &LobbyState::default(), Act::Back), None);
    }

    /// The Questlines menu: every line under its heading, a click sits one out or takes it
    /// again, a line with quests part way through asks first, Back returns to its button.
    #[test]
    fn the_questlines_menu_sits_lines_out_with_a_warning() {
        use fnv_game::coop_questlines::{bit, index, LINES};
        let state = guest_state();
        let house = index("house").unwrap();
        let mut screen = guest_screen(Some(true), &[]);
        assert_eq!(sync_press(&mut screen, &state, Act::Questlines), Some(None));
        assert_eq!(acts(&screen, &state).len(), LINES.len() + 1);
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Title("Questlines".into())));
        assert!(p.contains(&Piece::Line("Main story".into(), Shade::Dim)));
        assert!(p.contains(&Piece::Row(Act::Line(house), "  Mr. House   Synced".into())), "{p:?}");
        assert!(p.iter().any(|x| matches!(x, Piece::Line(t, Shade::Dim) if t.contains("more below"))), "the list scrolls: {p:?}");
        // The menu fits the screen (a long line taken as three lines of small print).
        let total = measured(&p);
        assert!(TOP + total <= 960.0, "the Questlines menu reaches {}", TOP + total);
        assert_eq!(sync_press(&mut screen, &state, Act::Line(house)), Some(Some(LobbyRequest::SitOut { line: house, out: true })));
        // Sat out (as the view says next frame): shown, and a click takes it again.
        screen.sync.sat_out = bit(house);
        screen.selected = house;
        assert!(pieces(&screen, &state).contains(&Piece::Row(Act::Line(house), "  Mr. House   Sitting out".into())));
        assert_eq!(sync_press(&mut screen, &state, Act::Line(house)), Some(Some(LobbyRequest::SitOut { line: house, out: false })));
        // The last line chosen: the window has scrolled to it.
        screen.selected = LINES.len() - 1;
        let last = LINES.len() - 1;
        assert!(pieces(&screen, &state).iter().any(|x| matches!(x, Piece::Row(Act::Line(i), _) if *i == last)));
        screen.selected = house;
        // A House quest part way through: the box, naming it, then back on its row.
        screen.sync.sat_out = 0;
        screen.sync.busy = vec!["The House Always Wins, I".into()];
        screen.sync.busy_by_line = vec![(house, vec!["The House Always Wins, I".into()])];
        assert_eq!(sync_press(&mut screen, &state, Act::Line(house)), Some(None));
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Title("Sit Out Mr. House?".into())), "{p:?}");
        assert!(p.iter().any(|x| matches!(x, Piece::Line(t, _) if t.contains("If you sit out Mr. House now") && t.contains("The House Always Wins, I"))));
        assert_eq!(sync_press(&mut screen, &state, Act::Confirm), Some(Some(LobbyRequest::SitOut { line: house, out: true })));
        assert!(screen.lines && screen.confirm.is_none());
        assert_eq!(acts(&screen, &state)[screen.selected], Act::Line(house));
        // Another line with nothing part way through: no box.
        let ncr = index("ncr").unwrap();
        assert_eq!(sync_press(&mut screen, &state, Act::Line(ncr)), Some(Some(LobbyRequest::SitOut { line: ncr, out: true })));
        // Back: the guest's lobby again, on Questlines; its button counts what is sat out.
        assert_eq!(sync_press(&mut screen, &state, Act::Back), Some(None));
        assert!(!screen.lines);
        assert_eq!(acts(&screen, &state)[screen.selected], Act::Questlines);
        screen.sync.sat_out = bit(house) | bit(ncr);
        assert!(pieces(&screen, &state).contains(&Piece::Button(Act::Questlines, "Questlines (2 out)".into())));
        // Sync off: the menu says its choices wait.
        screen.sync.on = Some(false);
        sync_press(&mut screen, &state, Act::Questlines);
        assert!(pieces(&screen, &state).contains(&Piece::Line("Quest sync is off: these apply once it is on.".into(), Shade::Dim)));
        // And sitting a line out while off asks no box (nothing follows the host then).
        assert_eq!(sync_press(&mut screen, &state, Act::Line(0)), Some(Some(LobbyRequest::SitOut { line: 0, out: true })));
    }
    /// A full lobby's page (the host and five guests, each with Kick and Ban) is taller than
    /// the view: the title stays, a window of the rest fits the room and says how many are out
    /// of sight, it follows the chosen button, and the wheel moves it. A page that fits is
    /// shown whole.
    #[test]
    fn a_full_lobbys_page_scrolls_in_a_window() {
        let measure = |v: &[Piece]| place(v, 992.0, |p| height(p, |t| 1 + t.len() / 90), |t| t.len() as f32 * 12.0).1;
        let screen = opened(Mode::Host);
        let names: Vec<String> = (1..=5).map(|i| format!("Guest {i} (direct, {} ms)", 30 + i)).collect();
        let state = LobbyState {
            hosting: Hosting::Open { code: "ABCD-EFGH".into(), note: None },
            players: std::iter::once("Cass (host, you)".to_string()).chain(names.clone()).collect(),
            guests: names.iter().enumerate().map(|(i, n)| (i as u8 + 1, n.clone())).collect(),
            ..default()
        };
        let all = pieces(&screen, &state);
        let tall = measure(&all);
        assert!(all.iter().filter(|p| matches!(p, Piece::Line(t, _) if t.starts_with("  Guest"))).count() == 5);
        // Room for it all: the same pieces, no marker.
        let (whole, first, marker) = window(all.clone(), tall, &measure, None, true, 0);
        assert_eq!((whole, first, marker), (all.clone(), 0, None));
        // Less room: the title, a window that fits, a line for what is below.
        let room = tall / 2.0;
        let list = acts(&screen, &state);
        let (top, first, marker) = window(all.clone(), room, &measure, None, true, 0);
        assert_eq!(first, 0);
        assert_eq!(top[0], all[0]);
        assert!(measure(&top) <= room, "fits: {} of {room}", measure(&top));
        assert!(matches!(top.last(), Some(Piece::Line(t, Shade::Dim)) if t.contains("more below")), "{top:?}");
        assert!(!top.iter().any(|p| matches!(p, Piece::Line(t, _) if t.contains("more above"))));
        let (at, len) = marker.expect("a marker");
        assert!(at == 0.0 && len > 0.0 && len < 1.0);
        // The last button chosen (Back, which has no piece: the window shows the bottom), with a
        // line for what is above.
        let last = *list.last().unwrap();
        assert_eq!(last, Act::Back);
        let (end, first, _) = window(all.clone(), room, &measure, Some(last), true, 0);
        assert!(first > 0 && end.last() == all.last(), "{end:?}");
        assert!(measure(&end) <= room);
        assert!(matches!(end.get(1), Some(Piece::Line(t, Shade::Dim)) if t.contains("more above")), "{end:?}");
        assert!(!end.iter().any(|p| matches!(p, Piece::Line(t, _) if t.contains("more below"))), "the end is reached: {end:?}");
        // Without following (the wheel), the window stays where it was put, and past the end
        // it comes back to the last full window.
        let (_, at, _) = window(all.clone(), room, &measure, Some(last), false, 2);
        assert_eq!(at, 2);
        let (far, at, _) = window(all.clone(), room, &measure, Some(last), false, 999);
        assert_eq!(at, first, "scrolled past the end: the last window");
        assert_eq!(far, end);
        // Every button is reachable by choosing it in turn.
        for a in list.iter().filter(|a| all.iter().any(|p| is_for(p, **a))) {
            let (w, ..) = window(all.clone(), room, &measure, Some(*a), true, 0);
            assert!(w.iter().any(|p| is_for(p, *a)), "{a:?} out of sight");
        }
    }

    /// The rows as the settings store shows them, for the menu tests.
    fn view_of(settings: &crate::lobby_settings::LobbySettings, hosting: bool) -> Vec<crate::lobby_settings::RowView> {
        crate::lobby_settings::views(settings, hosting)
    }

    fn buttons_of(p: &[Piece]) -> Vec<Act> {
        p.iter().filter_map(|p| if let Piece::Button(a, _) | Piece::Row(a, _) = p { Some(*a) } else { None }).chain(p.iter().filter_map(|p| if let Piece::Bar(items) = p { Some(items.iter().map(|(a, _, _)| *a).collect::<Vec<_>>()) } else { None }).flatten()).collect()
    }

    /// The Co-op screen has no Lobby button any more (the pause menu's Lobby entry opens the
    /// menu); the menu opens on the tab it was left on, and Back closes it.
    #[test]
    fn the_co_op_screen_has_no_lobby_button_and_back_closes_the_lobby_menu() {
        use crate::lobby_settings::LobbySettings;
        let state = LobbyState::default();
        let mut host = opened(Mode::Host);
        host.coop = true;
        host.split = Some(false);
        let list = acts(&host, &state);
        assert_eq!(list[0], Act::Coop);
        assert!(!list.contains(&Act::Lobby));
        let p = pieces(&host, &state);
        assert!(!buttons_of(&p).contains(&Act::Lobby));
        assert!(!p.contains(&Piece::Button(Act::Lobby, "Lobby".into())));
        // A guest's Co-op screen has none either.
        let guest = LobbyState { guest: true, ..default() };
        assert!(!acts(&host, &guest).contains(&Act::Lobby));
        assert!(!buttons_of(&pieces(&host, &guest)).contains(&Act::Lobby));
        // The pause menu's entry opens the menu, on the tab it was left on; Back closes it.
        let mut menu = LobbyScreen { rows: view_of(&LobbySettings::default(), false), ..default() };
        menu.open_lobby_settings();
        assert_eq!(menu.mode, Some(Mode::Options));
        assert_eq!(menu.lobby_tab, LobbyTab::Gameplay);
        run_take(&mut menu, &state, &[Act::Back]);
        assert_eq!(menu.mode, None, "back to the pause menu");
        // The old entry points are gone.
        assert!(!acts(&host, &state).iter().any(|a| matches!(a, Act::Emotes)));
    }

    /// The Username row: a box chosen and typed into, cut to the wire's name limit.
    #[test]
    fn the_username_row_is_a_box_typed_like_the_join_code() {
        use crate::lobby_settings::{LobbySettings, ROWS};
        let state = LobbyState::default();
        let mut screen = opened(Mode::Options);
        screen.rows = view_of(&LobbySettings::default(), false);
        screen.lobby_tab = LobbyTab::Social;
        let name = ROWS.iter().position(|r| r.key == "username").unwrap();
        // Clicking without a preceding hover must focus the box from another row.
        assert_eq!(sink(&screen, &state), None);
        run_take(&mut screen, &state, &[Act::Setting(name)]);
        assert_eq!(sink(&screen, &state), Some(Sink::Row(name)));
        assert_eq!(screen.set_ask, None);
        assert!(pieces(&screen, &state).contains(&Piece::Input(Act::Setting(name), "Username: (Courier / character name)".into())));
        screen.field_row = Some(name);
        type_into(&mut screen, Sink::Row(name), "Six\u{7}");
        assert_eq!(screen.field, "Six");
        assert!(pieces(&screen, &state).contains(&Piece::Input(Act::Setting(name), "Username: Six".into())));
        type_into(&mut screen, Sink::Row(name), &"\u{e9}".repeat(40));
        assert!(screen.field.len() <= 32 && screen.field.len() >= 31, "cut to the wire's name limit");
        screen.field = "x".repeat(31);
        type_into(&mut screen, Sink::Row(name), "\u{e9}Z");
        assert_eq!(screen.field, "x".repeat(31), "a paste keeps only the prefix that fits");
        assert_eq!(enter_in(&screen, Sink::Row(name)), None, "Enter moves on");
        screen.close();
        assert_eq!(screen.field_row, None);
    }

    #[test]
    fn mute_is_a_button_per_other_player_on_the_social_tab() {
        use crate::coop_mates::{Mate, SocialMates};
        use crate::coop_voice::VoiceChat;
        // Listed only while Voice chat is on, the others only, with this player's own mutes.
        let mates = SocialMates { me: Some(1), mates: vec![Mate { id: 2, name: "Ada".into(), ..default() }, Mate { id: 3, name: "Bo".into(), ..default() }], ..default() };
        let mut chat = VoiceChat::default();
        assert!(mutes_of(Some(&chat), Some(&mates)).is_empty(), "Voice chat off: nothing to mute");
        assert!(mutes_of(None, Some(&mates)).is_empty() && mutes_of(Some(&chat), None).is_empty());
        chat.enabled = true;
        chat.muted.insert(3);
        let list = mutes_of(Some(&chat), Some(&mates));
        assert_eq!(list, vec![(2, "Ada".to_string(), false), (3, "Bo".to_string(), true)]);

        let state = LobbyState { players: vec!["Cass (you)".into(), "Ada".into(), "Bo".into()], guest: true, ..default() };
        let mut screen = opened(Mode::Options);
        screen.mutes = list;
        let tabs = LobbyTab::ALL.map(Act::Pane).to_vec();
        assert!(!acts(&screen, &state).iter().any(|a| matches!(a, Act::Mute(_))), "not on Gameplay");
        run_take(&mut screen, &state, &[tabs[2]]);
        assert_eq!(acts(&screen, &state), [tabs.clone(), vec![Act::Emotes, Act::Mute(2), Act::Mute(3), Act::Back]].concat());
        let p = pieces(&screen, &state);
        assert!(p.contains(&Piece::Button(Act::Mute(2), "Mute Ada: Off".into())), "{p:?}");
        assert!(p.contains(&Piece::Button(Act::Mute(3), "Mute Bo: On".into())), "{p:?}");
        assert!(fits(&p));
        // A press is only this game's own ask: no request goes out for the network.
        let asked = run_take(&mut screen, &state, &[Act::Mute(2)]);
        assert!(asked.is_empty(), "nothing goes over the wire");
        assert_eq!(screen.mute_ask, Some(2));
    }

    #[test]
    fn a_mute_pressed_toggles_the_voice_chat_mute() {
        use crate::coop_voice::VoiceChat;
        let mut app = App::new();
        app.init_resource::<VoiceChat>().init_resource::<LobbyScreen>().init_resource::<LobbyState>().init_resource::<CoopSwitch>().add_message::<LobbyRequest>();
        app.init_resource::<ButtonInput<KeyCode>>().add_message::<KeyboardInput>().init_resource::<Time<Real>>().insert_resource(LobbyAid(Vec::new()));
        app.add_message::<bevy::input::mouse::MouseWheel>().add_message::<bevy::window::CursorMoved>();
        app.add_systems(Update, input);
        app.world_mut().resource_mut::<VoiceChat>().enabled = true;
        app.world_mut().resource_mut::<LobbyScreen>().mute_ask = Some(2);
        app.update();
        assert!(app.world().resource::<VoiceChat>().muted.contains(&2), "muted for this player");
        assert_eq!(app.world().resource::<LobbyScreen>().mute_ask, None);
        app.world_mut().resource_mut::<LobbyScreen>().mute_ask = Some(2);
        app.update();
        assert!(app.world().resource::<VoiceChat>().muted.is_empty(), "pressed again: unmuted");
    }

    #[test]
    fn the_lobby_menu_has_gameplay_progression_and_social_tabs() {
        use crate::lobby_settings::{LobbySettings, GUEST_ONLY, HOST_SETS, ROWS};
        let key = |a: Act| match a {
            Act::Setting(i) => ROWS[i].key,
            _ => "",
        };
        let state = LobbyState::default();
        let mut host = opened(Mode::Options);
        host.rows = view_of(&LobbySettings::default(), false);
        let tabs = LobbyTab::ALL.map(Act::Pane).to_vec();
        // Gameplay.
        let rows: Vec<&str> = acts(&host, &state).into_iter().map(key).filter(|k| !k.is_empty()).collect();
        assert_eq!(rows, ["friendly-fire", "kill-in-conversation", "difficulty-lock", "vats-style-lock", "coop-ask", "coop-voice-range", "shared-faction-standing", "shared-loot", "respawn-wait"]);
        assert_eq!(acts(&host, &state)[..3], tabs[..]);
        let p = pieces(&host, &state);
        assert!(p.contains(&Piece::Title("Lobby".into())));
        assert!(p.contains(&Piece::Bar(vec![(tabs[0], "Gameplay".into(), true), (tabs[1], "Progression".into(), false), (tabs[2], "Social".into(), false)])));
        assert!(p.contains(&Piece::Button(Act::Setting(0), "Friendly fire: Off".into())));
        // Progression: the host has the player's own switch greyed (it does nothing for it).
        run_take(&mut host, &state, &[tabs[1]]);
        assert_eq!(host.lobby_tab, LobbyTab::Progression);
        let open = LobbyState { hosting: Hosting::Open { code: "K7Q-M2X".into(), note: None }, ..default() };
        host.rows = view_of(&LobbySettings::default(), true);
        assert!(!acts(&host, &open).iter().any(|a| matches!(a, Act::Setting(_))), "nothing of the guest's to press");
        assert!(pieces(&host, &open).contains(&Piece::Off("Share quest progress with the host: Off".into())));
        assert!(pieces(&host, &open).contains(&Piece::Line(GUEST_ONLY.into(), Shade::Dim)));
        // Social: Emotes, and the games options.
        run_take(&mut host, &state, &[tabs[2]]);
        let list = acts(&host, &open);
        assert!(list.contains(&Act::Emotes));
        assert_eq!(list.into_iter().map(key).filter(|k| !k.is_empty()).collect::<Vec<_>>(), ["extra-coop-games", "party-mode", "chat-limit"]);
        assert!(pieces(&host, &open).contains(&Piece::Off("Username: (Courier / character name)".into())));
        // A press asks for the row turned over; the store keeps it next frame.
        let games = ROWS.iter().position(|r| r.key == "extra-coop-games").unwrap();
        run_take(&mut host, &state, &[Act::Setting(games)]);
        assert_eq!(host.set_ask, Some(("extra-coop-games".into(), "1".into())));
        assert!(fits(&pieces(&host, &state)));

        // A guest: the host's rows greyed with the note, the progression switch and Emotes its own.
        let mut guest = opened(Mode::Options);
        let gs = guest_state();
        let mut store = LobbySettings::default();
        store.set_host(Some(vec![("friendly-fire".into(), "1".into()), ("extra-coop-games".into(), "1".into())]));
        guest.rows = view_of(&store, false);
        guest.sync = QuestSyncView { guest: true, on: Some(true), ..default() };
        let list = acts(&guest, &gs);
        assert_eq!(list, [tabs.clone(), vec![Act::Back]].concat(), "Gameplay: nothing to press");
        let p = pieces(&guest, &gs);
        assert!(p.contains(&Piece::Off("Friendly fire: On".into())), "{p:?}");
        assert!(p.contains(&Piece::Line(HOST_SETS.into(), Shade::Dim)));
        run_take(&mut guest, &gs, &[tabs[1]]);
        assert_eq!(acts(&guest, &gs), [tabs.clone(), vec![Act::QuestSync, Act::Questlines, Act::Back]].concat());
        assert!(pieces(&guest, &gs).contains(&Piece::Button(Act::QuestSync, "Quest Sync: On".into())));
        run_take(&mut guest, &gs, &[Act::Questlines]);
        assert!(guest.lines);
        run_take(&mut guest, &gs, &[Act::Back]);
        assert!(!guest.lines && guest.mode == Some(Mode::Options));
        run_take(&mut guest, &gs, &[tabs[2]]);
        assert_eq!(acts(&guest, &gs), [tabs.clone(), vec![Act::Emotes, Act::Back]].concat(), "Social: only Emotes during a session");
        let p = pieces(&guest, &gs);
        assert!(p.contains(&Piece::Off("Extra co-op games: On".into())));
        assert!(fits(&p));
        // Nothing of the greyed rows can be pressed.
        run_take(&mut guest, &gs, &[Act::Setting(games)]);
        assert_eq!(guest.set_ask, None);
        // A guest without a character: the progression note, no rows.
        let mut plain = opened(Mode::Options);
        plain.rows = view_of(&store, false);
        plain.lobby_tab = LobbyTab::Progression;
        assert_eq!(acts(&plain, &gs)[3..], [Act::Setting(ROWS.iter().position(|r| r.key == "quest-sync").unwrap()), Act::Back]);
        assert!(buttons_of(&pieces(&plain, &gs)).contains(&Act::Back));
    }

    fn fits(p: &[Piece]) -> bool {
        TOP + measured(p) <= 960.0
    }

    /// The Emotes menu: a slot, then the emote for it; the choice is left for [`input`] to put
    /// in the wheel's loadout, and Back steps out one level at a time.
    #[test]
    fn the_emotes_menu_chooses_a_slot_then_its_emote() {
        use crate::emotes::{by_key, CATALOG};
        let mut screen = opened(Mode::Options);
        screen.installed = (0..CATALOG.len()).collect();
        screen.loadout = crate::emotes::EmoteSlots::default().slots;
        let state = LobbyState::default();
        run_take(&mut screen, &state, &[Act::Emotes]);
        assert_eq!(acts(&screen, &state), (0..crate::emotes::SLOTS).map(Act::Slot).chain([Act::Back]).collect::<Vec<_>>());
        assert!(fits(&pieces(&screen, &state)));
        run_take(&mut screen, &state, &[Act::Slot(2)]);
        assert_eq!(screen.emotes, Some(Some(2)));
        assert!(matches!(acts(&screen, &state).last(), Some(Act::Back)) && acts(&screen, &state).contains(&Act::EmptySlot));
        assert!(fits(&pieces(&screen, &state)), "a window of the list, not all of it");
        let wave = by_key("wave").expect("the catalogue has a wave");
        run_take(&mut screen, &state, &[Act::Equip(wave)]);
        assert_eq!(screen.edit, Some((2, Some(wave))));
        assert_eq!(screen.emotes, Some(None), "back at the slots");
        run_take(&mut screen, &state, &[Act::Slot(4), Act::EmptySlot]);
        assert_eq!(screen.edit, Some((4, None)));
        // Back from the slots: the page; Back again closes the screen.
        run_take(&mut screen, &state, &[Act::Back]);
        assert_eq!((screen.emotes, screen.mode), (None, Some(Mode::Options)));
        run_take(&mut screen, &state, &[Act::Back]);
        assert_eq!(screen.mode, None, "closed, back to the pause menu it was opened from");
    }

    /// The Emotes list: a key's move keeps the cursor in the window, jump keys and the wheel
    /// stop at the ends, and the list says which slot an emote is in.
    #[test]
    fn the_emote_list_follows_the_cursor_and_marks_the_slot() {
        for total in [1, EMOTE_ROWS, EMOTE_ROWS + 1, 40] {
            for from in 0..total {
                for at in 0..total {
                    let first = list_follow(from.min(total.saturating_sub(EMOTE_ROWS)), Some(at), total, EMOTE_ROWS);
                    assert!((first..first + EMOTE_ROWS.min(total)).contains(&at), "row {at} of {total} in view");
                    assert!(first + EMOTE_ROWS <= total.max(EMOTE_ROWS));
                }
            }
        }
        assert_eq!(emote_jump(0, 30, EmoteJump::PageUp), 0);
        assert_eq!(emote_jump(0, 30, EmoteJump::PageDown), EMOTE_ROWS - 2);
        assert_eq!(emote_jump(28, 30, EmoteJump::PageDown), 29);
        assert_eq!((emote_jump(12, 30, EmoteJump::Home), emote_jump(12, 30, EmoteJump::End)), (0, 29));
        assert_eq!((list_wheel(0, 30, EMOTE_ROWS, -3), list_wheel(18, 30, EMOTE_ROWS, 5), list_wheel(4, 30, EMOTE_ROWS, 2)), (0, 20, 6));
        assert_eq!(list_wheel(0, 0, EMOTE_ROWS, 1), 0);
        let loadout = [Some(5), None, Some(7)];
        assert!(emote_held(&loadout, 5, 0).contains(&tr("this slot").to_string()));
        assert!(emote_held(&loadout, 7, 0).contains('3'), "held by another slot");
        assert_eq!(emote_held(&loadout, 9, 0), "");
        // The end of the list is Empty this slot, not Back; the window shows it either way.
        assert_eq!(emote_jump(0, emote_reach(31), EmoteJump::End), 29);
        assert_eq!(emote_reach(1), 1);
        let mut screen = opened(Mode::Options);
        screen.installed = (0..crate::emotes::CATALOG.len()).collect();
        screen.loadout = crate::emotes::EmoteSlots::default().slots;
        let state = LobbyState::default();
        run_take(&mut screen, &state, &[Act::Emotes, Act::Slot(0)]);
        screen.selected = acts(&screen, &state).len() - 1;
        assert_eq!(acts(&screen, &state)[screen.selected], Act::Back);
        let p = pieces(&screen, &state);
        assert!(p.iter().any(|x| matches!(x, Piece::Row(Act::EmptySlot, _))), "Back chosen: the bottom of the list shows");
    }

    /// Trackpad deltas under a row add up across frames; a resting pointer does not take the
    /// cursor, a moved one does unless the wheel holds it.
    #[test]
    fn small_wheel_deltas_add_up_and_hover_needs_a_moving_pointer() {
        let mut left = 0.0;
        let total: i32 = (0..10).map(|_| wheel_steps(&mut left, 0.3)).sum();
        assert_eq!(total, 3);
        assert_eq!(wheel_steps(&mut left, -2.5), -2);
        assert!(!hover_takes(false, false), "a redraw under a resting pointer");
        assert!(!hover_takes(true, true), "the wheel holds the cursor");
        assert!(hover_takes(true, false));
    }

    /// Every piece's slot on the page, measured as [`measured`] does.
    fn slots_of(p: &[Piece]) -> Vec<Slot> {
        place(p, WIDTH - 2.0 * PAD, |x| height(x, |t| t.len().div_ceil(50)), |t| t.chars().count() as f32 * 14.0).0
    }

    /// The Lobby menu's buttons never move with the cursor: on every tab, for host and guest,
    /// the pieces' places are the same whichever button is chosen; the note stands under the
    /// grid and Back, in a slot kept when it is empty.
    #[test]
    fn the_lobby_menus_buttons_keep_still_as_the_cursor_moves() {
        use crate::lobby_settings::LobbySettings;
        let host_state = LobbyState::default();
        let gs = guest_state();
        let mut host = opened(Mode::Options);
        host.rows = view_of(&LobbySettings::default(), false);
        let mut guest = opened(Mode::Options);
        guest.rows = view_of(&LobbySettings::default(), false);
        guest.sync = QuestSyncView { guest: true, on: Some(true), ..default() };
        for (screen, state) in [(&mut host, &host_state), (&mut guest, &gs)] {
            for tab in LobbyTab::ALL {
                screen.lobby_tab = tab;
                screen.selected = 0;
                let still = slots_of(&pieces(screen, state));
                for i in 0..acts(screen, state).len() {
                    screen.selected = i;
                    let p = pieces(screen, state);
                    assert_eq!(slots_of(&p), still, "{tab:?}, button {i} chosen: {p:?}");
                    assert!(matches!(p.last(), Some(Piece::Note(..))), "the note is last: {p:?}");
                    assert!(matches!(p[p.len() - 2], Piece::Button(Act::Back, _)), "Back in the grid, above the note");
                }
            }
        }
        // Social (host) keeps Username on its own line and pairs chat length with Back.
        host.lobby_tab = LobbyTab::Social;
        let list = acts(&host, &host_state);
        host.selected = list.iter().position(|a| *a == Act::Emotes).unwrap();
        let p = pieces(&host, &host_state);
        let grid: Vec<Slot> = slots_of(&p).into_iter().zip(&p).filter(|(_, x)| matches!(x, Piece::Button(..) | Piece::Input(..))).map(|(s, _)| s).collect();
        assert_eq!(grid.len(), 6);
        assert!(grid[0].y < grid[1].y && grid[1].y < grid[2].y, "Username has its own line");
        assert_eq!(grid[2].y, grid[3].y, "the games options share a line");
        assert!(grid[4].y > grid[3].y, "chat length is below the games options");
        assert_eq!(grid[4].y, grid[5].y, "chat length and Back share a line");
        assert!(matches!(p.last(), Some(Piece::Note(t, _)) if t.starts_with("Emotes:")), "{p:?}");
        assert!(!p.iter().any(|x| matches!(x, Piece::Line(t, _) if t.starts_with("Emotes:"))), "no note above the grid");
        host.selected = 0;
        assert!(matches!(pieces(&host, &host_state).last(), Some(Piece::Note(t, _)) if t.is_empty()));
    }

    /// A long list keeps still under the pointer: once shown, the cursor moving (the pointer
    /// taking a row) leaves its first row where it was; the wheel moves it, stopping at the
    /// ends; a key's move brings the cursor into sight with the least move.
    #[test]
    fn hover_never_scrolls_a_list_the_wheel_does_and_keys_keep_the_cursor_in_sight() {
        let mut screen = opened(Mode::Options);
        screen.installed = (0..crate::emotes::CATALOG.len()).collect();
        screen.loadout = crate::emotes::EmoteSlots::default().slots;
        let state = LobbyState::default();
        run_take(&mut screen, &state, &[Act::Emotes, Act::Slot(0)]);
        let l = list_now(&screen, &state).expect("the Emotes list");
        assert!(l.total > EMOTE_ROWS, "a list longer than the window");
        // Pinned (as `input` does each frame), then the pointer takes every row in turn.
        let pinned = shown_first(&screen, &l);
        screen.list_first = Some((l.kind, pinned));
        let shown = |s: &LobbyScreen| pieces(s, &state).into_iter().filter(|p| matches!(p, Piece::Row(..))).collect::<Vec<_>>();
        let rows = shown(&screen);
        for i in 0..acts(&screen, &state).len() {
            screen.selected = i;
            let now = list_now(&screen, &state).unwrap();
            assert_eq!(shown_first(&screen, &now), pinned, "row {i} taken by the pointer");
            let still: Vec<String> = shown(&screen).iter().map(|p| format!("{p:?}")).collect();
            assert_eq!(still, rows.iter().map(|p| format!("{p:?}")).collect::<Vec<_>>());
        }
        // The wheel scrolls (and stops at the ends) without the cursor.
        screen.selected = 0;
        let down = list_wheel(pinned, l.total, l.shown, 3);
        assert_eq!(down, (pinned + 3).min(l.total - l.shown));
        screen.list_first = Some((l.kind, down));
        assert_eq!(screen.selected, 0);
        assert_eq!(list_wheel(0, l.total, l.shown, -5), 0);
        assert_eq!(list_wheel(l.total, l.total, l.shown, 5), l.total - l.shown);
        // Keys: a row in sight leaves the list still; one out of sight is brought just in.
        assert_eq!(list_follow(5, Some(8), 40, 10), 5);
        assert_eq!(list_follow(5, Some(15), 40, 10), 6);
        assert_eq!(list_follow(5, Some(2), 40, 10), 2);
        assert_eq!(list_follow(5, None, 40, 10), 5, "a button outside the list leaves it");
        // The Questlines and Browse lists keep the same rule.
        let gs = guest_state();
        let mut lines = opened(Mode::Options);
        lines.sync = QuestSyncView { guest: true, on: Some(true), ..default() };
        run_take(&mut lines, &gs, &[Act::Pane(LobbyTab::Progression), Act::Questlines]);
        let l = list_now(&lines, &gs).expect("the Questlines list");
        assert_eq!(l.kind, ListKind::Lines);
        lines.list_first = Some((l.kind, 1));
        for i in 0..acts(&lines, &gs).len() {
            lines.selected = i;
            assert_eq!(shown_first(&lines, &list_now(&lines, &gs).unwrap()), 1.min(l.total.saturating_sub(l.shown)));
        }
        let mut browse = opened(Mode::Join);
        browse.tab = Tab::Browse;
        let all: Vec<PublicLobby> = (0..20).map(|i| lobby_row(&format!("C{i:02}"), &format!("Lobby {i}"), 1, Some(30))).collect();
        let bs = LobbyState { browse: Browse::Ready(all), ..default() };
        let l = list_now(&browse, &bs).expect("the Browse list");
        assert_eq!((l.kind, l.total), (ListKind::Browse, 20));
        browse.list_first = Some((l.kind, 4));
        for i in 0..join_acts(&browse, &bs).len() {
            browse.selected = i;
            assert_eq!(shown_first(&browse, &list_now(&browse, &bs).unwrap()), 4);
        }
    }

    /// The Custom lock's numbers: a guest reads the host's `difficulty-lock-custom`, the
    /// Gameplay tab shows them under the note by the Settings page's names, and no other lock
    /// shows any.
    #[test]
    fn the_custom_lock_shows_the_hosts_numbers() {
        use crate::lobby_settings::{LobbySettings, CUSTOM_KEY};
        let mut l = LobbySettings::default();
        l.set_session(true);
        l.set_host(Some(vec![("difficulty-lock".into(), "Custom".into()), (CUSTOM_KEY.into(), "1.5,0.75,1".into())]));
        let c = lock_custom(&l).expect("the host's Custom numbers");
        let text = custom_text(c);
        assert_eq!(text, "Custom difficulty, from the host's Settings (Gameplay): Player damage 150%, NPC damage 75%, Kill XP 100%.");
        l.set_host(Some(vec![("difficulty-lock".into(), "Hard".into())]));
        assert_eq!(lock_custom(&l), None, "a level lock: no numbers");
        l.set_host(Some(vec![("difficulty-lock".into(), "Custom".into()), (CUSTOM_KEY.into(), "fast".into())]));
        assert_eq!(lock_custom(&l), None, "numbers that do not read: none shown");
        let gs = guest_state();
        let mut guest = opened(Mode::Options);
        guest.custom = Some(c);
        let p = pieces(&guest, &gs);
        assert!(matches!(p.last(), Some(Piece::Line(t, Shade::Dim)) if *t == text), "{p:?}");
        assert!(matches!(p[p.len() - 2], Piece::Note(..)), "under the note slot");
        guest.lobby_tab = LobbyTab::Social;
        assert!(!pieces(&guest, &gs).iter().any(|x| matches!(x, Piece::Line(t, _) if *t == text)), "Gameplay only");
    }
}
