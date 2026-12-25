//! Scripted weapon use: the `UseWeapon` function and the Use Weapon package
//! (docs/design/use-weapon.md, docs/spec-notes/use-weapon.md).
//!
//! Both give an actor a [`WeaponUse`]: a weapon, a place to stand, a target, how many
//! shots, and the behaviour flags (always hit, do no damage, crouch to reload, hold fire
//! when blocked). The layer that moves actors (`fnv_ai`) walks it to its place and turns
//! it to the target, then reports it is in place ([`Game::weapon_use_in_place`]); the
//! engine fires the shots, counting them here ([`WeaponUse::shot`]), and ends the use
//! when they are spent ([`Game::end_weapon_use`]).
//!
//! - **The function** [documented: GECK wiki UseWeapon (Function)]: weapon, where to
//!   stand, target and number of shots; crouch to reload and hold fire when blocked
//!   default to on, always hit and do no damage to off; the last argument is where the
//!   target has to be for the actor to fire ("default/NULL means anywhere"; the page's
//!   example passes a marker reference). The shots are one volley of that many
//!   [design]. A use from a script comes before the actor's package and its combat
//!   state while it lasts [hypothesis: the shipped scripts call StartCombat together
//!   with UseWeapon, e.g. a trigger that has an actor fire four shots and then fight
//!   the player, so the use must not wait for the fight; observed: FalloutNV.esm SCPT
//!   0x000FED52]; once spent it is gone and the actor goes back to its package (or its
//!   fight).
//! - **The package** [documented: xEdit PACK PKW3 field names; the meanings below are
//!   our reading of them]: location 1 is where to stand, target 1 the weapon (a weapon
//!   form, or an object type: 21 unarmed, 22 melee [hypothesis: #3668, from
//!   Fallout3.esm and FalloutNV.esm package names]; 23 ("Weapons: None") and others stay
//!   on whatever the actor holds until confirmed in the original), target 2
//!   whom to shoot. Fire
//!   count "Number of Bursts" fires that many volleys, "Repeat Fire" goes on for as
//!   long as the package runs; each volley is a random number of shots between Shots
//!   Per Volley min and max, and between volleys "Volley Fire" waits a random time
//!   between Pause Between Volleys min and max while "Auto Fire" goes straight on
//!   [hypothesis]. Spent, the package's goal is met (its end script runs) and the actor
//!   stays in it until it chooses again [design, as a Dialogue package that has
//!   talked]; a list package aimed at an object (a practice target), chosen again, then
//!   begins afresh and fires another round ([`Game::use_weapon_fires_again`], #5449)
//!   [hypothesis]. A package's use waits while the actor is in combat, as other package
//!   doings do [design]; with the package flag Continue During Combat its other doings
//!   go on in combat (`Game::continues_during_combat`), and so does its fire, at the
//!   package's own target from its stand ("Actor will continue to fire and stand at the
//!   designated position, even during Combat" [documented: GECK wiki Use Weapon
//!   Package, Flags]; that the target stays the package's, not whoever attacks it, is
//!   our reading [design]). While the engine's shooter acts on such a use (in place, its
//!   target having a drawn or placed aim point [design, #2652]) the combat AI's own
//!   attacks wait and the actor is drawn facing the use's target, not its enemy (#2120). Otherwise the ordinary
//!   attacks take over and it turns to its enemy ([`WeaponUse::taken`]); its package's
//!   walk to its stand goes on in combat all the same, so this is not the ordinary combat
//!   movement (docs/design/use-weapon.md §3).
//! - **Weapon**: the function equips the named weapon when the actor carries it; the
//!   page's "or grab one if one was nearby" is not built [design]. A package's weapon
//!   type the held weapon is not of has the actor take up what the engine's shooter
//!   picks ([`Game::arm_for_weapon_use`]): the fists in place of a held grenade for an
//!   unarmed package, a carried melee weapon for a melee one; the weapon it put away is
//!   held again when the use ends ([`Game::drop_weapon_use`], a new use, a script's
//!   use spent); a package's named weapon is taken up so too when the actor carries it
//!   [design, #8274: the Misfits' practice grenades] [design, #3668: the Citadel initiates of TTW, given a frag grenade by
//!   their script, stood holding it in their boxing ring once the grenade was no longer
//!   thrown; the wiki's "equips it" for a Weapons: Melee package backs the melee case
//!   only].
//! - **Melee** (docs/design/use-weapon.md §3.1): with a melee weapon, fists or a
//!   creature's own attack, each "shot" is a blow. Once in place, a script's use closes
//!   in on its target within the reach the engine sets ([`WeaponUse::reach`]) and swings
//!   there [hypothesis: the page says only "how many times to use the weapon"; a blow
//!   from where the actor stands would never land].
//! - Not part of the saved state: a use in progress is lost with a load [design].

