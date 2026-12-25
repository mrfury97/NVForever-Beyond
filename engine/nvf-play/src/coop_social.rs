//! The co-op interaction wheel [design]: looking at another player shows an Interact
//! prompt, as Talk shows on an NPC; E opens a wheel styled as the weapon wheel's with
//! **Duel**, **Trade** and **Play Caravan**. Choosing one asks the other player with a Y/N prompt that
//! names the sender ([`invite`]).
//!
//! - **Duel** ([`duel`]): pistols only, and only with room (outdoors, an open line through
//!   the challenger; lack of room is the one reason shown when both are missing). Once
//!   accepted both are told to equip a pistol if they have none, then to stand a few steps
//!   apart with their backs turned; a hidden countdown (2–7 s) holds both players still,
//!   cameras too; an orange sweep (VATS mode's, `crate::vats_mode::look_at`) is the signal
//!   to draw. The first shot to land wins (each game judges its own shot by its aim against
//!   the other's body; the challenger's game says who was first). No damage is done: the
//!   host's hits on the other's stand-in are dropped while it lasts (nvforever `coop.rs`,
//!   [`Social::spares`]); the loser is knocked down and thrown a few feet back.
//! - **Trade** ([`trade`]): browse the other's inventory and ask for items; the owner
//!   prices each item asked for (a price for one); the asker buys for caps. On the barter
//!   menu's own screen, keys and mouse ([`barter`]).
//!
//! - **Play Caravan**: the Caravan menu against the other player, both games opened at the
//!   bet (`crate::caravan`, the stake in `crate::stake`). The slice is greyed on the wheel
//!   while the player owns too few cards. This module carries the menu's messages
//!   ([`caravan_bridge`], `crate::caravan::PvpWire`): the stake, each deck, every move,
//!   and the end of the session (leaving, a lost link).
//!
//! The messages ride the players' actions ([`wire`], `crate::coop_tables`); nvforever
//! `coop.rs` fills [`SocialMates`] with where the others are each frame. The loser's own
//! game knocks it down and throws it (`Social::fall`); the other players see it lying
//! through its ordinary state (`nvforever::coop`), not thrown the same: the
//! throw's velocity is told ([`wire::Msg::Thrown`]) and logged, and nothing more.
//!
//! An invitation is answered with Y or N (Enter and Esc too; on a controller Y and X),
//! as the pause menu's questions are.
//!
//! Log lines: `co-op social: …` (invitations, wheel picks, duel phases, trades).
//!
//! Test aid `NVF_PLAY_TEST_SOCIAL=<seconds>:<step>[,...]`: `face` turns the view to the
//! nearest other player's chest at once; `drawface` does so only once a duel's signal to
//! draw has come, turning over [`AID_TURN_SECONDS`] (a player spinning round to shoot;
//! for recorded demos); `drawshoot` turns so too, then after [`AID_SHOT_REACTION`]
//! shoots (the trigger pulled [`AID_SHOT_SECONDS`] of every [`AID_SHOT_EVERY`]) while the
//! draw lasts; `turnback` turns the back to the nearest other player over
//! [`AID_TURNBACK_SECONDS`], only while a duel is getting into position with the two far
//! enough apart (a duel's stance, for recorded demos: give it again and again);
//! `pick=duel|trade|caravan` points the open wheel at a slice.

pub mod barter;
pub mod draw;
pub mod duel;
pub mod invite;
pub mod trade;
pub mod wheel;
pub mod wire;

use fnv_util::words::{tr, trf};
use crate::bindings::{Control, ControlInput};
use crate::coop_tables::{game, Tables};
use crate::player::{MoveIntent, Player};
use crate::sim::SimState;
use crate::{PlaySet, PlayState};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use duel::{Duel, Out};
use fnv_sim::FormId;
use invite::{Invites, Settled};
use rand_core::{RngCore, SeedableRng};
use trade::{Sale, Trade};
use fnv_game::caravan as rules;
use wheel::Wheel;
use wire::{Data, Kind, Line, Msg, Units};

/// How close another player must be for the Interact prompt, game units (an NPC's
/// activation reach is `activate::pick::REACH`; a little more, as the other player moves).
pub const INTERACT_REACH: f32 = 220.0;
/// The body the crosshair is tested against: a vertical capsule from the feet, game units.
const BODY_RADIUS: f32 = 30.0;
const BODY_HEIGHT: f32 = 128.0;
/// Real seconds a banner line stays.
const BANNER_SECONDS: f32 = 4.0;
/// The real seconds a trade waits for the answers to buys in flight after it closes.
const TRADE_LINGER: f32 = 6.0;
/// A guest that has lost the host this long is taken as the one who disconnected: its duel
/// is called off [design: long enough to ride out a short drop].
const DROPPED_SECONDS: f32 = 10.0;
/// Real seconds an accepted game of Caravan waits for the player to be free to open it
/// (not in a menu or paused) before it is called off [design].
const CARAVAN_OPEN_SECONDS: f32 = 15.0;
/// The orange sweep: how long it crosses and how long its grade fades (real seconds).
pub const SWEEP_SECONDS: f32 = crate::vats_mode::ENTER_SWIPE;
pub const SWEEP_FADE: f32 = 0.9;

/// The other players (piece 2's `crate::coop_mates`, filled by nvforever's `coop.rs`).
pub use crate::coop_mates::{Mate, SocialMates};

/// The other player `id`, if it is in the session.
pub fn mate(mates: &SocialMates, id: u8) -> Option<&Mate> {
    mates.mates.iter().find(|m| m.id == id)
}

/// A trade going on: its book, and the barter screen it is shown on ([`barter`]).
#[derive(Debug)]
pub struct TradeUi {
    pub book: Trade,
    pub name: String,
    /// The other player's puppet here (the screen's merchant).
    pub puppet: u32,
    /// The barter screen has been opened.
    pub opened: bool,
    /// What just happened, for the line under the lists, and when (real seconds).
    pub event: Option<(String, f32)>,
    /// Closed at: waiting for the answers to buys in flight.
    pub closing: Option<f32>,
    last_stock: f32,
}

/// A sale this player agreed to: `count` of `item`'s `units` go to player `with` (the
/// trade `nonce`) for `caps` (the price for them all, checked: `trade::cost`); `trade_step`
/// takes the units out of the inventory, with all their extra data, and tells the buyer.
#[derive(Debug, Clone, Copy)]
struct Selling {
    with: u8,
    nonce: u16,
    deal: u32,
    item: u32,
    units: Units,
    count: u16,
    each: u32,
    caps: u32,
}

/// The interaction wheel's state: invitations, the wheel, the session going on.
/// A game of Caravan with another player: the session the menu plays ([`caravan_bridge`]).
#[derive(Debug)]
pub struct CaravanLink {
    pub with: u8,
    pub nonce: u16,
    /// This player invited: it deals and proposes the stake.
    pub inviter: bool,
    /// The menu was asked to open (at, real seconds).
    opened: Option<f32>,
    /// The other's deck as its pages come.
    deck_in: wire::DeckPages,
    /// The other player's leaving or this player's lost link was passed to the menu.
    gone: bool,
    /// The host: since when the other's link has been lost (real seconds).
    mate_lost_since: Option<f32>,
}

/// The seed both games of a session deal Caravan from: the session's nonce, spread.
pub fn caravan_seed(nonce: u16) -> u64 {
    (nonce as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xC0A7_CA2A
}

#[derive(Resource, Default, Debug)]
pub struct Social {
    pub invites: Invites,
    pub wheel: Option<Wheel>,
    pub duel: Option<Duel>,
    pub trade: Option<TradeUi>,
    pub caravan: Option<CaravanLink>,
    /// A line shown under the crosshair, until (real seconds).
    pub banner: Option<(String, f32)>,
    /// When the duel's sweep began (real seconds).
    pub sweep_at: Option<f32>,
    /// This player lost a duel and is to be knocked down and thrown (done by `duel_step`).
    fall: bool,
    /// This player lost a duel and is thrown with this velocity (game units a second):
    /// the knockdown's camera follows the body (`nvforever::player_knockdown`) and takes
    /// this.
    pub thrown: Option<[f32; 3]>,
    /// Attacks begun by this player as last seen (`combat::WeaponAnim::attacks`).
    attacks: Option<u32>,
    /// Caps to give back (buys the other could not honour), and sales to carry out.
    refund: u32,
    sales: Vec<Selling>,
    /// A guest: since when its link to the host has been lost (real seconds).
    host_lost_since: Option<f32>,
    rng: Option<rand_chacha::ChaCha8Rng>,
    /// The wheel was open this frame: its Activate press is not also the prompt's
    /// ([`target`]).
    wheel_had_input: bool,
    /// The wheel closed and the attack and aim buttons are still down: they stay the
    /// wheel's until let go (the click that asked does not also fire).
    wheel_release: bool,
    stats: Stats,
}

#[derive(Debug, Default)]
struct Stats {
    wheels: u32,
    invites: u32,
    accepted: u32,
    duels: u32,
    trades: u32,
    caravans: u32,
    sold: u32,
    bought: u32,
}

impl Social {
    /// The wheel or the trade's screen has the mouse and the keys.
    pub fn holds_input(&self) -> bool {
        self.wheel.is_some() || self.trade.as_ref().is_some_and(|t| t.closing.is_none())
    }

    /// The wheel closed this frame (Esc, a click, a key): that press is the wheel's, so
    /// the pause menu does not also open on it (`crate::pause`).
    pub fn closed_now(&self) -> bool {
        self.wheel_had_input && self.wheel.is_none()
    }

    /// The duel's countdown: this player is held still, its view too.
    pub fn frozen(&self) -> bool {
        self.duel.as_ref().is_some_and(Duel::frozen)
    }

    /// Hits on player `id` do nothing now: it is this player's duel opponent.
    pub fn spares(&self, id: u8) -> bool {
        self.duel.as_ref().is_some_and(|d| d.with == id && d.harmless())
    }

    /// Busy with another player: invitations are declined by themselves.
    pub fn busy(&self) -> bool {
        self.duel.is_some() || self.trade.is_some() || self.caravan.is_some()
    }

    /// The image-space look of the duel's signal, as VATS mode's ([`crate::vats_mode::VatsMode::look`]).
    pub fn sweep_look(&self, now: f32) -> [f32; 4] {
        sweep_look(self.sweep_at.map(|t| now - t))
    }

    fn say(&mut self, line: impl Into<String>, now: f32) {
        let line = line.into();
        info!("co-op social: on screen: {line:?}");
        self.banner = Some((line, now + BANNER_SECONDS));
    }

    fn rng(&mut self) -> &mut rand_chacha::ChaCha8Rng {
        self.rng.get_or_insert_with(|| {
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
            rand_chacha::ChaCha8Rng::seed_from_u64(seed)
        })
    }
}

/// Test aid `NVF_PLAY_TEST_SWEEP_SHOTS=<folder>[:<seconds>,...]`: screenshots of the duel's
/// signal to draw, each so many real seconds after it (default: 0.05, 0.15, 0.25, 0.35,
/// 0.6, 0.9, 1.5), saved as `sweep-<seconds>.png` in the folder, so a run catches the
/// flash whenever the random countdown ends.
fn sweep_shots(social: Res<Social>, real: Res<Time<Real>>, mut commands: Commands, mut seen: Local<Option<f32>>, mut due: Local<Vec<(f32, std::path::PathBuf)>>) {
    use bevy::render::view::screenshot::{save_to_disk, Screenshot};
    let Some(spec) = std::env::var_os("NVF_PLAY_TEST_SWEEP_SHOTS") else { return };
    let spec = spec.to_string_lossy().into_owned();
    let now = real.elapsed_secs();
    if social.sweep_at.is_some() && social.sweep_at != *seen {
        *seen = social.sweep_at;
        // A drive letter's colon is part of the folder: the times follow the last colon.
        let (dir, times) = match spec.rsplit_once(':').filter(|(_, t)| t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')) {
            Some((d, t)) if !t.is_empty() => (d.to_string(), t.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()),
            _ => (spec.clone(), vec![0.05, 0.15, 0.25, 0.35, 0.6, 0.9, 1.5]),
        };
        let at = social.sweep_at.unwrap_or(now);
        for t in times {
            due.push((at + t, std::path::Path::new(&dir).join(format!("sweep-{t:.2}.png"))));
        }
        info!("test aid: sweep shots: the signal to draw at {at:.2}, {} shots to {dir}", due.len());
    }
    let (fire, keep): (Vec<_>, Vec<_>) = due.drain(..).partition(|(t, _)| *t <= now);
    *due = keep;
    for (_, path) in fire {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        info!("test aid: sweep shot {} (look {:?})", path.display(), social.sweep_look(now));
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
    }
}

/// The sweep `since` real seconds after the signal: the swipe across, then the amber
/// grade fading (VATS mode's look: edge, band, wash, grade).
pub fn sweep_look(since: Option<f32>) -> [f32; 4] {
    match since {
        Some(t) if (0.0..SWEEP_SECONDS).contains(&t) => crate::vats_mode::look_at(true, Some(t), None),
        Some(t) if (SWEEP_SECONDS..SWEEP_SECONDS + SWEEP_FADE).contains(&t) => {
            let f = (t - SWEEP_SECONDS) / SWEEP_FADE;
            [2.0, 0.0, crate::vats_mode::WASH_START * (1.0 - f), 1.0 - f]
        }
        _ => [0.0; 4],
    }
}

/// Where along the view ray (`eye`, `dir` unit) it passes through a standing body at
/// `feet`, if it does within `reach`.
pub fn ray_meets_body(eye: [f32; 3], dir: [f32; 3], feet: [f32; 3], reach: f32) -> Option<f32> {
    let flat = dir[0] * dir[0] + dir[1] * dir[1];
    let (fx, fy) = (feet[0] - eye[0], feet[1] - eye[1]);
    // Straight down or up: the body's axis is met only from right above it.
    let t = if flat < 1e-6 { fx.hypot(fy).le(&BODY_RADIUS).then_some(0.0)? } else { (fx * dir[0] + fy * dir[1]) / flat };
    let t = t.max(0.0);
    let (px, py, pz) = (eye[0] + dir[0] * t, eye[1] + dir[1] * t, eye[2] + dir[2] * t);
    let off = (px - feet[0]).hypot(py - feet[1]);
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-6);
    let along = t * len;
    (off <= BODY_RADIUS && pz >= feet[2] - 4.0 && pz <= feet[2] + BODY_HEIGHT && along <= reach).then_some(along)
}

