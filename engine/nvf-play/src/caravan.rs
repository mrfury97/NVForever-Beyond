//! Caravan, the card game (docs/spec-notes/caravan.md): a dialogue line's ShowCaravanMenu
//! (`fnv_game::caravan::CaravanRequest`) opens the menu against the speaker. Four screens,
//! as the original's: the bet, the deck builder, the game, the results. The rules and the
//! opponent are `fnv_game::caravan`; `screen` draws it flat from the game's textures.
//!
//! - Refused, with a corner message, while the player owns fewer than 30 cards.
//! - The ante is taken from the player's caps when the game starts (Play Caravan); the
//!   winner gets the pot (caravan.md §3). Leaving before then costs nothing; Cancel during
//!   the game forfeits (pressed twice).
//! - Bets in any currency (caravan.md §3.1, 2026-10-19) [documented: `HelpCaravanBetting`,
//!   "players may also offer NCR dollars or Legion coins"]: each side's funds are its caps
//!   and its NCR dollars and Legion coins at their records' value ([`CURRENCY`]); an ante
//!   is paid in caps first, then in notes and coins from the least valued up, the change
//!   of the last one given back in caps ([`pay_plan`]) [design]. The pot is paid in caps.
//! - The help messages come up once each, over the screen they explain.
//! - It is a `PlayState::Menu`: the world and the game clock stand still.
//!
//! Keys [observed: the owner's screenshots, the menu files' `_PCButtonText`]: bet W Auto
//! Match, A Raise, F Accept, R Exit; deck W Add, A Remove, S Randomize, F Play Caravan, Left
//! and Right (or the wheel) move along the cards; game W Select Card (and place it), Q
//! Discard Card, E Discard Track, R Cancel, Left and Right choose the hand's card or the
//! place for the chosen one. Cards, places and buttons can be clicked. Esc leaves before
//! the game; any key goes on from the results.
//!
//! - **Against another player** (`crate::coop_social`, the interaction wheel's Play
//!   Caravan): both games open this menu at the bet. The inviter proposes a stake in caps,
//!   the other player matches it, raises it or leaves ([`crate::stake`]); every stake
//!   starts at 0, and 0 plays for nothing, with no pot. Each game takes its own player's
//!   stake when that player's deck goes to the other, and pays its own player the pot on a
//!   win, so both inventories agree; leaving or forfeiting after that loses the stake. Each
//!   deck goes to the other once built ([`PvpWire`]), and both games deal the same game
//!   from the session's seed, the inviter's deck as side 0 (the other game swaps the sides,
//!   so each sees itself as the player). Each sends its own moves; the other's are played
//!   in place of the opponent's thinking. Leaving, forfeiting, a lost link or the other
//!   player leaving tells the other, who wins.
//!
//! Test aid `NVF_PLAY_TEST_CARAVAN=<seconds>:<step>[,…]`: `seed:<n>` (before `open`),
//! `caps:<n>` (the player carries that many caps), `cards:<deck hex>` (every card of a
//! CDCK deck given to the player, as AddCardToPlayer), `open:<actor hex>:<deck hex>[:<share>]`
//! (as ShowCaravanMenu on that actor), `match`, `raise`, `accept`, `add`, `remove`,
//! `randomize`, `play`, `auto` (the player's side plays by the opponent's rules from then
//! on, help boxes close by themselves and the results go on after [`AUTO_RESULTS`]),
//! `forfeit`, `help` (closes the help box), `continue`, `exit`, `tie:<value>` (the second
//! track's caravans, NEW RENO and REDDING, rebuilt from each side's own deck to that value,
//! a tie seen in game on 2026-11-15; test only). At exit, when the menu was asked for: "caravan
//! summary: …".

pub mod guide;
pub mod screen;

use fnv_util::words::{tr, trf};
use crate::lockpick::Help;
use crate::pause::{AidTime, Paused};
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::ui_sounds::{UiEvent, UiMenu, UiSound};
use crate::{PlaySet, PlayState};
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use crate::ui_pointer::PointerState;
use fnv_game::caravan::{self as rules, Bet, BetterCaravanConfig, Card, CaravanRequest, End, Event, Game, Move, Phase, Rank, Record, CAPS, MIN_DECK, OPPONENT, PLAYER};
use fnv_sim::FormId;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use std::collections::HashMap;

/// The menu's code to scripts (caravan.md §1).
pub const MENU_CARAVAN: u16 = rules::MENU_CODE;
/// Seconds the opponent takes over a move, from and to [design].
pub const THINK_SECONDS: (f32, f32) = (0.8, 1.4);
/// Seconds the player's side takes when it plays by itself (the test aid's `auto`).
pub const AUTO_SECONDS: f32 = 0.3;
/// Seconds the table stays after the game before the results [design].
pub const END_SECONDS: f32 = 2.5;
/// Seconds the menu takes to fade as it closes.
pub const LEAVE_SECONDS: f32 = 0.5;
/// Seconds the results stay under the test aid's `auto`.
pub const AUTO_RESULTS: f32 = 3.0;
/// The skill the test aid's `auto` plays the player's side with.
const AUTO_SKILL: f32 = 0.5;

/// Ask for the menu (the script function, the test aid).
#[derive(Message, Clone, Copy, Debug)]
pub struct OpenCaravan(pub CaravanRequest);

#[derive(Resource, Default)]
pub struct CaravanScreen(pub Option<Session>);

/// The game's table drawn in 3D (nvforever `caravan_view.rs`): the picture the game screen
/// shows in place of its flat planks and cards, laid out as [`screen::table_cards`] says
/// so the names, values and outlines drawn over it fall on its cards. Present only while
/// the table is built.
#[derive(Resource)]
pub struct CaravanView {
    pub image: Handle<Image>,
}