use crate::game::Game;
use crate::package::{flags, PackageType, TargetKind};
use fnv_sim::FormId;
use serde::Serialize;

/// Where a weapon use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Source {
    /// The `UseWeapon` function.
    Script,
    /// A Use Weapon package (the package).
    Package(FormId),
}

/// Weapon class requested by a Use Weapon package's target 1 object type
/// ([hypothesis: #3668, from the Fallout3.esm and FalloutNV.esm package names; xEdit's
/// `wbObjectTypeEnum` labels 21-23 differently — `package::object_type_name` keeps
/// xEdit's labels and object type 23 ("Weapons: None", used by 32 of 52 vanilla Use
/// Weapon packages) stays unmapped until confirmed in the original]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum WeaponType {
    /// Object type 21 (e.g. `CitInitiatePracticeMeleeB0x24`, `LittleBusterUnarmedPractice8x4`): fists or an unarmed weapon.
    Unarmed,
    /// Object type 22 (e.g. `FortLegionarySparringPackage`, `VRRCInitiation1PACKAGE`): a carried melee weapon.
    Melee,
}

/// One actor's weapon use (module notes).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WeaponUse {
    pub source: Source,
    /// A number of its own, so that a use given again is seen as new.
    pub seq: u64,
    /// The weapon to use (a base form); `None`: chosen by [`Self::weapon_type`] or the one it holds.
    pub weapon: Option<FormId>,
    /// Weapon class from a Use Weapon package's target 1 object type (21/22); `None`:
    /// use [`Self::weapon`] or whatever the actor holds (including type 23 until confirmed).
    pub weapon_type: Option<WeaponType>,
    /// Where to stand (a reference); `None`: where the package's location says, or
    /// where it is.
    pub stand: Option<FormId>,
    pub target: FormId,
    /// The actor fires only while its target is within [`TARGET_HERE_RADIUS`] of this
    /// reference.
    pub target_here: Option<FormId>,
    /// Volleys to fire; `None`: on and on (Repeat Fire).
    pub volleys: Option<u32>,
    /// Shots per volley, at least and at most.
    pub shots_per_volley: [u32; 2],
    /// Seconds between volleys, at least and at most; `None`: none (Auto Fire).
    pub pause: Option<[f32; 2]>,
    pub always_hit: bool,
    pub no_damage: bool,
    pub crouch_to_reload: bool,
    pub hold_fire_when_blocked: bool,
    /// The actor is where it is to stand ([`Game::weapon_use_in_place`]).
    pub in_place: bool,
    /// Shots fired, volleys finished, and shots left in the volley being fired (`None`:
    /// none begun).
    pub fired: u32,
    pub volleys_done: u32,
    pub left_in_volley: Option<u32>,
    /// It crouches while it reloads (`crouch_to_reload`; `Game::sneaks`).
    pub crouched: bool,
    /// All its shots are fired.
    pub done: bool,
    /// A use with a melee weapon, fists or a creature's own attack: the distances
    /// (centre to centre, game units) within which it stops closing in on its target and
    /// beyond which it sets off again, set by the engine from the weapon's reach; `None`
    /// for a gun (module notes).
    pub reach: Option<[f32; 2]>,
    /// The fight has the actor this frame: in Combat, a package's use the engine's
    /// shooter has nothing to act on (no drawn or placed aim point, not yet in place),
    /// so the ordinary attacks take over and the actor turns to its enemy, not the use's
    /// target. Set each frame by the engine's fight (`Game::weapon_use_taken`), cleared
    /// at the start of each of its frames, on a new use and at its end; read only while
    /// the actor is in Combat, so one left set as it leaves Combat means nothing [design].
    pub taken: bool,
    /// What [`Game::arm_for_weapon_use`] changed for this use: the weapon it put away and
    /// the one it took up (`None`: the fists); the first is held again when the use ends
    /// while the actor still holds the second.
    pub set_aside: Option<(FormId, Option<FormId>)>,
}