pub struct CoopSocialPlugin;

impl Plugin for CoopSocialPlugin {
    fn build(&self, app: &mut App) {
        crate::player::MoveStep::SocialHold.configure(app);
        app.init_resource::<Social>()
            .init_resource::<Tables>()
            .init_resource::<SocialMates>()
            .init_resource::<AidShoot>()
            .add_systems(Update, social_aid.in_set(PlaySet::Input).before(input))
            .add_systems(Update, sweep_shots)
            .add_systems(Update, social_aid_trigger.in_set(PlaySet::Input).after(crate::control::read_controls))
            .add_systems(Update, input.in_set(PlaySet::Input).after(crate::weapon_wheel::WheelRead).after(crate::flashlight::menu_key).before(crate::control::read_controls))
            .add_systems(Update, hold.in_set(crate::player::MoveStep::SocialHold).after(crate::control::enforce_locks))
            .add_systems(Update, target.in_set(PlaySet::Activation).after(crate::activate::find_target).before(crate::activate::activate))
            .add_systems(Update, (talk, duel_step, trade_step, caravan_bridge).chain().in_set(PlaySet::Ui).run_if(Tables::coop_active))
            .add_systems(Update, trade_screen.in_set(PlaySet::Ui).after(crate::menu::MenuSystems).after(trade_step).run_if(Tables::coop_active))
            .add_systems(Last, report);
        draw::build(app);
    }
}

/// What [`input`] reads beside the controls: the tables, the others, the menu key's hold,
/// and the scripts (for the cards the player owns).
type InputExtras<'w> = (ResMut<'w, Tables>, Res<'w, SocialMates>, Option<ResMut<'w, crate::flashlight::MenuKeyHold>>, Option<Res<'w, crate::script::ScriptState>>);

/// Keys and the mouse while the wheel or the trade panel is open, and the Y/N of an
/// invitation; the game's own controls stay off meanwhile (as the weapon wheel's,
/// `PlayerControl::wheel`), and while the duel's countdown holds the player.
#[allow(clippy::too_many_arguments)]
fn input(
    input: ControlInput,
    motion: Res<AccumulatedMouseMotion>,
    real: Res<Time<Real>>,
    state: Res<State<PlayState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut social: ResMut<Social>,
    mut control: ResMut<crate::control::PlayerControl>,
    (mut tables, mates, mut menu_key, script): InputExtras,
) {
    let now = real.elapsed_secs();
    let s = &mut *social;
    let playing = *state.get() == PlayState::Playing;
    let mut out: Vec<(u8, Msg)> = Vec::new();
    let keys = &input.keys;
    // The invitation on screen.
    if playing && s.wheel.is_none() && s.invites.shown().is_some() {
        if let Some(mut yes) = answer(&input) {
            let shown = *s.invites.shown().unwrap();
            // A game of Caravan needs a deck: with too few cards the invitation is declined.
            let owned = caravan_cards(script.as_deref());
            if yes && shown.kind == Kind::Caravan && owned < rules::MIN_DECK {
                s.say(crate::caravan::refusal_line(owned), now);
                yes = false;
            }
            info!("co-op social: {} the invitation of player {} ({})", if yes { "accepted" } else { "declined" }, shown.with + 1, shown.kind.label());
            if let Some(Settled::Accepted { with, kind, nonce, inviter }) = s.invites.answer(yes, &mut out) {
                start(s, with, kind, nonce, inviter, &mates, now, &mut out);
            }
        }
    }
    // The wheel.
    // The pointer's travel in units of the wheel as drawn, at the UI scale (as the weapon wheel's).
    let k = windows.single().map_or(1.0, |w| 960.0 / w.height().max(1.0)) / crate::interface::unit_scale();
    s.wheel_had_input = s.wheel.is_some();
    let stepped = s.wheel.as_mut().map(|w| {
        let moved = if playing { motion.delta * k } else { Vec2::ZERO };
        // On a controller the right stick points, as on the weapon wheel (y down).
        let stick = (playing && input.bindings.device == crate::bindings::InputDevice::Controller).then(|| {
            let s = crate::pad::stick(&input.pads, false);
            Vec2::new(s.x, -s.y)
        });
        let choose = playing && (input.mouse.just_pressed(MouseButton::Left) || input.just_pressed(Control::Activate));
        // Menu Mode (Tab, or B on a controller) backs out, as Esc and a right click do.
        let back = input.just_pressed(Control::MenuMode);
        let cancel = !playing || back || input.mouse.just_pressed(MouseButton::Right) || keys.just_pressed(KeyCode::Escape) || mate(&mates, w.with).is_none_or(|m| !m.here || m.lost);
        (w.step(moved, stick, None, choose, cancel), w.with, w.name.clone())
    });
    // The Menu Mode press that closed the wheel is the wheel's: used up, so its release
    // opens no Pip-Boy and its hold switches no flashlight (`crate::flashlight`), as VATS
    // mode does with it [design: B and Tab back out of the wheel without opening the Pip-Boy].
    if s.wheel_had_input && input.just_pressed(Control::MenuMode) {
        if let Some(hold) = menu_key.as_deref_mut() {
            hold.consume();
        }
    }
    match stepped {
        Some((wheel::Step::Cancelled, ..)) => {
            info!("co-op social: wheel closed: nothing chosen");
            s.wheel = None;
        }
        Some((wheel::Step::Refused(why), ..)) => s.say(why, now),
        Some((wheel::Step::Chose(kind), with, name)) => {
            s.wheel = None;
            match mates.me.map(|me| s.invites.send(me, with, kind, now, &mut out)) {
                Some(Ok(_)) => {
                    s.stats.invites += 1;
                    info!("co-op social: wheel: {} asked of {name} (player {})", kind.label(), with + 1);
                    s.say(trf("Waiting for {name} to answer…", &[("name", &name)]), now);
                }
                Some(Err(why)) => s.say(trf("Still {why}", &[("why", &why)]), now),
                None => {}
            }
        }
        _ => {}
    }
    // Closed by a click or a key: that press is not the game's, nor is the button held on.
    if s.closed_now() {
        s.wheel_release = true;
    }
    if s.wheel_release && !input.pressed(Control::Use) && !input.pressed(Control::Block) && !input.mouse.pressed(MouseButton::Left) && !input.mouse.pressed(MouseButton::Right) {
        s.wheel_release = false;
    }
    if s.holds_input() || s.frozen() || s.wheel_release {
        control.wheel = true;
        (control.trigger, control.aiming) = (false, false);
    }
    for (to, m) in out {
        tables.send(to as u32, game::SOCIAL, m.encode());
    }
}

/// The answer to the question on screen this frame: Y or Enter yes, N or Esc no (as the
/// pause menu's questions, `crate::pause`); on a controller Y yes and X no [design].
fn answer(input: &ControlInput) -> Option<bool> {
    let pad = |b: GamepadButton| input.pads.iter().any(|p| p.just_pressed(b));
    if input.keys.any_just_pressed([KeyCode::KeyY, KeyCode::Enter, KeyCode::NumpadEnter]) || pad(GamepadButton::North) {
        Some(true)
    } else if input.keys.any_just_pressed([KeyCode::KeyN, KeyCode::Escape]) || pad(GamepadButton::West) {
        Some(false)
    } else {
        None
    }
}

/// A step of `NVF_PLAY_TEST_SOCIAL` (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
enum AidStep {
    Face,
    /// Face the other player, only once the duel's signal came, turning smoothly.
    DrawFace,
    /// As [`AidStep::DrawFace`], then shoot while the draw lasts.
    DrawShoot,
    /// Turn the back to the other player, smoothly.
    TurnBack,
    Pick(Kind),
}

/// How long the test aid's `drawface` turn takes (seconds).
const AID_TURN_SECONDS: f32 = 0.3;
/// How long the test aid's `turnback` turn takes (seconds).
const AID_TURNBACK_SECONDS: f32 = 0.8;
/// The test aid's `drawshoot`: the trigger held this long of every [`AID_SHOT_EVERY`]
/// seconds (a semi-automatic pistol fires once a pull).
const AID_SHOT_SECONDS: f32 = 0.12;
const AID_SHOT_EVERY: f32 = 0.35;
/// The test aid's `drawshoot` waits this long once turned before its first shot (a
/// player's reaction; the throw then shows after the signal's sweep).
const AID_SHOT_REACTION: f32 = 0.6;

/// A test aid turn under way: since (aid seconds), how long, from and to (heading,
/// pitch), and whether `drawshoot` shoots once it ends.
type AidTurn = (f32, f32, [f32; 2], [f32; 2], bool);

/// When the test aid's `drawshoot` began shooting (aid seconds), while the draw lasts.
#[derive(Resource, Default)]
struct AidShoot(Option<f32>);

fn aid_steps(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    crate::test_aid::timed(v)?
        .into_iter()
        .map(|(t, rest)| {
            let step = match rest {
                "face" => AidStep::Face,
                "drawface" => AidStep::DrawFace,
                "drawshoot" => AidStep::DrawShoot,
                "turnback" => AidStep::TurnBack,
                "pick=duel" => AidStep::Pick(Kind::Duel),
                "pick=trade" => AidStep::Pick(Kind::Trade),
                "pick=caravan" => AidStep::Pick(Kind::Caravan),
                _ => return Err(format!("{rest:?}: expected face, drawface, drawshoot, turnback or pick=duel|trade|caravan")),
            };
            Ok((t, step))
        })
        .collect()
}

