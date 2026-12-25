//! Terminals as the game sees them (docs/spec-notes/hacking.md §1, §6): whether a
//! terminal opens straight away, must be hacked, refuses, or is locked for good; which
//! of its menu items are listed; and what choosing one does (its result script, its
//! note, its sub menu). The screens are the engine's; the hacking game itself is
//! [`crate::hacking`].

use crate::combat::setting;
use crate::data::terminal_flag;
use crate::functions::actor::actor_value_capped;
use crate::game::{Game, RunCtx};
use crate::hacking::{self, Difficulty, Refusal, Settings};
use crate::trace::EventKind;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// What became of a terminal reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Access {
    /// Hacked: it opens straight away from now on [documented: GECK wiki Lock, "if
    /// player successfully hacked terminal … will still have terminal access"].
    Hacked,
    /// Four wrong words: it can never be hacked again [documented: GECK wiki Lock,
    /// "if player failed to hack terminal … will still be locked out"; the owner,
    /// 2026-10-11].
    LockedOut,
}

/// A terminal a script locked or unlocked (Lock, Unlock).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptLock {
    pub locked: bool,
    /// The lock level GetLockLevel reads: what Lock set (0 to 5), -1 after Unlock.
    pub level: i32,
}

/// Every terminal reference's [`Access`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Terminals {
    pub access: BTreeMap<FormId, Access>,
    /// Lock and Unlock on terminals ([`lock`], [`unlock`]).
    pub script_locks: BTreeMap<FormId, ScriptLock>,
    /// Terminals locked out again on Computer Whiz's try (perk-entry-points.md §7).
    pub retried: std::collections::BTreeSet<FormId>,
    /// ForceTerminalBack was called by the result script running now
    /// ([`choose`] hands it on as [`Chosen::back`]).
    pub back: bool,
    /// Terminals opened at their menu this session: the Show Use Password tweak's prompt
    /// stops once one has been opened with its note [design: docs/design/tweaks.md]. Not saved.
    pub opened: std::collections::BTreeSet<FormId>,
    /// Session-only `SetPasswordNote` overrides by `TERM` base form (`None`: cleared).
    /// Carried across same-run loads via `Game::take_session` / `put_session`, not saved
    /// [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, 2026-11-24,
    /// 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room
    /// save/reload probe `w4f_07_set_password_note` (`SetPasswordNote 0x000151DA
    /// 0x0001F47D`): baseline `00000000`, mutated `000151DA`, same-process
    /// baseline/mutated reload `000151DA`, fresh-process with/without `.nvse` `00000000`;
    /// zero DLL/PDB/source consulted].
    pub password_notes: BTreeMap<FormId, Option<FormId>>,
}

/// What activating a terminal does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Opening {
    /// Its menu: unlocked, hacked before, or the player has its password note.
    Menu,
    /// The hacking game with this many words.
    Hack { difficulty: Difficulty, words: u32 },
    Refused(Refusal),
    LockedOut,
}

/// The player's Science skill (0 to 100).
pub fn science(g: &mut Game) -> f32 {
    actor_value_capped(g, FormId::PLAYER_REF, crate::actor_values::SCIENCE) as f32
}

/// Password note for terminal base `base`: session `SetPasswordNote` override first
/// (`None` when cleared), else the authored `TERM PNAM`. Returns `None` for non-terminals.
pub fn password_note(g: &Game, base: FormId) -> Option<FormId> {
    let t = g.data.terminals.get(&base)?;
    g.terminals.password_notes.get(&base).copied().unwrap_or(t.password_note)
}

/// `SetPasswordNote [note] [terminal]`: override `base`'s password note for the session
/// when `base` is a `TERM` record (`None` clears it); ignored for non-terminals.
pub fn set_password_note(g: &mut Game, base: FormId, note: Option<FormId>) {
    if g.data.terminals.contains_key(&base) {
        g.terminals.password_notes.insert(base, note);
    }
}

/// Whether the player holds terminal base `base`'s password note (including session
/// `SetPasswordNote` overrides): among their notes, or carried as an item.
pub fn has_password(g: &mut Game, base: FormId) -> bool {
    let Some(note) = password_note(g, base) else { return false };
    g.player.notes.contains(&note) || g.world.item_count(FormId::PLAYER_REF, note).is_ok_and(|n| n > 0)
}