/// A game against another player, between this menu and `crate::coop_social`.
#[derive(Resource, Default, Debug)]
pub struct PvpWire {
    /// Open the menu against this player (taken when it can open).
    pub open: Option<PvpOpen>,
    /// For the other player, in order.
    pub out: Vec<PvpOut>,
    /// From the other player (moves already in this game's frame).
    pub inbox: Vec<PvpIn>,
    /// A game against another player is open (set by the menu, cleared when it closes).
    pub playing: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PvpOpen {
    pub mate: u8,
    pub name: String,
    /// The other player's stand-in here, for the logs.
    pub reference: FormId,
    /// This player invited: its deck is side 0 of the dealt game, and it proposes the stake.
    pub leads: bool,
    pub seed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PvpOut {
    /// This player's caps and the stake it offers; `agreed`: the inviter's announcement.
    Bet { funds: u32, offer: Option<u32>, agreed: bool },
    Deck(Vec<FormId>),
    Move(Move),
    /// Gave up, or left before the game.
    Forfeit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PvpIn {
    Bet { funds: u32, offer: Option<u32>, agreed: bool },
    Deck(Vec<FormId>),
    Move(Move),
    /// The other player gave up, left, or went away.
    Forfeit,
    /// This player's own link to the session dropped: the one who disconnects loses.
    Dropped,
}

/// The part of a [`Session`] that is a game against another player.
#[derive(Debug, Clone)]
pub struct Pvp {
    pub mate: u8,
    pub leads: bool,
    pub seed: u64,
    /// This player's deck, once sent (its stake is held from then on).
    pub mine: Option<Vec<FormId>>,
    pub theirs: Option<Vec<FormId>>,
    pub stake: crate::stake::Stake,
    /// The caps taken from this player for the stake.
    pub held: u32,
    /// The other player was told this player left or gave up.
    pub told: bool,
    /// When this player first was seen to have told it: a leave or forfeit of the other
    /// long after that is not a crossing one (the stake stays lost) [design].
    pub told_at: Option<f32>,
    /// The other's moves that came before the game was dealt, played once it is.
    pub queued: Vec<Move>,
}

impl Pvp {
    /// The other player's caps, once heard.
    pub fn other_funds(&self) -> Option<u32> {
        self.stake.others.get(&self.mate).and_then(|s| s.funds)
    }
}

/// The game both players deal: the inviter's deck as side 0, from the session's seed; the
/// other's game sees it with the sides swapped (each is its own [`PLAYER`]), and the same
/// player moves first in both.
pub fn deal_pvp(leads: bool, mine: Vec<Card>, theirs: Vec<Card>, seed: u64) -> Game {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    if leads {
        Game::new(mine, theirs, &mut rng)
    } else {
        let mut g = Game::new(theirs, mine, &mut rng);
        g.sides.swap(PLAYER, OPPONENT);
        g.turn = Game::other(g.turn);
        g
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Bet,
    Deck,
    Play,
    Results,
}

/// What the player is choosing in the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// A card of the hand (`Session::hand`).
    Hand,
    /// A place for the chosen card: the legal moves and the one shown.
    Place { moves: Vec<Move>, at: usize },
    /// One of the player's caravans to throw away.
    Track { tracks: Vec<usize>, at: usize },
}

/// Additional keyboard keys parsed from `BetterCaravan.ini` (`sKeyUp`, `sKeyDown`,
/// `sKeyLeft`, `sKeyRight`). All `None` when the INI is absent [design].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BetterCaravanKeys {
    pub up: Option<KeyCode>,
    pub down: Option<KeyCode>,
    pub left: Option<KeyCode>,
    pub right: Option<KeyCode>,
}

impl BetterCaravanKeys {
    pub fn from_config(cfg: &BetterCaravanConfig) -> Self {
        Self {
            up: cfg.key_up.as_deref().and_then(parse_better_caravan_key),
            down: cfg.key_down.as_deref().and_then(parse_better_caravan_key),
            left: cfg.key_left.as_deref().and_then(parse_better_caravan_key),
            right: cfg.key_right.as_deref().and_then(parse_better_caravan_key),
        }
    }
}

/// Parse a BetterCaravan INI key name (single ASCII letter/digit, `KEY_NAMES` entry, or
/// common arrow/numpad alias) into a Bevy [`KeyCode`] [design].
pub(crate) fn parse_better_caravan_key(name: &str) -> Option<KeyCode> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    if let Some(crate::bindings::Input::Key(k)) = crate::bindings::parse_input(trimmed) {
        return Some(k);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "arrowup" => Some(KeyCode::ArrowUp),
        "arrowdown" => Some(KeyCode::ArrowDown),
        "arrowleft" => Some(KeyCode::ArrowLeft),
        "arrowright" => Some(KeyCode::ArrowRight),
        "esc" | "escape" => Some(KeyCode::Escape),
        "numpad0" => Some(KeyCode::Numpad0),
        "numpad1" => Some(KeyCode::Numpad1),
        "numpad2" => Some(KeyCode::Numpad2),
        "numpad3" => Some(KeyCode::Numpad3),
        "numpad4" => Some(KeyCode::Numpad4),
        "numpad5" => Some(KeyCode::Numpad5),
        "numpad6" => Some(KeyCode::Numpad6),
        "numpad7" => Some(KeyCode::Numpad7),
        "numpad8" => Some(KeyCode::Numpad8),
        "numpad9" => Some(KeyCode::Numpad9),
        _ => None,
    }
}

pub struct Session {
    pub opponent: FormId,
    pub opponent_name: String,
    pub deck_form: FormId,
    pub opponent_deck: Vec<Card>,
    pub skill: f32,
    pub stage: Stage,
    pub bet: Bet,
    /// Every card the player owns, each form once, in the builder's order.
    pub owned: Vec<FormId>,
    /// The deck being built.
    pub deck: Vec<FormId>,
    /// The builder's middle card (in `owned`).
    pub cursor: usize,
    pub game: Option<Game>,
    pub hand: usize,
    pub pick: Pick,
    /// Cancel was pressed once with nothing chosen: again forfeits.
    pub forfeit_armed: bool,
    /// The player's games against this opponent.
    pub record: Record,
    pub status: Option<String>,
    pub help: Option<Help>,
    /// Help messages still to show, in order, once the one up is closed.
    queued_help: Vec<rules::Help>,
    /// The side to move waits until then (aid seconds).
    pub think_until: f32,
    /// The game ended then.
    pub over_at: Option<f32>,
    pub leaving: Option<(f32, &'static str)>,
    /// The ante was taken (the game started).
    pub staked: bool,
    settled: bool,
    pub auto: bool,
    /// A card form's face and back textures (under `textures\`).
    pub textures: HashMap<FormId, (Option<String>, Option<String>)>,
    /// A card form's rank (for BetterCaravan face-card descriptions in Deck stage).
    pub card_ranks: HashMap<FormId, Rank>,
    /// Clean-room `BetterCaravan.ini` settings (all off when INI is absent).
    pub better: BetterCaravanConfig,
    /// Parsed additional directional keys from `BetterCaravan.ini`.
    pub better_keys: BetterCaravanKeys,
    rng: ChaCha8Rng,
    /// Against another player (co-op).
    pub pvp: Option<Pvp>,
    /// What is to go to the other player (taken by `apply`, `step` and `close`).
    outgoing: Vec<PvpOut>,
}

/// The Caravan guide on, kept with the settings as `caravan-tips`.
static TIPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn tips() -> bool {
    TIPS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_tips(on: bool) {
    TIPS.store(on, std::sync::atomic::Ordering::Relaxed);
}

impl Session {
    /// The guide's text for the table as it stands ([`guide::text`]), empty when the
    /// guide is off or it is not the player's turn.
    pub fn guide(&self) -> String {
        // A tie in the sold range is said whatever the tips and whoever's turn it is.
        let tie = self.game.as_ref().and_then(guide::tie_note);
        let tip = self.tip();
        match (tie, tip.is_empty()) {
            (Some(t), true) => t,
            (Some(t), false) => format!("{t} {tip}"),
            (None, _) => tip,
        }
    }

    /// The tips' text ([`guide::text`]), empty when they are off or it is not the
    /// player's turn.
    fn tip(&self) -> String {
        let Some(g) = self.game.as_ref().filter(|_| tips() && self.players_turn()) else { return String::new() };
        let shown = match &self.pick {
            Pick::Place { moves, at } => moves.get(*at).copied(),
            Pick::Track { tracks, at } => tracks.get(*at).map(|&track| Move::DiscardTrack { track }),
            Pick::Hand => None,
        };
        let refused = self.hand_moves(self.hand).next().is_none();
        guide::text(g, self.hand, shown.as_ref(), refused)
    }

    pub fn fade(&self, now: f32) -> f32 {
        self.leaving.map_or(1.0, |(since, _)| (1.0 - (now - since) / LEAVE_SECONDS).clamp(0.0, 1.0))
    }

    fn begin_leaving(&mut self, now: f32, why: &'static str) {
        if self.leaving.is_none() {
            info!("caravan: leaving ({why})");
            self.leaving = Some((now, why));
            self.help = None;
        }
    }

    pub fn players_turn(&self) -> bool {
        self.game.as_ref().is_some_and(|g| g.phase != Phase::Over && g.turn == PLAYER) && self.help.is_none()
    }

    /// Where the screen is for its controller buttons (`crate::pad::menu_buttons`): its
    /// stage, or the help box while one is up (whose A and B close it).
    pub fn hint_at(&self) -> crate::pad::MenuAt {
        if self.help.is_some() {
            return crate::pad::MenuAt { code: Some(MENU_CARAVAN), tab: crate::pad::HELP_PAGE };
        }
        self.stage_at()
    }

    /// The stage's own buttons, help box or not (the buttons under a help box keep their
    /// hints).
    fn stage_at(&self) -> crate::pad::MenuAt {
        let tab = match self.stage {
            Stage::Bet => crate::pad::CARAVAN_BET,
            Stage::Deck => crate::pad::CARAVAN_DECK,
            Stage::Play => crate::pad::CARAVAN_PLAY,
            Stage::Results => crate::pad::HELP_PAGE,
        };
        crate::pad::MenuAt { code: Some(MENU_CARAVAN), tab }
    }

    /// The hint for the keys `keys` on this screen ("[W]", with a controller "[A]").
    pub fn hint(&self, keys: &[KeyCode]) -> String {
        crate::pad::hint(keys, self.stage_at())
    }

    /// The screen's hints as one log line ("Auto Match W), Raise A), …", with a help box
    /// "…; help: Close [E]").
    pub fn hint_line(&self) -> String {
        use KeyCode::*;
        let parts: Vec<String> = match self.stage {
            Stage::Deck => [(tr("Randomize Caravan Deck"), KeyS), (tr("Add"), KeyW), (tr("Remove"), KeyA), (tr("Play Caravan"), KeyF)].iter().map(|(l, k)| format!("{l} {}", self.hint(&[*k]))).collect(),
            _ => self.buttons().into_iter().map(|(l, h, _, _)| format!("{l} {h}")).collect(),
        };
        let mut line = parts.join(", ");
        if let Some(h) = &self.help {
            line.push_str(&format!("; help: {} {}", h.words.close, crate::pad::game_hint(&h.words.close_hint, &[KeyE, Escape], crate::pad::HELP_AT)));
        }
        line
    }

    /// The buttons of the bet and game screens, top to bottom: label, key hint, command,
    /// lit.
    pub fn buttons(&self) -> Vec<(&'static str, String, CaravanInput, bool)> {
        use KeyCode::*;
        match self.stage {
            Stage::Bet => {
                let (m, r, a) = match &self.pvp {
                    Some(p) => (p.stake.can_match(), p.stake.can_raise(), p.stake.can_accept()),
                    None => (self.bet.can_match(), self.bet.can_raise(), self.bet.can_accept()),
                };
                vec![
                    (tr("Auto Match"), self.hint(&[KeyW]), CaravanInput::AutoMatch, m),
                    (tr("Raise"), self.hint(&[KeyA]), CaravanInput::Raise, r),
                    (tr("Accept"), self.hint(&[KeyF]), CaravanInput::Accept, a),
                    (tr("Exit"), self.hint(&[KeyR, Escape]), CaravanInput::Exit, true),
                ]
            }
            Stage::Play => {
                let mine = self.players_turn();
                let g = self.game.as_ref();
                let opening = g.is_some_and(|g| g.phase == Phase::Opening);
                let select = mine && (matches!(self.pick, Pick::Place { .. } | Pick::Track { .. }) || self.hand_moves(self.hand).next().is_some());
                let discard = mine && !matches!(self.pick, Pick::Track { .. });
                let track = mine && !opening && g.is_some_and(|g| g.sides[PLAYER].caravans.iter().any(|c| !c.is_empty()));
                vec![
                    (tr("Select Card"), self.hint(&[KeyW]), CaravanInput::Select, select),
                    (tr("Discard Card"), self.hint(&[KeyQ]), CaravanInput::Discard, discard),
                    (tr("Discard Track"), self.hint(&[KeyE]), CaravanInput::DiscardTrack, track),
                    (tr("Cancel"), self.hint(&[KeyR]), CaravanInput::Cancel, mine || self.game.as_ref().is_some_and(|g| g.phase != Phase::Over)),
                    (if tips() { tr("Tips On") } else { tr("Tips Off") }, String::new(), CaravanInput::Tips, true),
                ]
            }
            _ => Vec::new(),
        }
    }

    /// The legal places for the hand's card `i`.
    pub fn hand_moves(&self, i: usize) -> impl Iterator<Item = Move> + '_ {
        let g = self.game.as_ref();
        g.into_iter().flat_map(move |g| g.moves_for(PLAYER).into_iter().filter(move |m| matches!(m, Move::Play { card, .. } if *card == i)))
    }

    pub fn in_deck(&self, f: FormId) -> bool {
        self.deck.contains(&f)
    }

    fn show_help(&mut self, rt: &mut crate::script::Runtime, which: rules::Help, bindings: &crate::bindings::Bindings) {
        if self.help.is_some() {
            self.queued_help.push(which);
            return;
        }
        if let Some((title, text)) = rules::first_help(&mut rt.game, which) {
            info!("caravan: help message {} {title:?} shown (first time)", which.message());
            self.help = Some(Help::new(&rt.game, title, &text, bindings));
        }
    }
}

/// A command for the open menu.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum CaravanInput {
    AutoMatch,
    Raise,
    Accept,
    Exit,
    Add,
    Remove,
    Randomize,
    PlayDeck,
    /// Along the builder's cards, or the hand, or the places (by `n`).
    Step(i32),
    /// Vertical move along a track (`-1` up, `+1` down; BetterCaravan `sKeyUp`/`sKeyDown`).
    StepVertical(i32),
    /// The builder's card `n` to the middle.
    CursorTo(usize),
    Select,
    /// The hand's card `n` chosen (a click).
    PickCard(usize),
    /// The place `n` of the chosen card taken (a click).
    Place(usize),
    Discard,
    DiscardTrack,
    Cancel,
    Forfeit,
    CloseHelp,
    Continue,
    /// The guide on or off.
    Tips,
}

#[derive(Resource, Default, Debug)]
struct CaravanStats {
    asked: u32,
    opened: u32,
    refused: u32,
    games: u32,
    won: u32,
    lost: u32,
    net: i64,
    moves: u32,
}

/// `NVF_PLAY_TEST_CARAVAN`.
#[derive(Resource, Default)]
struct CaravanAid {
    steps: Vec<(f32, AidStep)>,
    seed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
enum AidStep {
    Seed(u64),
    Caps(u32),
    Cards(u32),
    Open(CaravanRequest),
    Auto,
    Input(CaravanInput),
    Tie(u32),
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn parse_aid(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    crate::test_aid::timed(v)?
        .into_iter()
        .map(|(t, what)| {
            let (op, arg) = what.split_once(':').unwrap_or((what, ""));
            let parts: Vec<&str> = arg.split(':').collect();
            let bad = || format!("{what:?}: expected seed:<n>, caps:<n>, cards:<deck>, open:<actor>:<deck>[:<share>], match, raise, accept, add, remove, randomize, play, auto, forfeit, help, continue, exit or tie:<value>");
            let num = |s: Option<&&str>| s.and_then(|s| s.trim().parse::<i64>().ok()).ok_or_else(bad);
            let step = match op {
                "seed" => AidStep::Seed(num(parts.first())? as u64),
                "caps" => AidStep::Caps(num(parts.first())?.max(0) as u32),
                "cards" => AidStep::Cards(parts.first().and_then(|s| hex(s)).ok_or_else(bad)?),
                "open" => {
                    let opponent = FormId(parts.first().and_then(|s| hex(s)).ok_or_else(bad)?);
                    let deck = FormId(parts.get(1).and_then(|s| hex(s)).ok_or_else(bad)?);
                    let max_bet_share = parts.get(2).and_then(|s| s.trim().parse::<f32>().ok()).unwrap_or(0.25);
                    AidStep::Open(CaravanRequest { opponent, deck, difficulty: 0, max_bet_share })
                }
                "match" => AidStep::Input(CaravanInput::AutoMatch),
                "raise" => AidStep::Input(CaravanInput::Raise),
                "accept" => AidStep::Input(CaravanInput::Accept),
                "add" => AidStep::Input(CaravanInput::Add),
                "remove" => AidStep::Input(CaravanInput::Remove),
                "randomize" => AidStep::Input(CaravanInput::Randomize),
                "play" => AidStep::Input(CaravanInput::PlayDeck),
                "auto" => AidStep::Auto,
                "forfeit" => AidStep::Input(CaravanInput::Forfeit),
                "help" => AidStep::Input(CaravanInput::CloseHelp),
                "continue" => AidStep::Input(CaravanInput::Continue),
                "exit" => AidStep::Input(CaravanInput::Exit),
                "tie" => AidStep::Tie(num(parts.first())?.clamp(1, 40) as u32),
                _ => return Err(bad()),
            };
            Ok((t, step))
        })
        .collect()
}

pub struct CaravanPlugin;

impl Plugin for CaravanPlugin {
    fn build(&self, app: &mut App) {
        let steps = match std::env::var("NVF_PLAY_TEST_CARAVAN").map(|v| parse_aid(&v)) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                warn!("NVF_PLAY_TEST_CARAVAN: {e}");
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        crate::settings::add_setting(
            app,
            crate::settings::Setting {
                key: "caravan-tips",
                group: crate::pause::GROUP_MENUS,
                label: "Caravan tips",
                note: "On: the Caravan table explains the chosen card and why one can't be played; the menu has Tips. Off: the game's messages. Not in the original.",
                switches: "",
                get: |_| tips(),
                set: |_, on| set_tips(on),
                slider: None,
            },
        );
        app.init_resource::<CaravanScreen>()
            .init_resource::<CaravanStats>()
            .init_resource::<PvpWire>()
            .insert_resource(CaravanAid { steps, ..default() })
            .add_message::<OpenCaravan>()
            .add_message::<CaravanInput>()
            .add_systems(
                Update,
                (
                    run_aid.run_if(|a: Res<CaravanAid>| !a.steps.is_empty()),
                    scripts_open,
                    open.run_if(on_message::<OpenCaravan>),
                    open_pvp.run_if(crate::coop_tables::Tables::coop_active),
                    (keys, buttons, apply, step, flush_out).chain().run_if(in_state(PlayState::Menu)),
                    screen::draw,
                    screen::fade,
                )
                    .chain()
                    .after(crate::menu::open_menus)
                    .in_set(PlaySet::Ui),
            )
            .add_systems(OnExit(PlayState::Menu), close)
            .add_systems(Last, report);
    }
}

fn run_aid(time: AidTime, mut aid: ResMut<CaravanAid>, mut open: MessageWriter<OpenCaravan>, mut input: MessageWriter<CaravanInput>, mut screen: ResMut<CaravanScreen>, mut sim: ResMut<SimState>, mut script: Option<ResMut<ScriptState>>) {
    if aid.steps.is_empty() {
        return;
    }
    let Some(now) = time.world_secs() else { return };
    let mut due: Vec<(f32, AidStep)> = aid.steps.iter().filter(|(t, _)| *t <= now).cloned().collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    aid.steps.retain(|(t, _)| *t > now);
    for (_, step) in due {
        info!("test aid NVF_PLAY_TEST_CARAVAN: {step:?}");
        match step {
            AidStep::Seed(s) => aid.seed = Some(s),
            AidStep::Caps(n) => {
                let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { continue };
                with_world(rt, &mut sim, |rt| {
                    let have = rt.game.world.item_count(FormId::PLAYER_REF, CAPS).unwrap_or(0);
                    let n = n as i32;
                    if n > have {
                        let _ = rt.game.world.add_item(FormId::PLAYER_REF, CAPS, n - have);
                    } else if n < have {
                        let _ = rt.game.world.remove_item(FormId::PLAYER_REF, CAPS, have - n);
                    }
                });
                info!("caravan: the player carries {n} caps");
            }
            AidStep::Cards(deck) => {
                let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { continue };
                let Some(cards) = rt.game.data.caravan_decks.get(&FormId(deck)).map(|d| d.cards.clone()) else {
                    warn!("caravan: {deck:08X} is not a Caravan deck");
                    continue;
                };
                let given = cards.iter().filter(|&&c| rules::add_card(&mut rt.game, c)).count();
                info!("caravan: {given} cards of deck {deck:08X} given to the player ({} owned)", rules::owned(&rt.game).len());
            }
            AidStep::Open(r) => {
                open.write(OpenCaravan(r));
            }
            AidStep::Auto => {
                if let Some(s) = screen.0.as_mut() {
                    s.auto = true;
                }
            }
            AidStep::Input(i) => {
                input.write(i);
            }
            AidStep::Tie(value) => {
                let Some(g) = screen.0.as_mut().and_then(|s| s.game.as_mut()) else {
                    warn!("caravan: test aid tie: no game on the table");
                    continue;
                };
                let done = [PLAYER, OPPONENT].map(|side| tie_track(g, side, TIE_TRACK, value));
                if done.iter().all(|&d| d) {
                    info!("caravan: test aid: {} and {} set to {value}", guide::track_name(PLAYER, TIE_TRACK), guide::track_name(OPPONENT, TIE_TRACK));
                } else {
                    warn!("caravan: test aid tie: no cards in the decks make {value} (player {}, opponent {})", done[0], done[1]);
                }
            }
        }
    }
}

/// The track the `tie` aid step sets: NEW RENO against REDDING, as in an in-game frame [observed: buckallobill, in game, FNV 1.4.0.525].
const TIE_TRACK: usize = 1;

/// Test aid: `side`'s caravan on `track` rebuilt from two to four number cards of its own
/// deck adding up to `value`; the caravan's old cards go to the bottom of the deck. False
/// (nothing changed) when no such cards are left.
fn tie_track(g: &mut Game, side: usize, track: usize, value: u32) -> bool {
    let s = &mut g.sides[side];
    let numbers: Vec<usize> = (0..s.deck.len()).filter(|&i| s.deck[i].rank.number().is_some()).collect();
    let worth = |i: usize| s.deck[i].rank.number().unwrap_or(0);
    let mut pick: Option<Vec<usize>> = None;
    'search: for n in 2..=4usize {
        let mut at: Vec<usize> = (0..n).collect();
        while numbers.len() >= n {
            if at.iter().map(|&k| worth(numbers[k])).sum::<u32>() == value {
                pick = Some(at.iter().map(|&k| numbers[k]).collect());
                break 'search;
            }
            // The next combination of `n` of the number cards, in order.
            let Some(j) = (0..n).rev().find(|&j| at[j] < numbers.len() - n + j) else { break };
            at[j] += 1;
            let base = at[j];
            for (o, a) in at[j + 1..].iter_mut().enumerate() {
                *a = base + 1 + o;
            }
        }
    }
    let Some(mut pick) = pick else { return false };
    pick.sort_unstable_by(|a, b| b.cmp(a));
    let mut cards: Vec<Card> = pick.iter().map(|&i| s.deck.remove(i)).collect();
    cards.reverse();
    let old = std::mem::take(&mut s.caravans[track].cards);
    for p in old {
        s.deck.insert(0, p.card);
        for f in p.faces {
            s.deck.insert(0, f);
        }
    }
    s.caravans[track].cards = cards.into_iter().map(|card| rules::Placed { card, faces: Vec::new() }).collect();
    true
}

/// The games scripts asked for (ShowCaravanMenu), opened while playing (after the
/// conversation that asked closed).
fn scripts_open(script: Option<ResMut<ScriptState>>, state: Res<State<PlayState>>, mut open: MessageWriter<OpenCaravan>) {
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    if rt.game.caravan_requests.is_empty() || *state.get() != PlayState::Playing {
        return;
    }
    if let Some(r) = rt.game.caravan_requests.pop() {
        open.write(OpenCaravan(r));
    }
    rt.game.caravan_requests.clear();
}

fn seed(opponent: FormId, now: f32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ ((opponent.0 as u64) << 20) ^ now.to_bits() as u64
}

/// The currencies other than caps a bet may use [documented: `HelpCaravanBetting`; the
/// FalloutNV.esm MISC records NCRMoney5, NCRMoney20, NCRMoney100, LegionMoney1 (Legion
/// Denarius) and LegionMoney25 (Legion Aureus); the mangled denarius is no currency], and
/// the caravan money (CMNY) records of the same notes and coins, MoneyNCR5, MoneyNCR20,
/// MoneyNCR100, MoneyLegion1 and MoneyLegion25, which are the ones the world's
/// inventories hold [observed: FalloutNV.esm; `fnv_sim::forms::Item::money`].
pub const CURRENCY: [FormId; 10] = [
    FormId(0x0013_A4D6),
    FormId(0x0013_A4D7),
    FormId(0x0013_A4D8),
    FormId(0x0013_7B9D),
    FormId(0x0013_A4D9),
    FormId(0x0017_6AC6),
    FormId(0x0017_6AC8),
    FormId(0x0017_6AC9),
    FormId(0x0017_6AC4),
    FormId(0x0017_6AC7),
];

/// What one side holds to bet: its caps, and each currency it carries as (item, count,
/// value in caps).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Purse {
    pub caps: u32,
    pub notes: Vec<(FormId, u32, u32)>,
}

impl Purse {
    /// Caps and the notes' and coins' worth.
    pub fn worth(&self) -> u32 {
        self.caps.saturating_add(self.notes.iter().map(|&(_, n, v)| n.saturating_mul(v)).sum::<u32>())
    }
}

/// How an amount is paid from a purse (module notes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Payment {
    pub caps: u32,
    pub notes: Vec<(FormId, u32)>,
    /// Caps given back for the last note's or coin's overpay.
    pub change: u32,
    /// What could not be paid (the purse was short).
    pub short: u32,
}

