//! Body armour a script took off an actor and a lost OnTriggerLeave never put back
//! (issue #8724; docs/spec-notes/trigger-occupancy.md §3).
//!
//! Hidden Valley's HVPaladinLockersScript takes a Paladin's power armour off with
//! `UnequipItem <armour> 1 1` as it enters the dormitory on a sleep package and puts it
//! back with `EquipItem` when it leaves awake [observed: `fnvtool script decompile`].
//! Until #8724 the engine forgot who was inside a trigger when the trigger's cell
//! unloaded, so a Paladin that woke while the player was elsewhere never got the Leave,
//! and a save made after that holds it undressed for good: nothing in the save says a
//! Leave is owed. [`Game::rewear_script_stripped`] is the repair the engine runs once
//! after loading such a save.
//!
//! What marks the state, and tells it from an actor the player undressed [design]:
//! - the actor still **carries** the armour (an actor the player stripped, pickpocketed
//!   or looted no longer does, and is left as it is);
//! - a **script** locked it off (`fnv_sim::world::EquipLock::NoEquip`, UnequipItem's
//!   NoEquipFlag): the actor's own choice of gear and the player's trade never set it;
//! - it covers the **upper body** and the actor wears nothing there (helmets a script
//!   keeps off, as Hidden Valley's OnLoad blocks do, stay off);
//! - the actor is alive, is not the player's companion (the player dresses those) and
//!   is **in no trigger** now, where the script that undressed it may still want it so.
//!
//! In FalloutNV.esm the dormitory's script is the only one that takes body armour off
//! another actor with the flag [observed: every `unequipitem … 1` of
//! `fnvtool script decompile`: the rest are helmets, a weapon and the player's own].

use crate::game::Game;
use fnv_sim::forms::ItemKind;
use fnv_sim::world::EquipLock;
use fnv_sim::FormId;
use std::collections::BTreeSet;

/// BMDT biped flag "Upper Body" [documented: xEdit wbDefinitionsFNV.pas, biped flags
/// bit 2; schemas/fnv].
const UPPER_BODY: u32 = 1 << 2;