/// The lock of terminal reference `reference` of base `base` when it does not open at
/// its menu (it must be hacked, is refused, or is locked out): its difficulty; None for
/// a terminal that opens at its menu, or a base that is not a terminal. The activate
/// prompt shows it as a lock's (the owner, 2026-10-22).
pub fn still_locked(g: &mut Game, reference: FormId, base: FormId) -> Option<Difficulty> {
    let t = g.data.terminals.get(&base)?;
    let script = g.terminals.script_locks.get(&reference).copied();
    // Unlock gives access "regardless of lock level or previously being locked out"
    // [documented: GECK wiki Unlock]; Lock overrides the Unlocked flag and an earlier
    // Unlock [documented: GECK wiki Lock].
    if script.is_some_and(|l| !l.locked) {
        return None;
    }
    let unlocked = script.is_none() && t.has(terminal_flag::UNLOCKED);
    // [hypothesis, hacking.md §6] The password note opens a terminal without hacking,
    // even one locked out (GECK wiki Lock: the note keeps access); it is checked first.
    let hacked = g.terminals.access.get(&reference) == Some(&Access::Hacked);
    let with_note = has_password(g, base);
    if unlocked || hacked || with_note {
        // The player's tweak: the password earns a share of the hack's experience,
        // once (the terminal counts as hacked after) [design: docs/design/tweaks.md].
        let share = g.tweaks.password_xp_share;
        if with_note && !hacked && !unlocked && share > 0.0 {
            let d = Difficulty::from_code(t.difficulty);
            let x = xp(g, d) * f64::from(share);
            g.terminals.access.insert(reference, Access::Hacked);
            crate::experience::award(g, crate::experience::Source::HackTerminal, x.round());
        }
        return None;
    }
    // The Leveled flag is not applied: how the level would change with the player's
    // level is not documented [hacking.md §6].
    let code = match script {
        Some(l) if l.level >= 0 => l.level.min(5) as u8,
        _ => t.difficulty,
    };
    Some(Difficulty::from_code(code))
}

/// The player's Show Use Password tweak [design: docs/design/tweaks.md]: a terminal that is locked to others but
/// opens to the player's password note, and has not been opened yet, shows as locked
/// with the password to use.
pub fn opens_by_password(g: &mut Game, reference: FormId, base: FormId) -> bool {
    if !g.tweaks.terminal_password_prompt || g.terminals.opened.contains(&reference) {
        return false;
    }
    let Some(t) = g.data.terminals.get(&base) else { return false };
    let script = g.terminals.script_locks.get(&reference).copied();
    if script.is_some_and(|l| !l.locked) || (script.is_none() && t.has(terminal_flag::UNLOCKED)) || g.terminals.access.get(&reference) == Some(&Access::Hacked) {
        return false;
    }
    has_password(g, base)
}

/// What activating the terminal reference `reference` of base `base` does, for a player
/// of Science skill `sci` ([`science`]).
pub fn opening(g: &mut Game, reference: FormId, base: FormId, sci: f32) -> Option<Opening> {
    g.data.terminals.get(&base)?;
    let Some(difficulty) = still_locked(g, reference, base) else {
        g.terminals.opened.insert(reference);
        return Some(Opening::Menu);
    };
    if g.terminals.access.get(&reference) == Some(&Access::LockedOut) {
        // Computer Whiz's Ignore Locked Terminal: one more try at a locked-out terminal
        // [documented: GECK wiki Entry Point, "run when the player attempts to activate a
        // locked terminal; if non-zero another chance will be granted"; observed: the perk,
        // "one extra attempt to hack a locked-down terminal"].
        if g.terminals.retried.contains(&reference) || !g.player_has_entry(crate::perks::IGNORE_LOCKED_TERMINAL) {
            return Some(Opening::LockedOut);
        }
        tracing::info!("terminal: {reference} is locked out; Ignore Locked Terminal (Computer Whiz) gives one more try");
    }
    let s = Settings::default();
    // The player's tweak: the skill is not asked for (the words are as before) [design: docs/design/tweaks.md].
    // The player's tweak: Science well over the lock skips the game [design: docs/design/tweaks.md].
    if g.tweaks.auto_unlock_terminals && hacking::Difficulty::lock_level(difficulty, &s).is_some_and(|needed| sci >= needed + g.tweaks.auto_unlock_margin) {
        tracing::info!("terminal: {reference} opened without the hacking game (Science {sci}, tweak)");
        g.terminals.opened.insert(reference);
        return Some(Opening::Menu);
    }
    let asked = if g.tweaks.hack_terminals_without_skill { sci.max(100.0) } else { sci };
    Some(match hacking::may_hack(asked, difficulty, &s) {
        Err(r) => Opening::Refused(r),
        Ok(()) => Opening::Hack { difficulty, words: hacking::word_count(sci, difficulty, &s) },
    })
}

