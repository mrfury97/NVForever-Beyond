//! Seamless doors (#5771, docs/design/seamless-doors.md): with the `seamless-doors` row on,
//! no load door shows a loading screen. The far side of the door the player stands at is
//! loaded ahead (the **staged** place); E on that door once it is in, into a place drawn
//! before in this run, cuts to it, and E on any other door whose far side can be staged
//! holds the screen black until it is in and drawn ([`fade`]); a door a script activates
//! into the place staged and ready does the same ([`Staged::cross_scripted`]). While the
//! black holds, the game waits as behind a loading screen ([`Crossing::holds_world`]). A
//! door whose far side cannot be staged beside the place the player is in (a worldspace
//! gate, a teleport within a worldspace) and any other door a script activates travel as
//! before, behind black instead of the loading screen (`crate::loading::Loading::black_next`).
//!
//! Everything here is NVForever's own design [design, #5771]: the original shows a
//! loading screen at every load door.
//!
//! This module holds the types every part shares (the contract):
//! - [`SeamlessSettings`]: the `seamless-doors` settings row (NVF Features, off) and the
//!   `seamless-door-transition` row under it ([`DoorTransition`], Instant by default): a
//!   faded choice fades every crossing to black and back, its third standing the door used
//!   ajar ([`Ajar`]) [design, #8227].
//! - [`Staged`]: whether doors go through with no loading screen now, the transition now,
//!   the staged place (its door link and phase) and a crossing under way. Written by
//!   [`stage`] (the rows, the selection, readiness), activation (`activate.rs`:
//!   [`Staged::cross`]), [`fade`] and [`swap`].
//! - [`StagedRender`]: what nvforever's render staging reports back (settled, or a place it
//!   does not draw ahead). Written by nvforever only.
//! - [`RenderWait`]: what the renderer still draws of the current place (pipelines, cells),
//!   which a crossing's black waits for after the swap. Written by nvforever only.
//! - [`StageEvent`]: staging began or the staged place was released; nvforever and
//!   physics follow it.
//! - [`PlaceSwap`]: a crossing; [`swap::apply_swap`] applies the play side, nvforever's
//!   readers the render side, the same frame.
//! - [`SwapCount`]: crossings so far, for temporal history cuts (upscalers, TAA).
//!
//! The row `seamless-doors` gates every system here: off (the default), nothing is staged,
//! nothing is cut, held black or sent behind black, and every load door shows its loading
//! screen as in the original; so does every door in a co-op session. Turned off, the row
//! releases the staged place (a crossing under way finishes first).
//!
//! Order within `PlaySet::Physics`: [`stage::travel_releases`] before the physics streaming
//! (`phys::PhysSystems`); after the camera is placed (`control::place_camera`),
//! [`stage::stage`] (the row, release rules, a crossing's door staged, readiness,
//! selection), [`fade::run`] (the cut or the held black, the [`PlaceSwap`]) and
//! [`swap::apply_swap`]. Activation (`PlaySet::Activation`) comes after them, so a cut goes
//! out in the next frame's physics, before that frame is drawn: the first frame drawn after
//! the press shows the place entered.
//!
//! Log: `seamless: staging <dest> for door 0x…`, `seamless: staged <dest> ready in <ms> ms`,
//! `seamless: released <dest>: <why>`, `seamless: door 0x… takes over <dest>, staged and
//! ready behind door 0x…`, `seamless: door 0x… cuts to <dest>`, `seamless: door 0x… holds
//! black into <dest> (<why>)`, `seamless: still black for door 0x… after <s> s, waiting for
//! <what>`, `seamless: crossed 0x… into <dest> (<mode>, <n> frames and <s> s from E)`,
//! `seamless: the cut through 0x… shows <dest> not drawn yet: …`, one line as each
//! crossing's place is drawn (`seamless: 0x… into <dest>: cut, drawn at once`, `…: cut, then
//! black <ms> ms for …` or `…: faded, black <ms> ms (…)`, [`fade`]), `seamless: door 0x…
//! travels behind black (<why>)`.

pub mod fade;
pub mod stage;
pub mod swap;

use bevy::prelude::*;
use fnv_sim::refs::LinkKind;
use fnv_world::doorway::DoorFrame;

use crate::settings::{add_choice_list, add_setting, ChoiceList, Setting};
use crate::Location;

/// The settings row (`seamless-doors`, NVF Features › World Interaction), off by default.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct SeamlessSettings {
    pub on: bool,
    /// The `seamless-door-transition` row: how a crossing looks (#8227).
    pub transition: DoorTransition,
}

/// How a seamless crossing looks, the `seamless-door-transition` row (NVF Features › World
/// Interaction) [design, #8227; the owner, 2026-12-15, from the video's comments].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum DoorTransition {
    /// As before the row: a ready door cuts in the next frame; a held one fades to black
    /// over [`fade::FADE_OUT`] and clears over [`fade::FADE_IN`].
    #[default]
    Cut,
    /// Every crossing, a cut too, fades to black and back in around the swap.
    Fade,
    /// A fade, and the door used opens a little while the screen goes dark ([`Ajar`]).
    FadeAjar,
}

