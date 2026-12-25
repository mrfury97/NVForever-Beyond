//! JIP's live-projectile functions over the shots in flight: GetProjectileRef… and
//! SetProjectileRef… speed multiplier, damage and source, the lifetime, distance and
//! weapon [documented: their pages; observed: proj1, the peer's capture of 2026-10-27].
//!
//! The engine fires and flies the shots (`nvf_play::combat`); for each one it asks the rules
//! for a temporary reference of the shot's PROJ base ([`Game::projectile_fired`]), which a
//! script finds with GetFirstRef 51 in the frame the shot is fired, says each frame how far
//! it has gone, takes back what a script set, and removes the reference when the shot has
//! landed or expired.
//!
//! Known difference: a script's FireWeapon shot is fired at the engine's next frame
//! (`CombatRequest::Fire`), so a walk finds it one frame later than the original did
//! [observed: proj1, GetFirstRef 51 found it in FireWeapon's own frame].

use crate::traits::*;
use fnv_game::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;
// Its state is defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_proj::{ProjState, Shot};

/// What this module adds to `Game`.
pub trait NvseProjGame {
    fn projectile_fired(&mut self, proj: FormId, source: FormId, weapon: FormId, damage: f32, at: [f32; 3]) -> Option<FormId>;
    fn projectile_moved(&mut self, r: FormId, at: [f32; 3], age: f32, travelled: f32);
    fn projectile_flies_on(&mut self, r: FormId, seconds: f32);
    fn projectile_impact(&mut self, r: FormId, what: FormId, material: Option<u32>) -> Option<Shot>;
    fn retire_deleted_projectile(&mut self, r: FormId) -> bool;
}

impl NvseProjGame for Game<'_> {
    /// A shot was fired: its temporary reference of the PROJ base `proj` at `at`, in the
    /// shooter's cell; `None` when none could be placed.
    fn projectile_fired(&mut self, proj: FormId, source: FormId, weapon: FormId, damage: f32, at: [f32; 3]) -> Option<FormId> {
        // Whom it is fired at, for an NPC's shot (`fnv_game::under_fire`).
        self.note_shot(source);
        let cell = self.cell_of(source).or_else(|| self.cell_of(FormId::PLAYER_REF));
        let r = self.world.place(proj, cell, at, [0.0; 3], 1).ok()?;
        // Not drawn or collided as a dropped item: the shot's flying model is the engine's
        // (`RefState::shot`, #2186).
        if let Ok(st) = self.world.get(r) {
            st.shot = true;
        }
        let ammo = if fnv_game::functions::items::equipped_weapon(self, source) == Some(weapon) { self.ammo_in_use(source) } else { None };
        self.gaps.projs.shots.insert(r, Shot { source, weapon, damage, speed_mult: 1.0, age: 0.0, travelled: 0.0, left: None, impact: None, ammo });
        // NPC shots and scripted FireWeapon shots enter `fnv-game` here rather than
        // through `Game::weapon_fired`; same-frame deduplication prevents double-firing
        // after `weapon_fired` or across a shotgun's pellets.
        self.fire_weapon_jip_event(source, weapon, true);
        self.showoff_on_fire_weapon(source, weapon, true);
        Some(r)
    }

    /// The engine's frame for a shot in flight: its place, its age and how far it went.
    fn projectile_moved(&mut self, r: FormId, at: [f32; 3], age: f32, travelled: f32) {
        if let Some(s) = self.gaps.projs.shots.get_mut(&r) {
            s.age = age;
            s.travelled = travelled;
            if let Ok(st) = self.world.get(r) {
                st.pos = at;
            }
        }
    }

    /// A shot whose flight the engine found over at once: its reference stays `seconds`
    /// more, ageing, then goes ([`Game::projectiles_tick`]).
    fn projectile_flies_on(&mut self, r: FormId, seconds: f32) {
        if let Some(s) = self.gaps.projs.shots.get_mut(&r) {
            s.left = Some(seconds.max(0.0));
        }
    }

    /// The shot hit `what` (0: the terrain or nothing placed) of Havok material `material`:
    /// what the scripts set on it, for the hit; the reference stays one frame more with the
    /// impact on it (GetProjectileRefImpactRef) [hypothesis: the original keeps a shot
    /// that hit for its impact's frame]. JIP's projectile-impact event runs then, on the
    /// shot's reference, with no arguments, for anything hit, the terrain too
    /// [documented: SetOnProjectileImpactEventHandler; the filter is the PROJ form or a
    /// list of them, matched against the reference's base].
    fn projectile_impact(&mut self, r: FormId, what: FormId, material: Option<u32>) -> Option<Shot> {
        let s = self.gaps.projs.shots.get_mut(&r)?;
        s.impact = Some((what, material));
        s.left = Some(self.cfg.frame_seconds as f32);
        let (owner, weapon) = (s.source, s.weapon);
        self.jip_event("projectileimpact", Some(r), Vec::new());
        // ShowOff's, after JIP's [hypothesis: the order] (ext-showoff.md §2a).
        self.showoff_projectile_impact(r, owner, weapon, what);
        self.gaps.projs.shots.get(&r).cloned()
    }

    /// Retire a deleted engine shot, including its fuse if its session entry has
    /// already gone. Ordinary references and reversible Disable are not cancellation
    /// requests. The engine supplies only references associated with its own shots.
    fn retire_deleted_projectile(&mut self, r: FormId) -> bool {
        if !self.world.peek(r).is_some_and(|s| s.shot && s.deleted()) {
            return false;
        }
        self.gaps.projs.shots.remove(&r);
        self.retire_projectile(r);
        true
    }
}

