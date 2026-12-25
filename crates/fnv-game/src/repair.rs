//! Repair by a vendor: the repair services menu scripts open with `ShowRepairMenu`, what
//! it lists, what a repair costs and how far it goes (docs/spec-notes/repair.md).
//!
//! - `actor.ShowRepairMenu` opens the menu; "the repair skill of the calling actor will be
//!   used, and any caps spent will be added to that actor's inventory". Called without a
//!   reference "nothing will happen". Called on the player, the caps come back to the
//!   player, who must still have enough to pay [documented: GECK wiki ShowRepairMenu,
//!   owner export].
//! - The menu is MenuMode 1058 [documented: GECK wiki GetMenuTargetRef: "1058 The actor
//!   (vendor) whose skills are used for repairing"].
//! - What it lists: the player's weapons and armour that are worn below full condition.
//!   An item at 100 % is not listed [owner's rule, 2026-10-17; the original lists it, dim,
//!   at "Cost: 0 caps" — observed, the owner's screenshots]. Armour needs a DT of at least
//!   1 [documented: GECK wiki Armor, "In Fallout: New Vegas, the item must have at least 1
//!   DT to be repaired by a vendor"].
//! - How far: up to the vendor's Repair skill as a percentage of full condition
//!   [hypothesis: the original's in-game help says vendors "are limited by their own
//!   skill" and that "extremely talented repair vendors may be able to restore a weapon or
//!   piece of apparel to almost perfect condition" (FalloutNV.esm MESG `HelpRepair`); the
//!   owner's screenshots at skill 100 restore every item to full]. An item already at or
//!   above that is beyond the vendor.
//! - What it costs: the item's value × `fItemRepairCostMult` × the condition gained (a
//!   fraction), whole caps, halves up, at least 1 [hypothesis: fitted to the owner's
//!   screenshots at vendor skill 100: the Varmint Rifle (value 75) from 34 % costs 98, the
//!   9mm Pistol (100) from 35 % 130, the Straight Razor (35) from 55 % 32; FalloutNV.esm
//!   sets `fItemRepairCostMult` to 2.0 — observed]. The value is the record's, not the
//!   worn item's lower one [hypothesis: the same fit].

//!
//! Repair from the inventory (the Pip-Boy's Repair, docs/spec-notes/repair.md §5): the
//! player takes the parts of a like item to raise an item's condition; the item used is
//! scrapped.
//! - Which items can be used: those on the item's repair list (WEAP/ARMO `REPL`, a form
//!   list), and items of the same kind always [documented: GECK wiki Armor, "Repair Item
//!   List"]. Items at full condition are neither repaired nor used [owner's rule,
//!   2026-10-17]; neither are equipped ones used [design].
//! - How much: the GECK wiki's "Item Repair Formula" with the player's Repair skill
//!   ([`merged_condition`]).

use crate::game::Game;
use fnv_sim::FormId;

/// MenuMode of the Pip-Boy's repair menu [documented: GECK wiki GetMenuTargetRef, "1035
/// The item being repaired"]. The Pip-Boy reports it while its repair list is open
/// (`nvf_play::pipboy`).
pub const REPAIR_MENU: u16 = 1035;

/// MenuMode of the repair services menu [documented: GECK wiki GetMenuTargetRef].
pub const REPAIR_SERVICES_MENU: u16 = 1058;

/// The masters' workbench script [observed: FalloutNV.esm SCPT 0x0013E11C].
const WORKBENCH_SCRIPT: &str = "CraftingWorkbenchRecipesScript";

/// The caps item (`Caps001`).
pub const CAPS: FormId = FormId(0xF);

/// `vendor.ShowRepairMenu`: the menu for the engine to draw; it is open for scripts
/// ([`REPAIR_SERVICES_MENU`]) until the engine closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepairRequest {
    /// The actor whose Repair skill is used and who is paid.
    pub vendor: FormId,
}

/// The settings repairs read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepairSettings {
    /// `fItemRepairCostMult` [observed: 2.0 in FalloutNV.esm].
    pub cost_mult: f32,
}

impl Default for RepairSettings {
    fn default() -> RepairSettings {
        RepairSettings { cost_mult: 2.0 }
    }
}