/// Pay `amount` from `purse`: caps first, then notes and coins from the least valued up,
/// as many of each as the rest needs; the overpay of the last comes back as change.
pub fn pay_plan(purse: &Purse, amount: u32) -> Payment {
    let caps = purse.caps.min(amount);
    let mut rest = amount - caps;
    let mut notes: Vec<(FormId, u32, u32)> = purse.notes.iter().filter(|n| n.1 > 0 && n.2 > 0).copied().collect();
    notes.sort_by_key(|&(id, _, v)| (v, id.0));
    let mut out = Payment { caps, ..Default::default() };
    for (id, count, value) in notes {
        if rest == 0 {
            break;
        }
        let n = count.min(rest.div_ceil(value));
        out.notes.push((id, n));
        let paid = n * value;
        if paid >= rest {
            out.change = paid - rest;
            rest = 0;
        } else {
            rest -= paid;
        }
    }
    out.short = rest;
    out
}

/// The caps and currency of `holders` (an actor and its merchant container) [hypothesis:
/// the container's as barter counts it, menu/model.rs `Trade::stock`].
fn purse_of(world: &mut fnv_sim::World<'_>, forms: &fnv_sim::forms::FormStore, holders: &[FormId]) -> Purse {
    let mut count = |h: FormId, i: FormId| world.item_count(h, i).unwrap_or(0).max(0) as u32;
    let caps = holders.iter().map(|&h| count(h, CAPS)).sum();
    let mut notes = Vec::new();
    for c in CURRENCY {
        let n: u32 = holders.iter().map(|&h| count(h, c)).sum();
        let v = forms.item(c).and_then(|it| it.worth()).unwrap_or(0).max(0) as u32;
        if n > 0 && v > 0 {
            notes.push((c, n, v));
        }
    }
    Purse { caps, notes }
}

/// Take `amount` from `holders` (in that order) by [`pay_plan`]; the change goes to the
/// first. Returns the payment for the log.
fn pay(world: &mut fnv_sim::World<'_>, forms: &fnv_sim::forms::FormStore, holders: &[FormId], amount: u32) -> Payment {
    let plan = pay_plan(&purse_of(world, forms, holders), amount);
    let mut take = |item: FormId, mut n: u32| {
        for &h in holders {
            let have = world.item_count(h, item).unwrap_or(0).max(0) as u32;
            let k = have.min(n);
            if k > 0 {
                let _ = world.remove_item(h, item, k as i32);
                n -= k;
            }
        }
    };
    take(CAPS, plan.caps);
    for &(id, n) in &plan.notes {
        take(id, n);
    }
    if plan.change > 0 {
        if let Some(&first) = holders.first() {
            let _ = world.add_item(first, CAPS, plan.change as i32);
        }
    }
    plan
}

/// A payment for the log: "54 caps", "18 caps, 3 x 0x0013A4D7 (change 2 caps)".
fn payment_text(p: &Payment, forms: &fnv_sim::forms::FormStore) -> String {
    let mut parts = vec![format!("{} caps", p.caps)];
    parts.extend(p.notes.iter().map(|&(id, n)| format!("{n} x {}", crate::menu::model::record_name(forms, id))));
    let mut t = parts.join(", ");
    if p.change > 0 {
        t.push_str(&format!(" (change {} caps)", p.change));
    }
    if p.short > 0 {
        t.push_str(&format!(" ({} short)", p.short));
    }
    t
}

/// The caps and currency an actor can bet: its own and its merchant container's
/// (caravan.md §3).
fn caps_of(sim: &mut SimState, actor: FormId) -> (u32, Option<FormId>) {
    let stock = sim.refs.get(actor).and_then(|p| p.merchant_container);
    let holders: Vec<FormId> = std::iter::once(actor).chain(stock).collect();
    (purse_of(&mut sim.world, sim.forms, &holders).worth(), stock)
}

/// The line shown when the menu does not open [hypothesis: the words are NVForever's].
pub fn refusal_line(owned: usize) -> String {
    trf("You need at least {n} Caravan cards to play (you have {owned}).", &[("n", &MIN_DECK), ("owned", &owned)])
}

#[allow(clippy::too_many_arguments)]
fn open(
    mut requests: MessageReader<OpenCaravan>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut screen: ResMut<CaravanScreen>,
    paused: Res<Paused>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    aid: Res<CaravanAid>,
    time: AidTime,
    (mut stats, mut corner, mut sounds, bindings): (ResMut<CaravanStats>, Option<ResMut<crate::corner_messages::CornerMessages>>, MessageWriter<UiSound>, Res<crate::bindings::Bindings>),
) {
    let Some(OpenCaravan(r)) = requests.read().last().copied() else { return };
    stats.asked += 1;
    if *state.get() != PlayState::Playing || screen.0.is_some() || paused.0 {
        info!("caravan: request against {} ignored, the player is not in the world", r.opponent);
        return;
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else {
        warn!("caravan: scripts are not running; the game needs the game's rules");
        return;
    };
    let Some(deck_def) = rt.game.data.caravan_decks.get(&r.deck).cloned() else {
        warn!("caravan: {} is not a Caravan deck", r.deck);
        return;
    };
    let owned = rules::owned(&rt.game);
    if owned.len() < MIN_DECK {
        stats.refused += 1;
        let line = refusal_line(owned.len());
        info!("caravan: refused against {}: {} cards owned: on screen: {line:?}", r.opponent, owned.len());
        if let Some(c) = corner.as_deref_mut() {
            c.push(line.into());
        }
        sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Refused });
        return;
    }
    stats.opened += 1;
    let now = time.elapsed_secs();
    let mut rng = ChaCha8Rng::seed_from_u64(aid.seed.unwrap_or_else(|| seed(r.opponent, now)));
    let opponent_deck = rules::cards_of(&rt.game, &deck_def.cards);
    let skill = rules::skill(&opponent_deck);
    // The opponent's name as shown everywhere (`SimState::ref_name`: SetActorFullName,
    // the template's name).
    let base = sim.world.get(r.opponent).map(|s| s.base).unwrap_or(r.opponent);
    let opponent_name = sim.ref_name(Some(&rt.game), r.opponent.0).or_else(|| sim.name(base)).or_else(|| sim.name(r.opponent)).as_deref().unwrap_or(tr("Opponent")).to_string();
    let forms = sim.forms;
    let purse = purse_of(&mut sim.world, forms, &[FormId::PLAYER_REF]);
    let funds = purse.worth();
    let (opponent_funds, _) = caps_of(&mut sim, r.opponent);
    let bet = Bet::new(funds, opponent_funds, r.max_bet_share);
    let mut textures = HashMap::new();
    let mut card_ranks = HashMap::new();
    for f in owned.iter().chain(deck_def.cards.iter()) {
        if let Some(d) = rt.game.data.caravan_cards.get(f) {
            textures.insert(*f, (d.face.clone(), d.back.clone()));
            card_ranks.insert(*f, d.rank);
        }
    }
    let (better, better_source) = rules::BetterCaravanConfig::load_from_game(&rt.game);
    let better_keys = BetterCaravanKeys::from_config(&better);
    if better.debug {
        info!(
            "caravan [BetterCaravan debug]: loaded from {:?}: ai_fixes={}, improved_ai={}, preview={}, highlight_winning={}, mod_cards={:?}x{}, view_npc_cards={}, keys={:?}",
            better_source,
            better.ai_fixes,
            better.improved_ai,
            better.preview_move_result,
            better.highlight_winning_caravans,
            better.mod_card_mode,
            better.mod_card_count,
            better.view_npc_cards,
            better_keys
        );
    }
    let deck = rules::saved_deck(&rt.game);
    let record = rt.game.player.caravan.records.get(&r.opponent).copied().unwrap_or_default();
    info!(
        "caravan: open against {opponent_name} ({}): deck {:?} ({}, {} cards, skill {skill:.2}, difficulty {} not used), bid {} of {opponent_funds} caps at {:.2}; the player has {funds} caps ({} in caps, {} in NCR dollars and Legion coins), {} cards owned, a saved deck of {}",
        r.opponent,
        deck_def.name,
        r.deck,
        opponent_deck.len(),
        r.difficulty,
        bet.bid,
        r.max_bet_share,
        purse.caps,
        funds - purse.caps,
        owned.len(),
        deck.len()
    );
    let _ = rng.next_u32();
    rt.game.open_menu(MENU_CARAVAN);
    let mut s = Session {
        opponent: r.opponent,
        opponent_name,
        deck_form: r.deck,
        opponent_deck,
        skill,
        stage: Stage::Bet,
        bet,
        owned,
        deck,
        cursor: 0,
        game: None,
        hand: 0,
        pick: Pick::Hand,
        forfeit_armed: false,
        record,
        status: None,
        help: None,
        queued_help: Vec::new(),
        think_until: now,
        over_at: None,
        leaving: None,
        staked: false,
        settled: false,
        auto: false,
        textures,
        card_ranks,
        better,
        better_keys,
        rng,
        pvp: None,
        outgoing: Vec::new(),
    };
    s.show_help(rt, rules::Help::Betting, &bindings);
    screen.0 = Some(s);
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Opened });
    next.set(PlayState::Menu);
}

/// Resolve keyboard/wheel inputs for `stage`, including optional BetterCaravan
/// directional keys (`sKeyUp`, `sKeyDown`, `sKeyLeft`, `sKeyRight`). When `better_keys`
/// has all fields `None` (INI absent), produces the exact vanilla inputs [design].
pub(crate) fn stage_inputs(stage: Stage, better_keys: &BetterCaravanKeys, just_pressed: impl Fn(KeyCode) -> bool, any_pressed: bool, wheel_y: f32) -> Vec<CaravanInput> {
    let mut out = Vec::new();
    let send = |out: &mut Vec<CaravanInput>, k: KeyCode, i: CaravanInput| {
        if just_pressed(k) {
            out.push(i);
        }
    };
    let send_extra = |out: &mut Vec<CaravanInput>, extra: Option<KeyCode>, existing: &[KeyCode], i: CaravanInput| {
        if extra.is_some_and(|k| !existing.contains(&k) && just_pressed(k)) {
            out.push(i);
        }
    };
    const DECK_VANILLA_KEYS: &[KeyCode] = &[KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyF, KeyCode::Escape, KeyCode::ArrowLeft, KeyCode::ArrowRight];
    const PLAY_VANILLA_KEYS: &[KeyCode] = &[KeyCode::KeyW, KeyCode::KeyQ, KeyCode::KeyE, KeyCode::KeyR, KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::KeyA, KeyCode::KeyD];
    match stage {
        Stage::Bet => {
            send(&mut out, KeyCode::KeyW, CaravanInput::AutoMatch);
            send(&mut out, KeyCode::KeyA, CaravanInput::Raise);
            send(&mut out, KeyCode::KeyF, CaravanInput::Accept);
            send(&mut out, KeyCode::KeyR, CaravanInput::Exit);
            send(&mut out, KeyCode::Escape, CaravanInput::Exit);
        }
        Stage::Deck => {
            send(&mut out, KeyCode::KeyW, CaravanInput::Add);
            send_extra(&mut out, better_keys.up, DECK_VANILLA_KEYS, CaravanInput::Add);
            send(&mut out, KeyCode::KeyA, CaravanInput::Remove);
            send_extra(&mut out, better_keys.down, DECK_VANILLA_KEYS, CaravanInput::Remove);
            send(&mut out, KeyCode::KeyS, CaravanInput::Randomize);
            send(&mut out, KeyCode::KeyF, CaravanInput::PlayDeck);
            send(&mut out, KeyCode::Escape, CaravanInput::Exit);
            send(&mut out, KeyCode::ArrowLeft, CaravanInput::Step(-1));
            send_extra(&mut out, better_keys.left, DECK_VANILLA_KEYS, CaravanInput::Step(-1));
            send(&mut out, KeyCode::ArrowRight, CaravanInput::Step(1));
            send_extra(&mut out, better_keys.right, DECK_VANILLA_KEYS, CaravanInput::Step(1));
            if wheel_y != 0.0 {
                out.push(CaravanInput::Step(if wheel_y > 0.0 { -1 } else { 1 }));
            }
        }
        Stage::Play => {
            send(&mut out, KeyCode::KeyW, CaravanInput::Select);
            send(&mut out, KeyCode::KeyQ, CaravanInput::Discard);
            send(&mut out, KeyCode::KeyE, CaravanInput::DiscardTrack);
            send(&mut out, KeyCode::KeyR, CaravanInput::Cancel);
            send(&mut out, KeyCode::ArrowLeft, CaravanInput::Step(-1));
            send(&mut out, KeyCode::ArrowRight, CaravanInput::Step(1));
            send(&mut out, KeyCode::KeyA, CaravanInput::Step(-1));
            send(&mut out, KeyCode::KeyD, CaravanInput::Step(1));
            send_extra(&mut out, better_keys.left, PLAY_VANILLA_KEYS, CaravanInput::Step(-1));
            send_extra(&mut out, better_keys.right, PLAY_VANILLA_KEYS, CaravanInput::Step(1));
            send_extra(&mut out, better_keys.up, PLAY_VANILLA_KEYS, CaravanInput::StepVertical(-1));
            send_extra(&mut out, better_keys.down, PLAY_VANILLA_KEYS, CaravanInput::StepVertical(1));
            if wheel_y != 0.0 {
                out.push(CaravanInput::Step(if wheel_y > 0.0 { -1 } else { 1 }));
            }
        }
        Stage::Results => {
            if any_pressed {
                out.push(CaravanInput::Continue);
            }
        }
    }
    out
}

fn keys(keys: crate::pad::ActionButtons<KeyCode>, wheel: Res<AccumulatedMouseScroll>, screen: Res<CaravanScreen>, mut out: MessageWriter<CaravanInput>) {
    let keys = keys.snapshot();
    let Some(s) = screen.0.as_ref() else { return };
    if s.leaving.is_some() {
        return;
    }
    // A help message closes on its own keys; the stage's other keys still act ([design]: a forfeit pressed under the opening's help was lost), and `apply` closes
    // the message before acting.
    let help = s.help.is_some();
    const CLOSE: [KeyCode; 4] = [KeyCode::KeyE, KeyCode::Escape, KeyCode::Tab, KeyCode::Enter];
    if help && keys.any_just_pressed(CLOSE) {
        out.write(CaravanInput::CloseHelp);
        return;
    }
    // Under a help message its closing keys only close it (above), and no key counts as
    // the results' "any key".
    let any_pressed = !help && keys.get_just_pressed().next().is_some();
    for cmd in stage_inputs(s.stage, &s.better_keys, |k| keys.just_pressed(k) && !(help && CLOSE.contains(&k)), any_pressed, wheel.delta.y) {
        out.write(cmd);
    }
}

type Clicked<'a> = (&'a PointerState, AnyOf<(&'a screen::CaravanButton, &'a crate::lockpick::screen::LockButton)>);

