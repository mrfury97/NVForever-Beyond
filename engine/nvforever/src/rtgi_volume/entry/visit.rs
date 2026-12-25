//! A visit's way to its bounce light under the loading screen, decided from plain values
//! (docs/design/rtgi-entry.md "The visit", "Late admission") [design]: armed, the room taken,
//! solved, published, drawn; past the screen's hold the screen lifts with the stock light and the
//! solve goes on, its volume bound when it is done and faded in; or the stock light for the whole
//! visit, with why. The clock is the caller's.

use super::super::Place;
use std::time::{Duration, Instant};

/// The request's revision of the empty texture that warms the readers, and of the solved one.
pub(crate) const WARM: u64 = 1;
pub(crate) const SOLVED: u64 = 2;
/// The empty texture again, in place of a published volume ([`SOLVED`]) refused once the screen no
/// longer covers the visit ([`Visit::stocked`], entry.rs `conclude`): newer than it, so it replaces
/// it with no change of key bits ([design]: the view keeps its bindings, so nothing is specialised
/// again in front of the player, and the volume's texture and its charge go). Asked for in three
/// cases: a volume published in time ([`Phase::Published`]) whose screen came down (the pipelines'
/// cap, the screen's timeout) before its draw ([`Visits::uncovered`]); and after a late publication
/// ([`Phase::Arriving`]), its first draw not coming within [`Visits::draw_deadline`]; in these two it
/// is what lets the volume go with the bindings kept. Third, the render world ending a late visit's
/// light (`Frame::ended`), where the render world drops the bindings anyway and the request only
/// stands in for the volume, at share 0, until the visit ends. A refusal in play before any
/// publication keeps the warm texture ([`WARM`]) where it was asked for and asks for nothing. The
/// exterior window's solved revisions start past it (rtgi_window/driver.rs `FIRST`).
pub(crate) const GAVE_UP: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Not armed yet: under the start's screen before its scripts are made and a save put back (the
    /// visit's game is not known for sure), or before the destination is loaded. Nothing runs and
    /// nothing is held.
    Unarmed,
    /// The hold runs; the device's answer and a room to take are waited for.
    Armed,
    /// The room is taken and the worker is at it, under the screen.
    Working,
    /// The volume and its fit are asked for together; their draw under the screen is waited for,
    /// as the screen waits for pipelines.
    Published,
    /// The screen lifted at the hold (or came down first) while the room was being solved: the
    /// worker goes on up to the give-up limit, the warm empty texture bound (the stock light).
    Late,
    /// Late: the volume is asked for at share 0; its first draw is waited for, then it fades in. Up
    /// to the give-up limit's length from its publication ([`Visits::draw_deadline`]), then refused.
    Arriving,
    /// Drawn: lit for the visit (under the screen, or late and fading in from [`Visit::fade`]).
    Lit,
    /// The stock light for the visit.
    Stock,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Visit {
    pub(crate) place: Place,
    pub(crate) phase: Phase,
    pub(crate) armed: Option<Instant>,
    /// When the room was taken, and when the volume was published.
    pub(crate) taken: Option<Instant>,
    pub(crate) published: Option<Instant>,
    /// When it stopped holding the screen.
    pub(crate) ended: Option<Instant>,
    /// When the screen was let go while the room was still being solved (late admission).
    pub(crate) lifted: Option<Instant>,
    /// When a late volume was first drawn: its fade-in runs from here.
    pub(crate) fade: Option<Instant>,
    warmed: bool,
}

/// What the stock light does with the visit's request ([`Visit::stocked`], entry.rs `conclude`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stocked {
    /// Under the screen, never let go: the request goes; the pipelines the view draws with then are
    /// the ones the screen waits for.
    Removed,
    /// In play, nothing published: what the view has stays (the warm empty texture at share 0, the
    /// stock light's uniform exactly, where it was asked for; else nothing, and nothing is added).
    Kept,
    /// In play, a volume published: the empty texture [`GAVE_UP`] replaces it, with no change of key
    /// bits.
    Emptied,
}

impl Visit {
    pub(crate) fn done(&self) -> bool {
        matches!(self.phase, Phase::Lit | Phase::Stock)
    }

    /// [design] What its stock light does with its request, decided on whether the screen still
    /// covers it, not on the phase that got there: `screen`, a start's or a travel's screen up as the
    /// stock light is decided, and never let go by the visit ([`Visit::lifted`]). Under it the request
    /// may go: what the view is specialised for again is waited for there. Once it is down (it lifted
    /// at the hold, or came down first: the pipelines' cap, its timeout), the view keeps its bindings,
    /// since taking the bindings component away changes the view's layout key and every mesh
    /// pipeline key it draws, so the room's pipelines would be specialised again in front of the
    /// player (docs/design/rtgi-entry.md "Why the empty texture is bound first"): a published volume
    /// is replaced by an empty texture, else what is there stays.
    pub(crate) fn stocked(&self, screen: bool) -> Stocked {
        match (screen && self.lifted.is_none(), self.published) {
            (true, _) => Stocked::Removed,
            (false, Some(_)) => Stocked::Emptied,
            (false, None) => Stocked::Kept,
        }
    }