impl RepairSettings {
    /// The settings as the plugins set them (`setting` reads a float game setting), the
    /// defaults for those they do not.
    pub fn from_settings(setting: impl Fn(&str) -> Option<f32>) -> RepairSettings {
        let d = RepairSettings::default();
        RepairSettings { cost_mult: setting("fItemRepairCostMult").unwrap_or(d.cost_mult) }
    }
}

/// The settings of the inventory repair [documented: GECK wiki "Item Repair Formula",
/// the defaults; FalloutNV.esm sets none of them, observed].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MergeSettings {
    /// `fRepairMax`: the effectiveness at Repair 100.
    pub repair_max: f32,
    /// `fRepairMin`: the effectiveness at Repair 0.
    pub repair_min: f32,
    /// `fRepairScavengeMult`: how much of the poorer item's condition is kept.
    pub scavenge_mult: f32,
}

impl Default for MergeSettings {
    fn default() -> MergeSettings {
        MergeSettings { repair_max: 2.0, repair_min: 0.5, scavenge_mult: 0.05 }
    }
}

impl MergeSettings {
    pub fn from_settings(setting: impl Fn(&str) -> Option<f32>) -> MergeSettings {
        let d = MergeSettings::default();
        MergeSettings {
            repair_max: setting("fRepairMax").unwrap_or(d.repair_max),
            repair_min: setting("fRepairMin").unwrap_or(d.repair_min),
            scavenge_mult: setting("fRepairScavengeMult").unwrap_or(d.scavenge_mult),
        }
    }
}

/// The condition (a fraction) of `target` after the parts of `source` (both fractions)
/// went into it at this Repair skill [documented: GECK wiki "Item Repair Formula": with
/// TIC and SIC the two conditions on 0 to 10, the gain in percent is `(max(TIC, SIC) +
/// fRepairMin + (fRepairMax − fRepairMin) × Repair / 100 + min(TIC, SIC) ×
/// fRepairScavengeMult − TIC) × 10`; the result is capped at 100 % and is at least 5 %;
/// in Fallout: New Vegas it is not rounded]. Checked against the owner's screenshots at
/// Repair 17: +9 % and +10 % for items near a third and a half [observed].
pub fn merged_condition(s: &MergeSettings, target: f32, source: f32, skill: f32) -> f32 {
    let (t, so) = (target.clamp(0.0, 1.0) * 10.0, source.clamp(0.0, 1.0) * 10.0);
    let skill = skill.clamp(0.0, 100.0);
    let gain = (t.max(so) + s.repair_min + (s.repair_max - s.repair_min) * skill / 100.0 + t.min(so) * s.scavenge_mult - t) * 10.0;
    (target + gain.max(0.0) / 100.0).clamp(0.05, 1.0)
}

/// Whether `source` can go into `target`: the same kind of item, or one on the target's
/// repair list.
pub fn repairs_with(target: FormId, source: FormId, repair_list: &[FormId]) -> bool {
    source == target || repair_list.contains(&source)
}

/// What Jury Rigging lets one item be repaired with [design: "Has Jury Rigging: access
/// alternate and predefined - but far more inclusive - repair lists" (GECK wiki Entry
/// Point); the original's lists are not in the records, so the perk's own examples set the
/// rule: "fix a Trail Carbine with a Hunting Rifle, a Plasma Defender with a Laser Pistol,
/// or even Power Armor with Metal Armor" (its DESC)]: a weapon of the same WEAP skill and
/// animation type; armour of the same class (light, medium, heavy) on the same part of the
/// body (the upper body, the head, else the very same slots). `kind` gives an item's
/// [`JuryKind`].
pub fn jury_rigs(target: FormId, source: FormId, kind: impl Fn(FormId) -> Option<JuryKind>) -> bool {
    target != source && kind(target).is_some_and(|k| kind(source) == Some(k))
}

/// The family Jury Rigging sorts an item into ([`jury_rigs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JuryKind {
    /// A weapon: its WEAP skill (actor value code) and animation type.
    Weapon { skill: i64, anim: i64 },
    /// Armour: its class (0 light, 1 medium, 2 heavy) and where it is worn.
    Armor { class: u8, place: ArmorPlace },
}

/// Where a piece of armour is worn, for Jury Rigging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmorPlace {
    Body,
    Head,
    Slots(u32),
}