/// `NVF_PLAY_TEST_SOCIAL` (module docs).
fn social_aid(
    time: crate::pause::AidTime,
    mut steps: Local<Option<Vec<(f32, AidStep)>>>,
    (mut turn, mut shoot): (Local<Option<AidTurn>>, ResMut<AidShoot>),
    mut social: ResMut<Social>,
    mates: Res<SocialMates>,
    player: Option<ResMut<Player>>,
    control: Res<crate::control::PlayerControl>,
) {
    let steps = steps.get_or_insert_with(|| match std::env::var("NVF_PLAY_TEST_SOCIAL") {
        Ok(v) => aid_steps(&v).unwrap_or_else(|e| {
            warn!("test aid: NVF_PLAY_TEST_SOCIAL: {e}");
            Vec::new()
        }),
        Err(_) => Vec::new(),
    });
    if steps.is_empty() {
        return;
    }
    let (Some(now), Some(mut player)) = (time.world_secs(), player) else { return };
    // A `drawface` or `turnback` turn under way: heading along the shorter way round,
    // pitch straight.
    if let Some((since, secs, from, to, then_shoot)) = *turn {
        let k = ((now - since) / secs).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        let dh = (to[0] - from[0] + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        (player.heading, player.pitch) = (from[0] + dh * k, from[1] + (to[1] - from[1]) * k);
        if k >= 1.0 {
            *turn = None;
            if then_shoot && shoot.0.is_none() {
                info!("test aid: social drawshoot: shooting");
                shoot.0 = Some(now + AID_SHOT_REACTION);
            }
        }
    }
    let due: Vec<AidStep> = steps.iter().filter(|(t, _)| *t <= now).map(|&(_, s)| s).collect();
    steps.retain(|(t, _)| *t > now);
    for step in due {
        match step {
            AidStep::DrawFace | AidStep::DrawShoot => {
                let drawing = social.duel.as_ref().is_some_and(Duel::drawing);
                let near = mates.mates.iter().filter(|m| m.here && !m.lost).min_by(|a, b| dist2(a.feet, player.feet).total_cmp(&dist2(b.feet, player.feet)));
                if let (true, None, Some(m)) = (drawing, *turn, near) {
                    let chest = [m.feet[0], m.feet[1], m.feet[2] + BODY_HEIGHT * 0.6];
                    let (h, p) = crate::control::Crosshair::aim_at(control.crosshair.as_ref(), player.eye(), chest);
                    if (h - player.heading).abs() > 1e-3 || (p - player.pitch).abs() > 1e-3 {
                        info!("test aid: social drawface: turning to {} over {AID_TURN_SECONDS} s", m.name);
                        *turn = Some((now, AID_TURN_SECONDS, [player.heading, player.pitch], [h, p], step == AidStep::DrawShoot));
                    } else if step == AidStep::DrawShoot && shoot.0.is_none() {
                        shoot.0 = Some(now + AID_SHOT_REACTION);
                    }
                }
            }
            AidStep::TurnBack => {
                let near = mates.mates.iter().filter(|m| m.here && !m.lost).min_by(|a, b| dist2(a.feet, player.feet).total_cmp(&dist2(b.feet, player.feet)));
                // Only while a duel is getting into position, the two far enough apart, and
                // not turned away already: a step given again and again turns once, in time.
                let positioning = social.duel.as_ref().is_some_and(|d| d.phase == duel::Phase::Positioning);
                let apart = |m: &&Mate| dist2(m.feet, player.feet) >= duel::APART.0 * duel::APART.0;
                let Some(m) = near.filter(|m| positioning && turn.is_none() && apart(m)) else { continue };
                let away = (player.feet[0] - m.feet[0]).atan2(player.feet[1] - m.feet[1]).rem_euclid(std::f32::consts::TAU);
                let off = (away - player.heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                if off.abs() < 0.2 {
                    continue;
                }
                info!("test aid: social turnback: from {} over {AID_TURNBACK_SECONDS} s, heading {:.0}", m.name, away.to_degrees());
                *turn = Some((now, AID_TURNBACK_SECONDS, [player.heading, player.pitch], [away, player.pitch], false));
            }
            AidStep::Face => {
                let near = mates.mates.iter().filter(|m| m.here && !m.lost).min_by(|a, b| dist2(a.feet, player.feet).total_cmp(&dist2(b.feet, player.feet)));
                let Some(m) = near else {
                    info!("test aid: social face: nobody here");
                    continue;
                };
                let chest = [m.feet[0], m.feet[1], m.feet[2] + BODY_HEIGHT * 0.6];
                (player.heading, player.pitch) = crate::control::Crosshair::aim_at(control.crosshair.as_ref(), player.eye(), chest);
                info!("test aid: social face {} at ({:.0}, {:.0}, {:.0}): heading {:.1}", m.name, m.feet[0], m.feet[1], m.feet[2], player.heading.to_degrees().rem_euclid(360.0));
            }
            AidStep::Pick(kind) => match social.wheel.as_mut() {
                Some(w) => {
                    w.picked = Kind::ALL.iter().position(|&k| k == kind).filter(|&i| i < w.n).unwrap_or(0);
                    info!("test aid: social pick {}", kind.label());
                }
                None => info!("test aid: social pick {}: no wheel open", kind.label()),
            },
        }
    }
}

/// The test aid's `drawshoot` pulls the trigger while the draw lasts (module docs).
fn social_aid_trigger(time: crate::pause::AidTime, mut shoot: ResMut<AidShoot>, social: Res<Social>, mut control: ResMut<crate::control::PlayerControl>) {
    let Some(since) = shoot.0 else { return };
    if !social.duel.as_ref().is_some_and(Duel::drawing) {
        info!("test aid: social drawshoot: the draw is over, no more shots");
        shoot.0 = None;
        return;
    }
    let Some(now) = time.world_secs() else { return };
    control.trigger = control.weapon_out && now >= since && (now - since).rem_euclid(AID_SHOT_EVERY) < AID_SHOT_SECONDS;
}

/// How many Caravan cards the player owns (0 when the scripts are not running).
fn caravan_cards(script: Option<&crate::script::ScriptState>) -> usize {
    script.and_then(|s| s.rt.as_ref()).map_or(0, |rt| rules::owned(&rt.game).len())
}

/// Why the Play Caravan slice is greyed: too few cards to make a deck (short, for the
/// wheel's two lines).
pub fn caravan_refusal(owned: usize) -> Option<String> {
    (owned < rules::MIN_DECK).then(|| trf("Needs {n} Caravan cards", &[("n", &rules::MIN_DECK)]))
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn caps_of(sim: &SimState) -> u32 {
    sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(fnv_game::caravan::CAPS).max(0) as u32)
}

/// This player's tradeable stock: its inventory but caps, equipped items and quest items;
/// then its caps (the other's screen shows them as this player's caps figure).
fn my_stock(sim: &SimState) -> Vec<Line> {
    let Some(inv) = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()) else { return Vec::new() };
    // One line per row of the barter menu (an item's units at one condition and mods,
    // `menu::model::listing`), a worn group, a planted charge and an entry that is no item
    // (#9520) left out.
    let items = inv
        .groups()
        .filter(|(f, e, _)| !e.equipped && !e.live && !sim.forms.is_not_an_item(*f) && !sim.forms.item(*f).is_some_and(|i| i.quest_item))
        .map(|(f, e, n)| (f.0, units_of(sim, f, &e), n))
        .collect::<Vec<_>>();
    let mut out = trade::tradeable(items, fnv_game::caravan::CAPS.0);
    out.push((fnv_game::caravan::CAPS.0, Units::default(), caps_of(sim).min(u16::MAX as u32) as u16));
    out
}

/// The units of the barter menu's row an inventory group is in: a weapon's or armour's
/// condition (whole when it has none) and its mods (`menu::model::listing`).
fn units_of(sim: &SimState, item: FormId, extra: &fnv_sim::inventory::Extra) -> Units {
    let at = sim.forms.item(item).is_some_and(|i| matches!(i.kind, fnv_sim::forms::ItemKind::Weapon | fnv_sim::forms::ItemKind::Armor)).then(|| extra.condition_or_whole());
    Units { at, mods: extra.mods & Units::MODS_MASK }
}

/// The mod slots a weapon has, as the flag bits of `Extra::mods` (WMI1 to WMI3, bits 1, 2,
/// 4; none for anything that is not a weapon with mods).
pub fn mod_slots(forms: &fnv_sim::forms::FormStore, item: FormId) -> u8 {
    forms.item(item).as_ref().and_then(|i| i.weapon_traits.as_ref()).map_or(0, |t| t.mods.iter().enumerate().map(|(n, m)| u8::from(m.is_some()) << n).sum::<u8>())
}

/// Whether the host's rule lets this sale through (`nvforever`'s social rule for
/// [`Msg::TradeSold`]): groups that add up to `count`, each in bounds, in the item's mod
/// slots, with an owner the load order has. The owner checks it before the units go.
pub fn sale_passes(forms: &fnv_sim::forms::FormStore, item: FormId, count: u16, msg: &Msg) -> bool {
    let Msg::TradeSold { groups, .. } = msg else { return false };
    let slots = mod_slots(forms, item);
    let weapon = forms.item(item).is_some_and(|i| i.weapon_traits.is_some());
    groups.iter().map(|g| u32::from(g.1)).sum::<u32>() == u32::from(count)
        && groups.iter().all(|(d, n)| *n >= 1 && d.in_bounds() && d.mods & !slots == 0 && (d.magazine.is_none() || weapon) && d.owner.is_none_or(|o| forms.sig(FormId(o)).is_some()))
}

fn close_trade(s: &mut Social, now: f32) {
    if let Some(t) = s.trade.as_mut() {
        t.closing.get_or_insert(now);
    }
}

/// An accepted invitation: its session starts here.
#[allow(clippy::too_many_arguments)]
fn start(s: &mut Social, with: u8, kind: Kind, nonce: u16, inviter: bool, mates: &SocialMates, now: f32, out: &mut Vec<(u8, Msg)>) {
    s.stats.accepted += 1;
    let name = name_of(mates, with);
    let me = mates.me.unwrap_or(0);
    info!("co-op social: {} with {name} (player {}) starts ({})", kind.label(), with + 1, if inviter { "this player asked" } else { "they asked" });
    match kind {
        Kind::Duel => {
            s.stats.duels += 1;
            s.duel = Some(Duel::new(me, with, nonce, inviter, now));
            s.attacks = None;
        }
        Kind::Caravan => {
            s.stats.caravans += 1;
            s.caravan = Some(CaravanLink { with, nonce, inviter, opened: None, deck_in: Default::default(), gone: false, mate_lost_since: None });
        }
        Kind::Trade => {
            s.stats.trades += 1;
            let book = Trade::new(with, nonce).numbered_from(nvf_coop::net::new_token() as u32);
            out.push((with, book.browse()));
            let puppet = mate(mates, with).map_or(0, |m| m.reference);
            s.trade = Some(TradeUi { book, name, puppet, opened: false, event: None, closing: None, last_stock: f32::MIN });
        }
    }
}

/// The social state and combat `target` reads.
type TargetState<'w> = (ResMut<'w, Social>, Option<Res<'w, crate::combat::Combat>>, Option<Res<'w, crate::script::ScriptState>>, Option<Res<'w, crate::extra_games::ExtraGames>>);

/// Whether `t` is the world's targeting of another player's stand-in as a person (Talk or
/// Interact), which the social layer takes over or drops. Not the Revive a downed player's
/// body gets (`crate::coop_mates`): that is the target, and stays it [observed:
/// buckallobill, in game: with it dropped here, the revive prompt never appeared].
fn is_stand_in_target(t: &crate::activate::Targeted, mates: &SocialMates) -> bool {
    !matches!(t.action, crate::activate::outcome::Action::Revive { .. }) && mates.mates.iter().any(|m| m.reference == t.form_id)
}

/// What may be up over the game when the prompt is looked for ([`MenuUp`]).
type MenusUp<'w> = (Option<Res<'w, State<PlayState>>>, Option<Res<'w, crate::menu::ActiveMenu>>, Option<Res<'w, crate::weapon_wheel::WeaponWheel>>);

