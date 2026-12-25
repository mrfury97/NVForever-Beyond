//! Live session overrides for `ARMO` (and shared item) traits/flags/slots
//! (docs/spec-notes/ext-last-core.md §11): keeps `field_overrides`, `World::item_overrides`,
//! `OtherState::power_armor`, and `Game::playable_overrides` synchronized across all
//! setters (`SetEquipmentSlotsMask`, `SetEquipmentBipedMask`, `SetArmorClass`,
//! `SetIsPowerArmor`, `SetIsPlayable`, `LNSetIsPlayable`, `SetArmorDT`,
//! `SetArmorArmorRating`, `SetArmorARAlt`, `SetWeight`, `SetObjectHealth`, `SetRepairList`)
//! and provides bi-directional `TempCloneForm` ARMO snapshot isolation.

use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::forms::ArmorClass;
use fnv_sim::world::ItemOverride;
use fnv_sim::FormId;

/// `ARMO` `BMDT/general_flags` (`u8`) bit masks
/// [documented: `schemas/fnv/objects.json` ARMO BMDT; GECK wiki SetArmorClass,
/// SetIsPowerArmor, SetIsPlayable, SetEquipmentBipedMask].
pub(crate) mod bmdt {
    pub const MEDIUM: u8 = 1 << 3;
    pub const POWER_ARMOR: u8 = 1 << 5;
    pub const NON_PLAYABLE: u8 = 1 << 6;
    pub const HEAVY: u8 = 1 << 7;
}

/// Decode `ArmorClass` from `ARMO` `BMDT/general_flags` [documented: SetArmorClass;
/// `schemas/fnv/objects.json` ARMO BMDT]: Heavy overrides Medium; neither is Light.
pub fn armor_class_from_flags(flags: u8) -> ArmorClass {
    if flags & bmdt::HEAVY != 0 {
        ArmorClass::Heavy
    } else if flags & bmdt::MEDIUM != 0 {
        ArmorClass::Medium
    } else {
        ArmorClass::Light
    }
}