    /// How long it held the screen.
    pub(crate) fn held(&self) -> Duration {
        match (self.armed, self.ended) {
            (Some(a), Some(e)) => e.saturating_duration_since(a),
            _ => Duration::ZERO,
        }
    }
}

/// What the screen waits for of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Nothing,
    /// The bounce light itself, within the hold.
    Light,
    /// Its draw, counted with the screen's pipelines and their cap.
    Draw,
}

/// What a frame brings.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame<'a> {
    pub(crate) now: Instant,
    pub(crate) here: Option<Place>,
    /// Admission window for a start, travel, New Game or seamless swap. An ordinary
    /// cover never opens it. Only a start or travel waits for this visit (`entry::tell`).
    pub(crate) screen: bool,
    /// An admitted New Game or seamless arrival with no start's or travel's screen up: no screen
    /// waits for it, so the hold does not end it while it waits for its room; the give-up limit
    /// and the arrival's own window do (#8339).
    pub(crate) arrival: bool,
    /// The scripts are made and a save put back, or there are none.
    pub(crate) scripts: bool,
    /// The destination is loaded: its root is there and its streaming settled.
    pub(crate) loaded: bool,
    /// Stage one's answer; none until the render world has asked.
    pub(crate) device: Option<Result<(), &'a str>>,
    /// Loaded, nothing of it spawning, and the worker free.
    pub(crate) room: bool,
    /// The last key a world camera drew with, its readers among what it drew.
    pub(crate) acked: Option<(Place, u64)>,
    /// The visit whose light the render world ended, and why.
    pub(crate) ended: Option<(Place, &'a str)>,
}

/// What the caller does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Do {
    /// Another visit or none: stop the worker, drop its result and the request.
    Forget,
    /// Ask for the empty texture of the visit, so that its readers are made under the screen.
    Warm(Place),
    /// Take the room in this frame and start the worker, which stops at the deadline (the give-up
    /// limit's).
    Take(Place, Instant),
    /// The screen is let go while the room is still being solved, and how ("at the limit of ..").
    Lifted(Place, String),
    Lit(Place),
    /// The stock light for the visit, and why; what becomes of the request is [`Visit::stocked`]'s
    /// (under the screen it goes; in play an empty texture stays bound).
    Stock(Place, String),
}

/// What [`Visits::solved`] decided of a worker's volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Admitted {
    /// Within the hold: at full share, drawn under the screen before it lifts.
    InTime,
    /// After the hold: at share 0, faded in once drawn; `lifted` when the screen is let go in this
    /// very look (the result came in the frame the hold passed).
    Late { lifted: bool },
}

/// The limits of a visit [design].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Real time from arming within which the volume is published for the screen to wait for it.
    pub(crate) hold: Duration,
    /// Real time from arming after which a late solve is given up (never less than the hold).
    pub(crate) give_up: Duration,
    /// How long a late volume takes to fade in from its first draw.
    pub(crate) fade: Duration,
}

/// The visit the player is in, and its limits.
#[derive(Debug)]
pub(crate) struct Visits {
    visit: Option<Visit>,
    limits: Limits,
}

/// Smoothstep from 0 to 1 over `length` [design]: no step in the light's rate at either end, so it
/// neither jumps as it starts nor as it settles; 1 for a length of zero.
pub(crate) fn ramp(elapsed: Duration, length: Duration) -> f32 {
    if length.is_zero() {
        return 1.0;
    }
    let t = (elapsed.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0) as f32;
    t * t * (3.0 - 2.0 * t)
}

impl Visits {
    pub(crate) fn new(limits: Limits) -> Visits {
        let give_up = limits.give_up.max(limits.hold);
        Visits { visit: None, limits: Limits { give_up, ..limits } }
    }

    pub(crate) fn limits(&self) -> Limits {
        self.limits
    }

    pub(crate) fn visit(&self) -> Option<&Visit> {
        self.visit.as_ref()
    }

    pub(crate) fn wait(&self) -> Wait {
        match self.visit.map(|v| v.phase) {
            Some(Phase::Armed | Phase::Working) => Wait::Light,
            Some(Phase::Published) => Wait::Draw,
            _ => Wait::Nothing,
        }
    }

    /// When the screen stops waiting for the light.
    pub(crate) fn hold_deadline(&self) -> Option<Instant> {
        Some(self.visit?.armed? + self.limits.hold)
    }