/// How near the "target should be here" reference the target has to be, game units
/// [design: the page gives no distance].
pub const TARGET_HERE_RADIUS: f32 = 256.0;

/// What a shot leaves of a weapon use ([`WeaponUse::shot`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum After {
    /// More shots in this volley.
    More,
    /// The volley is over: wait this many seconds before the next.
    Pause(f32),
    /// Every shot is fired.
    Done,
}

impl WeaponUse {
    /// The use of the `UseWeapon` function: `shots` shots in one volley.
    #[allow(clippy::too_many_arguments)]
    pub fn of_script(weapon: Option<FormId>, stand: Option<FormId>, target: FormId, shots: u32, crouch_to_reload: bool, hold_fire: bool, always_hit: bool, no_damage: bool, target_here: Option<FormId>) -> WeaponUse {
        WeaponUse {
            source: Source::Script,
            seq: 0,
            weapon,
            weapon_type: None,
            stand,
            target,
            target_here,
            volleys: Some(1),
            shots_per_volley: [shots, shots],
            pause: None,
            always_hit,
            no_damage,
            crouch_to_reload,
            hold_fire_when_blocked: hold_fire,
            in_place: false,
            fired: 0,
            volleys_done: 0,
            left_in_volley: None,
            crouched: false,
            done: shots == 0,
            reach: None,
            taken: false,
            set_aside: None,
        }
    }

    /// The shots of the next volley, from a roll in [0, 1).
    fn volley_size(&self, roll: f32) -> u32 {
        let [lo, hi] = self.shots_per_volley;
        let hi = hi.max(lo);
        (lo + ((hi - lo + 1) as f32 * roll.clamp(0.0, 0.999_999)) as u32).max(1)
    }

    /// A shot was fired; `roll` (in [0, 1)) sizes a new volley and its pause.
    pub fn shot(&mut self, roll: f32) -> After {
        if self.done {
            return After::Done;
        }
        let left = match self.left_in_volley {
            Some(n) => n,
            None => self.volley_size(roll),
        };
        self.fired += 1;
        let left = left.saturating_sub(1);
        if left > 0 {
            self.left_in_volley = Some(left);
            return After::More;
        }
        self.left_in_volley = None;
        self.volleys_done += 1;
        if self.volleys.is_some_and(|v| self.volleys_done >= v) {
            self.done = true;
            return After::Done;
        }
        After::Pause(self.pause.map_or(0.0, |[lo, hi]| lo + (hi - lo).max(0.0) * roll))
    }
}