impl Game<'_> {
    /// Whether `f` (or its `TempCloneForm` source) is an `ARMO` record.
    pub fn is_armo(&self, f: FormId) -> bool {
        self.data.sig(self.unclone(f)) == Some(*b"ARMO")
    }

    /// Current `ARMO` `BMDT/general_flags` byte for `armor` (session override first, then
    /// decoded record field, else reconstructed from `World::resolve_item`).
    pub fn armo_general_flags(&self, armor: FormId) -> u8 {
        if let Some(XVal::Num(x)) = crate::live_reads::record_value(self, armor, "BMDT", "general_flags") {
            return (x.max(0.0) as u32 & 0xFF) as u8;
        }
        let Some(it) = self.world.resolve_item(armor) else { return 0 };
        let mut flags = 0u8;
        match it.armor_class {
            ArmorClass::Medium => flags |= bmdt::MEDIUM,
            ArmorClass::Heavy => flags |= bmdt::HEAVY,
            ArmorClass::Light => {}
        }
        if it.power_armor {
            flags |= bmdt::POWER_ARMOR;
        }
        if it.non_playable {
            flags |= bmdt::NON_PLAYABLE;
        }
        flags
    }

    /// Write `ARMO` `BMDT/general_flags` for this session and synchronize every derived
    /// store (`field_overrides`, `other.power_armor`, `playable_overrides`, `World`).
    pub fn set_armo_general_flags(&mut self, armor: FormId, flags: u8) {
        self.field_overrides.insert((armor, "BMDT/general_flags".into()), XVal::Num(f64::from(flags)));
        let class = armor_class_from_flags(flags);
        let power_armor = flags & bmdt::POWER_ARMOR != 0;
        let non_playable = flags & bmdt::NON_PLAYABLE != 0;
        self.other.power_armor.insert(armor, power_armor);
        self.playable_overrides.insert(armor, !non_playable);
        self.world.mutate_item_override(armor, |ov| {
            ov.armor_class = Some(class);
            ov.power_armor = Some(power_armor);
            ov.non_playable = Some(non_playable);
        });
    }

    /// Write `ARMO` `BMDT/biped_flags` (slot mask) for this session and synchronize `World`.
    pub fn set_armo_slots(&mut self, armor: FormId, slots: u32) {
        self.field_overrides.insert((armor, "BMDT/biped_flags".into()), XVal::Num(f64::from(slots)));
        self.world.mutate_item_override(armor, |ov| {
            ov.slots = Some(slots);
        });
    }

    /// Write `ARMO` class (`1` Light, `2` Medium, `3` Heavy) through `BMDT/general_flags`.
    pub fn set_armo_class(&mut self, armor: FormId, class: u8) {
        let mut flags = self.armo_general_flags(armor) & !(bmdt::MEDIUM | bmdt::HEAVY);
        match class {
            2 => flags |= bmdt::MEDIUM,
            3 => flags |= bmdt::HEAVY,
            _ => {}
        }
        self.set_armo_general_flags(armor, flags);
    }

    /// Write `SetIsPowerArmor` for `f`: updates `BMDT/general_flags` bit 5 on `ARMO` (so
    /// `GetEquipmentBipedMask`, `IsPowerArmor`, `World::equip_check`, `carried_weight`, and
    /// `wears_power_armor` all agree), or `other.power_armor` for non-`ARMO` forms.
    pub fn set_armo_power_armor(&mut self, f: FormId, on: bool) {
        if self.is_armo(f) {
            let cur = self.armo_general_flags(f);
            let next = if on { cur | bmdt::POWER_ARMOR } else { cur & !bmdt::POWER_ARMOR };
            self.set_armo_general_flags(f, next);
        } else {
            self.other.power_armor.insert(f, on);
        }
    }

    /// Write `SetIsPlayable` / `LNSetIsPlayable` for an item (`ARMO`, `WEAP`, `AMMO`): on
    /// `ARMO`, synchronizes `BMDT/general_flags` bit 6 (`Non-Playable`) and `World`.
    pub fn set_item_playable(&mut self, f: FormId, playable: bool) {
        if self.is_armo(f) {
            let cur = self.armo_general_flags(f);
            let next = if playable { cur & !bmdt::NON_PLAYABLE } else { cur | bmdt::NON_PLAYABLE };
            self.set_armo_general_flags(f, next);
        } else {
            self.playable_overrides.insert(f, playable);
            self.world.mutate_item_override(f, |ov| {
                ov.non_playable = Some(!playable);
            });
        }
    }

    /// Mirror a generic `nvse.rs` `field_overrides` write (`DNAM/dt`, `DNAM/dr`,
    /// `DATA/weight`, `DAT2/weight`, `DATA/`, `DATA/health`) into `World::item_overrides`
    /// so equip/outfitting/weight/rating consumers see the updated value immediately.
    pub fn sync_item_field_override(&mut self, f: FormId, sub: &str, path: &str, v: &XVal) {
        let Ok(x) = v.num() else { return };
        if !x.is_finite() {
            return;
        }
        let sig = self.data.sig(self.unclone(f));
        match (sub, path) {
            ("DNAM", "dt") if sig == Some(*b"ARMO") => {
                self.world.mutate_item_override(f, |ov| ov.armor_dt = Some(x as f32));
            }
            ("DNAM", "dr") if sig == Some(*b"ARMO") => {
                self.world.mutate_item_override(f, |ov| ov.armor_dr = Some(x as f32 / 100.0));
            }
            ("DATA", "weight") | ("DAT2", "weight") => {
                self.world.mutate_item_override(f, |ov| ov.weight = Some(x.max(0.0) as f32));
            }
            ("DATA", "") if sig == Some(*b"ALCH") => {
                self.world.mutate_item_override(f, |ov| ov.weight = Some(x.max(0.0) as f32));
            }
            ("DATA", "health") if matches!(sig.as_ref(), Some(b"ARMO" | b"WEAP")) => {
                self.world.mutate_item_override(f, |ov| ov.health = Some(x.max(0.0).trunc() as i32));
            }
            _ => {}
        }
    }

    /// Snapshot `source`'s current live `ARMO` traits/flags/slots/repair-list onto `clone`
    /// at `TempCloneForm` creation time so edits to `clone` and later edits to `source`
    /// stay isolated in both directions.
    pub fn snapshot_armor_overrides(&mut self, source: FormId, clone: FormId) {
        if !self.is_armo(source) {
            return;
        }
        let slots = match crate::live_reads::record_value(self, source, "BMDT", "biped_flags") {
            Some(XVal::Num(x)) => x.max(0.0) as u32,
            _ => self.world.effective_slots(source).unwrap_or(0),
        };
        let general = self.armo_general_flags(source);
        let dt = match crate::live_reads::record_value(self, source, "DNAM", "dt") {
            Some(XVal::Num(x)) => Some(x),
            _ => self.world.effective_armor_dt(source).map(f64::from),
        };
        let dr_raw = match crate::live_reads::record_value(self, source, "DNAM", "dr") {
            Some(XVal::Num(x)) => Some(x),
            _ => self.world.effective_armor_dr(source).map(|d| f64::from(d) * 100.0),
        };
        let weight = match crate::live_reads::record_value(self, source, "DATA", "weight") {
            Some(XVal::Num(x)) => Some(x),
            _ => self.world.effective_weight(source).map(f64::from),
        };
        let health = match crate::live_reads::record_value(self, source, "DATA", "health") {
            Some(XVal::Num(x)) => Some(x),
            _ => self.world.effective_health(source).map(f64::from),
        };
        let repair_list = self.effective_repair_list_form(source);

        self.field_overrides.insert((clone, "BMDT/biped_flags".into()), XVal::Num(f64::from(slots)));
        self.field_overrides.insert((clone, "BMDT/general_flags".into()), XVal::Num(f64::from(general)));
        if let Some(v) = dt {
            self.field_overrides.insert((clone, "DNAM/dt".into()), XVal::Num(v));
        }
        if let Some(v) = dr_raw {
            self.field_overrides.insert((clone, "DNAM/dr".into()), XVal::Num(v));
        }
        if let Some(v) = weight {
            self.field_overrides.insert((clone, "DATA/weight".into()), XVal::Num(v));
        }
        if let Some(v) = health {
            self.field_overrides.insert((clone, "DATA/health".into()), XVal::Num(v));
        }
        self.field_overrides.insert((clone, "REPL/".into()), XVal::Ref(repair_list.map_or(0, |l| l.0)));

        let power_armor = general & bmdt::POWER_ARMOR != 0;
        let non_playable = general & bmdt::NON_PLAYABLE != 0;
        self.other.power_armor.insert(clone, power_armor);
        self.playable_overrides.insert(clone, !non_playable);
        self.world.set_item_override(
            clone,
            ItemOverride {
                slots: Some(slots),
                armor_class: Some(armor_class_from_flags(general)),
                power_armor: Some(power_armor),
                non_playable: Some(non_playable),
                armor_dt: dt.map(|v| v as f32),
                armor_dr: dr_raw.map(|v| v as f32 / 100.0),
                weight: weight.map(|v| v.max(0.0) as f32),
                health: health.map(|v| v.max(0.0).trunc() as i32),
            },
        );
    }

    /// Effective repair-list `FLST` FormId (`REPL/`) for `item`, honoring `SetRepairList`
    /// and `TempCloneForm` snapshots.
    pub(crate) fn effective_repair_list_form(&self, item: FormId) -> Option<FormId> {
        if let Some(v) = self.field_overrides.get(&(item, "REPL/".to_string())) {
            return match v {
                XVal::Ref(r) if *r != 0 => Some(FormId(*r)),
                _ => None,
            };
        }
        let orig = self.unclone(item);
        if orig != item {
            if let Some(v) = self.field_overrides.get(&(orig, "REPL/".to_string())) {
                return match v {
                    XVal::Ref(r) if *r != 0 => Some(FormId(*r)),
                    _ => None,
                };
            }
        }
        self.data.repair_lists.get(&orig).copied()
    }
}