fn buttons(mut screen: ResMut<CaravanScreen>, pressed: Query<Clicked, Changed<PointerState>>, mouse: crate::pad::ActionButtons<MouseButton>, mut out: MessageWriter<CaravanInput>) {
    let mouse = mouse.snapshot();
    let Some(s) = screen.0.as_mut() else { return };
    if s.stage == Stage::Results && s.help.is_none() && mouse.just_pressed(MouseButton::Left) {
        out.write(CaravanInput::Continue);
        return;
    }
    for (i, (b, help)) in &pressed {
        if let (PointerState::Hovered, Some(screen::CaravanButton(CaravanInput::Place(n)))) = (i, b) {
            if s.better.preview_move_result && s.stage == Stage::Play {
                match &mut s.pick {
                    Pick::Place { moves, at } if *n < moves.len() && *at != *n => *at = *n,
                    Pick::Track { tracks, at } if *n < tracks.len() && *at != *n => *at = *n,
                    _ => {}
                }
            }
        }
        if *i != PointerState::Pressed {
            continue;
        }
        if let Some(b) = b {
            out.write(b.0);
        }
        if help.is_some_and(|h| h.0 == crate::lockpick::LockpickInput::CloseHelp) {
            out.write(CaravanInput::CloseHelp);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply(
    mut input: MessageReader<CaravanInput>,
    mut screen: ResMut<CaravanScreen>,
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    time: AidTime,
    mut stats: ResMut<CaravanStats>,
    mut sounds: MessageWriter<UiSound>,
    (bindings, mut commands): (Res<crate::bindings::Bindings>, Commands),
) {
    let now = time.elapsed_secs();
    let sound = |sounds: &mut MessageWriter<UiSound>, event| {
        sounds.write(UiSound { menu: UiMenu::Caravan, event });
    };
    for &cmd in input.read() {
        let Some(s) = screen.0.as_mut() else { return };
        let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
        if cmd == CaravanInput::CloseHelp {
            if s.help.take().is_some() {
                info!("caravan: help message closed");
                if !s.queued_help.is_empty() {
                    let next = s.queued_help.remove(0);
                    s.show_help(rt, next, &bindings);
                }
            }
            continue;
        }
        if s.leaving.is_some() {
            continue;
        }
        if s.help.is_some() {
            // An action under a help message closes it and still acts; a message queued
            // after it comes up in its place.
            s.help = None;
            info!("caravan: help message closed by {cmd:?}");
            if !s.queued_help.is_empty() {
                let next = s.queued_help.remove(0);
                s.show_help(rt, next, &bindings);
            }
        }
        match (s.stage, cmd) {
            (Stage::Bet, CaravanInput::AutoMatch | CaravanInput::Raise | CaravanInput::Accept) if s.pvp.is_some() => {
                pvp_bet(s, rt, cmd, &mut sounds, &bindings);
            }
            (Stage::Bet, CaravanInput::AutoMatch) => {
                if s.bet.auto_match() {
                    sound(&mut sounds, UiEvent::Value { up: true });
                }
            }
            (Stage::Bet, CaravanInput::Raise) => {
                if s.bet.raise() {
                    sound(&mut sounds, UiEvent::Value { up: true });
                }
            }
            (Stage::Bet, CaravanInput::Accept) => {
                if !s.bet.can_accept() {
                    sound(&mut sounds, UiEvent::Refused);
                    continue;
                }
                info!("caravan: bet accepted: ante {} (pot {})", s.bet.ante, s.bet.pot());
                s.stage = Stage::Deck;
                s.status = None;
                sound(&mut sounds, UiEvent::Picked);
                s.show_help(rt, rules::Help::Deck, &bindings);
            }
            (Stage::Bet | Stage::Deck, CaravanInput::Exit) => {
                s.tell_left();
                s.begin_leaving(now, "the player left before the game")
            }
            (Stage::Deck, CaravanInput::Step(n)) => {
                let len = s.owned.len() as i32;
                let c = (s.cursor as i32 + n).clamp(0, (len - 1).max(0)) as usize;
                if c != s.cursor {
                    s.cursor = c;
                    sound(&mut sounds, UiEvent::Focus);
                }
            }
            (Stage::Deck, CaravanInput::CursorTo(i)) if i < s.owned.len() => {
                if i != s.cursor {
                    s.cursor = i;
                    sound(&mut sounds, UiEvent::Focus);
                }
            }
            (Stage::Deck, CaravanInput::Add) => match s.owned.get(s.cursor).copied() {
                Some(f) if !s.in_deck(f) => {
                    s.deck.push(f);
                    sound(&mut sounds, UiEvent::Picked);
                    s.cursor = (s.cursor + 1).min(s.owned.len().saturating_sub(1));
                }
                _ => sound(&mut sounds, UiEvent::Refused),
            },
            (Stage::Deck, CaravanInput::Remove) => match s.owned.get(s.cursor).copied() {
                Some(f) if s.in_deck(f) => {
                    s.deck.retain(|&d| d != f);
                    sound(&mut sounds, UiEvent::Picked);
                }
                _ => sound(&mut sounds, UiEvent::Refused),
            },
            (Stage::Deck, CaravanInput::Randomize) => {
                s.deck = rules::randomize(&s.owned, &mut s.rng);
                info!("caravan: random deck of {} cards", s.deck.len());
                sound(&mut sounds, UiEvent::Shuffled);
            }
            (Stage::Deck, CaravanInput::PlayDeck) => {
                if s.deck.len() < MIN_DECK {
                    s.status = Some(trf("Your Caravan deck needs at least {n} cards.", &[("n", &MIN_DECK)]));
                    sound(&mut sounds, UiEvent::Refused);
                    continue;
                }
                if s.pvp.is_some() {
                    send_deck(s, rt, &mut sim, &mut sounds);
                    continue;
                }
                start_game(s, rt, &mut sim, now, &bindings);
                stats.games += 1;
                sound(&mut sounds, UiEvent::Accepted);
            }
            (Stage::Play, CaravanInput::Tips) => {
                set_tips(!tips());
                info!("caravan: tips {}", if tips() { "on" } else { "off" });
                commands.queue(crate::settings::keep);
                sound(&mut sounds, UiEvent::Value { up: tips() });
            }
            (Stage::Play, CaravanInput::Forfeit) => forfeit(s, rt, &mut sim, now, &mut stats, &mut sounds),
            (Stage::Play, CaravanInput::Cancel) => match s.pick {
                Pick::Place { .. } | Pick::Track { .. } => {
                    s.pick = Pick::Hand;
                    sound(&mut sounds, UiEvent::Back);
                }
                Pick::Hand if s.game.as_ref().is_some_and(|g| g.phase != Phase::Over) => {
                    if s.forfeit_armed {
                        forfeit(s, rt, &mut sim, now, &mut stats, &mut sounds);
                    } else {
                        s.forfeit_armed = true;
                        s.status = Some(trf("Press {key} again to forfeit the game.", &[("key", &s.hint(&[KeyCode::KeyR]))]));
                    }
                }
                _ => {}
            },
            (Stage::Play, cmd) if s.players_turn() => {
                if cmd != CaravanInput::Cancel && s.forfeit_armed {
                    s.forfeit_armed = false;
                    s.status = None;
                }
                player_input(s, rt, &mut sim, cmd, now, &mut stats, &mut sounds, &bindings);
            }
            (Stage::Results, CaravanInput::Continue) => s.begin_leaving(now, "the results were seen"),
            _ => {}
        }
    }
}

/// The ante taken, the deck saved and both decks dealt.
fn start_game(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, now: f32, bindings: &crate::bindings::Bindings) {
    rt.game.player.caravan.deck = s.deck.clone();
    let ante = s.bet.ante;
    let forms = sim.forms;
    let paid = with_world(rt, sim, |rt| pay(&mut rt.game.world, forms, &[FormId::PLAYER_REF], ante));
    info!("caravan: the player's ante {ante} paid with {}", payment_text(&paid, forms));
    s.staked = true;
    let player_forms = if s.better.mod_card_count > 0 {
        let modified = rules::apply_deck_mod(&s.deck, &s.owned, s.better.mod_card_mode, s.better.mod_card_count, &mut s.rng);
        if s.better.debug {
            info!(
                "caravan [BetterCaravan debug]: deck mod {:?} (count {}): {} -> {} cards",
                s.better.mod_card_mode,
                s.better.mod_card_count,
                s.deck.len(),
                modified.len()
            );
        }
        modified
    } else {
        s.deck.clone()
    };
    let player = rules::cards_of(&rt.game, &player_forms);
    let game = Game::new(player, s.opponent_deck.clone(), &mut s.rng);
    info!("caravan: game {} against {}: the player's deck {} cards, the opponent's {} (skill {:.2}); ante {ante} taken", s.record.won + s.record.lost + 1, s.opponent_name, player_forms.len(), s.opponent_deck.len(), s.skill);
    s.game = Some(game);
    s.stage = Stage::Play;
    s.status = None;
    s.hand = 0;
    s.pick = Pick::Hand;
    s.think_until = now + think(&mut s.rng);
    s.show_help(rt, rules::Help::Starting, bindings);
}

/// A caps amount as the world's item count: never more than it can hold.
fn caps_i32(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The caps the player carries (the live world is the sim's).
fn player_caps(sim: &mut SimState) -> u32 {
    sim.world.item_count(FormId::PLAYER_REF, CAPS).unwrap_or(0).max(0) as u32
}

impl Session {
    /// Tell the other player, once, that this player left or gave up.
    fn tell_left(&mut self) {
        if let Some(p) = self.pvp.as_mut().filter(|p| !p.told) {
            p.told = true;
            self.outgoing.push(PvpOut::Forfeit);
        }
    }
}

/// What goes to the other player, sent on (the co-op layer takes it from [`PvpWire`]).
fn flush_out(mut screen: ResMut<CaravanScreen>, mut wire: ResMut<PvpWire>) {
    if let Some(s) = screen.0.as_mut().filter(|s| !s.outgoing.is_empty()) {
        wire.out.append(&mut s.outgoing);
    }
}

/// What [`open_pvp`] reads beside the screen and the scripts.
type OpenPvpRes<'w> = (ResMut<'w, CaravanStats>, Option<ResMut<'w, crate::corner_messages::CornerMessages>>, MessageWriter<'w, UiSound>, Res<'w, crate::bindings::Bindings>, ResMut<'w, SimState>);

/// The menu against another player, asked for by `crate::coop_social`: at the bet, the
/// stake to agree ([`crate::stake`]). It waits while the player is not in the world.
#[allow(clippy::too_many_arguments)]
fn open_pvp(
    mut wire: ResMut<PvpWire>,
    state: Res<State<PlayState>>,
    mut next: ResMut<NextState<PlayState>>,
    mut screen: ResMut<CaravanScreen>,
    paused: Res<Paused>,
    mut script: Option<ResMut<ScriptState>>,
    time: AidTime,
    (mut stats, mut corner, mut sounds, bindings, mut sim): OpenPvpRes,
) {
    if wire.open.is_none() || *state.get() != PlayState::Playing || screen.0.is_some() || paused.0 {
        return;
    }
    let Some(o) = wire.open.take() else { return };
    stats.asked += 1;
    let refuse = |wire: &mut PvpWire, why: &str| {
        info!("caravan: the game against {} (a player) cannot open: {why}", o.name);
        wire.out.push(PvpOut::Forfeit);
    };
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else {
        refuse(&mut wire, "scripts are not running");
        return;
    };
    let owned = rules::owned(&rt.game);
    if owned.len() < MIN_DECK {
        stats.refused += 1;
        if let Some(c) = corner.as_deref_mut() {
            c.push(refusal_line(owned.len()).into());
        }
        sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Refused });
        refuse(&mut wire, &format!("{} cards owned", owned.len()));
        return;
    }
    stats.opened += 1;
    let now = time.elapsed_secs();
    let mut textures = HashMap::new();
    let mut card_ranks = HashMap::new();
    for f in &owned {
        if let Some(d) = rt.game.data.caravan_cards.get(f) {
            textures.insert(*f, (d.face.clone(), d.back.clone()));
            card_ranks.insert(*f, d.rank);
        }
    }
    let deck = rules::saved_deck(&rt.game);
    let funds = player_caps(&mut sim);
    let stake = crate::stake::Stake::new(o.leads, funds, [o.mate]);
    wire.out.push(PvpOut::Bet { funds, offer: None, agreed: false });
    info!("caravan: open against {} (a player, {}): {} cards owned, a saved deck of {}; {}; the player has {funds} caps to stake", o.name, o.reference, owned.len(), deck.len(), if o.leads { "this player deals and proposes the stake" } else { "the other deals and proposes the stake" });
    rt.game.open_menu(MENU_CARAVAN);
    let status = if o.leads { tr("Set a stake with Raise, then Accept. A stake of 0 plays for nothing.").to_string() } else { trf("Waiting for {name} to offer a stake.", &[("name", &o.name)]) };
    let mut s = Session {
        opponent: o.reference,
        opponent_name: o.name.clone(),
        deck_form: FormId(0),
        opponent_deck: Vec::new(),
        skill: 0.0,
        stage: Stage::Bet,
        bet: stake.as_bet(),
        owned,
        deck,
        cursor: 0,
        game: None,
        hand: 0,
        pick: Pick::Hand,
        forfeit_armed: false,
        record: Record::default(),
        status: Some(status),
        help: None,
        queued_help: Vec::new(),
        think_until: now,
        over_at: None,
        leaving: None,
        staked: false,
        settled: false,
        auto: false,
        textures,
        card_ranks,
        better: Default::default(),
        better_keys: Default::default(),
        rng: ChaCha8Rng::seed_from_u64(o.seed ^ 0x5EED),
        pvp: Some(Pvp { mate: o.mate, leads: o.leads, seed: o.seed, mine: None, theirs: None, stake, held: 0, told: false, told_at: None, queued: Vec::new() }),
        outgoing: Vec::new(),
    };
    s.show_help(rt, rules::Help::Betting, &bindings);
    wire.playing = Some(o.mate);
    screen.0 = Some(s);
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Opened });
    next.set(PlayState::Menu);
}

/// Auto Match, Raise and Accept at the bet against another player ([`crate::stake`]).
fn pvp_bet(s: &mut Session, rt: &mut crate::script::Runtime, cmd: CaravanInput, sounds: &mut MessageWriter<UiSound>, bindings: &crate::bindings::Bindings) {
    let name = s.opponent_name.clone();
    let Some(p) = s.pvp.as_mut() else { return };
    let was = p.stake.agreed;
    let event = match cmd {
        CaravanInput::AutoMatch => p.stake.auto_match().then_some(UiEvent::Value { up: true }),
        CaravanInput::Raise => p.stake.raise().then_some(UiEvent::Value { up: true }),
        CaravanInput::Accept => Some(match p.stake.accept() {
            Some(o) => {
                // The inviter agreeing with the other's offer decides the stake, and says so.
                s.outgoing.push(PvpOut::Bet { funds: p.stake.funds, offer: Some(o), agreed: p.stake.agreed.is_some() });
                info!("caravan: the player offers {name} a stake of {o} caps");
                UiEvent::Picked
            }
            None => UiEvent::Refused,
        }),
        _ => None,
    };
    let (agreed, sent) = (p.stake.agreed, p.stake.sent);
    s.bet = p.stake.as_bet();
    if let Some(event) = event {
        sounds.write(UiSound { menu: UiMenu::Caravan, event });
    }
    if was.is_none() && agreed.is_some() {
        stake_agreed(s, rt, bindings);
    } else if let (Some(o), CaravanInput::Accept, None) = (sent, cmd, agreed) {
        s.status = Some(trf("You offered {n} caps. Waiting for {name}.", &[("n", &o), ("name", &name)]));
    }
}

/// The stake agreed: on to the deck builder.
fn stake_agreed(s: &mut Session, rt: &mut crate::script::Runtime, bindings: &crate::bindings::Bindings) {
    let ante = s.pvp.as_ref().and_then(|p| p.stake.agreed).unwrap_or(0);
    info!("caravan: stake agreed with {}: {ante} caps each (pot {})", s.opponent_name, ante.saturating_mul(2));
    s.stage = Stage::Deck;
    s.status = Some(match ante {
        0 => tr("No stake. Build your deck, then Play Caravan.").to_string(),
        _ => trf("Stake agreed: {n} caps each. Build your deck, then Play Caravan; your stake is held from then on.", &[("n", &ante)]),
    });
    s.show_help(rt, rules::Help::Deck, bindings);
}

/// Play Caravan against another player: the stake held, the deck sent. The game is dealt
/// ([`pvp_step`]) once the other's deck is in as well.
fn send_deck(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, sounds: &mut MessageWriter<UiSound>) {
    let name = s.opponent_name.clone();
    let deck = s.deck.clone();
    // The stake agreed is held in full or the deck stays unsent: the other game pays its winner
    // from the stake this one holds, so a smaller hold would make caps [design].
    let agreed = s.pvp.as_ref().filter(|p| p.mine.is_none()).map_or(0, |p| p.stake.agreed.unwrap_or(0));
    if agreed > player_caps(sim) {
        s.status = Some(trf("You no longer hold the {n} caps of the stake.", &[("n", &agreed)]));
        return;
    }
    let Some(p) = s.pvp.as_mut().filter(|p| p.mine.is_none()) else { return };
    let ante = agreed;
    if ante > 0 {
        with_world(rt, sim, |rt| {
            let _ = rt.game.world.remove_item(FormId::PLAYER_REF, CAPS, caps_i32(ante));
        });
        p.held = ante;
        s.staked = true;
        info!("caravan: the player's stake of {ante} caps held; the player has {} caps", player_caps(sim));
    }
    p.mine = Some(deck.clone());
    rt.game.player.caravan.deck = deck.clone();
    info!("caravan: the player's deck of {} cards sent to {name}", deck.len());
    s.outgoing.push(PvpOut::Deck(deck));
    s.status = Some(trf("Waiting for {name} to build a deck.", &[("name", &name)]));
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Accepted });
}