/// The menus that take Activate for themselves, as [`target`] sees them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct MenuUp {
    /// The play state, where there is one (`None`: playing).
    state: Option<PlayState>,
    /// A menu is open (`crate::menu::ActiveMenu`): the Pip-Boy, a container, a barter over
    /// a conversation, the Pip-Boy glance that leaves the game playing.
    menu_open: bool,
    /// The weapon wheel holds the input (docs/design/weapon-wheel.md §5).
    weapon_wheel: bool,
}

impl MenuUp {
    /// Activate goes to the menu: a conversation, any other menu, loading, or the weapon
    /// wheel; only plain play leaves it to the other player's prompt [design, #6010].
    fn takes_activate(self) -> bool {
        self.state.is_some_and(|s| s != PlayState::Playing) || self.menu_open || self.weapon_wheel
    }
}

/// The Interact prompt on another player in reach, and E on it opens the wheel.
#[allow(clippy::too_many_arguments)]
fn target(
    input: ControlInput,
    real: Res<Time<Real>>,
    player: Option<Res<Player>>,
    mut phys: Option<ResMut<crate::phys::PhysState>>,
    control: Res<crate::control::PlayerControl>,
    mates: Res<SocialMates>,
    mut found: ResMut<crate::activate::Target>,
    (mut social, combat, script, extra): TargetState,
    vats: Option<Res<crate::vats_mode::VatsMode>>,
    (state, menu, weapon_wheel): MenusUp,
) {
    let Some(player) = player else { return };
    // A menu that takes Activate is up (a conversation's lines above all): the press is
    // the menu's, so no Talk prompt and no wheel on the other player standing in front
    // [observed: a player's report, #6010, NVForever co-op: choosing a line with the
    // other player between the camera and the actor flashed the wheel open].
    let menu_up = MenuUp {
        state: state.map(|s| *s.get()),
        menu_open: menu.is_some_and(|m| m.0.is_some()),
        weapon_wheel: weapon_wheel.is_some_and(|w| w.holds_input()),
    };
    if menu_up.takes_activate() {
        if found.0.as_ref().is_some_and(|t| is_stand_in_target(t, &mates)) {
            found.0 = None;
        }
        return;
    }
    // VATS has Activate for itself (Accept plays the queued attacks), as for the world's
    // activation (`crate::activate`): no Talk prompt and no wheel on the other player
    // then [observed: buckallobill, in game, NVForever co-op: the host's Accept also
    // opened the wheel on the guest while the attacks played].
    if mates.me.is_none() || social.holds_input() || vats.is_some_and(|v| v.holds_input()) {
        return;
    }
    let (eye, dir) = crate::control::Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
    let wall = phys.as_deref_mut().and_then(|p| {
        let mut f = p.player.as_ref().map_or_else(fnv_phys::Filter::default, |c| fnv_phys::Filter::excluding(c.key()));
        f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        p.world.queries().ray(eye, dir, INTERACT_REACH, &f).filter(|h| !matches!(h.owner, fnv_phys::Owner::Actor { .. })).map(|h| h.distance)
    });
    let near = mates
        .mates
        .iter()
        .filter(|m| m.here && !m.lost && !m.down)
        .filter_map(|m| ray_meets_body(eye, dir, m.feet, INTERACT_REACH).filter(|d| wall.is_none_or(|w| *d <= w + 8.0)).map(|d| (d, m)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    // An invitation waiting for Y or N, or a duel under way: the message box stands where
    // the prompt would (`draw`, mockup 1B), and E there would only open the wheel over it.
    let near = near.filter(|_| social.invites.shown().is_none() && social.duel.is_none());
    let Some((d, m)) = near else {
        // A stand-in actor the world's targeting found (the host): not Talk.
        if found.0.as_ref().is_some_and(|t| is_stand_in_target(t, &mates)) {
            found.0 = None;
        }
        return;
    };
    // Something nearer than the other player keeps the prompt.
    if found.0.as_ref().is_some_and(|t| t.distance + 8.0 < d && t.form_id != m.reference) {
        return;
    }
    let t = crate::activate::Targeted { form_id: m.reference, name: m.name.clone(), action: crate::activate::outcome::Action::Player, distance: d, source: crate::activate::pick::Source::Collision, crime: false, empty: false, through: None };
    if found.0.as_ref() != Some(&t) {
        found.0 = Some(t);
    }
    if !input.just_pressed(Control::Activate) || social.frozen() || social.wheel_had_input {
        return;
    }
    let now = real.elapsed_secs();
    if social.busy() {
        social.say(tr("Finish what you are doing first"), now);
        return;
    }
    // Play Caravan is NVForever's own addition: on the wheel only while the Extra co-op games
    // are on (the host's choice counts for the party).
    let extra_games = crate::extra_games::enabled(extra.as_deref());
    let mut w = Wheel::new(m.id, m.name.clone(), extra_games);
    let mut clear_seen = [0.0f32; 8];
    let room = phys.as_deref_mut().is_some_and(|p| {
        let mut f = p.player.as_ref().map_or_else(fnv_phys::Filter::default, |c| fnv_phys::Filter::excluding(c.key()));
        f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        let from = [player.feet[0], player.feet[1], player.feet[2] + 60.0];
        let clear: [f32; 8] = std::array::from_fn(|i| {
            let a = (i as f32 * 45.0).to_radians();
            let d = [a.sin(), a.cos(), 0.0];
            // People are no walls: actors' hit volumes and characters' capsules (the other
            // player's puppet among them) do not count.
            let hit = p.world.queries().ray(from, d, duel::ROOM_CLEAR, &f).filter(|h| !matches!(h.owner, fnv_phys::Owner::Actor { .. } | fnv_phys::Owner::Character { .. }));
            if let Some(h) = hit.as_ref().filter(|h| h.distance < duel::ROOM_CLEAR) {
                info!("co-op social: room ray {}°: {:?} at {:.0}", i * 45, h.owner, h.distance);
            }
            hit.map_or(duel::ROOM_CLEAR, |h| h.distance)
        });
        clear_seen = clear;
        duel::room_for_duel(mates.interior, &clear)
    });
    let pistol = pistol_in_hand(combat.as_deref());
    w.refusals[0] = duel::duel_refusal(room, pistol).map(str::to_string);
    if extra_games {
        w.refusals[2] = caravan_refusal(caravan_cards(script.as_deref()));
    }
    info!("co-op social: wheel open on {} (player {}); duel: room {room} (clear N..NW {:?}, indoors {}), pistol {pistol}", m.name, m.id + 1, clear_seen.map(|d| d.round() as i32), mates.interior);
    social.stats.wheels += 1;
    social.wheel = Some(w);
}

/// The player has a pistol equipped.
fn pistol_in_hand(combat: Option<&crate::combat::Combat>) -> bool {
    combat.is_some_and(|c| c.player_weapon().filter(|w| Some(*w) != c.fists_id()).and_then(|w| c.player_stats(w)).is_some_and(|s| duel::is_pistol(s.anim_type.as_deref())))
}

/// The duel's countdown holds the player still; the trade panel too (its keys are the
/// panel's).
fn hold(social: Res<Social>, mut intent: ResMut<MoveIntent>, mut control: ResMut<crate::control::PlayerControl>) {
    if !social.frozen() && !social.trade.as_ref().is_some_and(|t| t.closing.is_none()) {
        return;
    }
    let (mut i, mut c) = (*intent, *control);
    (i.forward, i.right, i.jump) = (0.0, 0.0, false);
    (c.trigger, c.aiming, c.reload, c.ammo_swap, c.ready_held, c.auto_move) = (false, false, false, false, None, false);
    intent.set_if_neq(i);
    control.set_if_neq(c);
}

/// The messages heard, the invitations' timeouts, the sessions of players gone.
fn talk(real: Res<Time<Real>>, mut tables: ResMut<Tables>, mut social: ResMut<Social>, mates: Res<SocialMates>, sim: Res<SimState>, mut wire: ResMut<crate::caravan::PvpWire>, extra: Option<Res<crate::extra_games::ExtraGames>>) {
    let now = real.elapsed_secs();
    let s = &mut *social;
    let mut out: Vec<(u8, Msg)> = Vec::new();
    let Some(me) = tables.me.filter(|_| tables.on) else {
        // Out of co-op: everything ends.
        if s.duel.is_some() || s.trade.is_some() || s.caravan.is_some() || s.wheel.is_some() || s.invites.out.is_some() || !s.invites.asked.is_empty() {
            info!("co-op social: the session ended: everything with the others is off");
            if s.caravan.as_ref().is_some_and(|c| !c.gone) {
                wire.inbox.push(crate::caravan::PvpIn::Dropped);
            }
            let stats = std::mem::take(&mut s.stats);
            *s = Social { stats, ..Default::default() };
        }
        return;
    };
    let actions = tables.take_actions(game::SOCIAL);
    for (from, to, blob) in actions {
        if to != me as u32 {
            continue;
        }
        let Some(m) = Msg::decode(&blob) else {
            warn!("co-op social: player {} sent a message this game cannot read", from + 1);
            continue;
        };
        let nonce = m.nonce();
        match m {
            Msg::Invite { kind, nonce } => {
                // A game NVForever adds is not on this game while the Extra co-op games are off:
                // the invitation is declined without a prompt, as when busy.
                let off = kind == Kind::Caravan && !crate::extra_games::enabled(extra.as_deref());
                let busy = s.busy() || off;
                let shown_before = s.invites.asked.len();
                if let Some(Settled::Accepted { with, kind, nonce, inviter }) = s.invites.heard(me, from, kind, nonce, now, busy, &mut out) {
                    start(s, with, kind, nonce, inviter, &mates, now, &mut out);
                } else if s.invites.asked.len() > shown_before {
                    info!("co-op social: player {} asks: {}", from + 1, invite::invite_line(&name_of(&mates, from), kind));
                } else if busy {
                    info!("co-op social: player {}'s invitation declined: {}", from + 1, if off { "the Extra co-op games are off" } else { "this player is busy" });
                }
            }
            Msg::Answer { nonce, yes } => match s.invites.answered(from, nonce, yes) {
                Some(Settled::Accepted { with, kind, nonce, inviter }) => start(s, with, kind, nonce, inviter, &mates, now, &mut out),
                Some(Settled::Declined { with, kind }) => {
                    let line = trf("{name} declined {what}", &[("name", &name_of(&mates, with)), ("what", &invitation_word(kind))]);
                    s.say(line, now);
                }
                _ => {}
            },
            Msg::Quit { nonce } if s.invites.asked.iter().any(|i| i.nonce == nonce && i.with == from) => {
                s.invites.withdrawn(from, nonce);
            }
            Msg::Thrown { velocity, .. } => {
                let velocity = velocity.map(|v| v as f32);
                info!("co-op social: player {} was thrown at ({:.0}, {:.0}, {:.0}) units/s in its own game", from + 1, velocity[0], velocity[1], velocity[2]);
            }
            m @ (Msg::Quit { .. } | Msg::DuelReady { .. } | Msg::DuelFreeze { .. } | Msg::DuelHit { .. } | Msg::DuelOver { .. }) if s.duel.as_ref().is_some_and(|d| d.nonce == nonce && d.with == from) => {
                let d = s.duel.as_mut().unwrap();
                let outs = d.heard(&m, now);
                duel_outs(s, outs, &mates, now, &mut out);
            }
            Msg::Quit { nonce } if s.trade.as_ref().is_some_and(|t| t.book.nonce == nonce && t.book.with == from) => {
                let line = trf("{name} left the trade", &[("name", &name_of(&mates, from))]);
                s.say(line, now);
                close_trade(s, now);
            }
            Msg::Quit { .. } if s.caravan.as_ref().is_some_and(|c| c.nonce == nonce && c.with == from) => wire.inbox.push(crate::caravan::PvpIn::Forfeit),
            Msg::CaravanBet { funds, offer, agreed, .. } if s.caravan.as_ref().is_some_and(|c| c.nonce == nonce && c.with == from) => wire.inbox.push(crate::caravan::PvpIn::Bet { funds, offer, agreed }),
            Msg::CaravanMove { mv, .. } if s.caravan.as_ref().is_some_and(|c| c.nonce == nonce && c.with == from) => wire.inbox.push(crate::caravan::PvpIn::Move(mv.flipped())),
            Msg::CaravanDeck { page, pages, cards, .. } if s.caravan.as_ref().is_some_and(|c| c.nonce == nonce && c.with == from) => {
                if let Some(deck) = s.caravan.as_mut().and_then(|c| c.deck_in.push(page, pages, cards)) {
                    wire.inbox.push(crate::caravan::PvpIn::Deck(deck.into_iter().map(FormId).collect()));
                }
            }
            m if s.trade.as_ref().is_some_and(|t| t.book.nonce == nonce && t.book.with == from) => trade_heard(s, m, &sim, now, &mut out),
            _ => debug!("co-op social: a message of a session that is over: {m:?}"),
        }
    }
    for st in s.invites.step(now, &mut out) {
        match st {
            Settled::Lapsed { with, kind, mine: true } => {
                let line = trf("{name} did not answer {what}", &[("name", &name_of(&mates, with)), ("what", &invitation_word(kind))]);
                s.say(line, now);
            }
            Settled::Lapsed { with, .. } => info!("co-op social: player {}'s invitation lapsed", with + 1),
            _ => {}
        }
    }
    // A player gone (left, lost): its sessions end.
    let gone = |id: u8| mate(&mates, id).is_none_or(|m| m.lost);
    // A duel ends when either player goes. A link lost looks the same from both ends, so
    // the session decides: the host stays, and a guest that has lost the host for
    // DROPPED_SECONDS (or has no session left) is the one who disconnected.
    let host_lost = mates.me.is_none() || (mates.me != Some(0) && mate(&mates, 0).is_some_and(|m| m.lost));
    s.host_lost_since = if host_lost { s.host_lost_since.or(Some(now)) } else { None };
    let dropped = mates.me.is_none() || s.host_lost_since.is_some_and(|t| now - t >= DROPPED_SECONDS);
    let left = |id: u8| mates.me.is_some() && mate(&mates, id).is_none();
    for i in s.invites.asked.iter().map(|i| i.with).chain(s.invites.out.map(|o| o.with)).filter(|&i| gone(i)).collect::<Vec<_>>() {
        s.invites.gone(i);
    }
    if let Some(d) = s.duel.as_mut().filter(|d| (dropped || left(d.with)) && !d.done()) {
        let outs = if dropped {
            info!("co-op social: duel with player {}: this player's link was lost", d.with + 1);
            d.this_dropped()
        } else {
            info!("co-op social: duel with player {}: they left", d.with + 1);
            d.other_gone()
        };
        duel_outs(s, outs, &mates, now, &mut out);
        s.duel = None;
    }
    // A game of Caravan: the menu is told, and the one who disconnects loses. The host sees
    // its mate's link lost, not its own: after the grace period the mate is the one who
    // disconnected, and the host's game ends (the mate's own game forfeits for itself).
    if let Some(c) = s.caravan.as_mut() {
        let lost = mates.me == Some(0) && mate(&mates, c.with).is_some_and(|m| m.lost);
        c.mate_lost_since = if lost { c.mate_lost_since.or(Some(now)) } else { None };
    }
    let mate_dropped = |c: &CaravanLink| c.mate_lost_since.is_some_and(|t| now - t >= DROPPED_SECONDS);
    if let Some(c) = s.caravan.as_mut().filter(|c| !c.gone && (dropped || left(c.with) || mate_dropped(c))) {
        c.gone = true;
        if dropped {
            info!("co-op social: caravan with player {}: this player's link was lost", c.with + 1);
            wire.inbox.push(crate::caravan::PvpIn::Dropped);
        } else {
            info!("co-op social: caravan with player {}: they left", c.with + 1);
            wire.inbox.push(crate::caravan::PvpIn::Forfeit);
        }
    }
    if s.trade.as_ref().is_some_and(|t| gone(t.book.with) && t.closing.is_none()) {
        close_trade(s, now);
    }
    for (to, m) in out {
        tables.send(to as u32, game::SOCIAL, m.encode());
    }
}

fn name_of(mates: &SocialMates, id: u8) -> String {
    mate(mates, id).map_or_else(|| trf("Player {n}", &[("n", &(id + 1))]), |m| m.name.clone())
}

fn invitation_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Duel => tr("your challenge"),
        Kind::Trade => tr("your offer to trade"),
        Kind::Caravan => tr("your game of Caravan"),
    }
}