impl Game<'_> {
    /// Give `actor` a weapon use, in place of any it had.
    pub fn give_weapon_use(&mut self, actor: FormId, mut w: WeaponUse) {
        self.weapon_use_seq += 1;
        w.seq = self.weapon_use_seq;
        // A new use is the shooter's until the fight says otherwise.
        w.taken = false;
        w.set_aside = None;
        if let Some(old) = self.weapon_uses.insert(actor, w) {
            self.give_back_set_aside(actor, &old);
        }
    }

    /// `actor` takes up `weapon` (`None`: its fists) for its weapon use in place of the
    /// weapon it has equipped (module notes, Weapon). Returns whether its equipment
    /// changed; the weapon put away is kept on the use ([`WeaponUse::set_aside`]) to be
    /// held again when the use ends.
    pub fn arm_for_weapon_use(&mut self, actor: FormId, weapon: Option<FormId>) -> bool {
        if !self.weapon_uses.contains_key(&actor) {
            return false;
        }
        let held = self.weapon_equipped(actor);
        if held == weapon {
            return false;
        }
        let changed = match weapon {
            Some(w) => self.world.equip(actor, w).is_ok(),
            None => held.is_some_and(|h| self.world.unequip(actor, h).unwrap_or(false)),
        };
        if !changed {
            return false;
        }
        if let Some(u) = self.weapon_uses.get_mut(&actor) {
            // A second change keeps the weapon the actor first held.
            let first = u.set_aside.map(|(put, _)| put).or(held);
            u.set_aside = first.map(|put| (put, weapon));
        }
        true
    }

    /// The weapon `old`'s use put away is held again, while the actor is alive, still
    /// carries it and holds what the use had it take up.
    fn give_back_set_aside(&mut self, actor: FormId, old: &WeaponUse) {
        let Some((put, took)) = old.set_aside else { return };
        if self.extra.get(&actor).is_some_and(|e| e.dead) || self.weapon_equipped(actor) != took {
            return;
        }
        let carried = self.world.get(actor).ok().and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.count(put) > 0);
        if carried && self.world.equip(actor, put).is_ok() {
            tracing::info!("use weapon: {} {actor} holds its {} again, its use over", self.data.name(actor), self.data.name(put));
        }
    }

    /// The weapon use of an actor's Use Weapon package `package` (module notes); `None`
    /// when it names nobody to shoot.
    pub fn package_weapon_use(&self, actor: FormId, package: FormId) -> Option<WeaponUse> {
        let def = self.package_def(&package).filter(|d| d.ty == PackageType::UseWeapon)?;
        // SetLinkedReference's link first, as for the package's other targets (#7058).
        let linked = || self.linked_ref(actor);
        let target = match def.target2.map(|t| t.kind) {
            Some(TargetKind::Reference(Some(r))) => r,
            Some(TargetKind::LinkedReference) => linked()?,
            _ => return None,
        };
        let (weapon, weapon_type) = match def.target.map(|t| t.kind) {
            Some(TargetKind::ObjectId(Some(w))) if self.data.sig(w).as_ref() == Some(b"WEAP") => (Some(w), None),
            Some(TargetKind::ObjectType(21)) => (None, Some(WeaponType::Unarmed)),
            Some(TargetKind::ObjectType(22)) => (None, Some(WeaponType::Melee)),
            _ => (None, None),
        };
        let p = def.use_weapon.unwrap_or_default();
        let lo = u32::from(p.shots_per_volley[0]).max(1);
        Some(WeaponUse {
            source: Source::Package(package),
            seq: 0,
            weapon,
            weapon_type,
            stand: None,
            target,
            target_here: None,
            volleys: (!p.repeat_fire).then_some(u32::from(p.bursts).max(1)),
            shots_per_volley: [lo, u32::from(p.shots_per_volley[1]).max(lo)],
            pause: p.volley_fire.then_some(p.pause_between_volleys),
            always_hit: p.always_hit,
            no_damage: p.do_no_damage,
            crouch_to_reload: p.crouch_to_reload,
            hold_fire_when_blocked: p.hold_fire_when_blocked,
            in_place: false,
            fired: 0,
            volleys_done: 0,
            left_in_volley: None,
            crouched: false,
            done: false,
            reach: None,
            taken: false,
            set_aside: None,
        })
    }

    /// Whether `package`, `actor`'s current Use Weapon package from its list, chosen again
    /// once its volleys are spent, begins afresh and fires again (module notes, The
    /// package; [`Game::set_package`]): its goal is met, it is not the actor's script
    /// package (AddScriptPackage lets those go: `Game::select_package`), not Once Per
    /// Day (the choice leaves that one out for the day, or keeps it done), and its target
    /// is an object that is there (a practice target or a marker), not an actor [design:
    /// the staged shots and scripted kills of the masters aim at actors and run end
    /// scripts that move a scene on, which must not run again at each choice; a target
    /// gone ends the use for good] [hypothesis, #5449: the owner saw TTW's Citadel
    /// initiates not shoot at their targets; on `CitInitiatePracticeRifleBASE` (Number of
    /// Bursts 3) our run logged its 3 volleys in the first seconds, after which the
    /// package stayed done for the rest of its hours. A practice range is read as rounds
    /// of fire the package goes back to; the original's interval between rounds is not
    /// observed, here it is the next periodic choice (`GameConfig::package_interval`)].
    pub fn use_weapon_fires_again(&self, actor: FormId, package: FormId) -> bool {
        let Some(e) = self.extra.get(&actor) else { return false };
        if e.current_package != Some(package) || !e.package_goal_met || e.script_package == Some(package) {
            return false;
        }
        let Some(def) = self.package_def(&package).filter(|d| d.ty == PackageType::UseWeapon) else { return false };
        if def.has(flags::ONCE_PER_DAY) {
            return false;
        }
        let Some(target) = self.package_weapon_use(actor, package).map(|w| w.target) else { return false };
        let actor_target = target == FormId::PLAYER_REF || crate::functions::base_of(self, target).is_some_and(|b| crate::ai::is_actor_base(self.world.forms, b));
        !actor_target && self.present(target)
    }

    /// An actor's weapon use, while it has one.
    pub fn weapon_use(&self, actor: FormId) -> Option<&WeaponUse> {
        self.weapon_uses.get(&actor)
    }

    /// An actor's weapon use that is still to be carried out: not spent, and, from a
    /// package, not waiting for a fight to end, which a package with Continue During
    /// Combat does not do (module notes).
    pub fn active_weapon_use(&self, actor: FormId) -> Option<&WeaponUse> {
        self.weapon_uses.get(&actor).filter(|w| {
            !w.done
                && match w.source {
                    Source::Script => true,
                    Source::Package(p) => !self.awareness.state(actor).in_combat() || self.package_def(&p).is_some_and(|d| d.has(flags::CONTINUE_DURING_COMBAT)),
                }
        })
    }

    /// The actor is where its weapon use wants it.
    pub fn weapon_use_in_place(&mut self, actor: FormId) {
        if let Some(w) = self.weapon_uses.get_mut(&actor) {
            w.in_place = true;
        }
    }

    /// The actor is no longer where its weapon use wants it (put elsewhere, it walks to
    /// its stand again, #7057): it holds its shots until it is there.
    pub fn weapon_use_out_of_place(&mut self, actor: FormId) {
        if let Some(w) = self.weapon_uses.get_mut(&actor) {
            w.in_place = false;
        }
    }

    /// The fight took `actor`'s weapon use over this frame ([`WeaponUse::taken`]).
    pub fn weapon_use_taken(&mut self, actor: FormId) {
        if let Some(w) = self.weapon_uses.get_mut(&actor) {
            w.taken = true;
        }
    }

    /// A new frame of the fight: no use is taken over until it says so again.
    pub fn weapon_uses_untaken(&mut self) {
        for w in self.weapon_uses.values_mut() {
            w.taken = false;
        }
    }

    /// The weapon use's shots are spent (or it cannot go on): a script's use is gone,
    /// a package's goal is met (its end script runs) and the use stays, done, until
    /// the package changes.
    pub fn end_weapon_use(&mut self, actor: FormId) {
        let Some(w) = self.weapon_uses.get_mut(&actor) else { return };
        w.done = true;
        w.crouched = false;
        w.taken = false;
        match w.source {
            Source::Script => {
                if let Some(old) = self.weapon_uses.remove(&actor) {
                    self.give_back_set_aside(actor, &old);
                }
            }
            Source::Package(p) => {
                if self.extra.get(&actor).and_then(|e| e.current_package) == Some(p) {
                    self.package_goal_met(actor);
                }
            }
        }
    }

    /// The actor's weapon use is let go, whatever it was doing (ResetAI, death, Disable).
    pub fn drop_weapon_use(&mut self, actor: FormId) {
        if let Some(old) = self.weapon_uses.remove(&actor) {
            self.give_back_set_aside(actor, &old);
        }
    }
}