/// `Lock level` on a terminal: locked at `level.clamp(0, 5)` (0 Very Easy ... 4 Very
/// Hard, 5 Requires Key); `Lock 0` sets level 0 (Very Easy), not the prior difficulty
/// [observed: 2026-11-25, FNV 1.4.0.525 + JIP LN 57.30,
/// w6d9_25_terminal_lock_unlock_level_password_and_lockedout: tl=1|0(1,1)|50(2,5)|u(0,-1)|z(1,0);
/// w6d9p3_25_terminal_lock_levels: l1(1,1)|l4(1,4)|l5(2,5)|l50(2,5)|l0(1,0)]. A terminal
/// hacked before keeps its access, one locked out stays so [documented: GECK wiki Lock]:
/// [`opening`] checks those before the level.
pub fn lock(g: &mut Game, reference: FormId, level: i32) {
    let level = level.clamp(0, 5);
    g.terminals.script_locks.insert(reference, ScriptLock { locked: true, level });
}

/// `Unlock` on a terminal: it opens at its menu from now on [documented: GECK wiki
/// Unlock], GetLocked 0 and GetLockLevel -1 [observed: `fp3_terminal`].
pub fn unlock(g: &mut Game, reference: FormId) {
    g.terminals.script_locks.insert(reference, ScriptLock { locked: false, level: -1 });
}

/// GetLocked of a terminal reference in a loaded cell: 0 for an Unlocked terminal (no lock
/// data) or one a script unlocked, 1 for difficulty 0..=4 (Very Easy..Very Hard, even when
/// set via `Lock`), and 2 when locked out or at level 5 (Requires Key, e.g. `Lock 5` /
/// `Lock 50`) [documented: GECK wiki GetLocked; observed: `fp3_terminal` (`Lock 50` -> 2,
/// level 5); 2026-11-25, FNV 1.4.0.525 + JIP LN 57.30, w6d9p3_25_terminal_lock_levels:
/// l1(1,1)|l4(1,4)|l5(2,5)|l50(2,5)|l0(1,0)]. The caller answers 0 for a terminal whose
/// cell is not loaded [observed: the same terminal read 0 from another cell].
pub fn locked(g: &Game, reference: FormId) -> u8 {
    let locked_out = g.terminals.access.get(&reference) == Some(&Access::LockedOut);
    match g.terminals.script_locks.get(&reference) {
        Some(l) if !l.locked => 0,
        Some(l) => {
            if locked_out || l.level >= 5 {
                2
            } else {
                1
            }
        }
        None if locked_out => 2,
        None => {
            let base = crate::functions::base_of(g, reference);
            let unlocked = base.and_then(|b| g.data.terminals.get(&b)).is_none_or(|t| t.has(terminal_flag::UNLOCKED));
            (!unlocked) as u8
        }
    }
}

/// GetLockLevel of a terminal reference in a loaded cell: its Base Hacking Difficulty
/// (0 Very Easy ... 4 Very Hard, 5 Requires Key), or what Lock / Unlock left [observed,
/// `fp3_terminal`: 1 for an Easy terminal, 5 after `Lock 50`, -1 after Unlock; documented:
/// GECK wiki GetLockLevel's 0 to 5]. The Leveled flag is not applied (hacking.md §6).
pub fn lock_level(g: &Game, reference: FormId) -> i32 {
    match g.terminals.script_locks.get(&reference) {
        Some(l) => l.level,
        None => crate::functions::base_of(g, reference).and_then(|b| g.data.terminals.get(&b)).map_or(0, |t| t.difficulty as i32),
    }
}

