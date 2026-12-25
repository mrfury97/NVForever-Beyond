//! The state `nvse_one111` keeps in `Game`: plain data, apart from the functions that
//! work on it (#9648).

use crate::game::Game;
use crate::cond::Condition;
use fnv_sim::FormId;
use std::collections::HashMap;

/// This plugin's session state.
#[derive(Debug, Default)]
pub struct One111State {
    /// Condition lists a script changed: the whole changed list, read instead of the
    /// record's.
    pub lists: HashMap<ListKey, Vec<Condition>>,
    /// The weapons' additional stat vectors: (weapon base, vector type 0–6) -> the pairs
    /// (health 0–1, value), sorted by health [documented: GetWeapAdditionalVectorValue].
    pub vectors: HashMap<(FormId, u8), Vec<(f64, f64)>>,
    /// The hit whose damage event is running (`Game::one111_damage_calc_begin`); `None`
    /// outside one.
    pub damage_calc: Option<DamageCalc>,
}

/// The values of the hit being calculated, as One111's damage events give them
/// [documented: GetOnDamageCalcNumb, GetOnDamageCalcFlag, GetOnDamageCalcRef,
/// GetOnDamageCalcAdditionalNumb]: `numbers` by GetOnDamageCalcNumb's IDs 0–9 (`None` not
/// set), `additional` by GetOnDamageCalcAdditionalNumb's 0–5, `flags` the HitData flags,
/// `refs` source, target, weapon and projectile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DamageCalc {
    pub numbers: [Option<f64>; 10],
    pub additional: [Option<f64>; 6],
    pub flags: u32,
    pub refs: [Option<FormId>; 4],
}

/// A condition list, by the kind of entity [documented: GetConditionFormOneCount,
/// GetConditionFormTwoCount, GetConditionFormThreeCount]: FormOne a recipe, idle,
/// package or topic info; FormTwo an actor effect's or ingestible's effect, a message's
/// button or a terminal's menu item (`first`); FormThree a quest's (`first` −1) or an
/// objective's target (`first` the objective, `second` the target), a perk's (`first` −1)
/// or a perk entry's condition page (`first` the entry, `second` the page).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListKey {
    One(FormId),
    Two(FormId, i32),
    Three(FormId, i32, i32),
}

impl Game<'_> {
    /// The condition list the game's own systems read for an entity: the copy a script
    /// changed with One111's setters (Set…/Add…/Delete…/SwapConditionForm…), else
    /// `record`, the list the record gives. The changes last for the session and apply
    /// wherever the game tests that list [documented: SetConditionFormOneInt, "changes
    /// the condition"; hypothesis: that the game's own tests read the changed list, as
    /// they read the one the plugin edits in place]. Recipes, terminal items, message
    /// buttons, topic infos, packages, idles, effects, quests and their targets, and
    /// perks read through this or [`Game::perk_entry_conditions`]
    /// (docs/spec-notes/ext-one111.md).
    pub fn condition_list<'c>(&self, key: ListKey, record: &'c [Condition]) -> std::borrow::Cow<'c, [Condition]> {
        if !self.one111.lists.is_empty() {
            if let Some(l) = self.one111.lists.get(&key) {
                return std::borrow::Cow::Owned(l.clone());
            }
        }
        std::borrow::Cow::Borrowed(record)
    }

    /// A perk entry's conditions as (page, condition), with each page (0–2) a script
    /// changed (`ListKey::Three(perk, entry, page)`, the entry by its place in the perk's
    /// entries) read instead of the record's conditions on that page; `record` is the
    /// entry's own. A page the record leaves empty counts once a script gives it
    /// conditions [hypothesis: as [`Game::condition_list`]].
    pub fn perk_entry_conditions<'c>(&self, perk: FormId, entry: usize, record: &'c [(i8, Condition)]) -> std::borrow::Cow<'c, [(i8, Condition)]> {
        if self.one111.lists.is_empty() {
            return std::borrow::Cow::Borrowed(record);
        }
        let Ok(entry) = i32::try_from(entry) else { return std::borrow::Cow::Borrowed(record) };
        let pages: Vec<(i8, &Vec<Condition>)> = (0..=2i8).filter_map(|p| self.one111.lists.get(&ListKey::Three(perk, entry, i32::from(p))).map(|l| (p, l))).collect();
        if pages.is_empty() {
            return std::borrow::Cow::Borrowed(record);
        }
        let mut out: Vec<(i8, Condition)> = record.iter().filter(|(t, _)| !pages.iter().any(|(p, _)| p == t)).cloned().collect();
        for (p, l) in pages {
            out.extend(l.iter().map(|c| (p, c.clone())));
        }
        std::borrow::Cow::Owned(out)
    }
}
