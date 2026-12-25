//! The co-op lobby menu's settings: their own store, kept in a file of their own, shown on
//! the three tabs of the Lobby menu (Gameplay, Progression, Social; `crate::lobby`, the
//! pause menu's Lobby entry).
//!
//! **Who sets what.** Gameplay and Progression are the host's: a guest sees the host's values,
//! read-only ("Set by the host."). A guest changes exactly two things: its own progression
//! switch (`quest-sync`, on the Progression tab: whether the host's quest progress also counts
//! in its own save) and its emotes (the Social tab's button, `crate::emotes`, kept in the
//! player's own home). Extra co-op games, the games options, are the host's and sit on the
//! Social tab, where future settings go. Each setting is only a row of the table below, in the
//! tab (section) it belongs to; party mode is a host row of Social of its own, and
//! requires nothing.
//!
//! **Kept past a lobby.** The options a host chooses for a session (friendly fire, extra
//! co-op games, who may kill NPCs in conversation, asking before players join) and a player's
//! own progression answer are not part of a lobby that closes: they stay as they are, so the
//! next run with the same friends starts from them. [`LobbySettings`] is the one store. It is
//! read once at the start ([`load`], `PostStartup`) from `coop-lobby.ini` beside
//! `NVForever.ini` (the same INI form, `[Lobby]`, one `key=1` or `key=0` line each, a choice by
//! its name) and written at once at every change ([`set_text`]). A game that is a guest keeps
//! its own player's rows the same way: the file is each player's own, in their own home. A run
//! with no settings file (a unattended test run) reads and writes none. A line that is not
//! valid for its row is skipped with a warning and the row keeps its default; a missing or
//! unreadable file means every row's default.
//!
//! **Moved rows.** `kill-in-conversation`, `extra-coop-games` and `coop-ask` used to be rows
//! of the Settings page and `[Settings]` lines of `NVForever.ini`. When the lobby file has no
//! line for a row, the row's old `[Settings]` line is read as its starting value, once (the
//! first write of the lobby file then holds it); after that the lobby file owns it and
//! `NVForever.ini` is neither read nor written for these rows (they are not Settings rows).
//!
//! **A session.** The host's own values count: a guest's game shows the host's values,
//! read-only ([`LobbySettings::set_host`], set by nvforever's replication from the host's
//! `Effect::Lobby`, which carries every host row by key so a new row needs no wire change), and
//! reads them through [`LobbySettings::on`]. Single player never reads the host's values, and
//! is unchanged: the consumers of a row ([`apply_to_consumers`]) have their own default.
//!
//! # Adding a row
//!
//! One entry in the [`lobby_rows!`] table below, in the section it belongs to:
//!
//! ```text
//! switch "my-row" {
//!     label: "Shared loot",
//!     note: "On: ...",
//!     default: false,
//!     requires: []
//! },
//! ```
//!
//! - `key` is the file's key (also the test aid's).
//! - `requires` lists `(row key, reason)` pairs: while one of those rows is off the row is
//!   greyed with the reason and counts as off ([`LobbySettings::on`]), its own saved value kept
//!   for when it is on again. `requires: []` for none. Reasons and labels are English text
//!   given to `tr`, so add them to every file of `lang/`.
//! - A **choice** (a list of names, like a difficulty lock whose first name is "Off") is `choice "key" { label, note,
//!   names: ["A", "B"], default: "A", requires: [] }`; read it with
//!   [`LobbySettings::choice`]. A new row then needs only its consumer: read
//!   `LobbySettings::on("key")` (a system: `Res<LobbySettings>`; the world: [`is_on`]).
//! - A **number** (`number "key" { label, note, min, max, default, steps: [..], requires: [] }`)
//!   is a whole number kept within `min..=max` (a value outside is clamped, never refused; the
//!   file takes any value in range, `10,000` too); a press steps through `steps`. Read it with
//!   [`LobbySettings::number`] (the host's while a guest).
//! - `own_switch` is a player's own row (a guest edits it, and the host does not send it).
//!   Only the progression switch is one: a guest's other rows are the host's.
//! - Nothing else: the file, the tab, the guests' copy and the migration follow the table.
//!
//! Notes keep to the settings notes' budget ([`crate::settings::NOTE_BUDGET`]); a test checks
//! it and that the table's keys are unique and its requirements name rows of the table.

use crate::settings::SettingsFile;
use bevy::prelude::*;
use fnv_install::{guard_write, ini_get, ini_set};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The file beside `NVForever.ini`, and its INI section.
pub const FILE_NAME: &str = "coop-lobby.ini";
pub const SECTION: &str = "Lobby";
/// A row's old place, for the migration.
const LEGACY_SECTION: &str = crate::settings::SECTION;
/// What a guest's rows say while the host's values are shown.
pub const HOST_SETS: &str = "Set by the host.";
/// What a game's own (personal) rows say while this game hosts a lobby: only a guest uses them.
pub const GUEST_ONLY: &str = "Only a guest's game uses this.";

const USERNAME_LOCKED: &str = "Username can be changed between sessions.";

/// What a row holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Switch { default: bool },
    Choice { names: &'static [&'static str], default: &'static str },
    /// Typed text of at most `max` bytes (the co-op username); empty by default.
    Text { max: usize },
    /// A whole number within `min..=max` (a value outside it is clamped, never refused); a
    /// press steps through `steps`, any value in range can be written in the file.
    Number { min: u32, max: u32, default: u32, steps: &'static [u32] },
}

/// A row of the table ([`lobby_rows!`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSpec {
    pub key: &'static str,
    pub section: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    /// Rows that must be on for this one, each with the words said while it is not.
    pub requires: &'static [(&'static str, &'static str)],
    pub kind: Kind,
    /// Each player's own, not the host's: a guest edits it and the host does not send it
    /// (the quest sharing answer).
    pub personal: bool,
}

impl RowSpec {
    /// The row's default, as kept.
    pub fn default_text(&self) -> String {
        match self.kind {
            Kind::Switch { default } => switch_text(default).to_string(),
            Kind::Choice { default, .. } => default.to_string(),
            Kind::Text { .. } => String::new(),
            Kind::Number { default, .. } => default.to_string(),
        }
    }

    /// `text` as the row keeps it: a switch's 1 or 0 (also true/false, on/off, yes/no), a
    /// choice's name (any case); `None`: not one of its.
    pub fn normalize(&self, text: &str) -> Option<String> {
        match self.kind {
            Kind::Switch { .. } => crate::settings::parse_switch(text).map(|on| switch_text(on).to_string()),
            Kind::Choice { names, .. } => names.iter().find(|n| n.eq_ignore_ascii_case(text.trim())).map(|n| n.to_string()),
            Kind::Text { max } => Some(fit_text(text, max)),
            Kind::Number { min, max, .. } => parse_number(text).map(|n| n.clamp(min, max).to_string()),
        }
    }
}

/// Trim text after removing control characters and after cutting to a UTF-8 boundary.
pub fn fit_text(text: &str, max: usize) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    let mut end = clean.len().min(max);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    clean[..end].trim_end().to_string()
}

/// A whole number as a player writes it: digits, with `,` or `_` grouping or spaces allowed
/// (`10,000`); `None`: not a number. A number past `u32` reads as the largest.
fn parse_number(text: &str) -> Option<u32> {
    let digits: String = text.trim().chars().filter(|c| !matches!(c, ',' | '_' | ' ')).collect();
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse::<u32>().unwrap_or(u32::MAX))
}

fn switch_text(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        "0"
    }
}

