//! What `nvse_leveled` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

/// One leveled list as the functions see it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LevList {
    pub chance_none: u8,
    pub flags: u8,
    pub global: Option<FormId>,
    /// (level, form, count, condition).
    pub entries: Vec<(u16, FormId, u16, Option<f32>)>,
}

pub fn item_list_flags(l: &fnv_sim::forms::LeveledList) -> u8 {
    u8::from(l.all_levels) | u8::from(l.each) << 1 | u8::from(l.use_all) << 2
}

impl Game<'_> {
    /// A leveled list (item or actor) as the session has it.
    pub fn lev_list(&self, f: FormId) -> Option<LevList> {
        if let Some(l) = self.world.leveled_list(f) {
            return Some(LevList {
                chance_none: l.chance_none,
                flags: self.other.lev_flags.get(&f).copied().unwrap_or_else(|| item_list_flags(&l)),
                global: l.global,
                entries: l.entries.iter().map(|e| (e.level, e.item, e.count, e.condition)).collect(),
            });
        }
        if let Some(l) = self.other.lev_actors.get(&f) {
            return Some(l.clone());
        }
        let d = self.data.leveled_actors.get(&f)?;
        let mut entries: Vec<_> = d.entries.iter().enumerate().map(|(i, (lv, e))| (*lv, *e, d.counts.get(i).copied().unwrap_or(1), None)).collect();
        if let Some(added) = self.forms.actor_list_additions.get(&f) {
            entries.extend(added.iter().map(|&(lv, item)| (lv, item, 1, None)));
        }
        Some(LevList {
            chance_none: d.chance_none,
            flags: d.flags,
            global: None,
            entries,
        })
    }

    /// An edited actor list for the existing seeded template resolver; unchanged
    /// lists take its original borrowed-data path without an allocation.
    pub fn actor_list_override(&self, f: FormId) -> Option<crate::data::LeveledActorDef> {
        if !self.other.lev_actors.contains_key(&f) && !self.forms.actor_list_additions.contains_key(&f) {
            return None;
        }
        let l = self.lev_list(f)?;
        Some(crate::data::LeveledActorDef {
            chance_none: l.chance_none,
            all_levels: l.flags & 1 != 0,
            entries: l.entries.iter().map(|e| (e.0, e.1)).collect(),
            counts: l.entries.iter().map(|e| e.2).collect(),
            flags: l.flags,
        })
    }
}

impl Game<'_> {
    /// Refresh source metadata without generating or replacing inventory contents.
    /// List edits update cold inventories; restoration reconstructs every placed
    /// source after saved additions/rolls are available, including generated ones.
    pub fn refresh_actor_inventory_sources(&mut self, include_generated: bool) {
        #[cfg(test)]
        {
            self.actor_source_walks += 1;
        }
        let sources: Vec<_> = self.world.placed.refs.iter()
            .filter(|(_, p)| matches!(&p.sig, b"ACHR" | b"ACRE"))
            .filter(|(r, _)| include_generated || self.world.peek(**r).and_then(|s| s.inventory.as_ref()).is_none())
            .map(|(&r, p)| {
                let source = self.template_source_id(p.base, r, |d| d.template_inventory).filter(|&id| id != p.base);
                (r, source)
            }).collect();
        for (r, source) in sources {
            self.world.set_inventory_source(r, source);
        }
    }

    /// Bring the placed actors' inventory sources up to date if an NPC or creature list
    /// changed since they were last worked out ([`Game::actor_sources_stale`]).
    pub fn settle_actor_sources(&mut self) {
        if std::mem::take(&mut self.actor_sources_stale) {
            self.refresh_actor_inventory_sources(false);
        }
    }
}