/// What the other player sent: its stake, deck, moves and leaving; the game dealt once both
/// decks are in.
#[allow(clippy::too_many_arguments)]
fn pvp_step(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, inbox: Vec<PvpIn>, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>, bindings: &crate::bindings::Bindings) {
    if let Some(p) = s.pvp.as_mut().filter(|p| p.told && p.told_at.is_none()) {
        p.told_at = Some(now);
    }
    // A deck this load order cannot play (cards it has no record of, fewer than a deck needs)
    // is no honest deck: that player gave up [design].
    let inbox: Vec<PvpIn> = inbox
        .into_iter()
        .map(|m| match m {
            PvpIn::Deck(d) if d.iter().filter(|f| rt.game.data.caravan_cards.contains_key(f)).count() < MIN_DECK || d.iter().any(|f| !rt.game.data.caravan_cards.contains_key(f)) => {
                warn!("caravan: {}'s deck is not playable: the player gave up", s.opponent_name);
                PvpIn::Forfeit
            }
            m => m,
        })
        .collect();
    for m in inbox {
        match m {
            PvpIn::Bet { funds, offer, agreed } => {
                let name = s.opponent_name.clone();
                let Some(p) = s.pvp.as_mut() else { continue };
                let was = p.stake.agreed;
                p.stake.heard(p.mate, funds, offer, agreed);
                if let (true, Some(v)) = (was.is_none() && p.leads, p.stake.agreed) {
                    // The offer the inviter had out was matched: it announces the stake.
                    s.outgoing.push(PvpOut::Bet { funds: p.stake.funds, offer: Some(v), agreed: true });
                }
                info!("caravan: {name} has {funds} caps{}", offer.map_or(String::new(), |o| format!(" and offers a stake of {o}")));
                let settled_now = was.is_none() && p.stake.agreed.is_some();
                let open_offer = offer.filter(|_| p.stake.agreed.is_none());
                s.bet = p.stake.as_bet();
                if s.stage == Stage::Bet {
                    if let Some(o) = open_offer {
                        s.status = Some(trf("{name} offers {n} caps. Match and Accept to play, Raise to ask for more, or Exit.", &[("name", &name), ("n", &o)]));
                    }
                    if settled_now && s.leaving.is_none() {
                        stake_agreed(s, rt, bindings);
                    }
                }
            }
            PvpIn::Deck(d) => {
                info!("caravan: {}'s deck of {} cards came", s.opponent_name, d.len());
                for f in &d {
                    if let Some(c) = rt.game.data.caravan_cards.get(f) {
                        s.textures.entry(*f).or_insert((c.face.clone(), c.back.clone()));
                    }
                }
                if let Some(p) = s.pvp.as_mut() {
                    p.theirs = Some(d);
                }
            }
            PvpIn::Move(m) => {
                if s.game.is_none() {
                    // Heard before the deal (it came in the same batch as the deck, or this
                    // player has yet to press Play Caravan): kept, played once dealt.
                    match s.pvp.as_mut().filter(|p| p.queued.len() < QUEUED_MOVES) {
                        Some(p) => p.queued.push(m),
                        None => warn!("caravan: {}'s move before the deal dropped: {m:?}", s.opponent_name),
                    }
                } else if s.game.as_ref().is_some_and(|g| g.turn == OPPONENT && g.phase != Phase::Over) {
                    make_move(s, rt, sim, OPPONENT, m, now, stats, sounds, bindings);
                } else {
                    warn!("caravan: {}'s move came out of turn: {m:?}", s.opponent_name);
                }
            }
            // This player already gave up or left: both did, and each stake comes back.
            PvpIn::Forfeit if s.pvp.as_ref().is_some_and(|p| p.told && p.told_at.is_none_or(|t| now - t < CROSSING_SECONDS)) => abandoned_together(s, rt, sim, stats),
            PvpIn::Forfeit => match s.game.as_mut() {
                Some(g) if g.phase != Phase::Over => {
                    g.forfeit(OPPONENT);
                    info!("caravan: {} forfeits", s.opponent_name);
                    settle(s, rt, sim, PLAYER, End::Forfeit, now, stats, sounds);
                }
                Some(_) => {}
                None if !s.settled => {
                    // Before the deal: a player whose deck was sent had its stake held, and
                    // leaving loses it; this player's own comes back.
                    s.settled = true;
                    let (held, theirs) = s.pvp.as_ref().map_or((0, 0), |p| (p.held, if p.theirs.is_some() { p.stake.agreed.unwrap_or(0).min(p.other_funds().unwrap_or(0)) } else { 0 }));
                    let back = held.saturating_add(theirs);
                    if back > 0 {
                        with_world(rt, sim, |rt| {
                            let _ = rt.game.world.add_item(FormId::PLAYER_REF, CAPS, caps_i32(back));
                        });
                    }
                    info!("caravan: {} left before the deal: the player's stake {held} back, theirs {theirs} won; the player has {} caps", s.opponent_name, player_caps(sim));
                    let name = s.opponent_name.clone();
                    s.status = Some(if theirs > 0 { trf("Your opponent gives up. You win {ante} caps.", &[("ante", &theirs)]) } else { trf("{name} left the game.", &[("name", &name)]) });
                    s.begin_leaving(now + END_SECONDS - LEAVE_SECONDS, "the other player left");
                }
                None => {}
            },
            PvpIn::Dropped => match s.game.as_mut() {
                Some(g) if g.phase != Phase::Over => {
                    g.forfeit(PLAYER);
                    // Tell the other game anyway: harmless if the link is dead, and when only
                    // this side thinks so, the other does not wait for ever.
                    s.tell_left();
                    info!("caravan: the connection was lost: the player forfeits");
                    settle(s, rt, sim, OPPONENT, End::Forfeit, now, stats, sounds);
                }
                Some(_) => {}
                None if !s.settled => {
                    s.settled = true;
                    s.tell_left();
                    let held = s.pvp.as_ref().map_or(0, |p| p.held);
                    info!("caravan: the connection was lost before the deal: the player's stake {held} lost; the player has {} caps", player_caps(sim));
                    s.status = Some(if held > 0 { trf("You forfeit. You lose {ante} caps.", &[("ante", &held)]) } else { tr("The connection was lost.").to_string() });
                    s.begin_leaving(now + END_SECONDS - LEAVE_SECONDS, "the connection was lost");
                }
                None => {}
            },
        }
    }
    deal_when_both_decks_are_in(s, rt, sim, now, stats, sounds, bindings);
}

/// The most moves of the other's kept for before the deal: the game is turn by turn, so one
/// is all a player can make before the reply; more is not honest play.
const QUEUED_MOVES: usize = 4;

/// Deals the game once both decks are in (whichever came last: a press of Play Caravan or
/// the other's deck), then plays what the other sent in the meantime. Tried every frame.
#[allow(clippy::too_many_arguments)]
fn deal_when_both_decks_are_in(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>, bindings: &crate::bindings::Bindings) {
    if s.stage != Stage::Deck || s.game.is_some() || s.settled || s.leaving.is_some() {
        return;
    }
    let Some(p) = s.pvp.as_mut() else { return };
    let (Some(mine), Some(theirs)) = (p.mine.clone(), p.theirs.clone()) else { return };
    let queued = std::mem::take(&mut p.queued);
    let game = deal_pvp(p.leads, rules::cards_of(&rt.game, &mine), rules::cards_of(&rt.game, &theirs), p.seed);
    info!("caravan: game against {} (a player): the player's deck {} cards, theirs {}; {} goes first", s.opponent_name, mine.len(), theirs.len(), if game.turn == PLAYER { "the player" } else { "the other" });
    s.game = Some(game);
    s.stage = Stage::Play;
    s.status = None;
    s.hand = 0;
    s.pick = Pick::Hand;
    s.think_until = now;
    stats.games += 1;
    s.show_help(rt, rules::Help::Starting, bindings);
    for m in queued {
        if s.game.as_ref().is_some_and(|g| g.turn == OPPONENT && g.phase != Phase::Over) {
            make_move(s, rt, sim, OPPONENT, m, now, stats, sounds, bindings);
        } else {
            warn!("caravan: {}'s move came out of turn: {m:?}", s.opponent_name);
        }
    }
}

/// How long after telling the other that this player left, the other's leave still counts as
/// crossing ours [design].
const CROSSING_SECONDS: f32 = 5.0;

/// Both players gave up (or left) at once, each telling the other as it did: neither wins,
/// so each takes its own stake back.
fn abandoned_together(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, stats: &mut CaravanStats) {
    let Some(p) = s.pvp.as_mut() else { return };
    let held = std::mem::take(&mut p.held);
    if held == 0 {
        return;
    }
    with_world(rt, sim, |rt| {
        let _ = rt.game.world.add_item(FormId::PLAYER_REF, CAPS, caps_i32(held));
    });
    if s.game.is_some() && s.settled {
        // The game was counted as lost with the stake.
        s.record.losses = s.record.losses.saturating_sub(u64::from(held));
        stats.net += i64::from(held);
    }
    info!("caravan: both players gave up: the player's stake {held} is back; the player has {} caps", player_caps(sim));
    s.status = Some(trf("You both gave up. Your {ante} caps are back.", &[("ante", &held)]));
}

/// A game between players over: each game pays its own player (the stake it took, and the
/// other's on a win), so both inventories agree; the record of this sitting.
fn settle_pvp(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, winner: usize, end: End, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>) {
    let ante = s.pvp.as_ref().and_then(|p| p.stake.agreed).unwrap_or(0);
    let held = s.pvp.as_ref().map_or(0, |p| p.held);
    // The winner's own stake back, and the loser's: what the loser can have held, no more
    // than this game held itself nor the caps the other said it had (a hostile announcement
    // of a stake cannot pay out more than was put up).
    let won = ante.min(held).min(s.pvp.as_ref().and_then(|p| p.other_funds()).unwrap_or(0));
    let paid = held.saturating_add(won);
    if winner == PLAYER && paid > 0 {
        with_world(rt, sim, |rt| {
            let _ = rt.game.world.add_item(FormId::PLAYER_REF, CAPS, caps_i32(paid));
        });
    }
    if winner == PLAYER {
        s.record.won += 1;
        s.record.winnings += u64::from(won);
        s.record.biggest_pot = s.record.biggest_pot.max(won);
        stats.won += 1;
        stats.net += i64::from(won);
    } else {
        s.record.lost += 1;
        s.record.losses += u64::from(held);
        stats.lost += 1;
        stats.net -= i64::from(held);
    }
    let with: &[(&str, &dyn std::fmt::Display)] = &[("ante", &ante)];
    let line = match (ante, winner, end) {
        (0, PLAYER, End::Sold) => tr("You sold two of three caravans. You win.").to_string(),
        (0, PLAYER, End::OutOfCards) => tr("Your opponent is out of cards. You win.").to_string(),
        (0, PLAYER, End::Forfeit) => tr("Your opponent gives up. You win.").to_string(),
        (0, _, End::Sold) => tr("Your opponent sold two of three caravans. You lose.").to_string(),
        (0, _, End::OutOfCards) => tr("You are out of cards. You lose.").to_string(),
        (0, _, End::Forfeit) => tr("You forfeit. You lose.").to_string(),
        (_, PLAYER, End::Sold) => trf("You sold two of three caravans and win {ante} caps.", with),
        (_, PLAYER, End::OutOfCards) => trf("Your opponent is out of cards. You win {ante} caps.", with),
        (_, PLAYER, End::Forfeit) => trf("Your opponent gives up. You win {ante} caps.", with),
        (_, _, End::Sold) => trf("Your opponent sold two of three caravans. You lose {ante} caps.", with),
        (_, _, End::OutOfCards) => trf("You are out of cards. You lose {ante} caps.", with),
        (_, _, End::Forfeit) => trf("You forfeit. You lose {ante} caps.", with),
    };
    info!("caravan: game over against {} (a player): {} wins ({end:?}); stake {ante}, held {held}, paid {}; the player has {} caps; on screen: {line:?}", s.opponent_name, side_name(winner), if winner == PLAYER { paid } else { 0 }, player_caps(sim));
    s.status = Some(line);
    s.pick = Pick::Hand;
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::RoundOver { won: winner == PLAYER } });
}

fn think(rng: &mut ChaCha8Rng) -> f32 {
    let (lo, hi) = THINK_SECONDS;
    lo + (rng.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
}

/// Vertical screen order within a track: opponent cards top-to-bottom (`-len..-1`),
/// player cards top-to-bottom (`0..len`). Returns `None` when stepping down past the
/// bottommost move on the track (caller returns to hand) [design].
pub(crate) fn step_vertical(moves: &[Move], at: usize, dir: i32) -> Option<usize> {
    let Move::Play { track, .. } = *moves.get(at)? else {
        return Some(at);
    };
    let mut col: Vec<(i32, usize)> = moves
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| match *m {
            Move::Play { side, track: t, on, .. } if t == track => {
                let y_rank = if side == OPPONENT { -(on.unwrap_or(0) as i32) - 1 } else { on.unwrap_or(0) as i32 };
                Some((y_rank, idx))
            }
            _ => None,
        })
        .collect();
    col.sort_by_key(|&(rank, idx)| (rank, idx));
    let pos = col.iter().position(|&(_, idx)| idx == at)?;
    if dir < 0 {
        Some(col[pos.saturating_sub(1)].1)
    } else if pos + 1 < col.len() {
        Some(col[pos + 1].1)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn player_input(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, cmd: CaravanInput, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>, bindings: &crate::bindings::Bindings) {
    let sound = |sounds: &mut MessageWriter<UiSound>, event| {
        sounds.write(UiSound { menu: UiMenu::Caravan, event });
    };
    let hand_len = s.game.as_ref().map_or(0, |g| g.sides[PLAYER].hand.len());
    let choose_card = |s: &mut Session, i: usize, sounds: &mut MessageWriter<UiSound>| {
        let moves: Vec<Move> = s.hand_moves(i).collect();
        if moves.is_empty() {
            // The card picked before goes back into the hand: only the refused card, the
            // one in focus, stays raised [design].
            s.pick = Pick::Hand;
            s.status = Some(tr("That card cannot be played now.").into());
            sound(sounds, UiEvent::Refused);
        } else {
            s.status = None;
            s.pick = Pick::Place { moves, at: 0 };
            sound(sounds, UiEvent::CardFlipped);
        }
    };
    let mut chosen: Option<Move> = None;
    match (cmd, s.pick.clone()) {
        (CaravanInput::Step(n), Pick::Hand) if hand_len > 0 => {
            let h = (s.hand as i32 + n).rem_euclid(hand_len as i32) as usize;
            s.hand = h;
            sound(sounds, UiEvent::Focus);
        }
        (CaravanInput::Step(n), Pick::Place { moves, at }) => {
            s.pick = Pick::Place { at: (at as i32 + n).rem_euclid(moves.len() as i32) as usize, moves };
            sound(sounds, UiEvent::Switch);
        }
        (CaravanInput::Step(n), Pick::Track { tracks, at }) => {
            s.pick = Pick::Track { at: (at as i32 + n).rem_euclid(tracks.len() as i32) as usize, tracks };
            sound(sounds, UiEvent::Switch);
        }
        (CaravanInput::StepVertical(dir), Pick::Hand) if dir < 0 => choose_card(s, s.hand, sounds),
        (CaravanInput::StepVertical(dir), Pick::Place { moves, at }) => match step_vertical(&moves, at, dir) {
            Some(next) if next != at => {
                s.pick = Pick::Place { moves, at: next };
                sound(sounds, UiEvent::Switch);
            }
            Some(_) => {}
            None => {
                s.pick = Pick::Hand;
                sound(sounds, UiEvent::Back);
            }
        },
        (CaravanInput::StepVertical(dir), Pick::Track { .. }) if dir > 0 => {
            s.pick = Pick::Hand;
            sound(sounds, UiEvent::Back);
        }
        (CaravanInput::Select, Pick::Hand) => choose_card(s, s.hand, sounds),
        (CaravanInput::PickCard(i), _) if i < hand_len => {
            s.hand = i;
            choose_card(s, i, sounds);
        }
        (CaravanInput::Select, Pick::Place { moves, at }) => chosen = moves.get(at).copied(),
        (CaravanInput::Place(i), Pick::Place { moves, .. }) => chosen = moves.get(i).copied(),
        (CaravanInput::Place(i), Pick::Track { tracks, .. }) => chosen = tracks.get(i).map(|&track| Move::DiscardTrack { track }),
        (CaravanInput::Select | CaravanInput::DiscardTrack, Pick::Track { tracks, at }) => chosen = tracks.get(at).map(|&track| Move::DiscardTrack { track }),
        (CaravanInput::Discard, Pick::Hand | Pick::Place { .. }) if hand_len > 0 => {
            let card = match s.pick {
                Pick::Place { moves: ref m, .. } => match m.first() {
                    Some(Move::Play { card, .. }) => *card,
                    _ => s.hand,
                },
                _ => s.hand,
            };
            chosen = Some(Move::Discard { card });
        }
        (CaravanInput::DiscardTrack, Pick::Hand | Pick::Place { .. }) => {
            let tracks: Vec<usize> = s.game.as_ref().map(|g| g.moves_for(PLAYER).into_iter().filter_map(|m| if let Move::DiscardTrack { track } = m { Some(track) } else { None }).collect()).unwrap_or_default();
            if tracks.is_empty() {
                sound(sounds, UiEvent::Refused);
            } else {
                s.pick = Pick::Track { tracks, at: 0 };
                sound(sounds, UiEvent::Switch);
            }
        }
        _ => {}
    }
    if let Some(m) = chosen {
        make_move(s, rt, sim, PLAYER, m, now, stats, sounds, bindings);
    }
}

/// A move by either side: carried out, heard, logged; the next side waits its turn.
#[allow(clippy::too_many_arguments)]
fn make_move(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, by: usize, m: Move, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>, bindings: &crate::bindings::Bindings) {
    let Some(g) = s.game.as_mut() else { return };
    let what = describe(g, by, m);
    let events = match g.apply(by, m) {
        Ok(e) => e,
        Err(e) => {
            info!("caravan: {} move refused ({e:?}): {what}", side_name(by));
            sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Refused });
            return;
        }
    };
    stats.moves += 1;
    if by == PLAYER && s.pvp.is_some() {
        s.outgoing.push(PvpOut::Move(m));
    }
    let values: Vec<String> = (0..2).map(|side| g.sides[side].caravans.iter().map(|c| c.value().to_string()).collect::<Vec<_>>().join("/")).collect();
    info!("caravan: {} {what}; caravans player {} opponent {}; cards left {} / {}", side_name(by), values[PLAYER], values[OPPONENT], g.sides[PLAYER].cards_left(), g.sides[OPPONENT].cards_left());
    let mut over = None;
    for e in &events {
        let event = match e {
            Event::Played { .. } => Some(UiEvent::CardDealt),
            Event::Removed { cards, side, track } => {
                info!("caravan: {} cards leave the {} caravan on track {}", cards.len(), side_name(*side), track + 1);
                Some(UiEvent::Collected { dealer: *side == OPPONENT })
            }
            Event::TrackDiscarded { .. } | Event::Discarded { .. } => Some(UiEvent::Collected { dealer: by == OPPONENT }),
            Event::OpeningOver => {
                info!("caravan: the opening is over");
                None
            }
            Event::Over { winner, end } => {
                over = Some((*winner, *end));
                None
            }
            Event::Drew { .. } => None,
        };
        if let Some(event) = event {
            sounds.write(UiSound { menu: UiMenu::Caravan, event });
        }
    }
    if events.contains(&Event::OpeningOver) {
        s.show_help(rt, rules::Help::War, bindings);
    }
    s.pick = Pick::Hand;
    let hand_len = s.game.as_ref().map_or(0, |g| g.sides[PLAYER].hand.len());
    s.hand = s.hand.min(hand_len.saturating_sub(1));
    let next_player = s.game.as_ref().is_some_and(|g| g.turn == PLAYER);
    s.think_until = now + if s.auto && next_player { AUTO_SECONDS } else { think(&mut s.rng) };
    if let Some((winner, end)) = over {
        settle(s, rt, sim, winner, end, now, stats, sounds);
    }
}

