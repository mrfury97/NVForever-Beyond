//! The player attaching a weapon mod to a weapon, or taking one off (the Pip-Boy's mod
//! menu, `engine/nvf-play/src/pipboy/item_mod.rs`), and the Weapon Modifications
//! statistic it counts (docs/spec-notes/misc-stats.md §3). Scripts that set a weapon's mod
//! flags (the extender functions) and the mods an NPC's weapon is given
//! (`npc_weapon_mods`) do not come through here and count nothing [hypothesis: by the
//! name, the statistic counts the player's own modding].

use crate::game::Game;
use crate::misc_stats::WEAPON_MODIFICATIONS;
use fnv_sim::inventory::{Extra, Inventory};
use fnv_sim::FormId;

/// Attach: one unit of the mod leaves the inventory (no script of it runs [documented:
/// GECK wiki Weapon Mods]) and the weapon's unit `unit` gets the flags. Nothing changes
/// unless both are there.
pub fn attach(inv: &mut Inventory, weapon: FormId, unit: Extra, item_mod: FormId, flags: u8) -> bool {
    if inv.count(item_mod) < 1 || !inv.set_mods_one(weapon, unit, flags) {
        return false;
    }
    inv.remove(item_mod, 1) == 1
}

/// Remove: the weapon's unit `unit` gets the flags `flags` (the mod's taken away) and one
/// unit of the mod comes back to the inventory. Nothing changes unless the unit is there.
pub fn detach(inv: &mut Inventory, weapon: FormId, unit: Extra, item_mod: FormId, flags: u8) -> bool {
    if !inv.set_mods_one(weapon, unit, flags) {
        return false;
    }
    inv.add(item_mod, 1);
    true
}

impl Game<'_> {
    /// The player attaches `item_mod` to the unit `unit` of `weapon` in their own
    /// inventory, the weapon's flags becoming `flags` ([`attach`]). A successful attach
    /// counts one Weapon Modifications; a failed one counts nothing [hypothesis: by the
    /// name, misc-stats.md §3].
    pub fn player_attach_weapon_mod(&mut self, weapon: FormId, unit: Extra, item_mod: FormId, flags: u8) -> bool {
        let done = self.world.inventory_mut(FormId::PLAYER_REF).is_ok_and(|inv| attach(inv, weapon, unit, item_mod, flags));
        if done {
            self.count_stat(WEAPON_MODIFICATIONS, 1.0);
        }
        done
    }

    /// The player takes `item_mod` off the unit `unit` of `weapon` ([`detach`]). A removal
    /// counts nothing [hypothesis: by the name, misc-stats.md §3].
    pub fn player_detach_weapon_mod(&mut self, weapon: FormId, unit: Extra, item_mod: FormId, flags: u8) -> bool {
        self.world.inventory_mut(FormId::PLAYER_REF).is_ok_and(|inv| detach(inv, weapon, unit, item_mod, flags))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::GameData;
    use crate::game::GameConfig;
    use fnv_esm::{LoadOrder, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    const GUN: FormId = FormId(0x100);
    const MAGS: FormId = FormId(0x201);
    const SIGHT: FormId = FormId(0x202);

    fn empty_game() -> (GameData, FormStore, RefTable) {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        (data, forms, refs)
    }

    #[test]
    fn attaching_uses_the_mod_up_and_marks_the_weapon() {
        let mut inv = Inventory::new();
        inv.add(GUN, 1);
        assert!(inv.set_equipped(GUN));
        inv.add(MAGS, 2);
        let on = Extra { equipped: true, ..Extra::default() };
        assert!(attach(&mut inv, GUN, on, MAGS, 1));
        assert_eq!((inv.count(MAGS), inv.equipped_mods(GUN), inv.count(GUN)), (1, 1, 1));
        // A second time with the old unit: it is gone, nothing changes.
        assert!(!attach(&mut inv, GUN, on, MAGS, 1));
        assert_eq!(inv.count(MAGS), 1);
        // No mod carried: nothing changes.
        let now = Extra { mods: 1, ..on };
        assert!(!attach(&mut inv, GUN, now, SIGHT, 3));
        assert_eq!(inv.equipped_mods(GUN), 1);
    }

    #[test]
    fn removing_gives_the_mod_back_and_clears_the_flag() {
        let mut inv = Inventory::new();
        inv.add(GUN, 1);
        assert!(inv.set_equipped(GUN));
        inv.add(MAGS, 1);
        let on = Extra { equipped: true, ..Extra::default() };
        assert!(attach(&mut inv, GUN, on, MAGS, 1));
        assert_eq!(inv.count(MAGS), 0);
        let modded = Extra { mods: 1, ..on };
        assert!(detach(&mut inv, GUN, modded, MAGS, 0));
        assert_eq!((inv.count(MAGS), inv.equipped_mods(GUN), inv.count(GUN)), (1, 0, 1));
        // The modded unit is gone: nothing changes.
        assert!(!detach(&mut inv, GUN, modded, MAGS, 0));
        assert_eq!(inv.count(MAGS), 1);
    }

    /// #9231: an attach counts one Weapon Modifications; a removal and a failed attach
    /// count nothing.
    #[test]
    fn only_a_successful_attach_counts_a_weapon_modification() {
        let (data, forms, refs) = empty_game();
        let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        // The empty load order gives the player no carried items: a synthetic inventory.
        g.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(Inventory::new());
        let inv = g.world.inventory_mut(FormId::PLAYER_REF).unwrap();
        inv.add(GUN, 1);
        assert!(inv.set_equipped(GUN));
        inv.add(MAGS, 1);
        let on = Extra { equipped: true, ..Extra::default() };
        assert_eq!(g.misc_stat(WEAPON_MODIFICATIONS), 0.0);

        assert!(g.player_attach_weapon_mod(GUN, on, MAGS, 1));
        assert_eq!(g.misc_stat(WEAPON_MODIFICATIONS), 1.0);

        let modded = Extra { mods: 1, ..on };
        assert!(g.player_detach_weapon_mod(GUN, modded, MAGS, 0));
        assert_eq!(g.misc_stat(WEAPON_MODIFICATIONS), 1.0);

        // The laser sight is not carried: the attach fails and counts nothing.
        assert!(!g.player_attach_weapon_mod(GUN, on, SIGHT, 2));
        assert_eq!(g.misc_stat(WEAPON_MODIFICATIONS), 1.0);
    }
}