impl DoorTransition {
    /// Every choice, the default first, as the page lists them.
    pub const ALL: [DoorTransition; 3] = [DoorTransition::Cut, DoorTransition::Fade, DoorTransition::FadeAjar];

    /// As the page lists it, the words the INI keeps.
    pub fn name(self) -> &'static str {
        match self {
            DoorTransition::Cut => "Instant",
            DoorTransition::Fade => "Fade",
            DoorTransition::FadeAjar => "Fade, door opens a little",
        }
    }

    pub fn by_name(name: &str) -> Option<DoorTransition> {
        DoorTransition::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Whether every crossing fades to black and back around its swap, a cut too.
    pub fn faded(self) -> bool {
        self != DoorTransition::Cut
    }

    /// Whether the door used stands ajar for the crossing.
    pub fn ajar(self) -> bool {
        self == DoorTransition::FadeAjar
    }
}

/// The door a crossing has open a little, and how far (0 closed, 1 as far as it goes): drawn
/// by nvforever (`doors.rs`) as a pose of the door's own "Open" sequence, nothing else
/// changed: not its open state, its body or the simulation [design, #8227].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ajar {
    pub door: u32,
    pub progress: f32,
}

impl Crossing {
    /// The door ajar `now` (`Time<Real>::elapsed_secs`), while the crossing waits for its
    /// swap: it is closed again from the swap on, in the place left that is staged behind
    /// the door arrived at [design, #8227].
    pub fn ajar_at(&self, now: f32) -> Option<Ajar> {
        (self.ajar && self.swapped.is_none()).then(|| Ajar { door: self.link.door, progress: fade::ajar_progress(now - self.began) })
    }
}

impl Staged {
    /// The door a crossing under way has ajar, if any ([`Crossing::ajar_at`]).
    pub fn ajar(&self, now: f32) -> Option<Ajar> {
        self.crossing.as_ref()?.ajar_at(now)
    }
}

/// A door whose far side can be staged, and the place it leads to, from the current place's
/// side ([`stage::stageable`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorLink {
    /// The door in the current place.
    pub door: u32,
    /// Its partner in the staged place.
    pub partner: u32,
    pub kind: LinkKind,
    /// The door's opening (current place), which staging weighs the eye against, and the
    /// partner's (staged place), which it weighs after a crossing back.
    pub near: DoorFrame,
    pub far: DoorFrame,
    /// The staged place.
    pub dest: Location,
    /// The cell the player lands in (the far door's cell, or outdoors the exterior cell
    /// at the arrival).
    pub cell: u32,
    /// The door's XTEL: where the player arrives (feet, game space) and the compass
    /// heading in degrees.
    pub arrival: ([f32; 3], f32),
}

impl DoorLink {
    /// The same pair seen from the staged side, for after a crossing: the place just left
    /// (`dest`) is staged behind the door arrived at (`partner`), leading back to `door`.
    /// `arrival` is the arrived-at door's own XTEL (where crossing back lands, in front of
    /// `door`) and `cell` the cell it lands in [design, #5771].
    pub fn reversed(&self, dest: Location, cell: u32, arrival: ([f32; 3], f32)) -> DoorLink {
        let kind = match self.kind {
            LinkKind::ExteriorInterior => LinkKind::InteriorExterior,
            LinkKind::InteriorExterior => LinkKind::ExteriorInterior,
            k => k,
        };
        DoorLink { door: self.partner, partner: self.door, kind, near: self.far, far: self.near, dest, cell, arrival }
    }
}

/// Where the staged place is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Render and physics are loading it.
    Loading,
    /// Everything is in: E on its door cuts to it.
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StagedPlace {
    pub link: DoorLink,
    pub phase: Phase,
    /// Seconds (`Time::elapsed_secs`) when the phase began.
    pub since: f32,
    /// Since when the eye has been past `STAGE_FAR` of the door (release rule).
    pub away_since: Option<f32>,
}

/// How a crossing goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapMode {
    /// The door's far side was staged and ready at E, into a place drawn before in this run:
    /// no black, the place entered shows in the next frame.
    Cut,
    /// It was not: the screen goes black and stays black until the place entered is in and
    /// drawn ([`fade`]).
    Held,
}