fn describe(g: &Game, by: usize, m: Move) -> String {
    match m {
        Move::Play { card, side, track, on } => {
            let c = g.sides[by].hand.get(card).map_or("?".into(), Card::short);
            match on {
                None => format!("plays {c} on its caravan {}", track + 1),
                Some(i) => {
                    let t = g.sides[side].caravans[track].cards.get(i).map_or("?".into(), |p| p.card.short());
                    format!("plays {c} on {t} of the {} caravan {}", side_name(side), track + 1)
                }
            }
        }
        Move::Discard { card } => format!("discards {}", g.sides[by].hand.get(card).map_or("?".into(), Card::short)),
        Move::DiscardTrack { track } => format!("discards its caravan {}", track + 1),
    }
}

fn side_name(side: usize) -> &'static str {
    if side == PLAYER {
        "player"
    } else {
        "opponent"
    }
}

#[allow(clippy::too_many_arguments)]
fn forfeit(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>) {
    let Some(g) = s.game.as_mut() else { return };
    if g.phase == Phase::Over {
        return;
    }
    g.forfeit(PLAYER);
    s.tell_left();
    info!("caravan: the player forfeits");
    settle(s, rt, sim, OPPONENT, End::Forfeit, now, stats, sounds);
}

/// The pot to the winner, the record and the statistics (caravan.md §3, §7).
#[allow(clippy::too_many_arguments)]
fn settle(s: &mut Session, rt: &mut crate::script::Runtime, sim: &mut SimState, winner: usize, end: End, now: f32, stats: &mut CaravanStats, sounds: &mut MessageWriter<UiSound>) {
    if s.settled {
        return;
    }
    s.settled = true;
    s.over_at = Some(now);
    if s.pvp.is_some() {
        settle_pvp(s, rt, sim, winner, end, stats, sounds);
        return;
    }
    let ante = s.bet.ante;
    let (_, stock) = caps_of(sim, s.opponent);
    let opponent = s.opponent;
    let forms = sim.forms;
    let paid = with_world(rt, sim, |rt| {
        let w = &mut rt.game.world;
        if winner == PLAYER {
            let _ = w.add_item(FormId::PLAYER_REF, CAPS, (ante * 2) as i32);
            // The opponent's ante: its merchant container's first, then its own.
            let holders: Vec<FormId> = stock.into_iter().chain(std::iter::once(opponent)).collect();
            Some(pay(w, forms, &holders, ante))
        } else {
            let _ = w.add_item(stock.unwrap_or(opponent), CAPS, ante as i32);
            None
        }
    });
    if let Some(p) = paid {
        info!("caravan: the opponent's ante {ante} paid with {}", payment_text(&p, forms));
    }
    let mut record = rt.game.player.caravan.records.get(&opponent).copied().unwrap_or_default();
    if winner == PLAYER {
        record.won += 1;
        record.winnings += ante as u64;
        record.biggest_pot = record.biggest_pot.max(ante);
        rt.game.count_stat(fnv_game::misc_stats::CARAVAN_GAMES_WON, 1.0);
        stats.won += 1;
        stats.net += ante as i64;
    } else {
        record.lost += 1;
        record.losses += ante as u64;
        rt.game.count_stat(fnv_game::misc_stats::CARAVAN_GAMES_LOST, 1.0);
        stats.lost += 1;
        stats.net -= ante as i64;
    }
    rt.game.player.caravan.records.insert(opponent, record);
    s.record = record;
    // Each result one whole text, so a translation need not join pieces (#3146).
    let with: &[(&str, &dyn std::fmt::Display)] = &[("ante", &ante)];
    let line = match (winner, end) {
        (PLAYER, End::Sold) => trf("You sold two of three caravans and win {ante} caps.", with),
        (PLAYER, End::OutOfCards) => trf("Your opponent is out of cards. You win {ante} caps.", with),
        (PLAYER, End::Forfeit) => trf("Your opponent gives up. You win {ante} caps.", with),
        (_, End::Sold) => trf("Your opponent sold two of three caravans. You lose {ante} caps.", with),
        (_, End::OutOfCards) => trf("You are out of cards. You lose {ante} caps.", with),
        (_, End::Forfeit) => trf("You forfeit. You lose {ante} caps.", with),
    };
    info!("caravan: game over: {} wins ({end:?}); ante {ante}; record {}/{} against {}, net {}; on screen: {line:?}", side_name(winner), s.record.won, s.record.lost, s.opponent_name, s.record.net());
    s.status = Some(line);
    s.pick = Pick::Hand;
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::RoundOver { won: winner == PLAYER } });
}

/// The opponent's moves (and the player's under `auto`), the results after the game,
/// leaving.
#[allow(clippy::too_many_arguments)]
fn step(time: AidTime, mut screen: ResMut<CaravanScreen>, mut sim: ResMut<SimState>, mut script: Option<ResMut<ScriptState>>, mut stats: ResMut<CaravanStats>, mut sounds: MessageWriter<UiSound>, mut next: ResMut<NextState<PlayState>>, (bindings, mut wire): (Res<crate::bindings::Bindings>, ResMut<PvpWire>)) {
    let Some(s) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    // Every frame, also while leaving or after the game: what the other said still counts
    // (a leave that crosses ours returns the stake), and the deal waits for no message.
    if s.pvp.is_some() {
        if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
            let inbox = std::mem::take(&mut wire.inbox);
            pvp_step(s, rt, &mut sim, inbox, now, &mut stats, &mut sounds, &bindings);
        }
    }
    if let Some((since, why)) = s.leaving {
        if now - since >= LEAVE_SECONDS {
            info!("caravan: closed ({why})");
            next.set(PlayState::Playing);
        }
        return;
    }
    if s.help.is_some() {
        if s.auto {
            info!("caravan: help message closed (auto)");
            s.help = None;
            if !s.queued_help.is_empty() {
                let next = s.queued_help.remove(0);
                if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
                    s.show_help(rt, next, &bindings);
                }
            }
        }
        return;
    }
    if let Some(at) = s.over_at {
        if s.stage == Stage::Play && now - at >= END_SECONDS {
            s.stage = Stage::Results;
            info!("caravan: results: winnings {}, losses {}, {}/{}, biggest {}", s.record.winnings, s.record.losses, s.record.won, s.record.lost, s.record.biggest_pot);
        }
        if s.stage == Stage::Results && s.auto && now - at >= END_SECONDS + AUTO_RESULTS {
            s.begin_leaving(now, "the results were seen");
        }
        return;
    }
    if s.stage != Stage::Play || now < s.think_until {
        return;
    }
    let Some(g) = s.game.as_ref() else { return };
    let by = g.turn;
    if by == PLAYER && !s.auto {
        return;
    }
    // The other player moves for itself.
    if by == OPPONENT && s.pvp.is_some() {
        return;
    }
    let skill = if by == PLAYER { AUTO_SKILL } else { s.skill };
    let Some(m) = rules::choose_with_config(g, by, skill, &s.better, &mut s.rng) else { return };
    if s.better.debug {
        info!(
            "caravan [BetterCaravan debug]: AI ({}, skill {:.2}, ai_fixes={}, improved_ai={}) chose {}",
            side_name(by),
            skill,
            s.better.ai_fixes,
            s.better.improved_ai,
            describe(g, by, m)
        );
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    make_move(s, rt, &mut sim, by, m, now, &mut stats, &mut sounds, &bindings);
}

fn close(mut screen: ResMut<CaravanScreen>, mut sim: ResMut<SimState>, script: Option<ResMut<ScriptState>>, mut stats: ResMut<CaravanStats>, mut sounds: MessageWriter<UiSound>, mut wire: ResMut<PvpWire>) {
    let Some(mut s) = screen.0.take() else { return };
    if s.pvp.is_some() {
        // Closed before the game was over: the other player wins, and a stake held is lost.
        if !s.settled {
            s.tell_left();
            if let Some(p) = s.pvp.as_ref().filter(|p| p.held > 0) {
                info!("caravan: left against {} with the stake held: {} caps lost; the player has {} caps", s.opponent_name, p.held, player_caps(&mut sim));
            }
        }
        wire.out.append(&mut s.outgoing);
        wire.playing = None;
        wire.inbox.clear();
    }
    sounds.write(UiSound { menu: UiMenu::Caravan, event: UiEvent::Closed });
    let Some(rt) = script.and_then(|s| s.into_inner().rt.as_mut()) else { return };
    // Closed in the middle of a game (not by the menu): a forfeit.
    if s.staked && !s.settled && s.pvp.is_none() {
        if let Some(g) = s.game.as_mut() {
            g.forfeit(PLAYER);
        }
        settle(&mut s, rt, &mut sim, OPPONENT, End::Forfeit, 0.0, &mut stats, &mut sounds);
    }
    info!("caravan: closed against {}: record {}/{}, net {}", s.opponent_name, s.record.won, s.record.lost, s.record.net());
    if rt.game.menu == Some(MENU_CARAVAN) {
        rt.game.close_menu();
    }
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<CaravanStats>) {
    if exit.read().next().is_none() || stats.asked == 0 {
        return;
    }
    let s = &*stats;
    info!("caravan summary: {} asked, {} opened ({} refused); {} games: {} won, {} lost; net {}; {} moves", s.asked, s.opened, s.refused, s.games, s.won, s.lost, s.net, s.moves);
}

/// A plain session for the tests.
#[cfg(test)]
fn report_progress_fixture_for_tests() -> Session {
    Session {
        opponent: FormId(42),
        opponent_name: "Other".into(),
        deck_form: FormId(43),
        opponent_deck: vec![],
        skill: 0.5,
        stage: Stage::Bet,
        bet: Bet::new(100, 100, 0.5),
        owned: vec![],
        deck: vec![],
        cursor: 0,
        game: None,
        hand: 0,
        pick: Pick::Hand,
        forfeit_armed: false,
        record: Default::default(),
        status: None,
        help: None,
        queued_help: vec![],
        think_until: 0.0,
        over_at: None,
        leaving: None,
        staked: false,
        settled: false,
        auto: false,
        textures: Default::default(),
        card_ranks: Default::default(),
        better: Default::default(),
        better_keys: Default::default(),
        rng: ChaCha8Rng::seed_from_u64(1),
        pvp: None,
        outgoing: Vec::new(),
    }
}

