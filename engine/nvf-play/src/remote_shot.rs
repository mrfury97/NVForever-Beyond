//! Another player's game's shots, drawn here for show only (co-op).
//!
//! A projectile exists only in the game that simulates it: a guest was told of an NPC's
//! attack as a counter and drew the muzzle flash, so the gecko's flame, the Plasma
//! Caster's bolts and the laser's beams were never seen. The host now sends each such shot
//! as a `nvf_coop::repl::Shot` (its projectile, weapon, shooter, where it left and which
//! way); [`Flight`] is the guest's copy of the flight, stepped through this game's own
//! world by the same projectile rules ([`fnv_combat::projectile::Projectile`]) so it stops
//! on the same walls and passes the same actors, and drawn through
//! [`ShotVisuals`](crate::combat::ShotVisuals) as the host's is.
//!
//! **It deals no damage by construction.** A [`Flight`] has no shooter's weapon stats, no
//! explosion (the blast of a rocket reaches this game as its own item) and no way to write
//! a hit: [`Flight::step`] returns only where it [`Landed`], which the caller turns into
//! the weapon's impact (the model, the decal, the sound) and nothing else. Damage, burning
//! and the blast are the host's world's and reach a guest as its changes, hits and blasts
//! [design].

use fnv_combat::data::ProjectileStats;
use fnv_combat::projectile::{ActorId, CombatWorld, Motion, ProjEvent, Projectile};
use fnv_combat::vec::{self, V3};
use fnv_combat::CombatTuning;
use fnv_sim::FormId;

use crate::combat::{beam_strength, ShotVisual};

/// The numbers of the visuals of remote shots start here, so none meets the number of a
/// projectile this game simulates ([`ShotVisual::id`]).
pub const ID_BASE: u64 = 1 << 62;
/// Flights drawn at once at most; one that would be more is not drawn [design].
pub const MAX_FLIGHTS: usize = 96;
/// Shots waiting to start at most; the oldest go first [design].
pub const MAX_WAITING: usize = 64;
/// A flight with no end of its own stops after this long, seconds [design].
pub const LIFE_MAX: f32 = 6.0;
/// The longest step a flight is advanced in, seconds (a flight started `lead` late is run
/// up to the present in steps of this) [design].
pub const STEP_MAX: f32 = 1.0 / 30.0;

/// A shot to start: what `nvf_coop::repl::Shot` carried.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Remote {
    pub projectile: FormId,
    pub weapon: FormId,
    pub shooter: FormId,
    pub origin: V3,
    /// Unit.
    pub dir: V3,
    /// Seconds ago it left.
    pub lead: f32,
}

/// Where a flight met something: all the caller shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landed {
    /// The actor it struck, if it struck one (the hit volume's id as combat has it).
    pub actor: Option<ActorId>,
    pub point: V3,
    pub normal: V3,
    /// The way it was flying (unit).
    pub dir: V3,
    pub material: Option<u32>,
}

/// The actor a remote shot leaves from in this game, which its flight passes through
/// (`Projectile::spawn`'s shooter). The host tells its own player's shots with the player
/// reference, and this game draws the host's player as its stand-in (the first of
/// [`PLAYER_PUPPETS`](crate::hitvol::PLAYER_PUPPETS)), so that stand-in is the shooter here:
/// without it the copy of the host's flame landed on the very body that fired it. An NPC
/// has the same reference in every game. The host sends no stand-in's shots, so no other
/// player's reference comes this way [design].
fn shooter_actor(shooter: FormId) -> ActorId {
    if shooter == FormId::PLAYER_REF {
        crate::hitvol::PLAYER_PUPPETS.start as ActorId
    } else {
        shooter.0 as ActorId
    }
}