/// The Caravan menu's messages to the other player, and the session's end: the menu is
/// asked to open once the invitation is accepted; what it says goes out (the stake, a deck
/// in pages, each move, leaving) and the session is over when the menu has closed.
fn caravan_bridge(real: Res<Time<Real>>, mut social: ResMut<Social>, mut tables: ResMut<Tables>, mut wire: ResMut<crate::caravan::PvpWire>, mates: Res<SocialMates>) {
    let now = real.elapsed_secs();
    let s = &mut *social;
    let Some(c) = s.caravan.as_mut() else {
        wire.out.clear();
        wire.open = None;
        // An open menu still has to hear that the session is gone.
        if wire.playing.is_none() {
            wire.inbox.clear();
        }
        return;
    };
    let (with, nonce) = (c.with, c.nonce);
    match c.opened {
        None if wire.open.is_none() && wire.playing.is_none() => {
            c.opened = Some(now);
            let reference = mate(&mates, with).map_or(0, |m| m.reference);
            // What the other already said (its caps beside its answer) stays: `talk` only
            // passes on the messages of this session, so none is stale.
            wire.open = Some(crate::caravan::PvpOpen { mate: with, name: name_of(&mates, with), reference: FormId(reference), leads: c.inviter, seed: caravan_seed(nonce) });
            info!("co-op social: caravan with player {}: the menu is asked to open", with + 1);
            return;
        }
        Some(at) if wire.open.is_some() && now - at >= CARAVAN_OPEN_SECONDS => {
            info!("co-op social: caravan with player {}: this player could not open the menu in time; called off", with + 1);
            wire.open = None;
            wire.out.push(crate::caravan::PvpOut::Forfeit);
        }
        _ => {}
    }
    for o in std::mem::take(&mut wire.out) {
        let msgs = match o {
            crate::caravan::PvpOut::Deck(d) => wire::deck_pages(nonce, &d.into_iter().map(|f| f.0).collect::<Vec<_>>()),
            crate::caravan::PvpOut::Move(m) => match wire::CaravanMove::of(m) {
                Some(mv) => vec![Msg::CaravanMove { nonce, mv }],
                None => {
                    warn!("co-op social: a caravan move that does not fit the wire: {m:?}");
                    Vec::new()
                }
            },
            crate::caravan::PvpOut::Bet { funds, offer, agreed } => vec![Msg::CaravanBet { nonce, funds, offer, agreed }],
            crate::caravan::PvpOut::Forfeit => vec![Msg::Quit { nonce }],
        };
        for m in msgs {
            tables.send(with as u32, game::SOCIAL, m.encode());
        }
    }
    // The menu closed (or never opened): the session is over.
    if c.opened.is_some() && wire.open.is_none() && wire.playing.is_none() {
        info!("co-op social: caravan with player {} is over", with + 1);
        s.caravan = None;
        wire.inbox.clear();
    }
}

/// What the duel asked for.
fn duel_outs(s: &mut Social, outs: Vec<Out>, mates: &SocialMates, now: f32, out: &mut Vec<(u8, Msg)>) {
    let Some(with) = s.duel.as_ref().map(|d| d.with) else { return };
    for o in outs {
        match o {
            Out::Send(m) => out.push((with, m)),
            Out::Say(line) => s.say(line, now),
            Out::Sweep => {
                info!("co-op social: duel: the signal to draw");
                s.sweep_at = Some(now);
            }
            Out::Thrown => s.fall = true,
            Out::TheyFall => {
                info!("co-op social: duel: {} falls (it is knocked down in its own game)", name_of(mates, with));
            }
        }
    }
}

/// What [`duel_step`] reads and changes beyond the co-op state.
type DuelWorld<'w> = (Option<Res<'w, crate::combat::Combat>>, Option<Res<'w, crate::combat::WeaponAnim>>, ResMut<'w, SimState>, Option<ResMut<'w, crate::script::ScriptState>>);

/// The duel, each frame: the stance, the shots, the loser thrown.
#[allow(clippy::too_many_arguments)]
fn duel_step(
    real: Res<Time<Real>>,
    mut social: ResMut<Social>,
    mates: Res<SocialMates>,
    mut tables: ResMut<Tables>,
    player: Option<Res<Player>>,
    control: Res<crate::control::PlayerControl>,
    mut phys: Option<ResMut<crate::phys::PhysState>>,
    (combat, anim, mut sim, mut script): DuelWorld,
) {
    let now = real.elapsed_secs();
    let s = &mut *social;
    let mut out: Vec<(u8, Msg)> = Vec::new();
    let Some(player) = player else { return };
    if let Some(d) = s.duel.as_ref() {
        let with = d.with;
        let them = mate(&mates, with).cloned();
        let name = name_of(&mates, with);
        let pistol = pistol_in_hand(combat.as_deref());
        let stance = them.as_ref().map_or(duel::Stance::TooFar, |m| duel::stance(pistol, player.feet, player.heading, m.feet));
        let random = s.rng().next_u32();
        let d = s.duel.as_mut().unwrap();
        let outs = d.step(now, stance, &name, random);
        duel_outs(s, outs, &mates, now, &mut out);
        // Its shots: each new attack during the draw, along the aim, against the other's body.
        let attacks = anim.as_deref().map(|a| a.attacks);
        let fired = matches!((s.attacks, attacks), (Some(a), Some(b)) if b != a);
        s.attacks = attacks;
        if fired && s.duel.as_ref().is_some_and(Duel::drawing) {
            let (eye, dir) = crate::control::Crosshair::ray(control.crosshair.as_ref(), player.eye(), player.look_dir());
            let hit = them.as_ref().and_then(|m| ray_meets_body(eye, dir, m.feet, 20_000.0)).filter(|&d| {
                let wall = phys.as_deref_mut().and_then(|p| {
                    let mut f = p.player.as_ref().map_or_else(fnv_phys::Filter::default, |c| fnv_phys::Filter::excluding(c.key()));
                    f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
                    p.world.queries().ray(eye, dir, d, &f).filter(|h| !matches!(h.owner, fnv_phys::Owner::Actor { .. })).map(|h| h.distance)
                });
                wall.is_none_or(|w| w + 8.0 >= d)
            });
            info!("co-op social: duel: a shot {}", hit.map_or("missed".to_string(), |d| format!("hit {name} at {d:.0}")));
            if hit.is_some() {
                let outs = s.duel.as_mut().unwrap().hit(now);
                duel_outs(s, outs, &mates, now, &mut out);
            }
        }
        if s.duel.as_ref().is_some_and(Duel::done) {
            info!("co-op social: duel with player {} is over", with + 1);
            s.duel = None;
        }
    }
    // This player lost: knocked down, thrown away from the winner.
    if std::mem::take(&mut s.fall) {
        let winner = s.duel.as_ref().and_then(|d| mate(&mates, d.with)).map_or(player.feet, |m| m.feet);
        let shove = duel::throw(player.feet, winner);
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            let down = crate::script::with_world(rt, &mut sim, |rt| rt.game.knock_down(FormId::PLAYER_REF, None, shove));
            s.thrown = down.then_some(shove);
            info!("co-op social: duel: this player is thrown back ({shove:?}): {}", if down { "knocked down" } else { "could not be knocked down" });
            // Every player's copy of this body is thrown the same.
            if down {
                let nonce = s.duel.as_ref().map_or(0, |d| d.nonce);
                for m in mates.mates.iter().filter(|m| Some(m.id) != mates.me) {
                    out.push((m.id, Msg::Thrown { nonce, velocity: shove.map(|v| v.round() as i32) }));
                }
            }
        }
    }
    for (to, m) in out {
        tables.send(to as u32, game::SOCIAL, m.encode());
    }
}