/// The table: sections in page order, each with its rows. Builds [`ROWS`], [`SECTIONS`] and
/// [`register`] (module notes: adding a row).
macro_rules! lobby_rows {
    (@spec switch $sec:literal $key:literal $label:literal $note:literal default: $d:tt requires: $r:tt) => {
        RowSpec { key: $key, section: $sec, label: $label, note: $note, requires: &$r, kind: Kind::Switch { default: $d }, personal: false }
    };
    (@spec own_switch $sec:literal $key:literal $label:literal $note:literal default: $d:tt requires: $r:tt) => {
        RowSpec { key: $key, section: $sec, label: $label, note: $note, requires: &$r, kind: Kind::Switch { default: $d }, personal: true }
    };
    (@spec own_text $sec:literal $key:literal $label:literal $note:literal max: $m:tt requires: $r:tt) => {
        RowSpec { key: $key, section: $sec, label: $label, note: $note, requires: &$r, kind: Kind::Text { max: $m }, personal: true }
    };
    (@spec number $sec:literal $key:literal $label:literal $note:literal min: $mi:tt max: $ma:tt default: $d:tt steps: $st:tt requires: $r:tt) => {
        RowSpec { key: $key, section: $sec, label: $label, note: $note, requires: &$r, kind: Kind::Number { min: $mi, max: $ma, default: $d, steps: &$st }, personal: false }
    };
    (@spec choice $sec:literal $key:literal $label:literal $note:literal names: $n:tt default: $d:tt requires: $r:tt) => {
        RowSpec { key: $key, section: $sec, label: $label, note: $note, requires: &$r, kind: Kind::Choice { names: &$n, default: $d }, personal: false }
    };
    ($( $sec:literal { $( $kind:ident $key:literal { label: $label:literal, note: $note:literal, $($f:ident : $v:tt),* $(,)? } ),* $(,)? } )*) => {
        /// Every row, in page order.
        pub const ROWS: &[RowSpec] = &[ $( $( lobby_rows!(@spec $kind $sec $key $label $note $($f: $v)*) ),* ),* ];
        /// The page's sections: heading and the keys under it.
        pub const SECTIONS: &[(&str, &[&str])] = &[ $( ($sec, &[ $( $key ),* ] as &[&str]) ),* ];
    };
}

lobby_rows! {
    "Gameplay" {
        switch "friendly-fire" {
            label: "Friendly fire",
            note: "On: players' hits hurt other players and their companions. Off: they do not. The host's choice counts for all.",
            default: false,
            requires: []
        },
        switch "kill-in-conversation" {
            label: "Players can kill NPCs in conversation",
            note: "On: only players can hurt and kill an NPC another player is talking to. Off: nobody can until the talk ends. The host's choice counts for all.",
            default: true,
            requires: []
        },
        choice "difficulty-lock" {
            label: "Lock difficulty",
            note: "Off: each player keeps their own difficulty. Any other level is applied to every player in the lobby, the host too, and their own Difficulty rows are greyed.",
            names: ["Off", "Very Easy", "Easy", "Normal", "Hard", "Very Hard", "Custom"],
            default: "Off",
            requires: []
        },
        choice "vats-style-lock" {
            label: "Lock V.A.T.S. style",
            note: "Off: each player keeps their own V.A.T.S. style. Any other style is what the V.A.T.S. key starts for every player in the lobby, the host too; their own rows are greyed.",
            names: ["Off", "Classic", "Mark and Fire", "Real Time"],
            default: "Off",
            requires: []
        },
        switch "coop-ask" {
            label: "Ask before players join",
            note: "On: when you host, a player joining by online code waits until you let them in from the Co-op Lobby. Players on your network join at once.",
            default: true,
            requires: []
        },
        choice "coop-voice-range" {
            label: "Voice range",
            note: "The host's rule: how far a voice carries. It fades with distance and is gone at the range.",
            names: ["Short", "Normal", "Long", "Far"],
            default: "Normal",
            requires: []
        },
        switch "shared-faction-standing" {
            label: "Shared faction standing",
            note: "On: every player has the host's reputations and faction standing, but a disguise fools a faction only for the player wearing it. Each player's own save keeps its own standing.",
            default: false,
            requires: []
        },
        switch "shared-loot" {
            label: "Shared loot",
            note: "On: items on the ground, on bodies and in containers are the same for every player: what one takes is gone for all, what one puts in is there for all. Off: each player loots their own copy.",
            default: false,
            requires: []
        },
        number "respawn-wait" {
            label: "Respawn wait",
            note: "How many seconds a downed player waits before they can respawn, from 0 to 120. 0 is no wait: they can respawn right away, and a teammate can still revive them first. The host's choice counts for all.",
            min: 0,
            max: 120,
            default: 60,
            steps: [0, 5, 10, 15, 30, 45, 60, 90, 120],
            requires: []
        }
    }
    "Progression" {
        own_switch "quest-sync" {
            label: "Share quest progress with the host",
            note: "On: joining a lobby shares the host's quest progress with your character without asking. Off: stages and objectives stay out of your save, but you still get quest rewards. Asked until you answer once.",
            default: false,
            requires: []
        }
    }
    "Social" {
        own_text "username" {
            label: "Username",
            note: "Leave blank to use Courier in join requests and the player list, and your character's name above your head.",
            // The wire's name limit (nvf_coop::net::NAME_MAX).
            max: 32,
            requires: []
        },
        switch "extra-coop-games" {
            label: "Extra co-op games",
            note: "Not used yet: no extra games are in this build, so nothing reads this. The host's choice will count for all.",
            default: false,
            requires: []
        },
        switch "party-mode" {
            label: "Party mode",
            note: "Everyone plays as equals: any player can talk to anyone and move the shared quests on.",
            default: false,
            requires: []
        },
        number "chat-limit" {
            label: "Chat message length",
            note: "The most characters one chat message can have, from 10 to 10,000. A longer message is cut. The host's choice counts for all.",
            min: 10,
            max: 10000,
            default: 256,
            steps: [10, 64, 128, 256, 512, 1000, 2500, 5000, 10000],
            requires: []
        }
    }
}

/// The settings of the lobby: this game's own values, and the host's while this game is a
/// guest in its session.
#[derive(Resource, Default, Clone, Debug, PartialEq, Eq)]
pub struct LobbySettings {
    /// Row key -> kept text, for the rows that were set (or read from a file); the others
    /// are at their default.
    own: BTreeMap<String, String>,
    /// The host's values (every row, requirements applied) while a guest.
    host: Option<BTreeMap<String, String>>,
    /// Whether this game is in a co-op session (hosting or a guest): the difficulty lock
    /// counts only then, so single player is never touched by a kept lock.
    session: bool,
}

/// What a host sends besides the table's rows: the Custom multipliers (`dealt,taken,xp`)
/// while the difficulty lock is Custom.
pub const CUSTOM_KEY: &str = "difficulty-lock-custom";

/// Requirements are followed this deep (a table that loops stops being on) [design: longer
/// than any chain in the table, so only a loop reaches it].
const DEPTH: u8 = 8;