/// One remote shot in flight, for show.
pub struct Flight {
    pub id: u64,
    pub proj: FormId,
    pub weapon: FormId,
    pub shooter: FormId,
    p: Projectile,
    /// A beam stands where it was found at once: from, to, and what is left of its fade.
    beam: Option<(V3, V3)>,
    left: f32,
    fade: f32,
    age: f32,
    dir: V3,
    /// Its shot was a trace in the game that fired it (the Hitscan flag): there it landed
    /// once, on the first thing it met, so this copy stops at its first landing too.
    once: bool,
}

impl Flight {
    /// The flight of `r` (None: not one to draw: a hitscan bullet, a lobbed one, or a
    /// mine, which leave no flight worth a copy).
    pub fn new(id: u64, r: &Remote, stats: &ProjectileStats, gravity: f32, tuning: &CombatTuning) -> Option<Flight> {
        // No explosion: its blast is its own item, and a flight that cannot explode cannot
        // hurt.
        let shooter_id = shooter_actor(r.shooter);
        let shooter = Some(shooter_id);
        let mut p = Projectile::spawn(stats, None, r.origin, r.dir, shooter, gravity, tuning);
        let once = p.hitscan;
        // The flamer's PROJ is a Flame with the Hitscan flag: found at once it would leave
        // no flight to draw, so it flies at its speed and stops where the trace would have:
        // at the first thing it meets, not on through the actors as a flying flame goes
        // (`once`).
        if p.motion == Motion::Flame {
            p.hitscan = false;
        }
        let drawn = matches!(p.motion, Motion::Flame | Motion::Beam) || (p.motion == Motion::Missile && !p.hitscan);
        (drawn && !p.mine).then(|| Flight { id, proj: r.projectile, weapon: r.weapon, shooter: FormId(shooter_id as u32), dir: vec::normalize(r.dir), p, beam: None, left: stats.fade_duration, fade: stats.fade_duration, age: 0.0, once })
    }

    /// Whether it is still to be drawn.
    pub fn alive(&self) -> bool {
        self.age < LIFE_MAX && (self.p.alive || (self.beam.is_some() && self.left > 0.0))
    }

    /// Advance by `dt` seconds through `world`; where it met something goes in `landed`.
    pub fn step(&mut self, world: &dyn CombatWorld, dt: f32) -> Vec<Landed> {
        let mut out = Vec::new();
        self.age += dt;
        if self.beam.is_some() {
            self.left -= dt;
            return out;
        }
        let first = self.p.age == 0.0;
        let was = self.p.pos;
        for e in self.p.step(world, dt) {
            match e {
                ProjEvent::Hit { actor, point, normal, material, .. } => {
                    let dir = vec::normalize(self.p.vel);
                    let dir = if vec::len(dir) > 0.5 { dir } else { self.dir };
                    out.push(Landed { actor, point, normal, dir, material });
                    if first && self.p.motion == Motion::Beam {
                        self.beam = Some((was, point));
                    }
                    if self.once {
                        self.p.alive = false;
                        break;
                    }
                }
                ProjEvent::Expired { point } if first && self.p.motion == Motion::Beam => self.beam = Some((was, point)),
                // Its blast, a mine's rest and the water's ring are not shown from here.
                ProjEvent::Expired { .. } | ProjEvent::Explode { .. } | ProjEvent::Settled { .. } | ProjEvent::Splash { .. } => {}
            }
        }
        out
    }

    /// A beam with no fade may expire during catch-up. Show it once
    /// on its arrival frame before the normal retention pass [design].
    pub(crate) fn arrival_flash(&self) -> Option<ShotVisual> {
        if self.beam.is_some() && self.fade <= 0.0 && !self.alive() {
            self.visual()
        } else {
            None
        }
    }

    /// A remote visual never contributes a local detection sound. The
    /// collision query still uses the stand-in to ignore its own body.
    pub fn visual(&self) -> Option<ShotVisual> {
        if let Some((from, to)) = self.beam {
            let d = vec::sub(to, from);
            let len = vec::len(d);
            let dir = if len > 1e-3 { vec::scale(d, 1.0 / len) } else { self.dir };
            return Some(ShotVisual { id: self.id, projectile: self.proj, owner: FormId(0), shot: None, pos: from, dir, beam: Some(len), travelled: len, strength: beam_strength(true, self.left, self.fade) });
        }
        self.p.alive.then_some(ShotVisual { id: self.id, projectile: self.proj, owner: FormId(0), shot: None, pos: self.p.pos, dir: self.dir, beam: None, travelled: self.p.travelled, strength: 1.0 })
    }
}