/// The hacking game ended; a hacked terminal gives the player its XP ([`xp`]). The
/// experience earned.
///
/// xNVSE's `OnTerminalHacked` or `OnTerminalHackFailed` runs last, with the terminal's
/// reference [documented: NVSE Event Handling, "a terminal hack succeeds / fails", the
/// terminal; hypothesis: after the access and the XP are settled, the terminal as the
/// handler's one argument (as OnApplyIMOD)]. Under the no-lockout tweak a failure still
/// runs `OnTerminalHackFailed`: the hack failed, the tweak only spares the lockout
/// [design, #9045].
pub fn hacked(g: &mut Game, reference: FormId, success: bool) -> f64 {
    let x = settle_hack(g, reference, success);
    let event = if success { "OnTerminalHacked" } else { "OnTerminalHackFailed" };
    g.dispatch_event(event, vec![fnv_script::vm::XVal::Ref(reference.0)], None);
    x
}

fn settle_hack(g: &mut Game, reference: FormId, success: bool) -> f64 {
    // The player's tweak: a failure leaves the terminal as it was [design: docs/design/tweaks.md].
    if !success && g.tweaks.no_terminal_lockout {
        tracing::info!("terminal: {reference} hack failed; not locked out (tweak)");
        return 0.0;
    }
    let a = if success { Access::Hacked } else { Access::LockedOut };
    // Locked out again on Computer Whiz's try: that try is spent.
    if g.terminals.access.insert(reference, a) == Some(Access::LockedOut) && !success {
        g.terminals.retried.insert(reference);
    }
    if !success {
        return 0.0;
    }
    g.count_stat(crate::misc_stats::COMPUTERS_HACKED, 1.0);
    let difficulty = crate::functions::base_of(g, reference).and_then(|b| g.data.terminals.get(&b)).map(|t| Difficulty::from_code(t.difficulty));
    let x = difficulty.map_or(0.0, |d| xp(g, d));
    crate::experience::award(g, crate::experience::Source::HackTerminal, x)
}

/// The XP for hacking a terminal of `difficulty` [documented: GECK wiki Experience
/// Settings]: the difficulty's code picks the first class whose
/// `iXPLevelHackComputer<class>` (defaults 0 to 4; not in the masters) it does not pass,
/// and the class gives `iXPRewardHackComputer<class>` (defaults 20 to 60; FalloutNV.esm
/// sets the same five [observed]). None for Requires Key, which cannot be hacked. The
/// master also has an `iXPRewardHackComputer` of 20 without a class [observed]; what
/// reads it is unknown and it is not used.
pub fn xp(g: &Game, difficulty: Difficulty) -> f64 {
    const CLASSES: [(&str, f64, f64); 5] = [("VeryEasy", 0.0, 20.0), ("Easy", 1.0, 30.0), ("Average", 2.0, 40.0), ("Hard", 3.0, 50.0), ("VeryHard", 4.0, 60.0)];
    if difficulty == Difficulty::RequiresKey {
        return 0.0;
    }
    let code = f64::from(difficulty.code());
    let class = CLASSES.iter().find(|(c, level, _)| code <= setting(g, &format!("iXPLevelHackComputer{c}"), *level)).unwrap_or(&CLASSES[4]);
    setting(g, &format!("iXPRewardHackComputer{}", class.0), class.2)
}

/// The items of terminal `base` listed now, by index: those whose conditions hold, run
/// on the terminal reference with the player as target [hypothesis, hacking.md §6]. A
/// record's item reads the list a script changed with One111's SetConditionFormTwo…
/// (`Game::condition_list`, keyed by the item's place in the record); an item a script
/// added has none.
pub fn items(g: &mut Game, reference: FormId, base: FormId) -> Vec<usize> {
    if !g.data.terminals.contains_key(&base) {
        return Vec::new();
    }
    let slots = slots(g, base);
    let mut out = Vec::new();
    for i in 0..item_count(g, base) {
        let Some(item) = item(g, base, i) else { continue };
        let conds = match slots.get(i).copied().flatten() {
            Some(k) => g.condition_list(crate::ext_state::nvse_one111::ListKey::Two(base, k as i32), &item.conditions),
            None => std::borrow::Cow::Borrowed(item.conditions.as_slice()),
        };
        let label = format!("terminal 0x{:08X} item {i}", base.0);
        if g.conditions_pass(&conds, Some(reference), Some(FormId::PLAYER_REF), &label) {
            out.push(i);
        }
    }
    out
}