/// A trade message heard.
fn trade_heard(s: &mut Social, m: Msg, sim: &SimState, now: f32, out: &mut Vec<(u8, Msg)>) {
    let Some(t) = s.trade.as_mut() else { return };
    let with = t.book.with;
    // What this player has up for trade (not what is worn, nor quest items: `my_stock`).
    let stock = my_stock(sim);
    let have = |item: u32, units: Units| stock.iter().filter(|(f, u, _)| *f == item && *u == units).map(|&(_, _, n)| n).fold(0u16, u16::saturating_add);
    let mut say: Option<String> = None;
    match m {
        Msg::TradeBrowse { .. } => {
            let mine = my_stock(sim);
            out.extend(t.book.stock_msgs(&mine, true).into_iter().map(|m| (with, m)));
            t.last_stock = now;
        }
        Msg::TradeStock { page, pages, items, .. } => t.book.stock_heard(page, pages, items),
        Msg::TradeRequest { item, units, count, .. } => {
            let value = sim.forms.item(FormId(item)).and_then(|i| i.value).unwrap_or(1).max(1) as u32;
            t.book.request_heard(item, units, count, have(item, units), value);
            say = Some(if count == 0 {
                trf("{name} no longer asks for {item}", &[("name", &t.name), ("item", &item_name(sim, item))])
            } else {
                trf("{name} asks for {count} x {item}: set your price", &[("name", &t.name), ("count", &count), ("item", &item_name(sim, item))])
            });
        }
        Msg::TradePrice { item, units, each, .. } => {
            t.book.price_heard(item, units, each);
            say = Some(if each == 0 {
                trf("{name} will not sell {item}", &[("name", &t.name), ("item", &item_name(sim, item))])
            } else {
                trf("{name} asks {each} caps each for {item}", &[("name", &t.name), ("each", &each), ("item", &item_name(sim, item))])
            });
        }
        // The other buys from this player: the units go, the caps come, and the buyer is
        // told with what went (`trade_step`).
        Msg::TradeBuy { deal, item, units, count, each, .. } => {
            let (sale, reply) = t.book.buy_heard(deal, item, units, count, each, have(item, units));
            out.extend(reply.map(|m| (with, m)));
            if let Sale::Sell { item, units, count, each, caps } = sale {
                info!("co-op social: trade: sold {count} × {} to player {} for {caps} caps", FormId(item), with + 1);
                say = Some(trf("Sold {count} x {item} for {caps} caps", &[("count", &count), ("item", &item_name(sim, item)), ("caps", &caps)]));
                s.stats.sold += 1;
                s.sales.push(Selling { with, nonce: t.book.nonce, deal, item, units, count, each, caps });
            } else if sale == Sale::Replay {
                info!("co-op social: trade: player {}'s deal {deal} was settled already: ignored", with + 1);
            } else {
                info!("co-op social: trade: refused player {}'s buy of {count} × {} at {each}", with + 1, FormId(item));
            }
        }
        Msg::TradeSold { deal, item, units, count, each, groups, .. } => {
            if let (true, Some(caps)) = (t.book.sold(deal, item, units, count, each, groups), trade::cost(each, count)) {
                info!("co-op social: trade: bought {count} × {} from player {}", FormId(item), with + 1);
                say = Some(trf("Bought {count} x {item} for {caps} caps", &[("count", &count), ("item", &item_name(sim, item)), ("caps", &caps)]));
                s.stats.bought += 1;
            }
        }
        Msg::TradeRefused { deal, item, units, count, each, .. } => {
            if let Some(back) = t.book.refused(deal, item, units, count, each) {
                info!("co-op social: trade: player {} could not sell {}: {back} caps back", with + 1, FormId(item));
                say = Some(trf("{name} could not sell that: {back} caps given back", &[("name", &t.name), ("back", &back)]));
                s.refund = s.refund.saturating_add(back);
            }
        }
        _ => {}
    }
    if let Some(line) = say {
        if let Some(t) = s.trade.as_mut() {
            t.event = Some((line.clone(), now));
        }
        s.say(line, now);
    }
}

fn item_name(sim: &SimState, item: u32) -> String {
    sim.name(FormId(item)).map_or_else(|| FormId(item).to_string(), std::borrow::Cow::into_owned)
}

/// Take a sale's units out of the seller's inventory: `count` of `item`'s `units` with their
/// extra data (the groups, each as the inventory keeps it), or nothing when the inventory
/// no longer has that many (it is as it was).
fn take_units(sim: &mut SimState, item: FormId, units: Units, count: u16) -> Option<Vec<(fnv_sim::inventory::Extra, i32)>> {
    let inv = sim.world.inventory_mut(FormId::PLAYER_REF).ok()?;
    let taken = fnv_sim::inventory::unequipped(inv.take_at(item, i32::from(count), units.pick()));
    if taken.iter().map(|g| g.1).sum::<i32>() == i32::from(count) {
        return Some(taken);
    }
    for (e, n) in taken {
        let _ = sim.world.add_item_extra(FormId::PLAYER_REF, item, n, e);
    }
    None
}

/// The trade's inventory moves (what the messages decided), its stock sent again when it
/// changes, and its end once the buys in flight are answered.
fn trade_step(real: Res<Time<Real>>, mut social: ResMut<Social>, mut tables: ResMut<Tables>, mut sim: ResMut<SimState>) {
    let now = real.elapsed_secs();
    let s = &mut *social;
    let mut out: Vec<(u8, Msg)> = Vec::new();
    // Caps given back.
    if s.refund > 0 {
        let _ = sim.world.add_item(FormId::PLAYER_REF, fnv_game::caravan::CAPS, s.refund.min(i32::MAX as u32) as i32);
        s.refund = 0;
    }
    // Sold: the units go with all their extra data (condition, mods, magazine, owner) and
    // the caps come; the buyer is told what went. Units the inventory no longer has: the
    // buy is refused and nothing moves.
    for sale in std::mem::take(&mut s.sales) {
        match take_units(&mut sim, FormId(sale.item), sale.units, sale.count) {
            Some(taken) => {
                let groups = taken.iter().map(|(e, n)| (Data::of(e), u16::try_from(*n).unwrap_or(u16::MAX))).collect();
                let msg = Trade::sold_msg(sale.nonce, sale.deal, sale.item, sale.units, sale.count, sale.each, groups);
                // The host passes a sale only if its groups are what the item can have; one
                // it would drop is not committed (units gone, caps unpaid): the units go
                // back and the buy is refused.
                if !sale_passes(sim.forms, FormId(sale.item), sale.count, &msg) {
                    info!("co-op social: trade: the units of {} × {} are not ones the host would pass: the buy is refused", sale.count, FormId(sale.item));
                    for (e, n) in taken {
                        let _ = sim.world.add_item_extra(FormId::PLAYER_REF, FormId(sale.item), n, e);
                    }
                    out.push((sale.with, Trade::refused_msg(sale.nonce, sale.deal, sale.item, sale.units, sale.count, sale.each)));
                    continue;
                }
                let _ = sim.world.add_item(FormId::PLAYER_REF, fnv_game::caravan::CAPS, sale.caps.min(i32::MAX as u32) as i32);
                out.push((sale.with, msg));
            }
            None => {
                info!("co-op social: trade: {} × {} are gone from the inventory: the buy is refused", sale.count, FormId(sale.item));
                out.push((sale.with, Trade::refused_msg(sale.nonce, sale.deal, sale.item, sale.units, sale.count, sale.each)));
            }
        }
    }
    let Some(t) = s.trade.as_mut() else {
        for (to, m) in out {
            tables.send(to as u32, game::SOCIAL, m.encode());
        }
        return;
    };
    // Bought: the items come as they were, once (the ask is done with).
    for a in t.book.asks.iter_mut().filter(|a| a.state == trade::AskState::Bought) {
        // Only an item this game knows (`sim.forms.item`): a made-up one is not added.
        if sim.forms.item(FormId(a.item)).is_some() {
            let slots = mod_slots(sim.forms, FormId(a.item));
            for (data, n) in std::mem::take(&mut a.got) {
                let _ = sim.world.add_item_extra(FormId::PLAYER_REF, FormId(a.item), i32::from(n), data.extra(slots));
            }
        }
        a.count = 0;
    }
    t.book.asks.retain(|a| a.count > 0);
    if t.closing.is_none() && now - t.last_stock >= 1.0 {
        t.last_stock = now;
        let mine = my_stock(&sim);
        let with = t.book.with;
        out.extend(t.book.stock_msgs(&mine, false).into_iter().map(|m| (with, m)));
    }
    if let Some(since) = t.closing {
        let held = t.book.held();
        if held == 0 || now - since >= TRADE_LINGER {
            if held > 0 {
                info!("co-op social: trade: {held} caps of unanswered buys given back");
                let _ = sim.world.add_item(FormId::PLAYER_REF, fnv_game::caravan::CAPS, held.min(i32::MAX as u32) as i32);
            }
            s.trade = None;
        }
    }
    for (to, m) in out {
        tables.send(to as u32, game::SOCIAL, m.encode());
    }
}

/// The trade's barter screen ([`barter`]): opened once the trade starts and no other menu
/// is up, its commands done on the book, its lists filled from it; shut with the trade.
fn trade_screen(
    real: Res<Time<Real>>,
    state: Res<State<PlayState>>,
    mut social: ResMut<Social>,
    mut menu: (ResMut<crate::menu::ActiveMenu>, ResMut<crate::menu::FreshMenu>),
    mut input: MessageReader<crate::menu::MenuInput>,
    mut tables: ResMut<Tables>,
    mut sim: ResMut<SimState>,
) {
    let now = real.elapsed_secs();
    let (active, fresh) = (&mut menu.0, &mut menu.1);
    let s = &mut *social;
    let ours = active.0.as_ref().is_some_and(|m| m.coop);
    let Some(t) = s.trade.as_mut().filter(|t| t.closing.is_none()) else {
        input.clear();
        if ours {
            info!("co-op social: the trade's barter screen closes");
            active.0 = None;
        }
        return;
    };
    let with = t.book.with;
    let mut out: Vec<(u8, Msg)> = Vec::new();
    if !t.opened {
        input.clear();
        if active.0.is_none() && *state.get() == PlayState::Playing {
            info!("co-op social: trade with player {}: the barter screen opens", with + 1);
            active.0 = Some(barter::open(&t.name, t.puppet));
            fresh.0 = true;
            t.opened = true;
        }
    } else if !ours {
        // Shut under it (a conversation, a loading screen): the trade ends.
        input.clear();
        info!("co-op social: trade with player {}: the barter screen was shut, the trade ends", with + 1);
        out.push((with, Msg::Quit { nonce: t.book.nonce }));
        close_trade(s, now);
    } else {
        let mut close = false;
        for &crate::menu::MenuInput(cmd) in input.read() {
            let caps = caps_of(&sim);
            let Some(m) = active.bypass_change_detection().0.as_mut() else { break };
            let fx = barter::command(m, &mut t.book, cmd, caps);
            active.set_changed();
            for e in fx {
                match e {
                    barter::Effect::Send(msg) => {
                        info!("co-op social: trade: {cmd:?}: to player {}: {msg:?}", with + 1);
                        out.push((with, msg));
                    }
                    barter::Effect::TakeCaps(n) => {
                        let _ = sim.world.remove_item(FormId::PLAYER_REF, fnv_game::caravan::CAPS, n as i32);
                        info!("co-op social: trade: buying from player {} for {n} caps (held until they answer)", with + 1);
                    }
                    barter::Effect::Say(line) => {
                        info!("co-op social: trade: {cmd:?}: {line}");
                        t.event = Some((line, now));
                    }
                    barter::Effect::Close => close = true,
                }
            }
        }
        if close {
            info!("co-op social: the trade with player {} closed", with + 1);
            out.push((with, Msg::Quit { nonce: t.book.nonce }));
            active.0 = None;
            close_trade(s, now);
        } else {
            let mine = my_stock(&sim);
            if let Some(m) = active.bypass_change_detection().0.as_mut() {
                if barter::fill(m, &t.book, &t.name, &mine, &sim.world, t.event.as_ref(), now) {
                    active.set_changed();
                }
            }
        }
    }
    for (to, m) in out {
        tables.send(to as u32, game::SOCIAL, m.encode());
    }
}