    /// When a late solve is given up.
    pub(crate) fn give_up_deadline(&self) -> Option<Instant> {
        Some(self.visit?.armed? + self.limits.give_up)
    }

    /// [design] When a late volume still not drawn is given up: the give-up limit's length after its
    /// publication. In play nothing is made for its draw (the same visit's texture changes no key,
    /// so the readers the warm texture specialised draw it in the next frame), so a draw that has
    /// not come by then (a view never drawn again, a word lost) is not coming; counted from the
    /// publication, not from arming, so that a volume published just before the give-up limit has
    /// as long as any other. Not the screen's cap for pipelines: that counts frames under a screen,
    /// and there is none here. The test aid of the give-up limit shortens it too.
    pub(crate) fn draw_deadline(&self) -> Option<Instant> {
        let v = self.visit.filter(|v| v.phase == Phase::Arriving)?;
        Some(v.published? + self.limits.give_up)
    }

    /// The share of the solved light the visit's request is to have at `now`, before F8's: 0 while a
    /// late volume waits for its first draw, the ramp while it fades in, else all of it.
    pub(crate) fn level(&self, now: Instant) -> f32 {
        match self.visit {
            Some(Visit { phase: Phase::Arriving, .. }) => 0.0,
            Some(Visit { phase: Phase::Lit, fade: Some(f), .. }) => ramp(now.saturating_duration_since(f), self.limits.fade),
            _ => 1.0,
        }
    }

    fn end(&mut self, phase: Phase, now: Instant) -> Option<Place> {
        let v = self.visit.as_mut().filter(|v| !v.done())?;
        v.phase = phase;
        // A late visit let the screen go when it lifted.
        v.ended.get_or_insert(now);
        Some(v.place)
    }

    fn stock(&mut self, now: Instant, why: impl Into<String>) -> Option<Do> {
        self.end(Phase::Stock, now).map(|p| Do::Stock(p, why.into()))
    }

    /// The screen let go while the room is still being solved.
    fn lift(&mut self, now: Instant, why: String) -> Option<Do> {
        let v = self.visit.as_mut().filter(|v| v.phase == Phase::Working)?;
        (v.phase, v.lifted, v.ended) = (Phase::Late, Some(now), Some(now));
        Some(Do::Lifted(v.place, why))
    }

    fn at_the_hold(&self) -> String {
        format!("at the limit of {} s", self.limits.hold.as_secs_f64())
    }

    /// The frame's steps, in order.
    pub(crate) fn frame(&mut self, f: &Frame) -> Vec<Do> {
        let mut out = Vec::new();
        if self.visit.map(|v| v.place) != f.here {
            if self.visit.take().is_some() {
                out.push(Do::Forget);
            }
            self.visit = f.here.map(|place| Visit { place, phase: Phase::Unarmed, armed: None, taken: None, published: None, ended: None, lifted: None, fade: None, warmed: false });
            if f.here.is_some() && !f.screen {
                out.extend(self.stock(f.now, "no start's or travel's screen was up as it began"));
                return out;
            }
        }
        let Some(v) = self.visit else { return out };
        if v.done() {
            return out;
        }
        // After the screen lifted: the late way, whether a screen is up or not.
        if v.lifted.is_some() {
            if let Some((_, why)) = f.ended.filter(|e| e.0 == v.place) {
                out.extend(self.stock(f.now, format!("the render world: {why}")));
                return out;
            }
            let give_up = self.give_up_deadline().expect("armed");
            match v.phase {
                Phase::Late if f.now >= give_up => {
                    let why = self.gave_up();
                    out.extend(self.stock(f.now, why));
                }
                Phase::Arriving if f.acked == Some((v.place, SOLVED)) => {
                    let v = self.visit.as_mut().expect("there is one");
                    (v.phase, v.fade) = (Phase::Lit, Some(f.now));
                    out.push(Do::Lit(v.place));
                }
                Phase::Arriving if self.draw_deadline().is_some_and(|d| f.now >= d) => {
                    let why = self.not_drawn();
                    out.extend(self.stock(f.now, why));
                }
                _ => {}
            }
            return out;
        }
        if !f.screen {
            out.extend(self.uncovered(f.now));
            return out;
        }
        if let Some((_, why)) = f.ended.filter(|e| e.0 == v.place) {
            out.extend(self.stock(f.now, format!("the render world: {why}")));
            return out;
        }
        if v.phase == Phase::Unarmed {
            if !f.scripts || !f.loaded {
                return out;
            }
            let v = self.visit.as_mut().expect("there is one");
            (v.phase, v.armed) = (Phase::Armed, Some(f.now));
        }
        if let Some(Err(why)) = f.device {
            out.extend(self.stock(f.now, format!("the device: {why}")));
            return out;
        }
        let v = self.visit.expect("there is one");
        let (hold, give_up) = (self.hold_deadline().expect("armed"), self.give_up_deadline().expect("armed"));
        match v.phase {
            Phase::Armed if f.now >= hold && !f.arrival => {
                let why = self.not_taken();
                out.extend(self.stock(f.now, why));
            }
            // Only an arrival comes here (the hold is never past the give-up limit).
            Phase::Armed if f.now >= give_up => {
                let why = format!("the give-up limit of {} s passed before the room could be taken", self.limits.give_up.as_secs_f64());
                out.extend(self.stock(f.now, why));
            }
            Phase::Working if f.now >= hold => {
                let why = self.at_the_hold();
                out.extend(self.lift(f.now, why));
            }
            Phase::Armed if f.device.is_some() => {
                let v = self.visit.as_mut().expect("there is one");
                if !std::mem::replace(&mut v.warmed, true) {
                    out.push(Do::Warm(v.place));
                }
                if f.room {
                    (v.phase, v.taken) = (Phase::Working, Some(f.now));
                    out.push(Do::Take(v.place, give_up));
                }
            }
            Phase::Published if f.acked == Some((v.place, SOLVED)) => out.extend(self.end(Phase::Lit, f.now).map(Do::Lit)),
            _ => {}
        }
        out
    }