/// What stands at each menu position of terminal `base` for the session: the record's
/// item by its index, or `None` for an item a script added (AddTerminalMenuItem,
/// `crate::nvse_jg9`). Without a script's change, the record's items in order.
pub fn slots(g: &Game, base: FormId) -> Vec<Option<usize>> {
    match g.other.jg9.terminal_slots.get(&base) {
        Some(s) => s.clone(),
        None => (0..g.data.terminals.get(&base).map_or(0, |t| t.items.len())).map(Some).collect(),
    }
}

/// How many menu items terminal `base` has now (its record's, with a script's added and
/// removed ones).
pub fn item_count(g: &Game, base: FormId) -> usize {
    match g.other.jg9.terminal_slots.get(&base) {
        Some(s) => s.len(),
        None => g.data.terminals.get(&base).map_or(0, |t| t.items.len()),
    }
}

/// A script's changes to a menu item for the session (JohnnyGuitar's
/// Set…TerminalMenuItem…, `crate::nvse_jg3`): each field set replaces the record's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemEdit {
    pub text: Option<String>,
    pub result: Option<String>,
    pub flags: Option<u8>,
    pub note: Option<Option<FormId>>,
    pub submenu: Option<Option<FormId>>,
}

/// Item `item` of terminal `base` as it stands now: the record's, with a script's changes
/// ([`ItemEdit`]).
pub fn item(g: &Game, base: FormId, item: usize) -> Option<crate::data::TerminalItem> {
    let t = g.data.terminals.get(&base)?;
    let mut it = match g.other.jg9.terminal_slots.get(&base) {
        Some(s) => match *s.get(item)? {
            Some(k) => t.items.get(k)?.clone(),
            None => crate::data::TerminalItem::default(),
        },
        None => t.items.get(item)?.clone(),
    };
    if let Some(e) = g.other.terminal_items.get(&(base, item)) {
        if let Some(t) = &e.text {
            it.text = t.clone();
        }
        if let Some(r) = &e.result {
            it.result = r.clone();
        }
        it.flags = e.flags.unwrap_or(it.flags);
        it.note = e.note.unwrap_or(it.note);
        it.submenu = e.submenu.unwrap_or(it.submenu);
    }
    Some(it)
}

/// What choosing an item showed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chosen {
    /// RNAM, shown under the menu.
    pub result: String,
    /// The terminal to show next as a sub menu.
    pub submenu: Option<FormId>,
    /// INAM, the note shown in the screen.
    pub note: Option<FormId>,
    /// The item's result script called ForceTerminalBack: the terminal goes back one
    /// level, or closes from its top level [documented: GECK wiki ForceTerminalBack].
    pub back: bool,
}

/// The player chooses item `item` of terminal `base` at reference `reference`: its result
/// script runs on the reference [hypothesis, hacking.md §6], an Add Note item gives its
/// note to the player [documented: xEdit flag name].
pub fn choose(g: &mut Game, reference: FormId, base: FormId, item: usize) -> Option<Chosen> {
    let data = g.data;
    let it = self::item(g, base, item)?;
    g.terminals.back = false;
    if let Some(u) = it.unit {
        g.emit(EventKind::ResultScript { unit: data.unit(u).key(), on: Some(reference) });
        g.run_result(u, RunCtx { self_ref: Some(reference), action_ref: Some(FormId::PLAYER_REF), quest: None });
    }
    if it.flags & 1 != 0 {
        if let Some(n) = it.note {
            g.file_note(n);
        }
    }
    let back = std::mem::take(&mut g.terminals.back);
    Some(Chosen { result: it.result, submenu: it.submenu, note: it.note, back })
}

/// The server line of the header: "-Server 1-" to "-Server 10-" [documented: xEdit
/// TERM ServerType names]; the game's own text for each is a setting
/// (`sTerminalServerText<N>`), of which only the tenth is in the plugins.
pub fn server_text(server: u8) -> String {
    format!("-Server {}-", server as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_count_from_one() {
        assert_eq!(server_text(0), "-Server 1-");
        assert_eq!(server_text(5), "-Server 6-");
        assert_eq!(server_text(9), "-Server 10-");
    }
}

#[cfg(test)]
#[path = "w6d9_terminal_lock_tests.rs"]
mod w6d9_terminal_lock_tests;