fn num(args: &[XVal], k: usize) -> Option<f64> {
    match args.get(k)? {
        XVal::Num(n) => Some(*n),
        _ => None,
    }
}

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(r) if *r != 0 => Some(FormId(*r)),
        _ => None,
    }
}

/// The functions of this file; `None` for any other name. Called on anything but a shot
/// in flight, the getters read 0 and the setters do nothing [hypothesis].
pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let zero = XVal::Num(0.0);
    let shot = subject.and_then(|r| g.gaps.projs.shots.get_mut(&r));
    let v = match (name, shot) {
        ("getprojectilerefspeedmult", Some(s)) => XVal::Num(f64::from(s.speed_mult)),
        ("getprojectilerefdamage", Some(s)) => XVal::Num(f64::from(s.damage)),
        ("getprojectilereflifetime", Some(s)) => XVal::Num(f64::from(s.age)),
        ("getprojectilerefdistancetraveled", Some(s)) => XVal::Num(f64::from(s.travelled)),
        ("getprojectilerefsource", Some(s)) => XVal::Ref(s.source.0),
        ("getprojectilerefweapon", Some(s)) => XVal::Ref(s.weapon.0),
        // What the shot hit and its material, once it has hit [documented:
        // GetProjectileRefImpactRef, GetProjectileRefImpactMaterial; hypothesis: before a
        // hit 0 and -1].
        ("getprojectilerefimpactref", Some(s)) => XVal::Ref(s.impact.map_or(0, |(r, _)| r.0)),
        ("getprojectilerefimpactmaterial", Some(s)) => XVal::Num(s.impact.and_then(|(_, m)| m).map_or(-1.0, f64::from)),
        // The setters return 0 and hold from then on [observed: proj1, speed 0.5, damage
        // 5 and the source NPC read back that frame and the frames after].
        ("setprojectilerefspeedmult", Some(s)) => {
            if let Some(m) = num(args, 0) {
                s.speed_mult = m as f32;
            }
            zero
        }
        ("setprojectilerefdamage", Some(s)) => {
            if let Some(d) = num(args, 0) {
                s.damage = d as f32;
            }
            zero
        }
        ("setprojectilerefsource", Some(s)) => {
            if let Some(a) = form(args, 0) {
                s.source = a;
            }
            zero
        }
        ("getprojectilerefspeedmult" | "getprojectilerefdamage" | "getprojectilereflifetime" | "getprojectilerefdistancetraveled", None) => zero,
        ("getprojectilerefsource" | "getprojectilerefweapon" | "getprojectilerefimpactref", None) => XVal::Ref(0),
        // Non-projectile refs return 0, while live unimpacted projectiles return -1
        // [observed: w6d6_38_proj_ref_getters_nonproj_and_live_shot, w6d6p2_38_proj_ref_live_shot].
        ("getprojectilerefimpactmaterial", None) => zero,
        ("setprojectilerefspeedmult" | "setprojectilerefdamage" | "setprojectilerefsource", None) => zero,
        _ => return None,
    };
    Some(Ok(v))
}