/// The shots waiting to start and those flying, for show.
#[derive(Default)]
pub struct Remotes {
    pub waiting: Vec<Remote>,
    pub flying: Vec<Flight>,
    next: u64,
}

impl Remotes {
    /// A shot from another game: it starts at the next step. The oldest waiting one goes
    /// when too many wait.
    pub fn push(&mut self, r: Remote) {
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.remove(0);
        }
        self.waiting.push(r);
    }

    /// The next visual number.
    pub fn next_id(&mut self) -> u64 {
        self.next += 1;
        ID_BASE + self.next
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.flying.is_empty()
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.flying.clear();
    }
}

/// Advance `f` by `dt` in steps of at most [`STEP_MAX`], collecting where it landed.
pub fn advance(f: &mut Flight, world: &dyn CombatWorld, mut dt: f32) -> Vec<Landed> {
    let mut out = Vec::new();
    while dt > 1e-6 && f.alive() {
        let s = dt.min(STEP_MAX);
        out.extend(f.step(world, s));
        dt -= s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_combat::projectile::WorldHit;

    /// Open air, with a wall at x = `wall` (None: none) and an actor `actor` standing in
    /// front of it at x = `at`.
    struct Room {
        wall: Option<f32>,
        actor: Option<(ActorId, f32)>,
    }

    impl CombatWorld for Room {
        fn ray(&self, from: V3, to: V3, ignore: &[ActorId]) -> Option<WorldHit> {
            let hit = |x: f32, actor: Option<ActorId>| {
                (from[0] < x && to[0] >= x).then(|| {
                    let t = (x - from[0]) / (to[0] - from[0]);
                    WorldHit { point: [x, from[1] + t * (to[1] - from[1]), from[2] + t * (to[2] - from[2])], normal: [-1.0, 0.0, 0.0], distance: t * vec::len(vec::sub(to, from)), actor, part: None, object: None, small_transparent: false, material: None }
                })
            };
            let by_actor = self.actor.filter(|(a, _)| !ignore.contains(a)).and_then(|(a, x)| hit(x, Some(a)));
            by_actor.or_else(|| self.wall.and_then(|x| hit(x, None)))
        }
        fn actors_near(&self, _: V3, _: f32) -> Vec<(ActorId, V3)> {
            Vec::new()
        }
    }

    fn stats(kind: &str, speed: f32, range: f32) -> ProjectileStats {
        ProjectileStats { kind: Some(kind.to_string()), speed, range, fade_duration: 0.14, ..Default::default() }
    }

    fn shot(proj: u32) -> Remote {
        Remote { projectile: FormId(proj), weapon: FormId(0x77), shooter: FormId(0x100), origin: [0.0, 0.0, 50.0], dir: [1.0, 0.0, 0.0], lead: 0.0 }
    }

    fn flight(kind: &str) -> Flight {
        Flight::new(ID_BASE + 1, &shot(0x55), &stats(kind, 600.0, 500.0), 0.0, &CombatTuning::default()).unwrap()
    }

    #[test]
    fn a_flame_flies_and_lands_on_the_wall_and_on_each_actor_it_passes() {
        let mut f = flight("Flame");
        let room = Room { wall: Some(300.0), actor: Some((9, 100.0)) };
        let mut landed = Vec::new();
        for _ in 0..120 {
            landed.extend(f.step(&room, 1.0 / 60.0));
        }
        // The actor, then the wall; nothing else (nothing it could be told to hurt).
        assert_eq!(landed.len(), 2, "{landed:?}");
        assert_eq!(landed[0].actor, Some(9));
        assert!((landed[0].point[0] - 100.0).abs() < 1e-3);
        assert_eq!(landed[1].actor, None);
        assert!((landed[1].point[0] - 300.0).abs() < 1e-3);
        assert!(!f.alive() && f.visual().is_none(), "over once it landed");
    }

    /// The host's own shot (told with the player reference) leaves from the host's stand-in
    /// here and does not land on it; an NPC's shot does not land on that NPC either.
    #[test]
    fn a_shot_passes_the_body_that_fired_it() {
        let host = crate::hitvol::PLAYER_PUPPETS.start as ActorId;
        assert_eq!(shooter_actor(FormId::PLAYER_REF), host);
        assert_eq!(shooter_actor(FormId(0x100)), 0x100);
        for (shooter, body) in [(FormId::PLAYER_REF, host), (FormId(0x100), 0x100)] {
            let r = Remote { shooter, ..shot(0x55) };
            let mut f = Flight::new(ID_BASE + 1, &r, &stats("Flame", 600.0, 500.0), 0.0, &CombatTuning::default()).unwrap();
            // The shooter's own body stands right in front of the muzzle, a wall behind it.
            let room = Room { wall: Some(300.0), actor: Some((body, 10.0)) };
            let mut landed = Vec::new();
            for _ in 0..120 {
                landed.extend(f.step(&room, 1.0 / 60.0));
            }
            assert_eq!(landed.len(), 1, "{landed:?}");
            assert_eq!(landed[0].actor, None, "it landed on the body that fired it");
        }
    }

    #[test]
    fn a_flame_in_the_open_flies_to_its_range_and_stops() {
        let mut f = flight("Flame");
        let room = Room { wall: None, actor: None };
        let v = {
            f.step(&room, 0.5);
            f.visual().unwrap()
        };
        assert!((v.pos[0] - 300.0).abs() < 1.0 && v.beam.is_none() && v.id == ID_BASE + 1, "{v:?}");
        let mut n = 0;
        while f.alive() && n < 1000 {
            assert!(f.step(&room, 1.0 / 30.0).is_empty());
            n += 1;
        }
        assert!(n < 1000 && f.visual().is_none(), "the range ends it ({n})");
    }

    #[test]
    fn a_beam_stands_from_the_muzzle_to_where_it_ended_and_fades() {
        let mut f = flight("Continuous Beam");
        let room = Room { wall: Some(200.0), actor: None };
        let landed = f.step(&room, 1.0 / 60.0);
        assert_eq!(landed.len(), 1);
        let v = f.visual().unwrap();
        assert_eq!(v.pos, [0.0, 0.0, 50.0]);
        assert!((v.beam.unwrap() - 200.0).abs() < 1e-3 && v.strength > 0.5, "{v:?}");
        // Over its fade duration it is gone, and it never lands twice.
        let mut again = 0;
        for _ in 0..30 {
            again += f.step(&room, 1.0 / 60.0).len();
        }
        assert_eq!(again, 0);
        assert!(!f.alive());
    }

    #[test]
    fn what_has_no_flight_to_draw_is_not_drawn() {
        let tuning = CombatTuning::default();
        let hitscan = ProjectileStats { flags: vec!["Hitscan".to_string()], ..stats("Missile", 5000.0, 5000.0) };
        assert!(Flight::new(1, &shot(1), &hitscan, 0.0, &tuning).is_none(), "a bullet");
        assert!(Flight::new(1, &shot(1), &stats("Lobber", 600.0, 500.0), 0.0, &tuning).is_none(), "a lob");
        assert!(Flight::new(1, &shot(1), &stats("Missile", 600.0, 500.0), 0.0, &tuning).is_some(), "a plasma bolt");
    }

    #[test]
    fn the_flamer_flame_with_the_hitscan_flag_still_flies() {
        let hitscan = ProjectileStats { flags: vec!["Hitscan".to_string()], ..stats("Flame", 8000.0, 500.0) };
        let mut f = Flight::new(1, &shot(1), &hitscan, 0.0, &CombatTuning::default()).unwrap();
        let room = Room { wall: Some(300.0), actor: None };
        assert!(f.alive());
        let landed = advance(&mut f, &room, 0.25);
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert!((landed[0].point[0] - 300.0).abs() < 1e-3);
    }

    /// The host's flamer flame is a trace there: it lands once, on the first thing it meets
    /// (`Projectile::step`'s instant traces), and that game shows that one impact. Its copy
    /// here flies to be drawn, but stops at the same first landing: going on through the
    /// actor to the wall showed a second impact the host never had (run n92i: guest 88
    /// impact effects, host 60).
    #[test]
    fn the_flamer_flame_lands_once_as_the_hosts_trace_does() {
        let hitscan = ProjectileStats { flags: vec!["Hitscan".to_string()], ..stats("Flame", 8000.0, 500.0) };
        let mut f = Flight::new(1, &shot(1), &hitscan, 0.0, &CombatTuning::default()).unwrap();
        let room = Room { wall: Some(300.0), actor: Some((9, 100.0)) };
        let landed = advance(&mut f, &room, 0.25);
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert_eq!(landed[0].actor, Some(9));
        assert!(!f.alive(), "over once it landed");
    }

    #[test]
    fn the_hosts_players_shots_are_its_stand_ins_not_this_games_players() {
        let tuning = CombatTuning::default();
        let player = Remote { shooter: FormId::PLAYER_REF, ..shot(0x55) };
        let f = Flight::new(1, &player, &stats("Missile", 600.0, 500.0), 0.0, &tuning).unwrap();
        let stand_in = crate::hitvol::PLAYER_PUPPETS.start as ActorId;
        assert_eq!(f.p.shooter, Some(stand_in));
        let visual = f.visual().unwrap();
        assert_eq!(visual.owner, FormId(0));
        assert!(visual.shot.is_none());
        assert_ne!(stand_in, FormId::PLAYER_REF.0 as ActorId, "this game's own player is not the shooter");
        let npc = Flight::new(1, &shot(0x55), &stats("Missile", 600.0, 500.0), 0.0, &tuning).unwrap();
        assert_eq!(npc.p.shooter, Some(0x100));
    }

    #[test]
    fn an_instant_remote_beam_has_one_silent_arrival_frame() {
        let mut spec = stats("Continuous Beam", 600.0, 500.0);
        spec.fade_duration = 0.0;
        let mut f = Flight::new(1, &shot(0x55), &spec, 0.0, &CombatTuning::default()).unwrap();
        let room = Room { wall: Some(200.0), actor: None };
        advance(&mut f, &room, 0.1);
        f.step(&room, 1.0 / 60.0);
        let flash = f.arrival_flash().unwrap();
        assert_eq!(flash.owner, FormId(0));
        assert!(flash.shot.is_none() && flash.beam.is_some() && flash.strength > 0.0);
        assert!(!f.alive(), "not retained for a second draw");
    }

    #[test]
    fn a_late_shot_is_run_up_to_the_present() {
        let mut f = flight("Flame");
        let room = Room { wall: None, actor: None };
        assert!(advance(&mut f, &room, 0.25).is_empty());
        assert!((f.visual().unwrap().pos[0] - 150.0).abs() < 1.0, "{:?}", f.visual());
    }

    #[test]
    fn the_waiting_shots_are_bounded_and_ids_stay_clear_of_combats() {
        let mut r = Remotes::default();
        for i in 0..(MAX_WAITING as u32 + 10) {
            r.push(shot(i + 1));
        }
        assert_eq!(r.waiting.len(), MAX_WAITING);
        assert_eq!(r.waiting[0].projectile, FormId(11), "the oldest went");
        let (a, b) = (r.next_id(), r.next_id());
        assert!(a >= ID_BASE && b == a + 1);
        r.clear();
        assert!(r.is_empty());
    }
}