/// [design, #2403] Synthetic logical/ineffective states for detector regressions.
#[cfg(feature = "report-test-support")]
#[doc(hidden)]
pub fn report_progress_fixture(step: usize) -> CaravanScreen {
    CaravanScreen(Some(Session {
        opponent: FormId(42),
        opponent_name: String::new(),
        deck_form: FormId(43),
        opponent_deck: vec![],
        skill: 50.0,
        stage: if step >= 1 { Stage::Deck } else { Stage::Bet },
        bet: Bet::new(100, 100, 0.5),
        owned: vec![],
        deck: if step >= 2 { vec![FormId(44)] } else { vec![] },
        cursor: usize::from(step >= 3),
        game: None,
        hand: 0,
        pick: Pick::Hand,
        forfeit_armed: step >= 4,
        record: Default::default(),
        status: None,
        help: None,
        queued_help: vec![],
        think_until: step as f32,
        over_at: None,
        leaving: None,
        staked: false,
        settled: false,
        auto: false,
        textures: Default::default(),
        card_ranks: Default::default(),
        better: Default::default(),
        better_keys: Default::default(),
        rng: ChaCha8Rng::seed_from_u64(step as u64),
        pvp: None,
        outgoing: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deck of 40 cards of every kind, forms from `base`.
    fn pvp_deck(base: u32) -> Vec<Card> {
        use fnv_game::caravan::{Rank, Suit};
        let suits = [Suit::Hearts, Suit::Spades, Suit::Diamonds, Suit::Clubs];
        (0..40u32)
            .map(|i| {
                let rank = match i % 14 {
                    11 => Rank::Jack,
                    12 => Rank::Queen,
                    13 => Rank::King,
                    n => Rank::Num((n % 10 + 1) as u8),
                };
                Card::new(FormId(base + i), suits[(i % 4) as usize], rank)
            })
            .collect()
    }

    /// Each side's own view of the same game: the inviter's, the other's.
    fn two_games(seed: u64) -> (Game, Game) {
        (deal_pvp(true, pvp_deck(0x100), pvp_deck(0x200), seed), deal_pvp(false, pvp_deck(0x200), pvp_deck(0x100), seed))
    }

    #[test]
    fn both_games_deal_the_same_game_each_from_its_own_side() {
        let (a, b) = two_games(crate::coop_social::caravan_seed(9));
        for side in [PLAYER, OPPONENT] {
            let other = Game::other(side);
            assert_eq!(a.sides[side].hand, b.sides[other].hand, "one hand, seen from both ends");
            assert_eq!(a.sides[side].deck, b.sides[other].deck, "one deck, in one order");
        }
        assert_eq!(a.sides[PLAYER].hand.iter().map(|c| c.form.0 & 0xF00).max(), Some(0x100), "the inviter's own cards are its own");
        assert_eq!(b.sides[PLAYER].hand.iter().map(|c| c.form.0 & 0xF00).max(), Some(0x200));
        assert_eq!(a.turn, Game::other(b.turn), "the same player moves first in both");
        assert_eq!(a.turn, OPPONENT, "the one who was asked");
        let (c, _) = two_games(crate::coop_social::caravan_seed(10));
        assert_ne!(a.sides[PLAYER].hand, c.sides[PLAYER].hand, "another session, another deal");
    }

    /// Both games, the mover's choice carried through the wire to the other's.
    fn play_out(mut a: Game, mut b: Game, skill: f32) -> (Game, Game) {
        use crate::coop_social::wire::{CaravanMove, Msg};
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        for _ in 0..3000 {
            if a.phase == Phase::Over {
                break;
            }
            let (mover, other) = if a.turn == PLAYER { (&mut a, &mut b) } else { (&mut b, &mut a) };
            assert_eq!(mover.turn, PLAYER, "the mover is its own game's player");
            let m = rules::choose(mover, PLAYER, skill, &mut rng).expect("a move while the game is on");
            mover.apply(PLAYER, m).unwrap();
            let sent = Msg::CaravanMove { nonce: 1, mv: CaravanMove::of(m).unwrap() }.encode();
            let Some(Msg::CaravanMove { mv, .. }) = Msg::decode(&sent) else { panic!("a move comes back whole") };
            other.apply(OPPONENT, mv.flipped()).expect("the other game takes the move");
            assert_eq!((mover.phase, mover.turn), (other.phase, Game::other(other.turn)), "the same state after each move");
        }
        (a, b)
    }

    #[test]
    fn a_scripted_game_between_two_players_ends_the_same_in_both() {
        for seed in 1..=8u64 {
            let (a, b) = two_games(crate::coop_social::caravan_seed(seed as u16));
            let (a, b) = play_out(a, b, 0.3 + 0.1 * (seed % 5) as f32);
            assert_eq!(a.phase, Phase::Over, "seed {seed}: the game ends");
            let ((wa, ea), (wb, eb)) = (a.winner.unwrap(), b.winner.unwrap());
            assert_eq!((wa, ea), (Game::other(wb), eb), "seed {seed}: one winner, one way to win");
            for side in [PLAYER, OPPONENT] {
                let (x, y) = (&a.sides[side], &b.sides[Game::other(side)]);
                let values = |s: &rules::Side| s.caravans.iter().map(|c| c.value()).collect::<Vec<_>>();
                assert_eq!(values(x), values(y), "seed {seed}: the same caravans");
                assert_eq!(x.cards_left(), y.cards_left());
            }
        }
    }

    #[test]
    fn a_tie_in_the_sold_range_sells_neither_caravan_in_both_games() {
        let (mut a, mut b) = two_games(crate::coop_social::caravan_seed(2));
        // The same track at 24 apiece, built in the inviter's frame, mirrored in the other's.
        for (g, mine, theirs) in [(&mut a, PLAYER, OPPONENT), (&mut b, OPPONENT, PLAYER)] {
            for side in [mine, theirs] {
                g.sides[side].caravans[1].cards = [10u8, 8, 6].iter().enumerate().map(|(i, n)| rules::Placed { card: Card::new(FormId(0x900 + i as u32), fnv_game::caravan::Suit::Hearts, fnv_game::caravan::Rank::Num(*n)), faces: Vec::new() }).collect();
            }
        }
        for g in [&a, &b] {
            assert_eq!(g.sides[PLAYER].caravans[1].value(), 24);
            assert_eq!(g.sides[OPPONENT].caravans[1].value(), 24);
            assert_eq!(g.track_winner(1), None, "tied in 21 to 26: neither sells");
        }
    }

    #[test]
    fn a_player_who_gives_up_loses_in_both_games() {
        let (mut a, mut b) = two_games(crate::coop_social::caravan_seed(4));
        a.forfeit(PLAYER);
        b.forfeit(OPPONENT);
        assert_eq!(a.winner, Some((OPPONENT, End::Forfeit)), "the one who gave up loses in its own game");
        assert_eq!(b.winner, Some((PLAYER, End::Forfeit)), "and the other wins in its");
        // Dropped: the same, the dropped player's own game forfeits itself.
        let (mut a, mut b) = two_games(crate::coop_social::caravan_seed(5));
        b.forfeit(PLAYER);
        a.forfeit(OPPONENT);
        assert_eq!((a.winner.unwrap().0, b.winner.unwrap().0), (PLAYER, OPPONENT));
    }

    /// A session of a game against another player with nothing but its wire state.
    fn pvp_session() -> Session {
        let mut s = report_progress_fixture_for_tests();
        s.pvp = Some(Pvp { mate: 1, leads: true, seed: 1, mine: None, theirs: None, stake: crate::stake::Stake::new(true, 50, [1]), held: 0, told: false, told_at: None, queued: Vec::new() });
        s
    }

    #[test]
    fn leaving_tells_the_other_player_once() {
        let mut s = pvp_session();
        s.tell_left();
        s.tell_left();
        assert_eq!(s.outgoing, vec![PvpOut::Forfeit], "once, however often it is asked");
        let mut npc = report_progress_fixture_for_tests();
        npc.tell_left();
        assert!(npc.outgoing.is_empty(), "nobody to tell in a game against a character");
    }

    #[test]
    fn an_ante_is_paid_in_caps_then_the_least_valued_notes() {
        let (ncr5, ncr20, aureus) = (FormId(1), FormId(2), FormId(3));
        let purse = Purse { caps: 10, notes: vec![(ncr20, 3, 8), (ncr5, 2, 2), (aureus, 1, 100)] };
        assert_eq!(purse.worth(), 10 + 24 + 4 + 100);
        // Caps cover it.
        assert_eq!(pay_plan(&purse, 7), Payment { caps: 7, ..Default::default() });
        // 10 caps, both $5 notes (4), then one $20 note (8) for the last 1: change 7.
        assert_eq!(pay_plan(&purse, 15), Payment { caps: 10, notes: vec![(ncr5, 2), (ncr20, 1)], change: 7, short: 0 });
        // Everything but the aureus, then the aureus.
        let p = pay_plan(&purse, 50);
        assert_eq!(p.notes, vec![(ncr5, 2), (ncr20, 3), (aureus, 1)]);
        assert_eq!((p.change, p.short), (100 - 12, 0));
        // More than the purse holds.
        assert_eq!(pay_plan(&Purse { caps: 3, notes: vec![] }, 5).short, 2);
    }

    #[test]
    fn the_tie_aid_builds_both_caravans_to_the_value_from_their_own_decks() {
        use fnv_game::caravan::{Rank, Suit};
        let deck = |base: u32| (0..30u32).map(|i| Card::new(FormId(base + i), Suit::Hearts, Rank::Num((i % 10 + 1) as u8))).collect::<Vec<_>>();
        let mut g = Game::new(deck(0x100), deck(0x200), &mut ChaCha8Rng::seed_from_u64(7));
        g.phase = Phase::War;
        let before: usize = g.sides.iter().map(|s| s.deck.len()).sum();
        assert!(tie_track(&mut g, PLAYER, TIE_TRACK, 24) && tie_track(&mut g, OPPONENT, TIE_TRACK, 24));
        assert_eq!((g.sides[PLAYER].caravans[TIE_TRACK].value(), g.sides[OPPONENT].caravans[TIE_TRACK].value()), (24, 24));
        assert!(g.sides[PLAYER].caravans[TIE_TRACK].cards.iter().all(|p| p.card.form.0 / 0x100 == 1), "the player's own cards");
        assert!(guide::tie_note(&g).is_some_and(|n| n.starts_with("NEW RENO and REDDING are tied at 24")));
        let after: usize = g.sides.iter().map(|s| s.deck.len() + s.caravans[TIE_TRACK].cards.len()).sum();
        assert_eq!(after, before, "no card made or lost");
        // Nothing adds up to it: nothing changes.
        assert!(!tie_track(&mut g, PLAYER, TIE_TRACK, 41));
        assert_eq!(parse_aid("30:tie:24").unwrap()[0].1, AidStep::Tie(24));
    }

    #[test]
    fn the_aid_reads_its_steps() {
        let s = parse_aid("1:seed:7,1:caps:500,2:cards:15D7A2,3:open:104C5A:15D7A2:0.4,4:match,5:accept,6:randomize,7:play,8:auto,9:forfeit,10:continue,11:exit").unwrap();
        assert_eq!(s[0], (1.0, AidStep::Seed(7)));
        assert_eq!(s[1].1, AidStep::Caps(500));
        assert_eq!(s[2].1, AidStep::Cards(0x15D7A2));
        assert_eq!(s[3].1, AidStep::Open(CaravanRequest { opponent: FormId(0x104C5A), deck: FormId(0x15D7A2), difficulty: 0, max_bet_share: 0.4 }));
        assert_eq!(s[4].1, AidStep::Input(CaravanInput::AutoMatch));
        assert_eq!(s[8].1, AidStep::Auto);
        assert_eq!(s[11].1, AidStep::Input(CaravanInput::Exit));
        assert!(parse_aid("1:fold").is_err());
        assert!(parse_aid("1:open:zz").is_err());
    }

    #[test]
    fn the_refusal_says_how_many_cards_are_needed() {
        assert!(refusal_line(12).contains("30"));
        assert!(refusal_line(12).contains("12"));
    }

    #[test]
    fn better_caravan_keys_parse_bind_and_deduplicate() {
        let absent = BetterCaravanKeys::default();
        // Absent INI: I/J/K/L do nothing in Deck or Play.
        for k in [KeyCode::KeyI, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL] {
            assert!(stage_inputs(Stage::Deck, &absent, |x| x == k, true, 0.0).is_empty());
            assert!(stage_inputs(Stage::Play, &absent, |x| x == k, true, 0.0).is_empty());
        }

        let cfg = BetterCaravanConfig::parse("[Better Caravan]\nsKeyUp = i\nsKeyDown = k\nsKeyLeft = j\nsKeyRight = l\n");
        let keys = BetterCaravanKeys::from_config(&cfg);
        assert_eq!(keys.up, Some(KeyCode::KeyI));
        assert_eq!(keys.down, Some(KeyCode::KeyK));
        assert_eq!(keys.left, Some(KeyCode::KeyJ));
        assert_eq!(keys.right, Some(KeyCode::KeyL));

        assert_eq!(stage_inputs(Stage::Deck, &keys, |x| x == KeyCode::KeyI, true, 0.0), vec![CaravanInput::Add]);
        assert_eq!(stage_inputs(Stage::Deck, &keys, |x| x == KeyCode::KeyK, true, 0.0), vec![CaravanInput::Remove]);
        assert_eq!(stage_inputs(Stage::Deck, &keys, |x| x == KeyCode::KeyJ, true, 0.0), vec![CaravanInput::Step(-1)]);
        assert_eq!(stage_inputs(Stage::Deck, &keys, |x| x == KeyCode::KeyL, true, 0.0), vec![CaravanInput::Step(1)]);

        assert_eq!(stage_inputs(Stage::Play, &keys, |x| x == KeyCode::KeyI, true, 0.0), vec![CaravanInput::StepVertical(-1)]);
        assert_eq!(stage_inputs(Stage::Play, &keys, |x| x == KeyCode::KeyK, true, 0.0), vec![CaravanInput::StepVertical(1)]);
        assert_eq!(stage_inputs(Stage::Play, &keys, |x| x == KeyCode::KeyJ, true, 0.0), vec![CaravanInput::Step(-1)]);
        assert_eq!(stage_inputs(Stage::Play, &keys, |x| x == KeyCode::KeyL, true, 0.0), vec![CaravanInput::Step(1)]);

        // Overlapping bindings with any vanilla key bound in that stage (e.g. WASD)
        // never emit duplicate or conflicting extra actions.
        let wasd_cfg = BetterCaravanConfig::parse("[Better Caravan]\nsKeyUp = w\nsKeyDown = s\nsKeyLeft = a\nsKeyRight = d\n");
        let wasd_keys = BetterCaravanKeys::from_config(&wasd_cfg);
        assert_eq!(stage_inputs(Stage::Deck, &wasd_keys, |x| x == KeyCode::KeyW, true, 0.0), vec![CaravanInput::Add]);
        assert_eq!(stage_inputs(Stage::Deck, &wasd_keys, |x| x == KeyCode::KeyS, true, 0.0), vec![CaravanInput::Randomize]);
        assert_eq!(stage_inputs(Stage::Deck, &wasd_keys, |x| x == KeyCode::KeyA, true, 0.0), vec![CaravanInput::Remove]);
        assert_eq!(stage_inputs(Stage::Deck, &wasd_keys, |x| x == KeyCode::KeyD, true, 0.0), vec![CaravanInput::Step(1)]);
        assert_eq!(stage_inputs(Stage::Play, &wasd_keys, |x| x == KeyCode::KeyW, true, 0.0), vec![CaravanInput::Select]);
        assert_eq!(stage_inputs(Stage::Play, &wasd_keys, |x| x == KeyCode::KeyS, true, 0.0), vec![CaravanInput::StepVertical(1)]);
        assert_eq!(stage_inputs(Stage::Play, &wasd_keys, |x| x == KeyCode::KeyA, true, 0.0), vec![CaravanInput::Step(-1)]);
        assert_eq!(stage_inputs(Stage::Play, &wasd_keys, |x| x == KeyCode::KeyD, true, 0.0), vec![CaravanInput::Step(1)]);

        let dup_cfg = BetterCaravanConfig::parse("[Better Caravan]\nsKeyLeft = a\nsKeyRight = ArrowRight\n");
        let dup_keys = BetterCaravanKeys::from_config(&dup_cfg);
        assert_eq!(stage_inputs(Stage::Play, &dup_keys, |x| x == KeyCode::KeyA, true, 0.0), vec![CaravanInput::Step(-1)]);
        assert_eq!(stage_inputs(Stage::Play, &dup_keys, |x| x == KeyCode::ArrowRight, true, 0.0), vec![CaravanInput::Step(1)]);

        // Special key names & None.
        assert_eq!(parse_better_caravan_key("ArrowUp"), Some(KeyCode::ArrowUp));
        assert_eq!(parse_better_caravan_key("Numpad8"), Some(KeyCode::Numpad8));
        assert_eq!(parse_better_caravan_key("None"), None);
        assert_eq!(parse_better_caravan_key(""), None);
    }

    #[test]
    fn better_caravan_vertical_stepping_walks_track_and_returns_to_hand() {
        let moves = vec![
            Move::Play { card: 0, side: PLAYER, track: 0, on: Some(0) },
            Move::Play { card: 0, side: PLAYER, track: 0, on: Some(1) },
            Move::Play { card: 0, side: OPPONENT, track: 0, on: Some(0) },
            Move::Play { card: 0, side: OPPONENT, track: 0, on: Some(1) },
            Move::Play { card: 0, side: PLAYER, track: 1, on: Some(0) },
        ];
        // From PLAYER[1] (idx 1) stepping up: PLAYER[0] (0) -> OPPONENT[0] (2) -> OPPONENT[1] (3) -> stays 3.
        assert_eq!(step_vertical(&moves, 1, -1), Some(0));
        assert_eq!(step_vertical(&moves, 0, -1), Some(2));
        assert_eq!(step_vertical(&moves, 2, -1), Some(3));
        assert_eq!(step_vertical(&moves, 3, -1), Some(3));

        // Stepping down from OPPONENT[1] (3): OPPONENT[0] (2) -> PLAYER[0] (0) -> PLAYER[1] (1) -> None (hand).
        assert_eq!(step_vertical(&moves, 3, 1), Some(2));
        assert_eq!(step_vertical(&moves, 2, 1), Some(0));
        assert_eq!(step_vertical(&moves, 0, 1), Some(1));
        assert_eq!(step_vertical(&moves, 1, 1), None);

        // Numbered card row: down returns None (back to hand), up stays put.
        let num_moves = vec![
            Move::Play { card: 0, side: PLAYER, track: 0, on: None },
            Move::Play { card: 0, side: PLAYER, track: 1, on: None },
        ];
        assert_eq!(step_vertical(&num_moves, 0, -1), Some(0));
        assert_eq!(step_vertical(&num_moves, 0, 1), None);
    }

    #[test]
    fn better_caravan_screen_highlight_preview_and_face_descriptions() {
        use fnv_game::caravan::{Caravan, Placed, Side};

        let c = |s: &str| Card::parse(s).unwrap();
        let pile = |cards: &[&str]| Caravan { cards: cards.iter().map(|s| Placed { card: c(s), faces: Vec::new() }).collect() };
        let game = Game {
            sides: [
                Side {
                    deck: vec![c("2c"); 10],
                    hand: vec![c("6h"), c("Ks"), c("Jd")],
                    caravans: [pile(&["10h", "8h"]), pile(&["10s", "9s", "5s"]), pile(&["10c", "9c", "8c"])],
                },
                Side {
                    deck: vec![c("2d"); 10],
                    hand: vec![c("7h")],
                    caravans: [pile(&["10d", "6d", "5d"]), pile(&["10d", "9d", "5d"]), pile(&["5d"])],
                },
            ],
            turn: PLAYER,
            phase: Phase::War,
            winner: None,
            moves: 0,
        };
        // Track 0: player 18 vs opponent 21 (opponent winning).
        // Track 1: player 24 vs opponent 24 (tied, neither winning).
        // Track 2: player 27 (bust > 26) vs opponent 5.

        // The sold-range white (sRGB 1.0) and the winning white (`Color::WHITE`, linear) are the
        // same 8-bit colour; compare them as shown.
        let px = |c: Color| { let s = c.to_srgba(); [s.red, s.green, s.blue].map(|v| (v * 255.0).round() as u8) };
        // Vanilla (highlight off, no preview): a value in the sold range (21) is white, as in
        // the original (the ship's `value_colour`), bust 27 is red.
        let (t0, c0) = screen::value_display(&game, OPPONENT, 0, None, false);
        assert_eq!((t0.as_str(), px(c0)), ("21", px(Color::WHITE)));
        let (t2, c2) = screen::value_display(&game, PLAYER, 2, None, false);
        assert_eq!(t2, "27");
        assert_ne!(px(c2), px(Color::WHITE));
        assert_ne!(c2, crate::interface::amber(255.0));

        // Highlight winning caravans on: opponent track 0 (21) is white; tied track 1 (24) is
        // white too, being in the sold range; an unsold value stays amber.
        let (t0w, c0w) = screen::value_display(&game, OPPONENT, 0, None, true);
        assert_eq!((t0w.as_str(), px(c0w)), ("21", px(Color::WHITE)));
        let (t1w, c1w) = screen::value_display(&game, PLAYER, 1, None, true);
        assert_eq!((t1w.as_str(), px(c1w)), ("24", px(Color::WHITE)));
        let (t2o, c2o) = screen::value_display(&game, OPPONENT, 2, None, true);
        assert_eq!((t2o.as_str(), c2o), ("5", crate::interface::amber(255.0)));

        // Preview move result: playing 6h on player track 0 turns 18 -> 24 (winning white!).
        let mut better = BetterCaravanConfig::parse(
            "[Better Caravan]\nbPreviewMoveResult = 1\nbHighlightWinningCaravans = 1\nsDescriptionKing = King doubles.\nsDescriptionJack = Jack removes.\n",
        );
        let king_form = FormId(0x100);
        let num_form = FormId(0x101);
        let mut card_ranks = HashMap::new();
        card_ranks.insert(king_form, Rank::King);
        card_ranks.insert(num_form, Rank::Num(6));

        let mut session = Session {
            opponent: FormId(1),
            opponent_name: "Ringo".into(),
            deck_form: FormId(2),
            opponent_deck: vec![],
            skill: 0.3,
            stage: Stage::Play,
            bet: Bet::new(100, 100, 0.25),
            owned: vec![king_form, num_form],
            deck: vec![],
            cursor: 0,
            game: Some(game.clone()),
            hand: 1, // Ks
            pick: Pick::Place { moves: vec![Move::Play { card: 0, side: PLAYER, track: 0, on: None }], at: 0 },
            forfeit_armed: false,
            record: Default::default(),
            status: None,
            help: None,
            queued_help: vec![],
            think_until: 0.0,
            over_at: None,
            leaving: None,
            staked: true,
            settled: false,
            auto: false,
            textures: Default::default(),
            card_ranks,
            better: better.clone(),
            better_keys: BetterCaravanKeys::from_config(&better),
            rng: ChaCha8Rng::seed_from_u64(1),
            pvp: None,
            outgoing: Vec::new(),
        };

        let prev = screen::active_preview(&session).expect("preview active");
        let (pt, pc) = screen::value_display(&game, PLAYER, 0, Some(&prev), true);
        assert_eq!((pt.as_str(), px(pc)), ("18->24", px(Color::WHITE)));

        // Preview disabled -> None.
        better.preview_move_result = false;
        session.better = better.clone();
        assert!(screen::active_preview(&session).is_none());

        // Face-card description in Play (Pick::Hand on Ks -> King; on 6h -> None) and Deck.
        session.pick = Pick::Hand;
        session.hand = 1; // Ks
        assert_eq!(screen::active_face_description(&session), Some("King doubles."));
        session.hand = 2; // Jd
        assert_eq!(screen::active_face_description(&session), Some("Jack removes."));
        session.hand = 0; // 6h
        assert_eq!(screen::active_face_description(&session), None);

        session.stage = Stage::Deck;
        session.cursor = 0; // king_form
        assert_eq!(screen::active_face_description(&session), Some("King doubles."));
        session.cursor = 1; // num_form
        assert_eq!(screen::active_face_description(&session), None);
    }
}

/// The game against another player driven through the real systems (`apply`, `step`,
/// `flush_out`) with the other's messages arriving at chosen moments.
#[cfg(test)]
mod pvp_flow {
    use super::*;
    use fnv_game::caravan::{CardDef, Suit};

    const MINE: u32 = 0x100;
    const THEIRS: u32 = 0x200;

    fn defs(d: &mut fnv_game::data::GameData) {
        let suits = [Suit::Hearts, Suit::Spades, Suit::Diamonds, Suit::Clubs];
        for base in [MINE, THEIRS] {
            for i in 0..40u32 {
                let rank = match i % 14 {
                    11 => Rank::Jack,
                    12 => Rank::Queen,
                    13 => Rank::King,
                    n => Rank::Num((n % 10 + 1) as u8),
                };
                d.caravan_cards.insert(FormId(base + i), CardDef { name: format!("c{base:x}{i}"), suit: suits[(i % 4) as usize], rank, face: None, back: None });
            }
        }
    }

    fn forms(base: u32) -> Vec<FormId> {
        (0..40).map(|i| FormId(base + i)).collect()
    }

    struct Rig {
        app: App,
    }

    impl Rig {
        /// A menu against another player at the deck builder, the stake `ante` agreed, the
        /// player holding `caps`.
        fn new(leads: bool, ante: u32, caps: i32) -> Rig {
            let mut script = ScriptState::over_plugins_with(&[], defs);
            let rt = script.rt.as_mut().unwrap();
            let mut sim = crate::sim::test_world::sim(vec![crate::sim::test_world::item_base(CAPS.0)], Vec::new());
            with_world(rt, &mut sim, |rt| {
                let _ = rt.game.world.add_item(FormId::PLAYER_REF, CAPS, caps);
            });
            assert_eq!(player_caps(&mut sim), caps as u32, "the test world holds the caps");
            let mine = if leads { MINE } else { THEIRS };
            let mut stake = crate::stake::Stake::new(leads, caps as u32, [1]);
            stake.others.get_mut(&1).unwrap().funds = Some(caps as u32);
            stake.agreed = Some(ante);
            let mut s = report_progress_fixture_for_tests();
            s.stage = Stage::Deck;
            s.deck = forms(mine);
            s.owned = forms(mine);
            s.pvp = Some(Pvp { mate: 1, leads, seed: 7, mine: None, theirs: None, stake, held: 0, told: false, told_at: None, queued: Vec::new() });
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<crate::pause::PlayClock>()
                .init_resource::<CaravanStats>()
                .init_resource::<PvpWire>()
                .init_resource::<crate::bindings::Bindings>()
                .init_resource::<NextState<PlayState>>()
                .insert_resource(CaravanScreen(Some(s)))
                .insert_resource(sim)
                .insert_resource(script)
                .add_message::<UiSound>()
                .add_message::<CaravanInput>()
                .add_systems(Update, (apply, step, flush_out).chain());
            Rig { app }
        }

        fn frame(&mut self) {
            self.app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
            self.app.update();
        }

        fn press(&mut self, c: CaravanInput) {
            self.app.world_mut().write_message(c);
            self.frame();
        }

        fn feed(&mut self, m: Vec<PvpIn>) {
            self.app.world_mut().resource_mut::<PvpWire>().inbox.extend(m);
        }

        fn s(&mut self) -> &mut Session {
            self.app.world_mut().resource_mut::<CaravanScreen>().into_inner().0.as_mut().unwrap()
        }

        fn sent(&mut self) -> Vec<PvpOut> {
            std::mem::take(&mut self.app.world_mut().resource_mut::<PvpWire>().out)
        }

        fn caps(&mut self) -> u32 {
            player_caps(&mut self.app.world_mut().resource_mut::<SimState>())
        }

        fn dealt(&mut self) -> bool {
            self.s().game.is_some()
        }

        /// The first move the other makes (the asked player moves first), in this session's
        /// frame, found on a copy of the same deal.
        fn their_first_move(&mut self) -> Move {
            let rt = self.app.world().resource::<ScriptState>().rt.as_ref().unwrap();
            let g = deal_pvp(true, rules::cards_of(&rt.game, &forms(MINE)), rules::cards_of(&rt.game, &forms(THEIRS)), 7);
            assert_eq!(g.turn, OPPONENT);
            rules::choose(&g, OPPONENT, 0.5, &mut ChaCha8Rng::seed_from_u64(1)).expect("a first move")
        }
    }

    #[test]
    fn the_deck_came_first_then_play_caravan_deals() {
        let mut r = Rig::new(false, 0, 100);
        r.feed(vec![PvpIn::Deck(forms(MINE))]);
        r.frame();
        assert!(!r.dealt(), "this deck is not built yet");
        r.press(CaravanInput::PlayDeck);
        assert!(r.dealt(), "the press completes the pair: dealt without another message");
        assert_eq!(r.s().stage, Stage::Play);
        assert!(r.sent().iter().any(|o| matches!(o, PvpOut::Deck(_))), "the deck went out");
    }

    #[test]
    fn play_caravan_first_then_the_deck_deals() {
        let mut r = Rig::new(false, 0, 100);
        r.press(CaravanInput::PlayDeck);
        assert!(!r.dealt());
        r.feed(vec![PvpIn::Deck(forms(MINE))]);
        r.frame();
        assert!(r.dealt());
    }

    #[test]
    fn a_move_in_the_batch_of_the_deck_is_played_after_the_deal() {
        let mut r = Rig::new(true, 0, 100);
        r.press(CaravanInput::PlayDeck);
        let m = r.their_first_move();
        r.feed(vec![PvpIn::Deck(forms(THEIRS)), PvpIn::Move(m)]);
        r.frame();
        assert!(r.dealt());
        assert_eq!(r.s().game.as_ref().unwrap().turn, PLAYER, "the other's move was played: it is this player's turn");
        // A move that came before this player pressed Play Caravan is kept for the deal.
        let mut r = Rig::new(true, 0, 100);
        let m = r.their_first_move();
        r.feed(vec![PvpIn::Deck(forms(THEIRS)), PvpIn::Move(m)]);
        r.frame();
        assert!(!r.dealt());
        r.press(CaravanInput::PlayDeck);
        assert!(r.dealt());
        assert_eq!(r.s().game.as_ref().unwrap().turn, PLAYER, "queued, then played");
    }

    #[test]
    fn a_lost_link_tells_the_other_game() {
        let mut r = Rig::new(true, 0, 100);
        r.press(CaravanInput::PlayDeck);
        r.feed(vec![PvpIn::Deck(forms(THEIRS))]);
        r.frame();
        r.sent();
        r.feed(vec![PvpIn::Dropped]);
        r.frame();
        assert!(r.s().settled);
        assert_eq!(r.sent(), vec![PvpOut::Forfeit], "the forfeit is sent on a dropped link too");
        // Before the deal as well.
        let mut r = Rig::new(true, 0, 100);
        r.feed(vec![PvpIn::Dropped]);
        r.frame();
        assert_eq!(r.sent(), vec![PvpOut::Forfeit]);
    }

    #[test]
    fn both_forfeiting_at_once_returns_each_stake() {
        let mut r = Rig::new(true, 40, 100);
        r.press(CaravanInput::PlayDeck);
        assert_eq!(r.caps(), 60, "the stake is held");
        r.feed(vec![PvpIn::Deck(forms(THEIRS))]);
        r.frame();
        assert!(r.dealt());
        r.press(CaravanInput::Forfeit);
        assert!(r.s().settled);
        assert_eq!(r.caps(), 60, "a forfeit loses the stake");
        // The other forfeited at the same time: its Quit arrives after ours went out.
        r.feed(vec![PvpIn::Forfeit]);
        r.frame();
        assert_eq!(r.caps(), 100, "nobody won: the stake is back");
        assert_eq!(r.s().record.losses, 0);
        // Told twice changes nothing.
        r.feed(vec![PvpIn::Forfeit]);
        r.frame();
        assert_eq!(r.caps(), 100);
    }

    #[test]
    fn both_leaving_the_deck_screen_returns_each_stake() {
        let mut r = Rig::new(false, 40, 100);
        r.press(CaravanInput::PlayDeck);
        assert_eq!(r.caps(), 60);
        r.press(CaravanInput::Exit);
        assert!(r.s().leaving.is_some());
        r.feed(vec![PvpIn::Forfeit]);
        r.frame();
        assert_eq!(r.caps(), 100, "the other left too, while this one was leaving");
    }

    #[test]
    fn one_who_gives_up_alone_loses_its_stake_and_the_other_wins_it() {
        let mut r = Rig::new(true, 40, 100);
        r.press(CaravanInput::PlayDeck);
        r.feed(vec![PvpIn::Deck(forms(THEIRS))]);
        r.frame();
        r.feed(vec![PvpIn::Forfeit]);
        r.frame();
        assert_eq!(r.caps(), 140, "the other gave up: its stake and this player's own");
    }

    #[test]
    fn a_hostile_stake_never_pays_more_than_was_put_up() {
        for ante in [1_000_000u32, u32::MAX] {
            let mut r = Rig::new(true, 10, 20);
            r.press(CaravanInput::PlayDeck);
            assert_eq!(r.caps(), 10);
            // The announced stake is rewritten (as a hostile peer's announcement could).
            r.s().pvp.as_mut().unwrap().stake.agreed = Some(ante);
            r.s().pvp.as_mut().unwrap().stake.others.get_mut(&1).unwrap().funds = Some(20);
            r.feed(vec![PvpIn::Deck(forms(THEIRS))]);
            r.frame();
            r.feed(vec![PvpIn::Forfeit]);
            r.frame();
            assert_eq!(r.caps(), 30, "its own 10 back and at most the 10 it held again, not {ante}");
        }
        // A huge stake and funds never overflow the sums.
        let mut r = Rig::new(true, 10, 20);
        r.press(CaravanInput::PlayDeck);
        r.s().pvp.as_mut().unwrap().stake.agreed = Some(u32::MAX);
        r.s().pvp.as_mut().unwrap().stake.others.get_mut(&1).unwrap().funds = Some(u32::MAX);
        r.s().pvp.as_mut().unwrap().held = u32::MAX;
        r.feed(vec![PvpIn::Deck(forms(THEIRS))]);
        r.frame();
        r.feed(vec![PvpIn::Forfeit]);
        r.frame();
        assert!(r.caps() <= i32::MAX as u32);
    }
}