/// The Upper Body biped slot, and the head's [documented: xEdit's biped flag names; the
/// same bits as `fnv_combat::data::ArmorStats`].
const UPPER_BODY: u32 = 1 << 2;
const HEAD_SLOTS: u32 = 1 | 1 << 1 | 1 << 9 | 1 << 10 | 1 << 11 | 1 << 14;

impl ArmorPlace {
    pub fn of(slots: u32) -> ArmorPlace {
        if slots & UPPER_BODY != 0 {
            ArmorPlace::Body
        } else if slots & HEAD_SLOTS != 0 {
            ArmorPlace::Head
        } else {
            ArmorPlace::Slots(slots)
        }
    }
}

impl crate::game::Game<'_> {
    /// An item's [`JuryKind`]: a weapon by the game's records, armour by the world's.
    pub fn jury_kind(&self, item: FormId) -> Option<JuryKind> {
        use fnv_sim::forms::{ArmorClass, ItemKind};
        let orig = self.unclone(item);
        if let (Some(&skill), Some(&anim)) = (self.data.weapon_skills.get(&orig), self.data.weapon_anim_types.get(&orig)) {
            return Some(JuryKind::Weapon { skill, anim });
        }
        let it = self.world.resolve_item(item)?;
        if it.kind != ItemKind::Armor {
            return None;
        }
        let class = match self.world.effective_armor_class(item).unwrap_or(it.armor_class) {
            ArmorClass::Light => 0,
            ArmorClass::Medium => 1,
            ArmorClass::Heavy => 2,
        };
        Some(JuryKind::Armor { class, place: ArmorPlace::of(self.world.effective_slots(item).unwrap_or(0)) })
    }

    /// Whether the player is at a workbench: the crosshair (as it last was in play) on a
    /// reference running the masters' workbench script, the one that opens the Workbench
    /// recipes [observed: FalloutNV.esm `CraftingWorkbenchRecipesScript`, ShowRecipeMenu
    /// `WorkbenchRecipes`]. For the player's Prevent Repair Away From a Workbench tweak.
    pub fn at_workbench(&self) -> bool {
        let bench = self.data.by_edid(WORKBENCH_SCRIPT);
        bench.is_some() && self.senses.crosshair_ref.is_some_and(|r| self.ref_script(r) == bench)
    }

    /// The items the player may repair `item` with: its repair list, and with Jury
    /// Rigging (Has Jury Rigging) every `carried` item [`jury_rigs`] allows.
    pub fn player_repair_list(&self, item: FormId, carried: impl IntoIterator<Item = FormId>) -> Vec<FormId> {
        let mut list = crate::functions::repair_list(self, item);
        if let Some(perk) = self.holding_entry_point(FormId::PLAYER_REF, crate::perks::HAS_JURY_RIGGING) {
            // The Pip-Boy reads this list through a shared borrow. Deliver the result on the game tick.
            if self.itr_entry_point_listening() {
                self.repair_entry_events.lock().expect("repair entry event lock").push((perk, item));
            }
            for c in carried {
                if !list.contains(&c) && jury_rigs(item, c, |i| self.jury_kind(i)) {
                    list.push(c);
                }
            }
        }
        list.retain(|&c| !self.is_item_unique(c));
        list
    }
}

/// The ITEMS page's hint for an item: "Maintain" once it works as well as it can (a
/// weapon above 75 %, apparel above 50 %), "Repair" below [observed: the owner's
/// screenshots, "Maintain R)" on armour at about 65 %, "Repair R)" at about 35 % and on a
/// rifle at about 40 %; documented: FalloutNV.esm MESG `HelpWeapons` "At 75% Condition
/// or higher, a weapon does maximum damage and only needs to be maintained", `HelpApparel`
/// "Apparel above 50% CND provides maximum protection and only needs to be maintained"].
pub fn hint(gear: Gear, condition: f32) -> &'static str {
    let full = match gear {
        Gear::Weapon => 0.75,
        Gear::Armor => 0.5,
    };
    if condition >= full {
        "Maintain"
    } else {
        "Repair"
    }
}

/// The least condition (a fraction) the menus show as 100 %, rounded to whole percent.
pub const SHOWN_FULL: f32 = 0.995;