/// `actor.UseWeapon weapon whereToStand target numberOfShots [crouchToReload holdFire
/// alwaysHit doNoDamage targetShouldBeHere]` (module notes).
pub fn use_weapon(g: &mut Game, ctx: &crate::functions::Ctx, a: &crate::functions::Args) -> Result<fnv_script::vm::Value, String> {
    let actor = ctx.subject()?;
    let weapon = a.opt_form(0);
    let stand = a.opt_form(1).filter(|r| *r != actor);
    let target = a.form(2)?;
    let shots = a.num(3)?.max(0.0) as u32;
    let flag = |i: usize, d: bool| a.num_or(i, if d { 1.0 } else { 0.0 }) != 0.0;
    let target_here = a.opt_form(8).filter(|r| r.0 != 0);
    // The weapon in hand, when it carries one.
    let inventory = |g: &mut Game| g.world.get(actor).ok().and_then(|s| s.inventory.as_ref()).map(|i| (weapon.is_some_and(|w| i.count(w) > 0), weapon.is_some_and(|w| i.equipped().contains(&w))));
    if let (Some(w), Some((true, false))) = (weapon, inventory(g)) {
        g.itr_before_weapon_equip(actor, w, fnv_sim::inventory::Pick::ANY, false);
        let _ = g.world.equip(actor, w);
    }
    let use_ = WeaponUse::of_script(weapon, stand, target, shots, flag(4, true), flag(5, true), flag(6, false), flag(7, false), target_here);
    g.give_weapon_use(actor, use_);
    crate::functions::none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_use_is_one_volley_of_its_shots() {
        let mut w = WeaponUse::of_script(None, None, FormId::PLAYER_REF, 3, true, true, false, false, None);
        assert_eq!(w.shot(0.7), After::More);
        assert_eq!(w.shot(0.1), After::More);
        assert_eq!(w.shot(0.5), After::Done);
        assert!(w.done);
        assert_eq!((w.fired, w.volleys_done), (3, 1));
        assert_eq!(w.shot(0.5), After::Done);
        assert_eq!(w.fired, 3);
        // No shots: nothing to do.
        assert!(WeaponUse::of_script(None, None, FormId::PLAYER_REF, 0, true, true, false, false, None).done);
    }

    #[test]
    fn volleys_take_their_size_from_the_roll_and_pause_between() {
        let mut w = WeaponUse::of_script(None, None, FormId::PLAYER_REF, 1, true, true, false, false, None);
        (w.volleys, w.shots_per_volley, w.pause, w.done) = (Some(2), [2, 4], Some([0.5, 1.5]), false);
        // A low roll: two shots, then a pause from the same roll.
        assert_eq!(w.shot(0.0), After::More);
        assert_eq!(w.shot(0.0), After::Pause(0.5));
        // A high roll: four shots; the second volley ends the use.
        assert_eq!(w.shot(0.99), After::More);
        assert_eq!(w.shot(0.2), After::More);
        assert_eq!(w.shot(0.2), After::More);
        assert_eq!(w.shot(0.2), After::Done);
        assert_eq!(w.fired, 6);
        // Repeat fire never ends; Auto Fire does not pause.
        let mut r = WeaponUse::of_script(None, None, FormId::PLAYER_REF, 1, true, true, false, false, None);
        r.volleys = None;
        for _ in 0..50 {
            assert_eq!(r.shot(0.3), After::Pause(0.0));
        }
        assert!(!r.done);
    }
}