/// A crossing under way: from E on a door until the place entered is drawn (a cut) or its
/// black has cleared (held, or a cut whose place turned out not drawn yet).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    /// The door taken and its far side ([`stage::stage`] stages it at once when it is not
    /// the staged place's).
    pub link: DoorLink,
    pub mode: SwapMode,
    /// Why it was held ([`Staged::why_held`]), for the log.
    pub why: &'static str,
    /// `Time::elapsed_secs` at E.
    pub began: f32,
    /// Frames [`fade::run`] has counted since E.
    pub frames: u32,
    /// `Time::elapsed_secs` when the crossing's [`PlaceSwap`] went out. From then on the
    /// staged place is the place left.
    pub swapped: Option<f32>,
    /// [`RenderWait::frames`] when the swap went out: the render world's counts are the place
    /// entered's once it has counted [`fade::COUNT_LAG`] frames more.
    pub swap_frames: u32,
    /// `Time::elapsed_secs` when the place entered was found drawn: a black clears from then;
    /// a cut with no black ends there.
    pub drawn: Option<f32>,
    /// `Time::elapsed_secs` when a cut found its place not drawn yet: black from then on
    /// until it is.
    pub late: Option<f32>,
    /// The most pipelines compiling and cells to draw waited for after the swap.
    pub most: (u32, u32),
    /// Seconds after E the watchdog last said what the black waits for (0: not yet).
    pub told: f32,
    /// The game completed the door's activation already: a door a script activated, whose
    /// `Activate` moved the simulation's player and ran the arrival ([`Staged::cross_scripted`]);
    /// the swap only moves the engine's player.
    pub completed: bool,
    /// How this crossing looks: the `seamless-door-transition` row at E ([`Staged::cross`]
    /// takes it from [`Staged::transition`]) [design, #8227].
    pub transition: DoorTransition,
    /// The door stands ajar until the swap ([`Ajar`]): the `FadeAjar` transition (set by
    /// [`Staged::cross`] from the row).
    pub ajar: bool,
    /// `Time::elapsed_secs` when its far side was first found staged and ready: at E
    /// ([`Staged::cross`]) or the frame [`fade::run`] sees it; `None` while it is not.
    /// Under a faded transition the black is full [`fade::FADE_QUICK`] after it at the
    /// latest [design, #8227; the owner, 2026-12-20: a ready door's fade is quick].
    pub ready_at: Option<f32>,
}

impl Crossing {
    fn new(link: DoorLink, mode: SwapMode, why: &'static str, now: f32) -> Crossing {
        Crossing { link, mode, why, began: now, frames: 0, swapped: None, swap_frames: 0, drawn: None, late: None, most: (0, 0), told: 0.0, completed: false, transition: DoorTransition::Cut, ajar: false, ready_at: None }
    }

    /// Whether the screen is black for it: a held crossing, every crossing under a faded
    /// transition ([`DoorTransition::faded`], a cut too, from E [design, #8227]), or a cut
    /// whose place turned out not drawn yet.
    pub fn black(&self) -> bool {
        self.transition.faded() || self.mode == SwapMode::Held || self.late.is_some()
    }

    /// Whether it holds the game as a loading screen does: its screen black and the place
    /// entered not drawn yet (from E, or from a cut found not drawn, until the black starts
    /// to clear). The game's clock stands still (`pause::freeze_picture`), the scripts and
    /// the AI wait (`script::run_scripts`, `Game::loading`) and nothing fights
    /// ([`world_runs`]) [owner 2026-12-06, #5771: the player was shot during the fade].
    pub fn holds_world(&self) -> bool {
        self.black() && self.drawn.is_none()
    }
}

/// Whether the world's fights step this frame: not while a seamless door's crossing holds
/// the game ([`Crossing::holds_world`]). A run condition, beside `coop_hold::world_steps`.
pub fn world_runs(staged: Option<Res<Staged>>) -> bool {
    !staged.is_some_and(|s| s.holds_world())
}

/// What seamless doors hold: whether doors go through with no loading screen now, the staged
/// place, a crossing under way, and the places drawn in this run.
#[derive(Resource, Default, Debug)]
pub struct Staged {
    /// The row is on and no co-op session keeps classic doors: activation and the scripts
    /// send doors through with no loading screen. [`stage::stage`] writes it every frame.
    pub on: bool,
    /// The `seamless-door-transition` row now ([`stage::stage`] writes it every frame from
    /// [`SeamlessSettings`], like `on`): a crossing begun takes the value at E
    /// ([`Staged::cross`]) [design, #8227].
    pub transition: DoorTransition,
    pub place: Option<StagedPlace>,
    pub crossing: Option<Crossing>,
    /// The places drawn as the current place in this run ([`stage::stage`]): their meshes'
    /// pipelines are made, and Bevy keeps them for the run, so a cut into one shows it whole.
    /// A place never drawn has its pipelines made as it first shows, the view grey meanwhile
    /// [observed 2026-12-05: 47 pipelines asked as the Prospector Saloon first showed, the
    /// view one colour for over a second; 86 out of the General Store, 2.5 s].
    pub seen: std::collections::HashSet<Location>,
    /// The places nvforever reported it does not draw ahead ([`StagedRender::declined`]): never
    /// staged again in this run; their doors travel behind black ([`stage::declined`]).
    pub declined: std::collections::HashSet<Location>,
}

impl Staged {
    /// Whether the staged place is `door`'s and ready.
    pub fn ready_door(&self, door: u32) -> bool {
        self.place.as_ref().is_some_and(|s| s.link.door == door && s.phase == Phase::Ready)
    }