/// What kind of item a row is, for the rules that differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gear {
    Weapon,
    Armor,
}

/// Whether a vendor lists this item: a weapon or a piece of armour with a full health,
/// armour with a DT of at least 1, worn below full condition (`condition` a fraction).
/// Full is what the menu shows as 100 %: AddItem gives weapons and armour 99.9 %
/// (`functions::items::ADDED_CONDITION`), which the owner's rule counts as full (#951).
pub fn vendor_lists(gear: Gear, health: Option<i32>, dt: Option<f32>, condition: f32) -> bool {
    let sound = health.is_some_and(|h| h > 0) && condition < SHOWN_FULL;
    sound && (gear == Gear::Weapon || dt.is_some_and(|d| d >= 1.0))
}

/// The condition (a fraction) a vendor with this Repair skill restores an item to.
pub fn vendor_limit(skill: f32) -> f32 {
    (skill / 100.0).clamp(0.0, 1.0)
}

/// What a vendor would do for one item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quote {
    /// Raise it to `to` (a fraction) for `cost` caps.
    Repair { to: f32, cost: u32 },
    /// The vendor's skill does not reach above the item's condition.
    Beyond,
}

impl Quote {
    pub fn cost(&self) -> Option<u32> {
        match self {
            Quote::Repair { cost, .. } => Some(*cost),
            Quote::Beyond => None,
        }
    }
}

/// What a vendor with `skill` asks for an item of `value` caps at `condition`.
pub fn vendor_quote(s: &RepairSettings, value: i32, condition: f32, skill: f32) -> Quote {
    let from = condition.clamp(0.0, 1.0);
    let to = vendor_limit(skill);
    if to <= from {
        return Quote::Beyond;
    }
    let caps = value.max(0) as f32 * s.cost_mult * (to - from);
    Quote::Repair { to, cost: ((caps + 0.5).floor() as u32).max(1) }
}

/// The master's "Repairs Current Weapon" effect (`RepairKitEffect`), the Weapon Repair
/// Kit's (`NVRepairKit`) one effect [observed: FalloutNV.esm].
pub const REPAIR_KIT_EFFECT: FormId = FormId(0x0014_0A69);

/// The condition (a fraction) a weapon at `condition` reaches with a Weapon Repair Kit at
/// this Repair skill: the kit's own script's rule, +10 percentage points below Repair 25,
/// +15 below 50, +20 below 75, +25 below 100, +30 at 100 [observed: FalloutNV.esm
/// `RepairKitEffectSCRIPT`, GetWeaponHealthPerc plus the points, then SetWeaponHealthPerc],
/// at most 99.83 % [documented: GECK wiki SetWeaponHealthPerc].
pub fn kit_condition(condition: f32, skill: f32) -> f32 {
    let points = if skill < 25.0 {
        10.0
    } else if skill < 50.0 {
        15.0
    } else if skill < 75.0 {
        20.0
    } else if skill < 100.0 {
        25.0
    } else {
        30.0
    };
    (condition + points / 100.0).min(0.9983).max(condition)
}

impl crate::game::Game<'_> {
    /// Whether `item` is a weapon repair kit: an ingestible with the master's Repairs
    /// Current Weapon effect ([`REPAIR_KIT_EFFECT`]) [design: a mod's kit that reuses the
    /// effect counts; one with its own effect does not].
    pub fn is_weapon_repair_kit(&self, item: FormId) -> bool {
        self.data.ingestibles.contains_key(&item) && self.data.effect_items.get(&item).is_some_and(|e| e.iter().any(|e| e.effect == REPAIR_KIT_EFFECT))
    }
}

/// A condition gain as the menu shows it, in whole percent [observed: "+66 %" for the
/// Varmint Rifle from 34 % to full].
pub fn gain_percent(from: f32, to: f32) -> i32 {
    ((to - from) * 100.0).round().max(0.0) as i32
}

/// What a repair kind is for xNVSE's `OnRepair`: 0 a normal repair (the Pip-Boy's, the
/// player's own), 1 a vendor's [documented: NVSE Event Handling, OnRepair].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairKind {
    Normal = 0,
    Vendor = 1,
}