impl LobbySettings {
    fn spec<'a>(rows: &'a [RowSpec], key: &str) -> Option<&'a RowSpec> {
        rows.iter().find(|r| r.key == key)
    }

    /// Row `key`'s kept text: the host's while a guest, else this game's own, else the
    /// default; empty for a key not in `rows`.
    fn raw_in(&self, rows: &[RowSpec], key: &str, host: bool) -> String {
        let Some(spec) = Self::spec(rows, key) else { return String::new() };
        let stored = if host && self.host.is_some() && !spec.personal { self.host.as_ref().and_then(|h| h.get(key)) } else { self.own.get(key) };
        stored.cloned().unwrap_or_else(|| spec.default_text())
    }

    /// The requirement of `key` that is not met, as its reason; `None`: all are.
    pub fn unmet_in(&self, rows: &[RowSpec], key: &str, host: bool) -> Option<&'static str> {
        self.unmet_deep(rows, key, host, DEPTH)
    }

    fn unmet_deep(&self, rows: &[RowSpec], key: &str, host: bool, depth: u8) -> Option<&'static str> {
        let spec = Self::spec(rows, key)?;
        spec.requires.iter().find(|(parent, _)| !self.on_deep(rows, parent, host, depth.saturating_sub(1))).map(|(_, why)| *why)
    }

    fn on_deep(&self, rows: &[RowSpec], key: &str, host: bool, depth: u8) -> bool {
        depth > 0 && self.raw_in(rows, key, host) == "1" && self.unmet_deep(rows, key, host, depth).is_none()
    }

    /// Whether switch `key` is on in `rows`, `host`: the host's values while a guest
    /// (otherwise this game's own); a requirement that is off makes it off.
    pub fn on_in(&self, rows: &[RowSpec], key: &str, host: bool) -> bool {
        self.on_deep(rows, key, host, DEPTH)
    }

    /// Whether switch `key` is on for this game: the host's word while a guest, else its own
    /// row; off when a row it requires is off. A key that is not a row is off.
    pub fn on(&self, key: &str) -> bool {
        self.on_in(ROWS, key, true)
    }

    /// This game's own value of `key`, as a host's game sends it and uses it; the host's
    /// word is not looked at.
    pub fn own_on(&self, key: &str) -> bool {
        self.on_in(ROWS, key, false)
    }

    /// The name chosen on choice row `key` (the host's while a guest).
    pub fn choice(&self, key: &str) -> String {
        self.raw_in(ROWS, key, true)
    }

    /// The value of number row `key` (the host's while a guest), within its range; the row's
    /// default for a key that is not a number row.
    pub fn number(&self, key: &str) -> u32 {
        let Some(spec) = Self::spec(ROWS, key) else { return 0 };
        let Kind::Number { min, max, default, .. } = spec.kind else { return 0 };
        self.raw_in(ROWS, key, true).parse::<u32>().unwrap_or(default).clamp(min, max)
    }

    /// Why row `key` cannot be changed now, in `rows`: a guest's rows are the host's, then
    /// the first requirement that is off.
    pub fn status_in(&self, rows: &[RowSpec], key: &str) -> Option<&'static str> {
        if self.host.is_some() && !Self::spec(rows, key).is_some_and(|r| r.personal) {
            return Some(HOST_SETS);
        }
        self.unmet_in(rows, key, false)
    }

    /// Whether row `key` was set (by the player, or read from a file): the quest sharing
    /// question stays asked until it has been.
    pub fn is_set(&self, key: &str) -> bool {
        self.own.contains_key(key)
    }

    /// The host's values reached this guest, or the session ended (`None`).
    pub fn set_host(&mut self, host: Option<Vec<(String, String)>>) {
        self.host = host.map(|v| v.into_iter().filter(|(k, _)| Self::spec(ROWS, k).is_some() || k == CUSTOM_KEY).collect());
    }

    pub fn host(&self) -> Option<&BTreeMap<String, String>> {
        self.host.as_ref()
    }

    /// Every row's value as this game, hosting, counts it (requirements applied), to send the
    /// guests: (key, text).
    pub fn host_rows(&self) -> Vec<(String, String)> {
        self.host_rows_in(ROWS)
    }

    /// [`Self::host_rows`] for the rows `rows`.
    pub fn host_rows_in(&self, rows: &[RowSpec]) -> Vec<(String, String)> {
        rows.iter()
            .filter(|r| !r.personal)
            .map(|r| {
                let text = match r.kind {
                    Kind::Switch { .. } => switch_text(self.on_in(rows, r.key, false)).to_string(),
                    Kind::Choice { .. } | Kind::Text { .. } | Kind::Number { .. } => self.raw_in(rows, r.key, false),
                };
                (r.key.to_string(), text)
            })
            .chain(self.own_choice("difficulty-lock").eq("Custom").then(|| {
                let c = crate::difficulty::custom();
                (CUSTOM_KEY.to_string(), format!("{},{},{}", c.dealt, c.taken, c.kill_xp))
            }))
            .collect()
    }

    /// This game's own value of choice `key` (the host's word is not looked at).
    pub fn own_choice(&self, key: &str) -> String {
        self.raw_in(ROWS, key, false)
    }

    pub fn session(&self) -> bool {
        self.session
    }

    /// Say whether this game is in a co-op session (hosting or a guest).
    pub fn set_session(&mut self, session: bool) {
        self.session = session;
    }

    /// A guest has a session but is still waiting for the host's V.A.T.S. style row.
    pub(crate) fn waiting_for_vats_style_lock(&self) -> bool {
        self.session && self.host.as_ref().is_some_and(|rows| !rows.contains_key("vats-style-lock"))
    }

    /// The host's V.A.T.S. style lock (`vats-style-lock`) in a co-op session: the style the
    /// V.A.T.S. key starts for every player, the host too; `None` while it is Off or out of
    /// a session (`crate::vats_classic::in_use`) [design: the fork owner 2026-12-11, "the
    /// host can also lock it: a lobby setting that forces one mode for every player"].
    pub fn vats_style_lock(&self) -> Option<crate::vats_classic::VatsStyle> {
        if !self.session {
            return None;
        }
        let name = self.choice("vats-style-lock");
        crate::vats_classic::VatsStyle::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The difficulty every player plays at while the lock is on, and the Custom
    /// multipliers it comes with: the host's word while a guest, this game's own while hosting;
    /// `None` when the lock is Off, the game is not in a session, or the host's word names no
    /// level (a guest checks what it hears: unknown names and bad numbers are not a lock).
    pub fn difficulty_lock(&self) -> Option<(fnv_game::difficulty::Difficulty, fnv_game::difficulty::CustomDifficulty)> {
        use fnv_game::difficulty::{CustomDifficulty, CHOICES};
        if !self.session {
            return None;
        }
        let name = self.choice("difficulty-lock");
        let level = *CHOICES.iter().find(|d| d.name() == name)?;
        let custom = match &self.host {
            Some(h) if level == fnv_game::difficulty::Difficulty::Custom => {
                let parts: Vec<f64> = h.get(CUSTOM_KEY)?.split(',').map(|p| p.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
                let [dealt, taken, kill_xp] = parts[..] else { return None };
                if ![dealt, taken, kill_xp].iter().all(|v| v.is_finite()) {
                    return None;
                }
                CustomDifficulty { dealt, taken, kill_xp }.clamped()
            }
            _ => crate::difficulty::custom(),
        };
        Some((level, custom))
    }

    /// Set row `key` to `text` (as [`RowSpec::normalize`] reads it); false: not a row, or not a
    /// value of it.
    pub fn set_own(&mut self, key: &str, text: &str) -> bool {
        let Some(v) = Self::spec(ROWS, key).and_then(|s| s.normalize(text)) else { return false };
        self.own.insert(key.to_string(), v);
        true
    }

    /// The values read from `text` (the lobby file, or empty) in `rows`; a row without a line
    /// there takes its old `[Settings]` line of `legacy` (the settings INI's text, or empty),
    /// else its default. The second value says what was wrong: lines that are not valid.
    pub fn parse_in(rows: &[RowSpec], text: &str, legacy: &str) -> (LobbySettings, Vec<String>) {
        let mut out = LobbySettings::default();
        let mut bad = Vec::new();
        for r in rows {
            match ini_get(text, SECTION, r.key) {
                Some(v) => match r.normalize(&v) {
                    Some(v) => {
                        out.own.insert(r.key.to_string(), v);
                    }
                    None => bad.push(format!("{}={}", r.key, v.trim())),
                },
                None => {
                    if let Some(v) = ini_get(legacy, LEGACY_SECTION, r.key).and_then(|v| r.normalize(&v)) {
                        out.own.insert(r.key.to_string(), v);
                    }
                }
            }
        }
        (out, bad)
    }

    /// The rows of `rows` that take their value from an old `[Settings]` line of `legacy`
    /// because `text` (the lobby file) has no line for them, as `key=value`.
    pub fn moved_in(rows: &[RowSpec], text: &str, legacy: &str) -> Vec<String> {
        rows.iter()
            .filter(|r| ini_get(text, SECTION, r.key).is_none())
            .filter_map(|r| ini_get(legacy, LEGACY_SECTION, r.key).and_then(|v| r.normalize(&v)).map(|v| format!("{}={v}", r.key)))
            .collect()
    }

    /// `base` (the file's text, or empty) with the value of every row that was set in
    /// `[Lobby]`, its other lines kept. A row never set has no line, so it follows its default
    /// (and, for the rows that moved, the old settings line) until it is.
    pub fn render_in(&self, rows: &[RowSpec], base: &str) -> String {
        rows.iter().filter(|r| self.own.contains_key(r.key)).fold(base.to_string(), |t, r| ini_set(&t, SECTION, r.key, &self.raw_in(rows, r.key, false)))
    }
}

/// The file the lobby settings are kept in; `None`: none (a run without a settings file).
#[derive(Resource, Clone, Debug, Default)]
pub struct LobbySettingsFile(pub Option<PathBuf>);

/// The file beside the settings INI at `settings_ini`.
pub fn file_for(settings_ini: &std::path::Path) -> PathBuf {
    settings_ini.with_file_name(FILE_NAME)
}

fn read(path: &std::path::Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            warn!("lobby settings: {} not read: {e}", path.display());
            String::new()
        }
    }
}