impl Game<'_> {
    /// Put body armour back on every actor that carries it taken off under a script's
    /// NoEquip lock and wears nothing in its place (module notes). `inside`: the actors
    /// in a trigger now, left alone. The lock goes with it, as EquipItem takes it. The
    /// (actor, armour) pairs dressed, in FormID order.
    pub fn rewear_script_stripped(&mut self, inside: &BTreeSet<FormId>) -> Vec<(FormId, FormId)> {
        let body = |g: &Game, item: FormId| {
            g.world.resolve_item(item).is_some_and(|it| it.kind == ItemKind::Armor) && g.world.effective_slots(item).unwrap_or(0) & UPPER_BODY != 0
        };
        let mut owed: Vec<(FormId, FormId)> = Vec::new();
        for (r, s) in self.world.changed() {
            if r == FormId::PLAYER_REF || s.deleted() || !s.outfitted || s.equip_locks.is_empty() || inside.contains(&r) {
                continue;
            }
            let Some(inv) = s.inventory.as_ref() else { continue };
            if inv.equipped_iter().any(|i| body(self, i)) {
                continue;
            }
            let stripped = s.equip_locks.iter().find(|&(&item, &lock)| lock == EquipLock::NoEquip && inv.count(item) > 0 && body(self, item));
            if let Some((&item, _)) = stripped {
                owed.push((r, item));
            }
        }
        owed.retain(|&(r, _)| !self.extra.get(&r).is_some_and(|e| e.dead) && !self.is_teammate(r));
        let mut done = Vec::new();
        for (r, item) in owed {
            let _ = self.world.lock_equip(r, item, None);
            if self.world.equip(r, item).is_ok() {
                done.push((r, item));
            } else {
                let _ = self.world.lock_equip(r, item, Some(EquipLock::NoEquip));
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::*;
    use crate::data::GameData;
    use crate::game::GameConfig;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    const ACTOR: FormId = FormId(0x810);
    const ARMOUR: FormId = FormId(0x820);
    const OTHER_ARMOUR: FormId = FormId(0x821);
    const HELMET: FormId = FormId(0x822);

    /// An NPC carrying body armour, a second body armour's record and a helmet, loaded
    /// and outfitted: it wears the armour and the helmet.
    fn with_actor(test: impl FnOnce(&mut Game<'_>)) {
        let (base, cell) = (0x800u32, 0x801u32);
        let carried = |item: FormId| sub(b"CNTO", [item.0.to_le_bytes(), 1i32.to_le_bytes()].concat());
        let npc = record(b"NPC_", 0, base, &[sub(b"ACBS", vec![0; 24]), carried(ARMOUR), carried(HELMET)]);
        let actor = record(b"ACHR", 0, ACTOR.0, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
        let interior = record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]);
        let children = group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &actor));
        let armor = |id: FormId, slots: u32| record(b"ARMO", 0, id.0, &[sub(b"BMDT", [slots.to_le_bytes(), [0; 4]].concat())]);
        let bytes = [
            tes4(),
            top(b"NPC_", &npc),
            top(b"CELL", &[interior, children].concat()),
            top(b"ARMO", &[armor(ARMOUR, UPPER_BODY), armor(OTHER_ARMOUR, UPPER_BODY), armor(HELMET, 1)].concat()),
        ]
        .concat();
        let plugins = [Plugin::parse(&bytes, "RewearTest.esm".into()).unwrap()];
        let order = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&order, &schema);
        let refs = RefTable::build(&order, &schema);
        let data = GameData::build(&order, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
        let world = World::new(&forms, &refs, SimConfig::default());
        let mut game = Game::new(&data, world, GameConfig::default());
        assert!(game.world.outfit(ACTOR).unwrap());
        assert_eq!(game.world.equipment(ACTOR).unwrap(), [ARMOUR, HELMET]);
        test(&mut game);
    }

    /// What `UnequipItem item 1` does: off, and locked off.
    fn strip(g: &mut Game<'_>, item: FormId) {
        assert!(g.world.unequip(ACTOR, item).unwrap());
        g.world.lock_equip(ACTOR, item, Some(EquipLock::NoEquip)).unwrap();
    }

    #[test]
    fn armour_a_script_locked_off_goes_back_on_and_the_helmet_stays_off() {
        with_actor(|g| {
            strip(g, ARMOUR);
            strip(g, HELMET);
            assert!(g.world.equipment(ACTOR).unwrap().is_empty());
            assert_eq!(g.rewear_script_stripped(&BTreeSet::new()), [(ACTOR, ARMOUR)]);
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [ARMOUR]);
            assert_eq!(g.world.equip_lock(ACTOR, ARMOUR), None, "the lock went with it");
            assert_eq!(g.world.equip_lock(ACTOR, HELMET), Some(EquipLock::NoEquip), "a helmet kept off stays off");
            assert!(g.rewear_script_stripped(&BTreeSet::new()).is_empty(), "nothing left to do");
        });
    }

    #[test]
    fn an_actor_in_a_trigger_is_left_as_the_script_has_it() {
        with_actor(|g| {
            strip(g, ARMOUR);
            assert!(g.rewear_script_stripped(&BTreeSet::from([ACTOR])).is_empty());
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [HELMET]);
            assert_eq!(g.world.equip_lock(ACTOR, ARMOUR), Some(EquipLock::NoEquip));
        });
    }

    #[test]
    fn armour_the_player_took_is_not_handed_back() {
        with_actor(|g| {
            // Taken off by the player's hand (no script lock), then by a script but
            // looted since: neither is put back.
            assert!(g.world.unequip(ACTOR, ARMOUR).unwrap());
            assert!(g.rewear_script_stripped(&BTreeSet::new()).is_empty(), "no script lock: the actor's own state");
            g.world.lock_equip(ACTOR, ARMOUR, Some(EquipLock::NoEquip)).unwrap();
            g.world.remove_item(ACTOR, ARMOUR, 1).unwrap();
            assert!(g.rewear_script_stripped(&BTreeSet::new()).is_empty());
            assert_eq!(g.world.item_count(ACTOR, ARMOUR).unwrap(), 0);
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [HELMET]);
        });
    }

    #[test]
    fn an_actor_wearing_other_body_armour_or_dead_is_left_alone() {
        with_actor(|g| {
            strip(g, ARMOUR);
            g.world.add_item(ACTOR, OTHER_ARMOUR, 1).unwrap();
            g.world.equip(ACTOR, OTHER_ARMOUR).unwrap();
            assert!(g.rewear_script_stripped(&BTreeSet::new()).is_empty(), "its body is covered");
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [OTHER_ARMOUR, HELMET]);
        });
        with_actor(|g| {
            strip(g, ARMOUR);
            g.extra.entry(ACTOR).or_default().dead = true;
            assert!(g.rewear_script_stripped(&BTreeSet::new()).is_empty(), "a corpse keeps what it wore");
        });
    }
}
