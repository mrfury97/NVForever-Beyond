//! What `nvse_showoff5` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;
use std::collections::HashMap;

/// How the level-up menu is to open, asked by ShowPerkMenu or ShowSkillMenu; the engine
/// takes it when it opens the menu (`nvf_play::levelup`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LevelUpOpen {
    /// The perks page alone, its Back button hidden (ShowPerkMenu); else the skills page as
    /// the last page (ShowSkillMenu).
    pub perks_only: bool,
    /// The perks or skill points to allot in place of the level's.
    pub count: Option<i32>,
    /// The menu's title in place of `sLevelUpTitleText`'s.
    pub title: Option<String>,
}

/// The level-up menu as scripts see it: what the engine's menu says each frame, and what
/// the scripts ask of it [documented: GetLevelUpMenuCurrentPage, GetLevelUpMenuPoints,
/// SetLevelUpMenuCurrentPage, SetLevelUpMenuCanExitEarly].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LevelUpAsk {
    /// The page shown, 0 skills, 1 perks; `None` while the menu is closed. Written by the
    /// engine.
    pub page: Option<u8>,
    /// Skill points to allot and allotted, perks to take and taken. Written by the engine.
    pub points: [i32; 4],
    /// The menu may be left with points unallotted.
    pub can_exit_early: bool,
    pub open_as: Option<LevelUpOpen>,
    /// A page change asked by SetLevelUpMenuCurrentPage: 0 skills, 1 perks, 2 close.
    pub page_request: Option<u8>,
}

/// A live explosion: a temporary reference of the EXPL base the engine places for each
/// blast ([`Game::explosion_placed`]), gone after its frame.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveExplosion {
    pub source: Option<FormId>,
    pub radius: f32,
    /// `Game::time` it goes at.
    pub until: f64,
    /// PlaceAtMe made it, and told the engine of it, which is told when it goes too
    /// ([`Game::remove_placed_explosion`]).
    pub placed: bool,
}

/// This batch's session state (not saved).
#[derive(Debug, Default)]
pub struct State {
    pub levelup: LevelUpAsk,
    /// ShowPauseMenu calls so far and the last one's page (0 main, 1 load, 2 save, 3
    /// settings, 4 help); the engine opens the pause menu on each new count.
    pub pause_asks: u64,
    pub pause_mode: u8,
    pub explosions: HashMap<FormId, LiveExplosion>,
    /// [`Game::take_removed_explosions`].
    pub removed: Vec<FormId>,
    /// SetForceDrawHitscanProjectiles: hitscan shots drawn as in VATS.
    pub force_draw_hitscan: bool,
    /// SetProjectileTracerChanceOverride: `Some(false)` never a tracer, `Some(true)` always
    /// one for a projectile with a tracer chance; `None` the chance rolls.
    pub tracer_override: Option<bool>,
    /// HighlightAdditionalReferenceAlt's references, and the one flashing.
    pub highlighted: Vec<FormId>,
    pub flashing: Option<FormId>,
    /// `Game::time` the player last drank from placed water (`Game::drink_from`).
    pub last_drink: Option<f64>,
    /// The player's rotation last frame, and whether it changed (IsPlayerLookingAround).
    pub last_rot: Option<[f32; 3]>,
    pub looking: bool,
}

impl Game<'_> {
    /// A blast of `base` at `at`: its live reference, which GetExplosionRefRadius and
    /// GetExplosionRefSource read until the next frame; `None` when none could be placed.
    /// The engine reads [`Game::explosion_radius`] back before working out who it reaches.
    pub fn explosion_placed(&mut self, base: FormId, source: Option<FormId>, at: [f32; 3], radius: f32) -> Option<FormId> {
        let cell = source.and_then(|s| self.cell_of(s)).or_else(|| self.cell_of(FormId::PLAYER_REF));
        let place_base = self.unclone(base);
        let r = self.world.place(place_base, cell, at, [0.0; 3], 1).ok()?;
        self.note_live_explosion(r, base, source, radius, false);
        Some(r)
    }

    pub fn note_live_explosion(&mut self, r: FormId, base: FormId, source: Option<FormId>, radius: f32, placed: bool) {
        let radius = self.explosion_radius_override(base).unwrap_or(radius);
        let until = self.time + self.cfg.frame_seconds;
        self.showoff.b5.explosions.insert(r, LiveExplosion { source, radius, until, placed });
    }

    /// The blast of an explosion a script placed (`CombatRequest::Explode`): the reference
    /// `placed`, which PlaceAtMe returned, is the blast's live reference, and goes after the
    /// blast's frame as any blast's does [hypothesis, observer check
    /// 9550-placed-explosion-reference: that the two are one, and when it goes]. When the
    /// script has removed it since, the blast gets one of its own ([`Game::explosion_placed`]).
    pub fn placed_explosion_goes_off(&mut self, placed: FormId, base: FormId, source: Option<FormId>, at: [f32; 3], radius: f32) -> Option<FormId> {
        if self.world.peek(placed).is_none_or(|s| s.deleted()) {
            return self.explosion_placed(base, source, at, radius);
        }
        self.note_live_explosion(placed, base, source, radius, true);
        Some(placed)
    }

    /// The reference PlaceAtMe made for an explosion goes: its blast is over, or was
    /// dropped before it went off. The value a script holds still names it (deleted) until
    /// a load. The engine is told ([`Game::take_removed_explosions`]).
    pub fn remove_placed_explosion(&mut self, r: FormId) {
        self.showoff.b5.explosions.remove(&r);
        if self.world.peek(r).is_some_and(|s| !s.deleted()) && self.world.set_deleted(r, true).is_ok() {
            self.showoff.b5.removed.push(r);
        }
    }
}