/// Read the lobby settings once at the start (module notes), after the settings INI's rows.
pub fn load(world: &mut World) {
    let ini = world.get_resource::<SettingsFile>().and_then(|f| f.0.clone());
    let path = ini.as_deref().map(file_for);
    world.insert_resource(LobbySettingsFile(path.clone()));
    let mut settings = LobbySettings::default();
    if let (Some(ini), Some(path)) = (&ini, &path) {
        let (file, old) = (read(path), read(ini));
        let (s, bad) = LobbySettings::parse_in(ROWS, &file, &old);
        let moved = LobbySettings::moved_in(ROWS, &file, &old);
        if !moved.is_empty() {
            info!("lobby settings: {} row(s) moved from the old [{LEGACY_SECTION}] lines of {}: {}", moved.len(), ini.display(), moved.join(", "));
        }
        for b in &bad {
            warn!("lobby settings: [{SECTION}] {b} in {} is not a value of its row; left at its default", path.display());
        }
        info!("lobby settings: {} row(s) of {} read from {}", s.own.len(), ROWS.len(), path.display());
        settings = s;
    }
    // The test aids of the two-window checks (not kept until something is changed).
    if std::env::var("NVF_COOP_KILL_IN_TALK").is_ok_and(|v| v == "0") {
        settings.own.insert("kill-in-conversation".into(), "0".into());
    }
    if std::env::var("NVF_COOP_FRIENDLY_FIRE").is_ok_and(|v| v == "1") {
        settings.own.insert("friendly-fire".into(), "1".into());
    }
    if std::env::var("NVF_COOP_SHARED_STANDING").is_ok_and(|v| v == "1") {
        settings.own.insert("shared-faction-standing".into(), "1".into());
    }
    if let Some(name) = std::env::var("NVF_COOP_DIFFICULTY_LOCK").ok().and_then(|v| ROWS.iter().find(|r| r.key == "difficulty-lock").and_then(|r| r.normalize(&v))) {
        settings.own.insert("difficulty-lock".into(), name);
    }
    world.insert_resource(settings);
}

/// Write the lobby settings, keeping the file's other lines.
fn save(world: &World) {
    let Some(path) = world.get_resource::<LobbySettingsFile>().and_then(|f| f.0.clone()) else { return };
    let Some(settings) = world.get_resource::<LobbySettings>() else { return };
    let written = guard_write(&path, None).map_err(|e| e.to_string()).and_then(|()| {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, settings.render_in(ROWS, &read(&path))).map_err(|e| format!("{}: {e}", path.display()))
    });
    match written {
        Ok(()) => {
            // Read the file back as the next start reads it: it must hold what was written.
            let (back, _) = LobbySettings::parse_in(ROWS, &read(&path), "");
            if back.own == settings.own {
                info!("lobby settings: {} row(s) written to {} and read back", settings.own.len(), path.display());
            } else {
                warn!("lobby settings: {} read back differs from what was written", path.display());
            }
        }
        Err(e) => warn!("lobby settings: not saved: {e}"),
    }
}

/// Row `key`'s own text, or the default: what a choice row's list shows.
pub fn text_of(world: &World, key: &str) -> String {
    world.get_resource::<LobbySettings>().map_or_else(|| LobbySettings::spec(ROWS, key).map(RowSpec::default_text).unwrap_or_default(), |s| s.choice(key))
}

/// Whether switch `key` is on now (the host's word while a guest). Off without the plugin.
pub fn is_on(world: &World, key: &str) -> bool {
    world.get_resource::<LobbySettings>().map_or_else(|| matches!(LobbySettings::spec(ROWS, key).map(|r| r.kind), Some(Kind::Switch { default: true })), |s| s.on(key))
}

/// Why row `key` cannot be changed now in `settings`: a guest's host rows are the host's, a
/// player's own row is greyed for the host of an open lobby (`hosting`: it does nothing there),
/// then the first requirement that is off.
pub fn status_of(settings: &LobbySettings, hosting: bool, key: &str) -> Option<&'static str> {
    if key == "username" && (hosting || settings.session() || settings.host.is_some()) {
        return Some(USERNAME_LOCKED);
    }
    // The quest sharing answer is a guest's: it does nothing for the host of an open lobby.
    if hosting && LobbySettings::spec(ROWS, key).is_some_and(|r| r.personal && !matches!(r.kind, Kind::Text { .. })) {
        return Some(GUEST_ONLY);
    }
    settings.status_in(ROWS, key)
}

/// A row as a menu shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    /// Its place in [`ROWS`].
    pub row: usize,
    /// The value kept: a switch's `1` or `0` as it counts now (the host's for a guest), a
    /// choice's name.
    pub text: String,
    /// Why it cannot be changed now (greyed), if it cannot.
    pub locked: Option<&'static str>,
}

/// Every row as the Lobby menu shows it now, in table order.
pub fn views(settings: &LobbySettings, hosting: bool) -> Vec<RowView> {
    ROWS.iter()
        .enumerate()
        .map(|(row, r)| {
            let text = match r.kind {
                Kind::Switch { .. } => switch_text(settings.on(r.key)).to_string(),
                Kind::Choice { .. } | Kind::Text { .. } | Kind::Number { .. } => settings.choice(r.key),
            };
            RowView { row, text, locked: status_of(settings, hosting, r.key) }
        })
        .collect()
}