    /// E on `link.door`, a second door into the place staged and ready behind another of its
    /// doors (a building's other door), where that staging holds `link`'s arrival too: the
    /// staging passes to this door as it is, ready, so the crossing cuts as through the door
    /// it was staged for. An interior is staged whole; outdoors only the cells around the
    /// staged arrival are, so the arrival must stand in the same cell, and `physics` says the
    /// staged physics world is ready around it (`PhysState::ready_around`). Returns whether
    /// it passed [design, #5771].
    pub fn pass_to(&mut self, link: &DoorLink, physics: bool) -> bool {
        let Some(s) = self.place.as_mut().filter(|s| s.phase == Phase::Ready && s.link.door != link.door && s.link.dest == link.dest) else { return false };
        if !physics || (link.dest.interior.is_none() && s.link.cell != link.cell) {
            return false;
        }
        info!("seamless: door 0x{:08X} takes over {:?}, staged and ready behind door 0x{:08X}", link.door, link.dest, s.link.door);
        s.link = *link;
        true
    }

    /// A seamless crossing is moving the player (no activation, no autosave now).
    pub fn crossing(&self) -> bool {
        self.crossing.is_some()
    }

    /// A crossing holds the game as a loading screen does ([`Crossing::holds_world`]).
    pub fn holds_world(&self) -> bool {
        self.crossing.as_ref().is_some_and(Crossing::holds_world)
    }

    /// Whether `actor` stands in the staged place ([`swap::stands_in`]): its position is that
    /// place's, not the current place's, so the conversation view does not face it [owner
    /// 2026-12-06, #5771: the view turned 52,000 units to a speaker in the place left].
    pub fn holds_actor(&self, world: &fnv_sim::World, actor: fnv_sim::FormId) -> bool {
        self.place.as_ref().is_some_and(|p| swap::stands_in(world, actor, p.link.dest) == Some(true))
    }

    /// E took `link.door`, its teleport deferred: a cut when its far side is staged and ready
    /// and a place drawn before in this run ([`Staged::seen`]), else the black held until it
    /// is in and drawn ([`stage::stage`] stages it at once). `now`: `Time<Real>::elapsed_secs`.
    /// The crossing remembers [`Staged::transition`] now, its door ajar only under
    /// `FadeAjar` [design, #8227].
    pub fn cross(&mut self, link: DoorLink, now: f32) -> SwapMode {
        let mode = if self.ready_door(link.door) && self.seen.contains(&link.dest) { SwapMode::Cut } else { SwapMode::Held };
        let mut c = Crossing::new(link, mode, self.why_held(link.door, link.dest), now);
        (c.transition, c.ajar, c.ready_at) = (self.transition, self.transition.ajar(), self.ready_door(link.door).then_some(now));
        self.crossing = Some(c);
        mode
    }

    /// A door a script activated (its OnActivate's `Activate`, or a script's `Activate` on
    /// it) whose far side is the place staged and ready, behind it or behind another of its
    /// doors that holds its arrival ([`Staged::pass_to`], `physics` as there): the game has
    /// moved its player through it and run the arrival, and the crossing moves the engine's
    /// player, a cut or a held black as by hand ([`Staged::cross`]), with no travel and the
    /// staged place kept. Doc Mitchell's front door is the first door of every new game
    /// (its script sets a quest variable and activates the door) [observed: fnvtool script
    /// decompile of GSDocMitchellDoor's script 0x00107231]. `None` when the place is not
    /// staged and ready: the travel goes behind black [design, #5771].
    pub fn cross_scripted(&mut self, link: DoorLink, physics: bool, now: f32) -> Option<SwapMode> {
        self.pass_to(&link, physics);
        if !self.ready_door(link.door) {
            return None;
        }
        let mode = self.cross(link, now);
        if let Some(c) = self.crossing.as_mut() {
            c.completed = true;
        }
        Some(mode)
    }

    /// While a crossing's black is up after its swap (a held or faded black, or a cut
    /// whose place was not drawn yet): whether the place entered is drawn, its black
    /// clearing. `None` before the swap, for an Instant cut drawn at once and with no
    /// crossing.
    pub fn arrival_black(&self) -> Option<bool> {
        let c = self.crossing.as_ref().filter(|c| c.swapped.is_some() && c.black())?;
        Some(c.drawn.is_some())
    }

    /// The door a crossing has taken whose far side is not the staged place, before its swap
    /// ([`stage::stage`] stages it at once). After the swap the staged place is the place
    /// left, staged behind the door arrived at: it stays.
    pub fn crossing_unstaged(&self) -> Option<DoorLink> {
        let link = self.crossing.filter(|c| c.swapped.is_none())?.link;
        (!self.place.as_ref().is_some_and(|p| p.link.door == link.door)).then_some(link)
    }