#[cfg(test)]
mod session_mirror_tests {
    use crate::common::*;
    use crate::game::{Game, GameConfig, RunCtx};
    use crate::GameData;
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::vm::XVal;
    use fnv_script::FunctionTable;
    use fnv_sim::forms::ArmorClass;
    use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
    use serde_json::Value as Json;

    #[test]
    fn session_load_keeps_acbs_flags_and_armor_mirrors_in_sync() {
        const TEST_NPC: u32 = 0x200;
        const TEST_ARMOR: u32 = 0x300;
        let player = record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))]);
        // ACBS is 24 bytes: flags u32 at offset 0 (initially 0).
        let npc = record(b"NPC_", 0, TEST_NPC, &[sub(b"EDID", z("MirrorNpc")), sub(b"ACBS", vec![0u8; 24])]);
        // BMDT: biped_flags u32 (0x4 = UpperBody) + general_flags u8 (0 = Light, playable, not power armor) + 3 pad.
        let mut bmdt = Vec::new();
        bmdt.extend_from_slice(&0x4u32.to_le_bytes());
        bmdt.extend_from_slice(&[0u8, 0, 0, 0]);
        // DATA: value i32, max_health i32, weight f32.
        let mut data_sub = Vec::new();
        data_sub.extend_from_slice(&100i32.to_le_bytes());
        data_sub.extend_from_slice(&200i32.to_le_bytes());
        data_sub.extend_from_slice(&10.0f32.to_le_bytes());
        // DNAM: dr i16, flags u16, dt f32, pad 4 bytes.
        let mut dnam = Vec::new();
        dnam.extend_from_slice(&0i16.to_le_bytes());
        dnam.extend_from_slice(&0u16.to_le_bytes());
        dnam.extend_from_slice(&5.0f32.to_le_bytes());
        dnam.extend_from_slice(&[0u8; 4]);
        let armor = record(
            b"ARMO",
            0,
            TEST_ARMOR,
            &[sub(b"EDID", z("MirrorArmor")), sub(b"BMDT", bmdt), sub(b"DATA", data_sub), sub(b"DNAM", dnam)],
        );
        let bytes = [tes4(), top(b"NPC_", &[player, npc].concat()), top(b"ARMO", &armor)].concat();
        let plugins = [Plugin::parse(&bytes, "MirrorSession.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let funcs = root.join("script/functions.json");
        let json: Json = serde_json::from_str(&std::fs::read_to_string(&funcs).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let table = FunctionTable::load(&funcs).unwrap();
        let data = GameData::build(&lo, &schema, table, &json, &refs);

        let mut startup = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        startup
            .run_query(
                "Begin Function {}\n\
                 SetActorBaseFlagsLow 2 MirrorNpc\n\
                 SetArmorClass MirrorArmor 3\n\
                 SetIsPowerArmor 1 MirrorArmor\n\
                 SetIsPlayable 0 MirrorArmor\n\
                 SetArmorDT 28 MirrorArmor\n\
                 SetEquipmentSlotsMask 12 MirrorArmor\n\
                 End\n",
                RunCtx::default(),
            )
            .unwrap();

        let session = startup.take_session();
        let mut restored = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        restored.put_session(session);

        // 1. ACBS/flags: script getter and Game::acbs_flag typed mirror must agree.
        let low = restored
            .run_query("Begin Function {}\nSetFunctionValue (GetActorBaseFlagsLow MirrorNpc)\nEnd\n", RunCtx::default())
            .unwrap();
        assert_eq!(low, XVal::Num(2.0));
        let npc_id = FormId(TEST_NPC);
        let npc_def = data.actors.get(&npc_id).expect("MirrorNpc actor def");
        assert!(restored.acbs_flag(npc_id, npc_def, 1, |d| d.essential), "acbs_flag typed mirror must match SetActorBaseFlagsLow across load");

        // 2. ARMO mirrors: script getters, other.power_armor, playable_overrides, and World::item_overrides must agree.
        let armor_id = FormId(TEST_ARMOR);
        assert_eq!(
            restored.run_query("Begin Function {}\nSetFunctionValue (IsPowerArmor MirrorArmor)\nEnd\n", RunCtx::default()).unwrap(),
            XVal::Num(1.0)
        );
        assert_eq!(
            restored.run_query("Begin Function {}\nSetFunctionValue (IsPlayable MirrorArmor)\nEnd\n", RunCtx::default()).unwrap(),
            XVal::Num(0.0)
        );
        assert_eq!(
            restored.run_query("Begin Function {}\nSetFunctionValue (GetArmorClass MirrorArmor)\nEnd\n", RunCtx::default()).unwrap(),
            XVal::Num(3.0)
        );
        assert_eq!(
            restored.run_query("Begin Function {}\nSetFunctionValue (GetArmorDT MirrorArmor)\nEnd\n", RunCtx::default()).unwrap(),
            XVal::Num(28.0)
        );
        assert_eq!(
            restored.run_query("Begin Function {}\nSetFunctionValue (GetEquipmentSlotsMask MirrorArmor)\nEnd\n", RunCtx::default()).unwrap(),
            XVal::Num(12.0)
        );
        assert_eq!(restored.other.power_armor.get(&armor_id), Some(&true));
        assert_eq!(restored.playable_overrides.get(&armor_id), Some(&false));
        assert!(restored.world.effective_power_armor(armor_id));
        assert!(restored.world.effective_non_playable(armor_id));
        assert_eq!(restored.world.effective_armor_class(armor_id), Some(ArmorClass::Heavy));
        assert_eq!(restored.world.effective_armor_dt(armor_id), Some(28.0));
        assert_eq!(restored.world.effective_slots(armor_id), Some(12));
    }
}