/// The text row `row` would be set to by a press: a switch turned over, a choice's next name.
pub fn pressed(view: &RowView) -> Option<String> {
    let r = ROWS.get(view.row)?;
    Some(match r.kind {
        Kind::Switch { .. } => switch_text(view.text != "1").to_string(),
        Kind::Choice { names, .. } => {
            let at = names.iter().position(|n| n.eq_ignore_ascii_case(&view.text)).map_or(0, |i| i + 1);
            names[at % names.len()].to_string()
        }
        // Typed into, not pressed.
        Kind::Text { .. } => return None,
        Kind::Number { default, steps, .. } => {
            let now = view.text.parse::<u32>().unwrap_or(default);
            steps.iter().copied().find(|&s| s > now).or_else(|| steps.first().copied()).unwrap_or(default).to_string()
        }
    })
}

/// Set row `key` to `text` and keep it at once; false: refused (not a value of the row, or
/// this game is a guest, whose rows are the host's, or Username is locked in a session).
pub fn set_text(world: &mut World, key: &str, text: &str) -> bool {
    let Some(mut settings) = world.get_resource_mut::<LobbySettings>() else { return false };
    if key == "username" && status_of(&settings, false, key).is_some() {
        return false;
    }
    if settings.host.is_some() && !LobbySettings::spec(ROWS, key).is_some_and(|r| r.personal) {
        info!("lobby settings: {key} is the host's to set");
        return false;
    }
    let before = settings.own.get(key).cloned();
    if !settings.set_own(key, text) {
        warn!("lobby settings: {text:?} is not a value of {key}");
        return false;
    }
    if before.as_ref() != settings.own.get(key) {
        info!("lobby settings: {key} {}", settings.own[key]);
    }
    save(world);
    true
}

/// Hand this game's own values to what reads them in play: the extra games' row and the
/// kill rule's (nvforever's co-op reads friendly fire and join approval the same way).
pub fn apply_to_consumers(settings: Option<Res<LobbySettings>>, extra: Option<ResMut<crate::extra_games::ExtraGames>>, talk: Option<ResMut<crate::coop_talk::TalkGuard>>) {
    let Some(settings) = settings.filter(|s| s.is_changed()) else { return };
    if let Some(mut extra) = extra {
        let on = settings.own_on("extra-coop-games");
        if extra.own() != on {
            info!("co-op: extra games {}", if on { "on" } else { "off" });
            extra.set_own(on);
        }
    }
    if let Some(mut talk) = talk {
        let on = settings.own_on("kill-in-conversation");
        if talk.players_may_kill != on {
            info!("co-op talk: players can{} kill NPCs in conversation", if on { "" } else { "not" });
            talk.players_may_kill = on;
        }
    }
}

pub struct LobbySettingsPlugin;