/// One unit of `item` in the player's inventory was repaired by `repairer` (the player,
/// or the vendor whose menu it was): xNVSE's `OnRepair` runs with the repaired inventory
/// item, the repairer and the kind [documented: NVSE Event Handling, OnRepair: "the
/// repaired inventory item; then the repairer and the repair kind (0 normal, 1 vendor)";
/// hypothesis: the item as the handler's first argument, as OnApplyIMOD's modifier is
/// (observed), so three arguments where the page counts four; that it runs after the
/// condition and the caps changed]. The inventory item is the extender's inventory
/// reference to the item's kind in the player's inventory (`Game::temp_ref`, the one
/// GetInvRefsForItem gives), not one unit of a stack of several conditions [design, #9045].
pub fn repaired(g: &mut Game, item: FormId, repairer: FormId, kind: RepairKind) {
    use fnv_script::vm::XVal;
    // No inventory reference is made when nothing listens.
    if !g.handled("onrepair") {
        return;
    }
    let inv = g.temp_ref(FormId::PLAYER_REF, item);
    g.dispatch_event("OnRepair", vec![XVal::Ref(inv.0), XVal::Ref(repairer.0), XVal::Num(kind as i32 as f64)], None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kit_adds_its_scripts_points_by_skill() {
        assert!((kit_condition(0.4, 10.0) - 0.5).abs() < 1e-6);
        assert!((kit_condition(0.4, 50.0) - 0.6).abs() < 1e-6);
        assert!((kit_condition(0.4, 100.0) - 0.7).abs() < 1e-6);
        assert!((kit_condition(0.9, 100.0) - 0.9983).abs() < 1e-6);
        assert_eq!(kit_condition(0.999, 100.0), 0.999);
    }

    #[test]
    fn costs_fit_the_owners_screenshots() {
        let s = RepairSettings::default();
        // At vendor skill 100 everything goes to full.
        assert_eq!(vendor_quote(&s, 75, 0.345, 100.0), Quote::Repair { to: 1.0, cost: 98 });
        assert_eq!(vendor_quote(&s, 100, 0.35, 100.0), Quote::Repair { to: 1.0, cost: 130 });
        assert_eq!(vendor_quote(&s, 35, 0.55, 100.0), Quote::Repair { to: 1.0, cost: 32 });
        // A Minigun (5500) a tenth of a percent short: 11 caps.
        assert_eq!(vendor_quote(&s, 5500, 0.999, 100.0).cost(), Some(11));
        // Anything short of full costs at least a cap.
        assert_eq!(vendor_quote(&s, 1, 0.999, 100.0).cost(), Some(1));
    }

    #[test]
    fn a_vendor_goes_no_further_than_its_skill() {
        let s = RepairSettings::default();
        assert_eq!(vendor_quote(&s, 100, 0.3, 60.0), Quote::Repair { to: 0.6, cost: 60 });
        assert_eq!(vendor_quote(&s, 100, 0.6, 60.0), Quote::Beyond);
        assert_eq!(vendor_quote(&s, 100, 0.7, 60.0), Quote::Beyond);
        assert_eq!(vendor_limit(150.0), 1.0);
        assert_eq!(vendor_limit(-5.0), 0.0);
    }

    #[test]
    fn what_a_vendor_lists() {
        // Full condition: not listed (owner's rule).
        assert!(!vendor_lists(Gear::Weapon, Some(100), None, 1.0));
        assert!(vendor_lists(Gear::Weapon, Some(100), None, 0.99));
        // AddItem's 99.9 % shows as 100 %: full, not listed (#951).
        assert!(!vendor_lists(Gear::Weapon, Some(100), None, crate::functions::items::ADDED_CONDITION));
        // Items without health cannot be worn.
        assert!(!vendor_lists(Gear::Weapon, Some(0), None, 0.5));
        assert!(!vendor_lists(Gear::Weapon, None, None, 0.5));
        // Armour needs DT 1.
        assert!(!vendor_lists(Gear::Armor, Some(100), Some(0.0), 0.5));
        assert!(!vendor_lists(Gear::Armor, Some(100), None, 0.5));
        assert!(vendor_lists(Gear::Armor, Some(100), Some(1.0), 0.5));
    }

    #[test]
    fn gains_in_whole_percent() {
        assert_eq!(gain_percent(0.345, 1.0), 66);
        assert_eq!(gain_percent(0.999, 1.0), 0);
        assert_eq!(gain_percent(0.55, 1.0), 45);
    }

    #[test]
    fn merging_follows_the_wikis_formula() {
        let s = MergeSettings::default();
        // Repair 17: 0.5 + 1.5 x 0.17 = 0.755 on the 0-10 scale, and 5 % of the poorer.
        let gain = |t: f32, so: f32| ((merged_condition(&s, t, so, 17.0) - t) * 100.0 * 100.0).round() / 100.0;
        // The owner's screenshots: armour at about 53 % with a piece at 30 %: +9 %; two
        // rifles at about 40 %: +10 %.
        assert_eq!(gain(0.53, 0.30), 9.05);
        assert_eq!(gain(0.40, 0.40), 9.55);
        // The better item's condition is the base: a poor target gains the source's.
        assert!((merged_condition(&s, 0.2, 0.6, 100.0) - 0.81).abs() < 1e-5);
        // Capped at full, and at least 5 %.
        assert_eq!(merged_condition(&s, 0.9, 0.9, 100.0), 1.0);
        assert_eq!(merged_condition(&MergeSettings { repair_min: 0.0, repair_max: 0.0, scavenge_mult: 0.0 }, 0.0, 0.0, 0.0), 0.05);
        assert_eq!(MergeSettings::from_settings(|n| (n == "fRepairMax").then_some(3.0)).repair_max, 3.0);
    }

    #[test]
    fn what_repairs_what_and_the_hint() {
        let (a, b, c) = (FormId(1), FormId(2), FormId(3));
        assert!(repairs_with(a, a, &[]));
        assert!(repairs_with(a, b, &[a, b]));
        assert!(!repairs_with(a, c, &[a, b]));
    }

    #[test]
    fn jury_rigging_pairs_like_weapons_and_armour() {
        let (carbine, rifle, pistol, defender, laser, power, metal, helmet) = (FormId(1), FormId(2), FormId(3), FormId(4), FormId(5), FormId(6), FormId(7), FormId(8));
        let rifle_kind = JuryKind::Weapon { skill: 41, anim: 5 };
        let kind = |i: FormId| match i.0 {
            1 | 2 => Some(rifle_kind),
            3 => Some(JuryKind::Weapon { skill: 41, anim: 3 }),
            4 | 5 => Some(JuryKind::Weapon { skill: 34, anim: 4 }),
            6 | 7 => Some(JuryKind::Armor { class: 2, place: ArmorPlace::Body }),
            8 => Some(JuryKind::Armor { class: 2, place: ArmorPlace::Head }),
            _ => None,
        };
        // The perk's examples: a Trail Carbine with a Hunting Rifle, a Plasma Defender with a
        // Laser Pistol, Power Armor with Metal Armor.
        assert!(jury_rigs(carbine, rifle, kind));
        assert!(jury_rigs(defender, laser, kind));
        assert!(jury_rigs(power, metal, kind));
        // Not a pistol for a rifle, nor a helmet for a body armour, nor an unknown item.
        assert!(!jury_rigs(carbine, pistol, kind));
        assert!(!jury_rigs(power, helmet, kind));
        assert!(!jury_rigs(carbine, FormId(99), kind));
        assert!(!jury_rigs(carbine, carbine, kind), "the same item is the plain rule's");
        assert_eq!(ArmorPlace::of(1 << 2), ArmorPlace::Body);
        assert_eq!(ArmorPlace::of(1 << 1), ArmorPlace::Head);
        assert_eq!(ArmorPlace::of(1 << 20), ArmorPlace::Slots(1 << 20));
        assert_eq!(hint(Gear::Weapon, 0.74), "Repair");
        assert_eq!(hint(Gear::Weapon, 0.75), "Maintain");
        assert_eq!(hint(Gear::Armor, 0.35), "Repair");
        assert_eq!(hint(Gear::Armor, 0.65), "Maintain");
    }

    #[test]
    fn settings_from_the_plugins() {
        assert_eq!(RepairSettings::from_settings(|_| None), RepairSettings::default());
        assert_eq!(RepairSettings::from_settings(|n| (n == "fItemRepairCostMult").then_some(3.0)).cost_mult, 3.0);
    }
}