fn report(mut exit: MessageReader<AppExit>, social: Res<Social>) {
    if exit.read().next().is_none() {
        return;
    }
    let s = &social.stats;
    if s.wheels + s.invites + s.accepted == 0 {
        return;
    }
    info!(
        "co-op social summary: {} wheels opened, {} invitations sent, {} accepted; {} duels, {} trades ({} sold, {} bought), {} games of Caravan",
        s.wheels, s.invites, s.accepted, s.duels, s.trades, s.sold, s.bought, s.caravans
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_social_layer_leaves_a_downed_players_revive_target_alone() {
        let mates = SocialMates { me: Some(0), interior: false, mates: vec![crate::coop_mates::Mate { id: 1, reference: 77, ..Default::default() }] };
        let target = |action| crate::activate::Targeted { form_id: 77, name: "A".into(), action, distance: 100.0, source: crate::activate::pick::Source::Collision, crime: false, empty: false, through: None };
        assert!(is_stand_in_target(&target(crate::activate::outcome::Action::Player), &mates), "a standing player's prompt is the social layer's to take over");
        assert!(!is_stand_in_target(&target(crate::activate::outcome::Action::Revive { with: None }), &mates), "the revive prompt on a body stays");
        let elsewhere = crate::activate::Targeted { form_id: 5, ..target(crate::activate::outcome::Action::Player) };
        assert!(!is_stand_in_target(&elsewhere, &mates), "a world target is not a player's");
    }

    use super::*;

    const GUN: u32 = 0x0001_4EA9;
    const GUN_MOD: u32 = 0x0001_4EAA;

    /// A guest's load starts its invitations' count again while the host still knows the
    /// deals of before: two trades under one nonce do not number their buys alike.
    #[test]
    fn a_trade_after_a_load_does_not_reuse_the_deals_of_the_one_before() {
        let first_deal = || {
            let mut s = Social::default();
            start(&mut s, 1, Kind::Trade, 1 << 12 | 1, true, &SocialMates::default(), 0.0, &mut Vec::new());
            let mut book = s.trade.expect("the trade is open").book;
            book.asks.push(trade::Ask { item: GUN, units: Default::default(), count: 1, state: trade::AskState::Priced(10), deal: 0, got: Vec::new() });
            match book.buy(0, 10) {
                Ok((_, Msg::TradeBuy { deal, .. })) => deal,
                other => panic!("no buy: {other:?}"),
            }
        };
        // Four runs: all alike by chance once in 2^96.
        let deals = [first_deal(), first_deal(), first_deal(), first_deal()];
        assert!(deals.iter().any(|d| *d != deals[0]), "{deals:?}");
    }

    /// A world that knows one weapon, with a first mod slot, and the two players' inventories
    /// are made by the tests.
    fn gun_sim() -> SimState {
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item, ItemKind, WeaponTraits};
        let item = |kind, traits| {
            BaseData::Item(Item { kind, value: Some(100), money: None, auto_worth: None, weight: Some(3.0), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: traits })
        };
        let mut forms = fnv_sim::forms::FormStore::default();
        let traits = WeaponTraits { mods: [Some(FormId(GUN_MOD)), None, None], ..Default::default() };
        for (id, sig, data) in [(GUN, *b"WEAP", item(ItemKind::Weapon, Some(traits))), (GUN_MOD, *b"IMOD", item(ItemKind::Misc, None)), (7, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }))] {
            let id = FormId(id);
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    fn gun_groups(sim: &SimState) -> Vec<(fnv_sim::inventory::Extra, i32)> {
        sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or_else(Vec::new, |i| i.groups().filter(|g| g.0 == FormId(GUN)).map(|g| (g.1, g.2)).collect())
    }

    /// #9520: a carried entry naming a record that is no item (the player's NPC_ here) is not
    /// offered; one the load order does not define is, as in the other menus.
    #[test]
    fn a_trade_offers_no_entry_that_is_no_item() {
        let mut sim = gun_sim();
        for id in [GUN, 7, 0xABC] {
            sim.world.inventory_mut(FormId::PLAYER_REF).unwrap().add(FormId(id), 1);
        }
        let mut offered: Vec<u32> = my_stock(&sim).iter().map(|l| l.0).collect();
        offered.sort_unstable();
        assert_eq!(offered, [fnv_game::caravan::CAPS.0, 0xABC, GUN]);
    }

    /// What the host would drop is not committed by the owner: a sale of units whose owner
    /// the load order lacks, a mod the weapon has no slot for, or groups that do not add up.
    #[test]
    fn a_sale_the_host_would_drop_is_not_committed() {
        let sim = gun_sim();
        let sold = |count: u16, groups: Vec<(Data, u16)>| Trade::sold_msg(1, 1, GUN, Units::default(), count, 10, groups);
        let good = Data { condition: Some(0.4), mods: 1, magazine: Some(0), owner: Some(7) };
        assert!(sale_passes(sim.forms, FormId(GUN), 2, &sold(2, vec![(good, 2)])));
        assert!(!sale_passes(sim.forms, FormId(GUN), 2, &sold(2, vec![(Data { owner: Some(0xBAD), ..good }, 2)])), "an owner the host's data lacks");
        assert!(!sale_passes(sim.forms, FormId(GUN), 2, &sold(2, vec![(Data { mods: 2, ..good }, 2)])), "a mod slot the weapon lacks");
        assert!(!sale_passes(sim.forms, FormId(GUN_MOD), 1, &Trade::sold_msg(1, 1, GUN_MOD, Units::default(), 1, 10, vec![(Data { magazine: Some(1), ..Default::default() }, 1)])), "a magazine on a non-weapon");
        assert!(!sale_passes(sim.forms, FormId(GUN), 3, &sold(3, vec![(good, 2)])), "groups that fall short");
        assert!(!sale_passes(sim.forms, FormId(GUN), 1, &Trade::refused_msg(1, 1, GUN, Units::default(), 1, 10)), "not a sale");
    }

    /// A paid trade end to end on the two inventories: the seller's units out with their
    /// whole data, over the wire, into the buyer's inventory.
    fn sell(seller: &mut SimState, buyer: &mut SimState, units: Units, count: u16) -> Vec<(Data, u16)> {
        let taken = take_units(seller, FormId(GUN), units, count).expect("the seller has them");
        let groups: Vec<(Data, u16)> = taken.iter().map(|(e, n)| (Data::of(e), u16::try_from(*n).unwrap())).collect();
        let Msg::TradeSold { groups, units, count, .. } = Msg::decode(&Trade::sold_msg(1, 1, GUN, units, count, 10, groups).encode()).unwrap() else { panic!() };
        let slots = mod_slots(buyer.forms, FormId(GUN));
        for (data, n) in trade::groups_for(units, count, groups.clone()) {
            buyer.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), i32::from(n), data.extra(slots)).unwrap();
        }
        groups
    }

    #[test]
    fn a_paid_trade_hands_over_condition_mods_owner_and_an_empty_magazine() {
        use fnv_sim::inventory::Extra;
        let row = Units { at: Some(0.4), mods: 1 };
        let plain = Extra { condition: Some(0.4), mods: 1, ..Default::default() };
        let empty = Extra { magazine: Some(0), ..plain };
        let owned = Extra { owner: Some(FormId(0x13BA3)), ..plain };
        let sound = Extra::default();
        for unit in [plain, empty, owned, Extra { magazine: Some(6), owner: Some(FormId(0x13BA3)), ..plain }] {
            // The seller sells; the buyer's inventory has the unit exactly as it was.
            let (mut seller, mut buyer) = (gun_sim(), gun_sim());
            seller.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, unit).unwrap();
            seller.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 3, sound).unwrap();
            assert_eq!(my_stock(&seller).iter().filter(|l| l.0 == GUN).count(), 2, "the damaged and the sound are two rows");
            sell(&mut seller, &mut buyer, row, 1);
            assert_eq!(gun_groups(&buyer), vec![(unit, 1)], "{unit:?}");
            assert_eq!(gun_groups(&seller), vec![(sound, 3)], "the sound ones are untouched");
        }
        // Selling the other way is the same: the buyer sells it back.
        let (mut a, mut b) = (gun_sim(), gun_sim());
        a.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, empty).unwrap();
        sell(&mut a, &mut b, row, 1);
        sell(&mut b, &mut a, row, 1);
        assert_eq!(gun_groups(&a), vec![(empty, 1)], "back as it was, an empty magazine still empty");
    }

    #[test]
    fn a_partial_stack_sale_moves_exactly_the_count_and_keeps_each_units_data() {
        use fnv_sim::inventory::Extra;
        let row = Units { at: Some(0.4), mods: 0 };
        let (one, two) = (Extra { condition: Some(0.4), magazine: Some(0), ..Default::default() }, Extra { condition: Some(0.4), owner: Some(FormId(0x13BA3)), ..Default::default() });
        let sound = Extra::default();
        let (mut seller, mut buyer) = (gun_sim(), gun_sim());
        seller.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, one).unwrap();
        seller.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 2, two).unwrap();
        seller.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 4, sound).unwrap();
        buyer.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, sound).unwrap();
        let groups = sell(&mut seller, &mut buyer, row, 2);
        assert_eq!(groups.iter().map(|g| g.1).sum::<u16>(), 2, "exactly the 2 bought");
        let got: i32 = gun_groups(&buyer).iter().filter(|g| g.0 != sound).map(|g| g.1).sum();
        assert_eq!(got, 2, "the buyer gained 2 damaged units");
        assert!(gun_groups(&buyer).contains(&(sound, 1)), "its own sound unit is unchanged");
        let left: i32 = gun_groups(&seller).iter().filter(|g| g.0 != sound).map(|g| g.1).sum();
        assert_eq!(left, 1, "of 3 damaged, 1 left");
        assert!(gun_groups(&seller).contains(&(sound, 4)), "the sound stack is untouched");
        // What the buyer has plus what the seller kept is what the seller had, unit by unit.
        let mut all: Vec<(Extra, i32)> = gun_groups(&buyer).into_iter().filter(|g| g.0 != sound).collect();
        all.extend(gun_groups(&seller).into_iter().filter(|g| g.0 != sound));
        let n = |e: Extra| all.iter().filter(|g| g.0 == e).map(|g| g.1).sum::<i32>();
        assert_eq!((n(one), n(two)), (1, 2), "no unit's data smeared onto another");
        // More than the seller has: nothing moves.
        let before = gun_groups(&seller);
        assert!(take_units(&mut seller, FormId(GUN), row, 9).is_none());
        assert_eq!(gun_groups(&seller), before);
    }

    /// A co-op game with the other player (id 1) standing 100 units ahead of this one,
    /// under the crosshair, in `state` (#6010).
    fn wheel_app(state: PlayState) -> App {
        let player = Player { heading: 0.0, pitch: 0.0, eye_height: 112.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None };
        let (eye, dir) = (player.eye(), player.look_dir());
        let feet = [eye[0] + dir[0] * 100.0, eye[1] + dir[1] * 100.0, 0.0];
        let mate = crate::coop_mates::Mate { id: 1, name: "B".into(), reference: 77, here: true, feet, ..Default::default() };
        let mut app = App::new();
        app.insert_resource(State::new(state))
            .insert_resource(Time::<Real>::default())
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<crate::control::PlayerControl>()
            .init_resource::<crate::activate::Target>()
            .init_resource::<crate::menu::ActiveMenu>()
            .init_resource::<Social>()
            .insert_resource(SocialMates { me: Some(0), interior: false, mates: vec![mate] })
            .insert_resource(player)
            .add_systems(Update, target);
        app
    }

    /// Activate pressed this frame, then one frame run.
    fn press_activate(app: &mut App) {
        // E: Activate's key by default.
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
        app.update();
    }

    #[test]
    fn activate_on_the_other_player_opens_the_wheel_with_no_menu_up() {
        let mut app = wheel_app(PlayState::Playing);
        press_activate(&mut app);
        let social = app.world().resource::<Social>();
        assert!(social.wheel.as_ref().is_some_and(|w| w.with == 1), "the wheel opens on the other player");
        assert!(app.world().resource::<crate::activate::Target>().0.as_ref().is_some_and(|t| t.action == crate::activate::outcome::Action::Player));
    }

    #[test]
    fn activate_in_a_conversation_never_opens_the_wheel_on_the_other_player() {
        let mut app = wheel_app(PlayState::Dialogue);
        press_activate(&mut app);
        assert!(app.world().resource::<Social>().wheel.is_none(), "the press is the conversation's");
        assert!(app.world().resource::<crate::activate::Target>().0.is_none(), "no prompt on the other player");
    }

    #[test]
    fn menus_that_take_activate_keep_it_from_the_wheel() {
        let up = |state, menu_open, weapon_wheel| MenuUp { state: Some(state), menu_open, weapon_wheel }.takes_activate();
        assert!(!up(PlayState::Playing, false, false), "plain play");
        assert!(!MenuUp::default().takes_activate(), "no play state at all");
        for state in [PlayState::Dialogue, PlayState::Menu, PlayState::Loading] {
            assert!(up(state, false, false), "{state:?}");
        }
        assert!(up(PlayState::Playing, true, false), "a menu open while playing (the Pip-Boy glance)");
        assert!(up(PlayState::Playing, false, true), "the weapon wheel");
    }

    #[test]
    fn the_footer_names_the_device_in_use() {
        use crate::bindings::{Bindings, InputDevice};
        let mut b = Bindings::default();
        b.device = InputDevice::KeyboardMouse;
        let keys = draw::footer(Some(&b));
        assert!(keys.starts_with("Mouse: pick") && keys.contains("Esc or Tab: cancel"), "{keys}");
        b.device = InputDevice::Controller;
        let pad = draw::footer(Some(&b));
        assert!(pad.starts_with("RS: pick") && pad.ends_with(": back") && !pad.contains("Mouse"), "{pad}");
    }

    #[test]
    fn the_caravan_slice_is_greyed_below_the_minimum_deck() {
        assert_eq!(caravan_refusal(0).as_deref(), Some("Needs 30 Caravan cards"));
        assert!(caravan_refusal(rules::MIN_DECK - 1).is_some());
        assert_eq!(caravan_refusal(rules::MIN_DECK), None);
        assert!(caravan_refusal(0).unwrap().len() <= 32, "short enough for the wheel's two lines");
    }

    #[test]
    fn both_games_deal_one_caravan() {
        assert_eq!(caravan_seed(5), caravan_seed(5));
        assert_ne!(caravan_seed(5), caravan_seed(6));
    }

    #[test]
    fn a_game_of_caravan_makes_the_player_busy() {
        let mut s = Social::default();
        assert!(!s.busy());
        s.caravan = Some(CaravanLink { with: 1, nonce: 1, inviter: true, opened: None, deck_in: Default::default(), gone: false, mate_lost_since: None });
        assert!(s.busy(), "invitations are declined by themselves");
    }

    #[test]
    fn the_social_aid_reads_its_steps() {
        assert_eq!(aid_steps("3:face, 4.5:pick=trade, 6:drawface, 7:turnback, 8:drawshoot").unwrap(), vec![(3.0, AidStep::Face), (4.5, AidStep::Pick(Kind::Trade)), (6.0, AidStep::DrawFace), (7.0, AidStep::TurnBack), (8.0, AidStep::DrawShoot)]);
        assert_eq!(aid_steps("4:pick=caravan").unwrap(), vec![(4.0, AidStep::Pick(Kind::Caravan))]);
        assert!(aid_steps("3:wave").is_err());
    }

    #[test]
    fn the_crosshair_meets_a_body() {
        let eye = [0.0, 0.0, 120.0];
        // Looking north at a player 150 units away.
        assert!(ray_meets_body(eye, [0.0, 1.0, 0.0], [0.0, 150.0, 0.0], INTERACT_REACH).is_some_and(|d| (d - 150.0).abs() < 1.0));
        assert_eq!(ray_meets_body(eye, [0.0, 1.0, 0.0], [0.0, 400.0, 0.0], INTERACT_REACH), None, "out of reach");
        assert_eq!(ray_meets_body(eye, [0.0, 1.0, 0.0], [100.0, 150.0, 0.0], INTERACT_REACH), None, "beside the line");
        assert_eq!(ray_meets_body(eye, [0.0, -1.0, 0.0], [0.0, 150.0, 0.0], INTERACT_REACH), None, "behind");
        // Looking down over its head.
        let up = [0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];
        assert_eq!(ray_meets_body(eye, up, [0.0, 150.0, 0.0], INTERACT_REACH), None, "over its head");
    }

    #[test]
    fn the_sweep_crosses_then_fades() {
        assert_eq!(sweep_look(None), [0.0; 4]);
        let start = sweep_look(Some(0.0));
        assert!(start[0] < 0.01 && start[3] == 1.0);
        let mid = sweep_look(Some(SWEEP_SECONDS / 2.0));
        assert!(mid[0] > start[0] && mid[0] < 2.0);
        let fading = sweep_look(Some(SWEEP_SECONDS + SWEEP_FADE / 2.0));
        assert!((fading[3] - 0.5).abs() < 1e-3);
        assert_eq!(sweep_look(Some(SWEEP_SECONDS + SWEEP_FADE)), [0.0; 4]);
    }
}