impl Plugin for LobbySettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LobbySettings>().init_resource::<LobbySettingsFile>();
        app.add_systems(PostStartup, load.after(crate::settings::apply_stored));
        app.add_systems(Update, apply_to_consumers);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    const A: RowSpec = RowSpec { key: "a", section: "S", label: "A", note: "n", requires: &[], kind: Kind::Switch { default: false }, personal: false };
    const B: RowSpec = RowSpec { key: "b", section: "S", label: "B", note: "n", requires: &[("a", "Needs A.")], kind: Kind::Switch { default: true }, personal: false };
    const C: RowSpec = RowSpec { key: "c", section: "S", label: "C", note: "n", requires: &[("b", "Needs B.")], kind: Kind::Switch { default: true }, personal: false };

    fn set(rows: &[RowSpec], s: &mut LobbySettings, key: &str, text: &str) {
        let v = LobbySettings::spec(rows, key).and_then(|r| r.normalize(text)).unwrap();
        s.own.insert(key.into(), v);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nvf-lobby-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app_with_file(ini: Option<PathBuf>) -> App {
        let mut app = App::new();
        app.insert_resource(SettingsFile(ini));
        app.add_plugins(LobbySettingsPlugin);
        app.world_mut().run_system_once(load).unwrap();
        app
    }

    #[test]
    fn the_table_is_sound() {
        let mut keys: Vec<&str> = ROWS.iter().map(|r| r.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ROWS.len(), "keys are unique");
        for r in ROWS {
            assert!(crate::settings::note_over_budget(r.note).is_none(), "{}: note within budget", r.key);
            for (p, why) in r.requires {
                assert!(ROWS.iter().any(|o| o.key == *p), "{}: requires {p}, which is not a row", r.key);
                assert!(!why.is_empty());
            }
            if let Kind::Choice { names, default } = r.kind {
                assert!(names.contains(&default), "{}: the default is one of its names", r.key);
            }
            if let Kind::Text { max } = r.kind {
                assert!(r.personal && max > 0, "{}: a text row is each player's own", r.key);
            }
            if let Kind::Number { min, max, default, steps } = r.kind {
                assert!(min <= default && default <= max, "{}: the default is in range", r.key);
                assert!(steps.windows(2).all(|w| w[0] < w[1]), "{}: steps ascend", r.key);
                assert!(steps.iter().all(|s| (min..=max).contains(s)) && steps.contains(&default), "{}: steps are in range and include the default", r.key);
            }
        }
        let listed: usize = SECTIONS.iter().map(|(_, k)| k.len()).sum();
        assert_eq!(listed, ROWS.len(), "every row is in a section");
    }

    #[test]
    fn defaults_are_the_games_own_choices() {
        let s = LobbySettings::default();
        assert!(!s.on("friendly-fire"));
        assert!(s.on("kill-in-conversation"));
        assert!(!s.on("extra-coop-games"));
        assert!(s.on("coop-ask"));
        // Owner's choice: each player keeps their own standing unless the host turns this on.
        assert!(!s.on("shared-faction-standing"));
        assert!(!s.on("not-a-row"));
        assert!(!s.is_set("friendly-fire"));
    }

    #[test]
    fn a_row_needing_another_is_off_and_greyed_while_it_is_off() {
        let rows = [A, B, C];
        let mut s = LobbySettings::default();
        // A off: B (default on) is forced off, so is C that needs B; both say why.
        assert!(!s.on_in(&rows, "b", false));
        assert_eq!(s.status_in(&rows, "b"), Some("Needs A."));
        assert!(!s.on_in(&rows, "c", false));
        assert_eq!(s.status_in(&rows, "c"), Some("Needs B."));
        assert_eq!(s.status_in(&rows, "a"), None);
        // A on: the saved values show again.
        set(&rows, &mut s, "a", "1");
        assert!(s.on_in(&rows, "b", false) && s.on_in(&rows, "c", false));
        assert_eq!(s.status_in(&rows, "c"), None);
        // B saved off while A is off stays saved off when A comes back.
        set(&rows, &mut s, "b", "0");
        set(&rows, &mut s, "a", "0");
        set(&rows, &mut s, "a", "1");
        assert!(!s.on_in(&rows, "b", false));
        assert!(!s.on_in(&rows, "c", false));
        // A table that loops is off, not endless.
        let loops = [RowSpec { requires: &[("y", "Needs Y.")], key: "x", ..A }, RowSpec { requires: &[("x", "Needs X.")], key: "y", ..A }];
        let mut l = LobbySettings::default();
        set(&loops, &mut l, "x", "1");
        set(&loops, &mut l, "y", "1");
        assert!(!l.on_in(&loops, "x", false));
    }

    #[test]
    fn a_guest_sees_the_hosts_values_read_only() {
        let mut s = LobbySettings::default();
        assert!(s.set_own("friendly-fire", "0"));
        s.set_host(Some(vec![("friendly-fire".into(), "1".into()), ("kill-in-conversation".into(), "0".into()), ("unknown".into(), "1".into())]));
        assert!(s.on("friendly-fire"), "the host's word");
        assert!(!s.on("kill-in-conversation"));
        assert!(!s.own_on("friendly-fire"), "its own row is still its own");
        assert!(s.on("coop-ask"), "a row the host did not name: the default");
        assert_eq!(s.status_in(ROWS, "friendly-fire"), Some(HOST_SETS));
        assert!(s.host().is_some_and(|h| !h.contains_key("unknown")));
        s.set_host(None);
        assert!(!s.on("friendly-fire"), "the session ended: its own again");
        assert_eq!(s.status_in(ROWS, "friendly-fire"), None);
    }

    #[test]
    fn the_hosts_rows_go_with_the_requirements_applied() {
        let mut s = LobbySettings::default();
        s.set_own("friendly-fire", "1");
        let rows = s.host_rows();
        assert_eq!(rows.len(), ROWS.iter().filter(|r| !r.personal).count());
        assert!(rows.contains(&("friendly-fire".to_string(), "1".to_string())));
        assert!(rows.contains(&("coop-ask".to_string(), "1".to_string())));
    }

    #[test]
    fn values_survive_a_save_and_a_load() {
        let mut s = LobbySettings::default();
        s.set_own("friendly-fire", "1");
        s.set_own("kill-in-conversation", "off");
        s.set_own("extra-coop-games", "true");
        let text = s.render_in(ROWS, "[Other]\nkeep=me\n");
        assert!(text.contains("[Other]\nkeep=me"), "the file's other lines are kept");
        assert!(text.contains("[Lobby]") && text.contains("friendly-fire=1") && text.contains("kill-in-conversation=0"));
        assert!(!text.contains("quest-sync"), "a row never set has no line: it stays asked");
        let (back, bad) = LobbySettings::parse_in(ROWS, &text, "");
        assert!(bad.is_empty());
        for r in ROWS {
            assert_eq!(back.raw_in(ROWS, r.key, false), s.raw_in(ROWS, r.key, false), "{}", r.key);
        }
        assert!(back.on("friendly-fire") && !back.on("kill-in-conversation") && back.on("extra-coop-games"));
    }

    #[test]
    fn the_old_settings_lines_are_the_starting_values_once() {
        let legacy = "[Settings]\nkill-in-conversation=0\nextra-coop-games=1\ncoop-ask=0\nunrelated=1\n";
        let (s, bad) = LobbySettings::parse_in(ROWS, "", legacy);
        assert!(bad.is_empty());
        assert!(!s.on("kill-in-conversation") && s.on("extra-coop-games") && !s.on("coop-ask"));
        assert!(!s.on("friendly-fire"), "a row with no old line: its default");
        // The lobby file has the say once it holds a line: the old one no longer counts.
        let file = "[Lobby]\nkill-in-conversation=1\n";
        let (s, _) = LobbySettings::parse_in(ROWS, file, legacy);
        assert!(s.on("kill-in-conversation"), "the lobby file wins");
        assert!(s.on("extra-coop-games"), "the others still start from the old lines");
    }

    #[test]
    fn a_missing_or_corrupt_file_means_the_defaults() {
        let (s, bad) = LobbySettings::parse_in(ROWS, "", "");
        assert!(bad.is_empty());
        assert_eq!(s, LobbySettings::default());
        let (s, bad) = LobbySettings::parse_in(ROWS, "[Lobby]\nfriendly-fire=maybe\nkill-in-conversation=\ngarbage line\n=\n[Lobby\ncoop-ask=0\n", "");
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(!s.on("friendly-fire"), "an invalid value leaves the default");
        assert!(s.on("kill-in-conversation"));
        let (s, _) = LobbySettings::parse_in(ROWS, "\u{0}\u{1}binary \u{fffd}", "");
        assert_eq!(s, LobbySettings::default());
    }

    #[test]
    fn a_choice_is_kept_by_its_name() {
        const D: RowSpec = RowSpec { key: "level", section: "S", label: "Level", note: "n", requires: &[], kind: Kind::Choice { names: &["Off", "Easy", "Normal", "Hard"], default: "Off" }, personal: false };
        assert_eq!(D.normalize(" hard "), Some("Hard".to_string()));
        assert_eq!(D.normalize("Insane"), None);
        let rows = [D];
        let (s, bad) = LobbySettings::parse_in(&rows, "[Lobby]\nlevel=Easy\n", "");
        assert!(bad.is_empty());
        assert_eq!(s.raw_in(&rows, "level", false), "Easy");
        assert_eq!(LobbySettings::default().raw_in(&rows, "level", false), "Off", "a choice row can start at Off (a lock the host may leave open)");
    }

    #[test]
    fn a_change_is_written_at_once_and_read_at_the_next_start() {
        let dir = temp_dir("roundtrip");
        let ini = dir.join("NVForever.ini");
        std::fs::write(&ini, "[Settings]\nextra-coop-games=1\n").unwrap();
        let mut app = app_with_file(Some(ini.clone()));
        assert!(is_on(app.world(), "extra-coop-games"), "the old line is the start");
        assert!(set_text(app.world_mut(), "friendly-fire", "1"));
        assert!(set_text(app.world_mut(), "extra-coop-games", "0"));
        let file = dir.join(FILE_NAME);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("friendly-fire=1") && text.contains("extra-coop-games=0"), "{text}");
        // The settings INI is not written by a lobby row.
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), "[Settings]\nextra-coop-games=1\n");
        // "A lobby closes": nothing changes in the file; the next start has the same values.
        let app = app_with_file(Some(ini));
        assert!(is_on(app.world(), "friendly-fire") && !is_on(app.world(), "extra-coop-games"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_run_without_a_settings_file_keeps_nothing() {
        let mut app = app_with_file(None);
        assert!(set_text(app.world_mut(), "friendly-fire", "1"));
        assert!(is_on(app.world(), "friendly-fire"));
        assert!(!set_text(app.world_mut(), "friendly-fire", "perhaps"));
        assert!(!set_text(app.world_mut(), "no-such-row", "1"));
    }

    #[test]
    fn a_personal_row_is_a_guests_own() {
        let mut app = app_with_file(None);
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![("quest-sync".into(), "0".into())]));
        assert!(set_text(app.world_mut(), "quest-sync", "1"), "a guest answers for itself");
        assert!(is_on(app.world(), "quest-sync"), "the host's word does not count for it");
        let s = app.world().resource::<LobbySettings>();
        assert_eq!(s.status_in(ROWS, "quest-sync"), None, "not greyed");
        assert!(!s.host_rows().iter().any(|(k, _)| k == "quest-sync"), "the host does not send it");
        assert!(s.is_set("quest-sync"));
    }

    #[test]
    fn the_tabs_are_gameplay_progression_and_social() {
        let heads: Vec<&str> = SECTIONS.iter().map(|(h, _)| *h).collect();
        assert_eq!(heads, ["Gameplay", "Progression", "Social"]);
        let keys = |h: &str| SECTIONS.iter().find(|(s, _)| *s == h).map(|(_, k)| k.to_vec()).unwrap();
        assert_eq!(keys("Gameplay"), ["friendly-fire", "kill-in-conversation", "difficulty-lock", "vats-style-lock", "coop-ask", "coop-voice-range", "shared-faction-standing", "shared-loot", "respawn-wait"]);
        assert_eq!(keys("Progression"), ["quest-sync"]);
        assert_eq!(keys("Social"), ["username", "extra-coop-games", "party-mode", "chat-limit"]);
        for r in ROWS {
            assert!(SECTIONS.iter().any(|(h, k)| *h == r.section && k.contains(&r.key)), "{} is under its own section", r.key);
        }
    }

    #[test]
    fn a_guest_changes_only_its_progression_switch() {
        let mut app = app_with_file(None);
        let host: Vec<(String, String)> = ROWS.iter().filter(|r| !r.personal).map(|r| (r.key.to_string(), "1".to_string())).collect();
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(host));
        let s = app.world().resource::<LobbySettings>();
        for v in views(s, false) {
            let r = &ROWS[v.row];
            if r.key == "username" {
                assert_eq!(v.locked, Some(USERNAME_LOCKED));
            } else if r.personal {
                assert_eq!(v.locked, None, "{}: the guest's own", r.key);
            } else {
                assert_eq!(v.locked, Some(HOST_SETS), "{}: read-only for a guest, with the host's note", r.key);
                assert_eq!(v.text, "1", "{}: shows the host's value", r.key);
            }
        }
        for r in ROWS.iter().filter(|r| !r.personal) {
            assert!(!set_text(app.world_mut(), r.key, "0"), "{} refused for a guest", r.key);
            assert!(is_on(app.world(), r.key));
        }
        assert!(set_text(app.world_mut(), "quest-sync", "1"));
        assert!(is_on(app.world(), "quest-sync"));
    }

    #[test]
    fn the_host_of_an_open_lobby_has_every_host_row_and_not_the_guests_switch() {
        let s = LobbySettings::default();
        for v in views(&s, true) {
            let r = &ROWS[v.row];
            let lock = match r.key {
                "username" => Some(USERNAME_LOCKED),
                _ if r.personal => Some(GUEST_ONLY),
                _ => None,
            };
            assert_eq!(v.locked, lock, "{}", r.key);
        }
        assert!(views(&s, false).iter().all(|v| v.locked.is_none()), "before a lobby is open every row is editable");
    }

    #[test]
    fn a_press_turns_a_switch_over_and_walks_a_choice() {
        let v = |text: &str| RowView { row: ROWS.iter().position(|r| r.key == "friendly-fire").unwrap(), text: text.into(), locked: None };
        assert_eq!(pressed(&v("0")).as_deref(), Some("1"));
        assert_eq!(pressed(&v("1")).as_deref(), Some("0"));
    }

    /// A value other than the row's default: a switch's opposite, a choice's last name, a
    /// typed name.
    fn changed(r: &RowSpec) -> String {
        match r.kind {
            Kind::Switch { default } => switch_text(!default).to_string(),
            Kind::Choice { names, default } => names.iter().find(|n| **n != default).map(|n| n.to_string()).unwrap_or_default(),
            Kind::Text { .. } => "Courier Six".to_string(),
            Kind::Number { min, max, default, .. } => (if default == max { min } else { max }).to_string(),
        }
    }

    #[test]
    fn the_username_row_is_typed_text_kept_per_player() {
        let r = ROWS.iter().find(|r| r.key == "username").unwrap();
        assert_eq!(r.kind, Kind::Text { max: 32 });
        assert_eq!(r.default_text(), "");
        assert_eq!(r.normalize(" Six\u{7} "), Some("Six".into()), "control characters dropped, trimmed");
        let cut = r.normalize(&"\u{e9}".repeat(40)).unwrap();
        assert_eq!(cut.len(), 32);
        let mut s = LobbySettings::default();
        assert!(s.set_own("username", "Boone"));
        assert!(!s.host_rows().iter().any(|(k, _)| k == "username"), "the host does not send it");
        s.set_host(Some(vec![("username".into(), "Host".into())]));
        assert_eq!(s.choice("username"), "Boone", "a guest keeps its own");
        assert_eq!(status_of(&s, false, "username"), Some(USERNAME_LOCKED));
        s.set_host(None);
        assert_eq!(status_of(&s, true, "username"), Some(USERNAME_LOCKED));
        assert_eq!(status_of(&s, false, "username"), None);
        let v = views(&s, false).into_iter().find(|v| ROWS[v.row].key == "username").unwrap();
        assert_eq!(v.text, "Boone");
        assert_eq!(pressed(&v), None, "typed into, not pressed");
    }

    #[test]
    fn a_username_is_the_same_before_and_after_reading_the_ini() {
        for (raw, expected) in [
            ("\u{7}  Guest  \u{7}".to_string(), "Guest"),
            (format!("{} \u{e9}", "x".repeat(30)), "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"),
        ] {
            let mut settings = LobbySettings::default();
            assert!(settings.set_own("username", &raw));
            let (back, bad) = LobbySettings::parse_in(ROWS, &settings.render_in(ROWS, ""), "");
            assert!(bad.is_empty());
            assert_eq!(settings.own_choice("username"), expected);
            assert_eq!(back.own_choice("username"), expected);
        }
    }

    #[test]
    fn a_local_session_locks_username_and_refuses_queued_edits() {
        let mut app = app_with_file(None);
        assert!(set_text(app.world_mut(), "username", "Before"));
        // A split-screen host has a session but no online host settings.
        app.world_mut().resource_mut::<LobbySettings>().set_session(true);
        let settings = app.world().resource::<LobbySettings>();
        assert_eq!(status_of(settings, false, "username"), Some(USERNAME_LOCKED));
        assert!(!set_text(app.world_mut(), "username", "During"));
        assert_eq!(app.world().resource::<LobbySettings>().own_choice("username"), "Before");
        app.world_mut().resource_mut::<LobbySettings>().set_session(false);
        assert!(set_text(app.world_mut(), "username", "After"));
    }

    #[test]
    fn host_settings_round_trip_through_the_file() {
        let dir = temp_dir("host-round");
        let ini = dir.join("NVForever.ini");
        let mut app = app_with_file(Some(ini.clone()));
        for r in ROWS {
            // The opposite of each default, and again from a fresh start.
            assert!(set_text(app.world_mut(), r.key, &changed(r)));
        }
        let want = views(app.world().resource::<LobbySettings>(), false);
        let app = app_with_file(Some(ini));
        assert_eq!(views(app.world().resource::<LobbySettings>(), false), want);
        let s = app.world().resource::<LobbySettings>();
        assert!(ROWS.iter().all(|r| s.is_set(r.key)), "every row came back from the file");
        for r in ROWS {
            assert_eq!(s.raw_in(ROWS, r.key, false), changed(r), "{} kept at its changed value", r.key);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two players, each with a home of their own: each one's progression switch and emote
    /// loadout is kept in that home alone and comes back from it.
    #[test]
    fn a_players_own_settings_are_kept_per_player() {
        let (a, b) = (temp_dir("player-a"), temp_dir("player-b"));
        let wave = crate::emotes::by_key("wave").expect("the catalogue has the wave");
        for (home, share, slot) in [(&a, "1", 0), (&b, "0", 2)] {
            let mut app = app_with_file(Some(home.join("NVForever.ini")));
            app.world_mut().resource_mut::<LobbySettings>().set_host(Some(Vec::new()));
            assert!(set_text(app.world_mut(), "quest-sync", share));
            let mut slots = crate::emotes::EmoteSlots { file: Some(home.join("emote-slots.txt")), ..Default::default() };
            slots.equip(slot, wave);
            slots.save();
        }
        for (home, share, slot) in [(&a, true, 0), (&b, false, 2)] {
            let app = app_with_file(Some(home.join("NVForever.ini")));
            let s = app.world().resource::<LobbySettings>();
            assert!(s.is_set("quest-sync"));
            assert_eq!(s.own_on("quest-sync"), share, "{}", home.display());
            let line = std::fs::read_to_string(home.join("emote-slots.txt")).unwrap();
            assert_eq!(crate::emotes::EmoteSlots::read_line(line.lines().next().unwrap())[slot], Some(wave));
        }
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    #[test]
    fn party_mode_does_not_need_shared_progression() {
        const SHARED: RowSpec = RowSpec { key: "shared", section: "Progression", label: "Shared", note: "n", requires: &[], kind: Kind::Switch { default: false }, personal: true };
        const PARTY: RowSpec = RowSpec { key: "party", section: "Progression", label: "Party", note: "n", requires: &[], kind: Kind::Switch { default: false }, personal: false };
        let rows = [SHARED, PARTY];
        let mut s = LobbySettings::default();
        set(&rows, &mut s, "party", "1");
        set(&rows, &mut s, "shared", "0");
        assert!(s.on_in(&rows, "party", false), "on with shared progression off");
        assert_eq!(s.status_in(&rows, "party"), None, "not greyed by it");
        assert!(s.host_rows_in(&rows).contains(&("party".to_string(), "1".to_string())), "sent to the guests whatever the host's own switch is");
        // And no row of the real table needs the progression switch.
        assert!(ROWS.iter().all(|r| r.requires.iter().all(|(p, _)| *p != "quest-sync")));
    }

    #[test]
    fn a_change_of_the_row_changes_the_store_and_what_reads_it() {
        let mut app = app_with_file(None);
        app.add_plugins(crate::extra_games::ExtraGamesPlugin);
        app.insert_resource(crate::coop_talk::TalkGuard::default());
        app.update();
        assert!(set_text(app.world_mut(), "extra-coop-games", "1"));
        app.update();
        assert!(crate::extra_games::on(app.world()), "the games' own accessor follows");
        assert!(set_text(app.world_mut(), "kill-in-conversation", "0"));
        app.update();
        assert!(!app.world().resource::<crate::coop_talk::TalkGuard>().players_may_kill);
    }

    #[test]
    fn a_guests_game_refuses_a_change() {
        let mut app = app_with_file(None);
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![("friendly-fire".into(), "1".into())]));
        assert!(!set_text(app.world_mut(), "friendly-fire", "0"));
        assert!(is_on(app.world(), "friendly-fire"));
    }

    /// The difficulty lock: Off by default, counts only in a session, the host's word for a
    /// guest (with the Custom numbers checked), and a bad word is no lock.
    #[test]
    fn the_difficulty_lock_follows_the_host_in_a_session() {
        use fnv_game::difficulty::Difficulty;
        let mut l = LobbySettings::default();
        assert_eq!(l.choice("difficulty-lock"), "Off");
        l.set_session(true);
        assert_eq!(l.difficulty_lock(), None, "Off is no lock");
        assert!(l.set_own("difficulty-lock", "hard"));
        assert_eq!(l.difficulty_lock().map(|(d, _)| d), Some(Difficulty::Hard));
        l.set_session(false);
        assert_eq!(l.difficulty_lock(), None, "single player is never locked");
        l.set_session(true);
        // A guest hears the host: its own row is not looked at.
        l.set_host(Some(vec![("difficulty-lock".into(), "Easy".into())]));
        assert_eq!(l.difficulty_lock().map(|(d, _)| d), Some(Difficulty::Easy));
        l.set_host(Some(vec![("difficulty-lock".into(), "Impossible".into())]));
        assert_eq!(l.difficulty_lock(), None, "an unknown level is no lock");
        let custom = |t: &str| {
            let mut l = l.clone();
            l.set_host(Some(vec![("difficulty-lock".into(), "Custom".into()), (CUSTOM_KEY.into(), t.into())]));
            l.difficulty_lock()
        };
        let (d, c) = custom("2,0.75,1.5").unwrap();
        assert_eq!((d, c.dealt, c.taken, c.kill_xp), (Difficulty::Custom, 2.0, 0.75, 1.5));
        assert_eq!(custom("99,0.1,1").unwrap().1.dealt, 3.0, "a guest keeps the numbers in range");
        assert_eq!(custom("1,2"), None);
        assert_eq!(custom("1,2,nan"), None);
        assert_eq!(custom("a,b,c"), None);
        // A host sends the numbers only for Custom, and a stray key from a host is not kept.
        let mut h = LobbySettings::default();
        assert!(h.host_rows().iter().all(|(k, _)| k != CUSTOM_KEY));
        assert!(h.set_own("difficulty-lock", "Custom"));
        assert!(h.host_rows().iter().any(|(k, _)| k == CUSTOM_KEY));
        l.set_host(Some(vec![("bogus".into(), "1".into())]));
        assert!(l.host().unwrap().is_empty());
    }

    #[test]
    fn the_chat_limit_is_clamped_to_its_range_and_steps_through_its_list() {
        let spec = LobbySettings::spec(ROWS, "chat-limit").unwrap();
        assert_eq!(spec.default_text(), "256");
        assert_eq!(spec.normalize("5").as_deref(), Some("10"), "under the least: the least");
        assert_eq!(spec.normalize("10,000").as_deref(), Some("10000"), "grouped digits read");
        assert_eq!(spec.normalize(" 99999999999999 ").as_deref(), Some("10000"), "past u32 still clamps");
        assert_eq!(spec.normalize("300").as_deref(), Some("300"), "any value in range is kept");
        assert_eq!(spec.normalize("lots"), None);
        assert_eq!(spec.normalize("-4"), None);
        assert_eq!(spec.normalize(""), None);
        let mut s = LobbySettings::default();
        assert_eq!(s.number("chat-limit"), 256);
        assert!(s.set_own("chat-limit", "20"));
        assert_eq!(s.number("chat-limit"), 20);
        // A guest counts the host's value; garbage from the host still lands in range.
        s.set_host(Some(vec![("chat-limit".into(), "1".into())]));
        assert_eq!(s.number("chat-limit"), 10);
        s.set_host(Some(vec![("chat-limit".into(), "x".into())]));
        assert_eq!(s.number("chat-limit"), 256, "unreadable: the default");
        assert_eq!(s.number("not-a-row"), 0);
        let row = ROWS.iter().position(|r| r.key == "chat-limit").unwrap();
        let view = |text: &str| RowView { row, text: text.into(), locked: None };
        assert_eq!(pressed(&view("256")).as_deref(), Some("512"));
        assert_eq!(pressed(&view("300")).as_deref(), Some("512"), "the next step above");
        assert_eq!(pressed(&view("10000")).as_deref(), Some("10"), "wraps round");
    }

    #[test]
    fn the_respawn_wait_defaults_to_sixty_seconds_and_allows_no_wait() {
        let spec = LobbySettings::spec(ROWS, "respawn-wait").unwrap();
        assert_eq!(spec.default_text(), "60");
        assert_eq!(spec.normalize("0").as_deref(), Some("0"), "no wait is a value");
        assert_eq!(spec.normalize("500").as_deref(), Some("120"), "past the most: the most");
        let mut s = LobbySettings::default();
        assert_eq!(s.number("respawn-wait"), 60);
        assert!(s.set_own("respawn-wait", "0"));
        assert_eq!(s.number("respawn-wait"), 0);
        // A guest counts the host's value.
        s.set_host(Some(vec![("respawn-wait".into(), "15".into())]));
        assert_eq!(s.number("respawn-wait"), 15);
        let row = ROWS.iter().position(|r| r.key == "respawn-wait").unwrap();
        let view = |text: &str| RowView { row, text: text.into(), locked: None };
        assert_eq!(pressed(&view("60")).as_deref(), Some("90"));
        assert_eq!(pressed(&view("120")).as_deref(), Some("0"), "wraps round to no wait");
    }
}