    /// The screen came down (its own cap for pipelines, its timeout) before the visit was done: a
    /// room still being solved goes on late, as at the hold; otherwise the stock light at once, in
    /// the frame it came down, before anything of a published volume is drawn uncovered. The screen
    /// is down, so the caller keeps the view's bindings ([`Visit::stocked`] with no screen): a
    /// volume published and not yet drawn gives way to the empty texture [`GAVE_UP`], the warm one
    /// stays. Nothing for a visit already late.
    pub(crate) fn uncovered(&mut self, now: Instant) -> Option<Do> {
        let why = match self.visit.filter(|v| !v.done() && v.lifted.is_none())?.phase {
            Phase::Working => return self.lift(now, "as it came down first".into()),
            Phase::Published => "the screen came down before the volume was drawn under it",
            _ => "the screen came down first",
        };
        self.stock(now, why)
    }

    /// The worker's volume and fit for `place`, at `now` sampled just before the publication: whether
    /// to publish them, and how. Only the current visit's, while it is at work: within the hold, in
    /// time; after it (the screen let go in this look where it was still held) and before the give-up
    /// limit, late.
    pub(crate) fn solved(&mut self, place: Place, now: Instant) -> Option<Admitted> {
        let (hold, give_up) = (self.hold_deadline()?, self.give_up_deadline()?);
        let v = self.visit.filter(|v| v.place == place)?;
        match v.phase {
            Phase::Working if now < hold => {
                let v = self.visit.as_mut().expect("there is one");
                (v.phase, v.published) = (Phase::Published, Some(now));
                Some(Admitted::InTime)
            }
            Phase::Working | Phase::Late if now < give_up => {
                let lifted = v.phase == Phase::Working;
                if lifted {
                    let why = self.at_the_hold();
                    self.lift(now, why);
                }
                let v = self.visit.as_mut().expect("there is one");
                (v.phase, v.published) = (Phase::Arriving, Some(now));
                Some(Admitted::Late { lifted })
            }
            _ => None,
        }
    }

    /// The capture, the worker or the publication refused the current visit. Before the room was
    /// taken past the hold, the hold is the reason; a solve stopped at the give-up limit has that
    /// limit as its reason, whatever stopped the worker first.
    pub(crate) fn refused(&mut self, place: Place, now: Instant, why: impl Into<String>) -> Option<Do> {
        let v = self.visit.filter(|v| v.place == place)?;
        if v.phase == Phase::Armed && self.hold_deadline().is_some_and(|d| now >= d) {
            let why = self.not_taken();
            return self.stock(now, why);
        }
        if matches!(v.phase, Phase::Working | Phase::Late) && self.give_up_deadline().is_some_and(|d| now >= d) {
            let why = self.gave_up();
            return self.stock(now, why);
        }
        self.stock(now, why)
    }

    fn not_taken(&self) -> String {
        format!("the limit of {} s passed before the room could be taken", self.limits.hold.as_secs_f64())
    }

    fn not_drawn(&self) -> String {
        format!("its late volume was not drawn within {} s of its publication", self.limits.give_up.as_secs_f64())
    }

    fn gave_up(&self) -> String {
        let after = if self.visit.is_some_and(|v| v.lifted.is_some()) { ", after the screen lifted" } else { "" };
        format!("the give-up limit of {} s passed while the room was being solved{after}", self.limits.give_up.as_secs_f64())
    }
}