/// The Caravan link through the real systems (`talk`, `caravan_bridge`): messages of the
/// other player arriving beside the answer, a lost link.
#[cfg(test)]
mod caravan_link_tests {
    use super::*;
    use crate::caravan::{PvpIn, PvpOut, PvpWire};

    fn app(me: u8) -> App {
        let script = crate::script::ScriptState::over_no_plugins();
        let rt = script.rt.as_ref().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let mate = |id| Mate { id, name: format!("P{id}"), reference: 0x1000 + u32::from(id), here: true, feet: [0.0; 3], yaw: 0.0, down: false, body: None, lost: false, ..Mate::default() };
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Social>()
            .init_resource::<PvpWire>()
            .insert_resource(Tables { on: true, me: Some(me), host: me == 0, ..Default::default() })
            .insert_resource(SocialMates { me: Some(me), interior: false, mates: [0u8, 1].into_iter().filter(|&i| i != me).map(mate).collect() })
            .insert_resource(sim)
            .add_systems(Update, (talk, caravan_bridge).chain());
        app
    }

    fn frame(app: &mut App) {
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_millis(500));
        app.update();
    }

    fn hear(app: &mut App, from: u8, me: u8, m: Msg) {
        app.world_mut().resource_mut::<Tables>().actions_in.push((from, u32::from(me), game::SOCIAL, m.encode()));
    }

    #[test]
    fn the_others_caps_beside_its_answer_are_not_thrown_away() {
        let mut app = app(0);
        let nonce = {
            let mut out = Vec::new();
            app.world_mut().resource_mut::<Social>().invites.send(0, 1, Kind::Caravan, 0.0, &mut out).unwrap()
        };
        // One batch: the answer, then the opening bet of the other game.
        hear(&mut app, 1, 0, Msg::Answer { nonce, yes: true });
        hear(&mut app, 1, 0, Msg::CaravanBet { nonce, funds: 80, offer: None, agreed: false });
        frame(&mut app);
        let wire = app.world().resource::<PvpWire>();
        assert!(wire.open.is_some(), "the menu is asked to open");
        assert_eq!(wire.inbox, vec![PvpIn::Bet { funds: 80, offer: None, agreed: false }], "the other's caps reach the menu");
    }

    #[test]
    fn a_caravan_invitation_is_declined_while_the_extra_games_are_off() {
        for (on, asked) in [(false, 0), (true, 1)] {
            let mut app = app(1);
            let mut games = crate::extra_games::ExtraGames::default();
            games.set_own(on);
            app.insert_resource(games);
            hear(&mut app, 0, 1, Msg::Invite { kind: Kind::Caravan, nonce: 5 });
            frame(&mut app);
            assert_eq!(app.world().resource::<Social>().invites.asked.len(), asked, "extra games {on}");
            let answered: Vec<_> = app.world().resource::<Tables>().actions_out.iter().filter(|a| a.1 == game::SOCIAL).collect();
            assert_eq!(answered.len(), 1 - asked, "off: one decline goes back; on: the player is asked");
        }
    }

    #[test]
    fn a_duel_invitation_is_not_gated_by_the_extra_games() {
        let mut app = app(1);
        hear(&mut app, 0, 1, Msg::Invite { kind: Kind::Duel, nonce: 6 });
        frame(&mut app);
        assert_eq!(app.world().resource::<Social>().invites.asked.len(), 1, "no resource, extra games off: duels and trades still ask");
    }

    #[test]
    fn a_session_that_is_over_leaves_no_stale_messages() {
        let mut app = app(0);
        app.world_mut().resource_mut::<Social>().caravan = Some(CaravanLink { with: 1, nonce: 3, inviter: true, opened: Some(0.0), deck_in: Default::default(), gone: false, mate_lost_since: None });
        app.world_mut().resource_mut::<PvpWire>().inbox.push(PvpIn::Forfeit);
        frame(&mut app);
        assert!(app.world().resource::<Social>().caravan.is_none());
        assert!(app.world().resource::<PvpWire>().inbox.is_empty());
    }

    #[test]
    fn the_host_ends_the_game_when_its_mates_link_stays_lost() {
        let mut app = app(0);
        let link = CaravanLink { with: 1, nonce: 3, inviter: true, opened: Some(0.0), deck_in: Default::default(), gone: false, mate_lost_since: None };
        app.world_mut().resource_mut::<Social>().caravan = Some(link);
        app.world_mut().resource_mut::<PvpWire>().playing = Some(1);
        app.world_mut().resource_mut::<SocialMates>().mates[0].lost = true;
        frame(&mut app);
        assert!(app.world().resource::<PvpWire>().inbox.is_empty(), "not at once: a short drop is ridden out");
        for _ in 0..(DROPPED_SECONDS as usize * 2 + 2) {
            frame(&mut app);
        }
        assert_eq!(app.world().resource::<PvpWire>().inbox, vec![PvpIn::Forfeit], "the mate is the one who disconnected: the host's game ends once");
        // A link that came back in time starts the count again.
        let mut app = self::app(0);
        let link = CaravanLink { with: 1, nonce: 3, inviter: true, opened: Some(0.0), deck_in: Default::default(), gone: false, mate_lost_since: None };
        app.world_mut().resource_mut::<Social>().caravan = Some(link);
        app.world_mut().resource_mut::<PvpWire>().playing = Some(1);
        for round in 0..6 {
            app.world_mut().resource_mut::<SocialMates>().mates[0].lost = round % 2 == 0;
            for _ in 0..8 {
                frame(&mut app);
            }
        }
        assert!(app.world().resource::<PvpWire>().inbox.is_empty());
    }

    #[test]
    fn a_guest_that_lost_the_host_tells_the_menu_it_dropped() {
        let mut app = app(1);
        app.world_mut().resource_mut::<Social>().caravan = Some(CaravanLink { with: 0, nonce: 3, inviter: false, opened: Some(0.0), deck_in: Default::default(), gone: false, mate_lost_since: None });
        app.world_mut().resource_mut::<PvpWire>().playing = Some(0);
        app.world_mut().resource_mut::<SocialMates>().mates[0].lost = true;
        for _ in 0..(DROPPED_SECONDS as usize * 2 + 2) {
            frame(&mut app);
        }
        assert_eq!(app.world().resource::<PvpWire>().inbox, vec![PvpIn::Dropped]);
        // The menu's forfeit goes out as a Quit even then (the link may still carry it).
        app.world_mut().resource_mut::<PvpWire>().out.push(PvpOut::Forfeit);
        frame(&mut app);
        assert!(app.world().resource::<PvpWire>().out.is_empty(), "taken for sending");
    }
}