    /// Why E on `door` (into `dest`) holds black rather than cutting, for its log.
    pub fn why_held(&self, door: u32, dest: Location) -> &'static str {
        match &self.place {
            None => "nothing staged",
            Some(s) if s.link.door != door => "another door staged",
            Some(s) if s.phase != Phase::Ready => "its far side still loading",
            _ if !self.seen.contains(&dest) => "not drawn before this run: its pipelines to make",
            _ => "staged, ready and drawn before",
        }
    }

    /// Stage `link`'s far side ([`StageEvent::Stage`]), for the selection or a crossing.
    /// Staged already for this door: nothing to do. Staged for another door into the same
    /// place (a building's second door): what is loaded stays, and the place is ready again
    /// once it is in around this door's arrival. Else what was staged goes (`why`, the
    /// release's log) [design, #5771].
    pub(crate) fn stage(&mut self, link: DoorLink, now: f32, why: &str, send: &mut impl FnMut(StageEvent)) {
        match &self.place {
            Some(p) if p.link.door == link.door => return,
            Some(p) if p.link.dest == link.dest => info!("seamless: staging {:?} for door 0x{:08X}, loaded already behind door 0x{:08X}", link.dest, link.door, p.link.door),
            _ => {
                self.drop_place(why, send);
                info!("seamless: staging {:?} for door 0x{:08X}", link.dest, link.door);
            }
        }
        self.place = Some(StagedPlace { link, phase: Phase::Loading, since: now, away_since: None });
        send(StageEvent::Stage(link));
    }

    /// Drop the staged place, and a crossing with it (nvforever and physics follow the
    /// [`StageEvent::Release`]); `why` for the log. Nothing staged: nothing happens.
    pub(crate) fn release(&mut self, why: &str, send: &mut impl FnMut(StageEvent)) {
        self.crossing = None;
        self.drop_place(why, send);
    }

    fn drop_place(&mut self, why: &str, send: &mut impl FnMut(StageEvent)) {
        if let Some(s) = self.place.take() {
            info!("seamless: released {:?}: {why}", s.link.dest);
            send(StageEvent::Release { dest: s.link.dest });
        }
    }
}

/// What nvforever's render staging reports for the staged place. Written by nvforever
/// only; reset when staging starts.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct StagedRender {
    /// The place these fields are for.
    pub dest: Option<Location>,
    /// The staged streamer is settled around the arrival.
    pub settled: bool,
    /// A place asked for that nvforever does not draw ahead (an exterior of another worldspace
    /// than the one drawn, which [`stage::stage_rule`] never stages): nvf-play releases it and
    /// sends its doors behind black ([`stage::declined`]).
    pub declined: Option<Location>,
}

/// The staged place whose residents nvforever is still putting at their package's places
/// (its arrival, `residents::Core::arrive_staged`, spread over frames to keep each within
/// its budget): the place is not ready before they are all placed, so a crossing never
/// enters it half arrived. Written by nvforever only, every frame its residents run; absent
/// or `None`: nothing to wait for.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct StagedArrivals(pub Option<Location>);

/// What the renderer still draws of the current place, from nvforever each frame
/// (`world::loading_gate`, the counts a loading screen waits for): a crossing's black waits
/// for it after the swap ([`fade`]). Inserted by nvforever only: without a renderer an
/// arrival counts as drawn at once.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderWait {
    /// Render frames finished (nvforever's pipeline gate): its counts are a few frames old.
    pub frames: u32,
    /// Pipelines queued or compiling: what they draw is missing from the view.
    pub pipelines: u32,
    /// Cells around the camera, or a door's arrival outdoors, still to draw.
    pub cells: u32,
}

/// The actors whose bodies are drawn in the staged place (under nvforever's staged world
/// root), by reference FormID. Written by nvforever only; read where drawn bodies would
/// otherwise go into the current physics world (`crate::hitvol`'s volumes and blocks).
#[derive(Resource, Default, Debug)]
pub struct StagedActors(pub std::collections::HashSet<u32>);

/// Staging began or the staged place was released. Sent by [`stage`] (and by
/// [`swap::apply_swap`] when the place left becomes the staged one, as `Restaged`).
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum StageEvent {
    /// Start loading `link.dest` as the staged place (or, staged already through another
    /// of its doors, keep it and load it around this door's arrival).
    Stage(DoorLink),
    /// The swap made the place just left the staged place: nothing to load, the staged
    /// resources already hold it.
    Restaged(DoorLink),
    /// Drop the staged place.
    Release { dest: Location },
}

/// The player crosses into the staged place: the current and staged places swap.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct PlaceSwap {
    pub from: Location,
    pub to: Location,
    pub door: u32,
    pub partner: u32,
    /// The cell the player lands in.
    pub cell: u32,
    /// Where the player arrives (feet, game space: the door's XTEL) and the compass heading
    /// there in degrees; the pitch is kept.
    pub feet: [f32; 3],
    pub heading_deg: f32,
    /// Whether the far side was staged and ready at E. A faded cut keeps `Cut` here: its
    /// black is the crossing's own ([`Crossing::black`], [`fade`]), and the place entered
    /// was drawn ahead, so the render side treats it as a cut (its exterior cells around
    /// the arrival already drawn) [design, #8227].
    pub mode: SwapMode,
}

/// Seamless crossings so far: a camera cut for every temporal history.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwapCount(pub u32);

/// Take the `seamless-door-transition` row's choice by its name.
fn pick_transition(w: &mut World, name: &str) -> bool {
    match DoorTransition::by_name(name) {
        Some(t) => {
            w.resource_mut::<SeamlessSettings>().transition = t;
            true
        }
        None => false,
    }
}

pub struct SeamlessPlugin;

impl Plugin for SeamlessPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SeamlessSettings>()
            .init_resource::<Staged>()
            .init_resource::<StagedRender>()
            .init_resource::<StagedArrivals>()
            .init_resource::<SwapCount>()
            .init_resource::<StagedActors>()
            .add_message::<StageEvent>()
            .add_message::<PlaceSwap>();
        stage::build(app);
        fade::build(app);
        swap::build(app);
        // NVF Features › World Interaction, off by default [owner 2026-12-04, #5771; confirmed
        // owner 2026-12-06, #6118].
        add_setting(
            app,
            Setting {
                key: "seamless-doors",
                group: crate::pause::GROUP_MENUS,
                label: "Seamless doors",
                note: "On: doors take you through with no loading screen, at once or after a short black. Off: the original's loading screens.",
                switches: "",
                get: |w| w.resource::<SeamlessSettings>().on,
                set: |w, on| w.resource_mut::<SeamlessSettings>().on = on,
                slider: None,
            },
        );
        // NVF Features › World Interaction, right after Seamless doors, Instant by default:
        // the row changes nothing unless another choice is picked [design, #8227; the owner,
        // 2026-12-15].
        add_choice_list(
            app,
            Setting {
                key: "seamless-door-transition",
                group: crate::pause::GROUP_MENUS,
                label: "Door transition",
                note: "Instant: a ready door cuts at once; an unready one fades to black. Fade: every door fades to black and back. Fade, door opens a little: the door opens a little as it fades.",
                switches: "",
                get: |_| false,
                set: |_, _| {},
                slider: None,
            },
            ChoiceList {
                names: |_| DoorTransition::ALL.iter().map(|t| t.name().to_string()).collect(),
                chosen: |w| w.resource::<SeamlessSettings>().transition.name().to_string(),
                pick: pick_transition,
                save: |w| w.resource::<SeamlessSettings>().transition.name().to_string(),
                load: pick_transition,
                ask_keep: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(origin: [f32; 3], heading: f32) -> DoorFrame {
        DoorFrame { origin, n: [heading.sin(), heading.cos()], half_width: 45.0, height: 140.0 }
    }

    const OUTSIDE: Location = Location { world: 0xA, interior: None };
    const SALOON: Location = Location { world: 0xA, interior: Some(0x11) };
    const SHACK: Location = Location { world: 0xA, interior: Some(0x12) };

    pub(crate) fn link(door: u32, dest: Location) -> DoorLink {
        let (near, far) = (frame([100.0, 200.0, 0.0], 0.4), frame([-3000.0, 900.0, -50.0], 2.2));
        DoorLink { door, partner: door + 1, kind: LinkKind::ExteriorInterior, near, far, dest, cell: dest.interior.unwrap_or(0xE1), arrival: ([-3000.0, 960.0, -50.0], 15.0) }
    }

    /// `link`'s far side staged in `phase`, every place drawn before.
    fn staged(link: DoorLink, phase: Phase) -> Staged {
        let seen = [OUTSIDE, SALOON, SHACK].into_iter().collect();
        Staged { on: true, transition: DoorTransition::Cut, place: Some(StagedPlace { link, phase, since: 0.0, away_since: None }), crossing: None, seen, declined: default() }
    }

    /// #5771: after a crossing the place left is staged through the door arrived at: the
    /// doors, their frames and the kind of link trade sides, and the reverse of the reverse
    /// is the link the player came through.
    #[test]
    fn the_reverse_link_leads_back_through_the_door_arrived_at() {
        let link = DoorLink { partner: 0x20, ..link(0x10, SALOON) };
        let back = link.reversed(OUTSIDE, 0xE1, ([140.0, 230.0, 0.0], 200.0));
        assert_eq!((back.door, back.partner, back.kind, back.dest, back.cell, back.arrival), (0x20, 0x10, LinkKind::InteriorExterior, OUTSIDE, 0xE1, ([140.0, 230.0, 0.0], 200.0)));
        assert_eq!((back.near, back.far), (link.far, link.near));
        assert_eq!(back.reversed(link.dest, link.cell, link.arrival), link);
        let rooms = DoorLink { kind: LinkKind::InteriorInterior, ..link };
        assert_eq!(rooms.reversed(OUTSIDE, 0xE1, link.arrival).kind, LinkKind::InteriorInterior);
    }

    /// #5771: E on the door whose far side is staged and ready, into a place drawn before in
    /// this run, is a cut; on that door while its far side still loads or into a place never
    /// drawn, on another door, or with nothing staged, the black is held.
    #[test]
    fn e_on_a_ready_door_into_a_place_seen_cuts_and_on_any_other_holds_black() {
        let saloon = link(0x10, SALOON);
        let mut s = staged(saloon, Phase::Ready);
        assert_eq!(s.cross(saloon, 3.0), SwapMode::Cut);
        assert_eq!(s.crossing.map(|c| (c.link.door, c.mode, c.began, c.swapped, c.black())), Some((0x10, SwapMode::Cut, 3.0, None, false)));
        assert!(s.crossing());
        let mut s = staged(saloon, Phase::Loading);
        assert_eq!((s.why_held(0x10, SALOON), s.cross(saloon, 3.0)), ("its far side still loading", SwapMode::Held));
        assert!(s.crossing.is_some_and(|c| c.black()));
        let mut s = staged(saloon, Phase::Ready);
        s.seen.remove(&SALOON);
        assert_eq!((s.why_held(0x10, SALOON), s.cross(saloon, 3.0)), ("not drawn before this run: its pipelines to make", SwapMode::Held));
        let mut s = staged(saloon, Phase::Ready);
        let shack = link(0x30, SHACK);
        assert_eq!((s.why_held(0x30, SHACK), s.cross(shack, 3.0)), ("another door staged", SwapMode::Held));
        let mut s = Staged { on: true, ..default() };
        assert_eq!((s.why_held(0x10, SALOON), s.cross(saloon, 3.0)), ("nothing staged", SwapMode::Held));
    }

    /// #5771: E on a building's other door into the place staged and ready behind its first
    /// cuts like the first: the staging passes to it when it holds that door's arrival (an
    /// interior, staged whole; outdoors an arrival in the staged arrival's cell) and the
    /// staged physics is ready there. Not while the place still loads, into another place,
    /// outdoors in another cell, or with the physics not ready around the arrival: the black
    /// is held there, the place staged again around that door.
    #[test]
    fn a_second_door_into_the_place_staged_and_ready_cuts() {
        let (front, back) = (link(0x10, SALOON), DoorLink { arrival: ([-2500.0, 400.0, -50.0], 90.0), ..link(0x40, SALOON) });
        let mut s = staged(front, Phase::Ready);
        assert!(!s.pass_to(&back, false), "the physics not ready around its arrival");
        assert!(s.pass_to(&back, true));
        assert_eq!(s.place.map(|p| (p.link, p.phase)), Some((back, Phase::Ready)));
        assert_eq!(s.cross(back, 3.0), SwapMode::Cut);
        let mut s = staged(front, Phase::Loading);
        assert!(!s.pass_to(&back, true), "still loading");
        assert_eq!(s.cross(back, 3.0), SwapMode::Held);
        let mut s = staged(front, Phase::Ready);
        assert!(!s.pass_to(&link(0x30, SHACK), true), "another place");
        // Outdoors: only an arrival in the staged arrival's cell is held by the staging.
        let (street, yard) = (link(0x50, OUTSIDE), DoorLink { cell: 0xE2, ..link(0x60, OUTSIDE) });
        let mut s = staged(street, Phase::Ready);
        assert!(!s.pass_to(&yard, true), "outdoors in another cell");
        assert_eq!(s.cross(yard, 3.0), SwapMode::Held);
        let mut s = staged(street, Phase::Ready);
        assert!(s.pass_to(&DoorLink { cell: street.cell, ..yard }, true));
        assert_eq!(s.place.map(|p| p.link.door), Some(0x60));
    }

    /// #5771: the black after a swap, for nvforever's warming of the place entered: none
    /// before the swap or for a cut drawn at once; a held black's, waiting and then clearing;
    /// a cut found not drawn has one too.
    #[test]
    fn the_black_after_a_swap_is_a_held_crossings_or_a_late_cuts() {
        let saloon = link(0x10, SALOON);
        let mut s = staged(saloon, Phase::Loading);
        s.cross(saloon, 3.0);
        assert_eq!(s.arrival_black(), None, "before the swap");
        let c = s.crossing.as_mut().expect("crossing");
        c.swapped = Some(3.2);
        assert_eq!(s.arrival_black(), Some(false), "held after the swap, its place not drawn");
        s.crossing.as_mut().expect("crossing").drawn = Some(3.9);
        assert_eq!(s.arrival_black(), Some(true), "drawn: clearing");
        let mut s = staged(saloon, Phase::Ready);
        s.cross(saloon, 3.0);
        s.crossing.as_mut().expect("crossing").swapped = Some(3.01);
        assert_eq!(s.arrival_black(), None, "a cut");
        s.crossing.as_mut().expect("crossing").late = Some(3.04);
        assert_eq!(s.arrival_black(), Some(false), "a cut found not drawn");
        s.crossing = None;
        assert_eq!(s.arrival_black(), None);
    }

    /// #5771: a crossing's door is staged at once only while it waits for its swap; once the
    /// swap went out the staged place is the place left, behind the door arrived at, and it
    /// stays (it was released and the place entered staged again, in the frame after every
    /// crossing).
    #[test]
    fn only_a_crossing_waiting_for_its_swap_asks_for_its_door_staged() {
        let (saloon, shack) = (link(0x10, SALOON), link(0x30, SHACK));
        let mut s = staged(saloon, Phase::Ready);
        s.cross(saloon, 3.0);
        assert_eq!(s.crossing_unstaged(), None, "its far side is the staged place");
        s.cross(shack, 3.0);
        assert_eq!(s.crossing_unstaged(), Some(shack), "another door's far side is staged");
        let mut s = staged(saloon, Phase::Ready);
        s.cross(saloon, 3.0);
        s.crossing.as_mut().expect("crossing").swapped = Some(3.01);
        s.place = Some(StagedPlace { link: saloon.reversed(OUTSIDE, 0xE1, ([140.0, 230.0, 0.0], 200.0)), phase: Phase::Ready, since: 3.01, away_since: None });
        assert!(s.crossing() && s.crossing_unstaged().is_none(), "swapped: the place left stays staged");
    }

    /// #5771: staging the door staged already sends nothing; another door into the place
    /// staged keeps it, loading again around its own arrival; a door into another place
    /// releases the staged one first. A release ends a crossing with it.
    #[test]
    fn staging_keeps_the_place_staged_through_any_of_its_doors_and_replaces_another() {
        let mut sent = Vec::new();
        let saloon = link(0x10, SALOON);
        let mut s = staged(saloon, Phase::Ready);
        s.stage(saloon, 5.0, "a nearer door", &mut |e| sent.push(e));
        assert!(sent.is_empty() && s.ready_door(0x10), "staged already");
        let back_door = DoorLink { arrival: ([500.0, 0.0, 0.0], 90.0), ..link(0x40, SALOON) };
        s.stage(back_door, 5.0, "a nearer door", &mut |e| sent.push(e));
        assert_eq!(sent, vec![StageEvent::Stage(back_door)], "no release: the saloon stays loaded");
        assert_eq!(s.place.map(|p| (p.link.door, p.phase, p.since)), Some((0x40, Phase::Loading, 5.0)));
        sent.clear();
        let shack = link(0x30, SHACK);
        s.cross(shack, 6.0);
        s.stage(shack, 6.0, "another door taken", &mut |e| sent.push(e));
        assert_eq!(sent, vec![StageEvent::Release { dest: SALOON }, StageEvent::Stage(shack)]);
        assert!(s.crossing(), "staging the crossing's door keeps the crossing");
        sent.clear();
        s.release("a travel behind a loading screen", &mut |e| sent.push(e));
        assert_eq!(sent, vec![StageEvent::Release { dest: SHACK }]);
        assert!(s.place.is_none() && !s.crossing(), "the crossing ends with its place");
    }

    /// #8227: the transition choices read back by their page names, Instant (the default)
    /// first; only FadeAjar stands the door ajar, and only the faded choices black a cut.
    #[test]
    fn the_transition_names_read_back_and_only_fade_ajar_is_ajar() {
        assert_eq!(DoorTransition::default(), DoorTransition::Cut);
        assert_eq!(DoorTransition::ALL.map(|t| t.name()), ["Instant", "Fade", "Fade, door opens a little"]);
        for t in DoorTransition::ALL {
            assert_eq!(DoorTransition::by_name(t.name()), Some(t));
            assert_eq!(t.ajar(), t == DoorTransition::FadeAjar);
            assert_eq!(t.faded(), t != DoorTransition::Cut);
        }
        assert_eq!(DoorTransition::by_name(" fade "), Some(DoorTransition::Fade));
        assert_eq!(DoorTransition::by_name("Slow"), None);
    }

    /// #8227: a crossing remembers the transition at E and stands its door ajar only under
    /// FadeAjar, until its swap; a faded cut is black and holds the world from E, a plain
    /// cut neither.
    #[test]
    fn cross_remembers_the_transition_and_only_fade_ajar_stands_the_door_ajar() {
        let saloon = link(0x10, SALOON);
        for (transition, ajar) in [(DoorTransition::Cut, false), (DoorTransition::Fade, false), (DoorTransition::FadeAjar, true)] {
            let mut s = staged(saloon, Phase::Ready);
            s.transition = transition;
            assert_eq!(s.cross(saloon, 10.0), SwapMode::Cut);
            let c = s.crossing.as_ref().expect("crossing");
            assert_eq!((c.transition, c.ajar, c.black(), c.holds_world()), (transition, ajar, transition.faded(), transition.faded()), "{transition:?}");
            let at = |t, c: &Crossing| c.ajar_at(t).map(|a| (a.door, a.progress));
            if ajar {
                assert_eq!(at(10.0, c), Some((0x10, 0.0)), "closed at E");
                assert!(at(10.15, c).is_some_and(|(_, p)| p > 0.0 && p < 1.0), "opening");
                assert_eq!(at(10.0 + fade::AJAR_SECS, c), Some((0x10, 1.0)), "as far as it goes");
            } else {
                assert_eq!(at(10.15, c), None, "{transition:?} stands no door ajar");
            }
        }
        let mut s = staged(saloon, Phase::Ready);
        s.transition = DoorTransition::FadeAjar;
        s.cross(saloon, 10.0);
        s.crossing.as_mut().expect("crossing").swapped = Some(10.3);
        assert_eq!(s.ajar(10.31), None, "closed again from the swap on");
    }
}
