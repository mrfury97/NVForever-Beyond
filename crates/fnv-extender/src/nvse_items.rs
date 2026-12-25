//! xNVSE's ammo, item-condition and inventory-reference functions, and some reference
//! odds and ends (docs/handoff/xnvse-remaining.md, the "other" group) [documented: their
//! pages].

use crate::traits::*;
use fnv_game::game::{Game, RunCtx};
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        XVal::Num(x) if *x >= 1.0 && x.fract() == 0.0 => Some(FormId(*x as u32)),
        _ => None,
    }
}

fn int(args: &[XVal], k: usize, dflt: i64) -> i64 {
    match args.get(k) {
        Some(XVal::Num(x)) => *x as i64,
        _ => dflt,
    }
}

fn yes(b: bool) -> XVal {
    XVal::Num(f64::from(u8::from(b)))
}

/// The `Game` methods of this module that only this crate uses.
pub(crate) trait NvseItemsOwn {
    fn ammo_in_use(&mut self, actor: FormId) -> Option<FormId>;
    fn full_health(&self, item: FormId) -> f64;
    fn cells_within(&self, cell: FormId, depth: i64) -> Vec<FormId>;
    fn reset_variables(&mut self, r: FormId);
}

impl NvseItemsOwn for Game<'_> {
    /// The ammo an actor's weapon uses: the first of its ammo the actor carries, else the
    /// first (the engine's rule, fnv-combat `CombatForms::ammo_for`).
    fn ammo_in_use(&mut self, actor: FormId) -> Option<FormId> {
        let w = fnv_game::functions::items::equipped_weapon(self, actor)?;
        let choices = self.weapon_ammo(w);
        let carried = |g: &mut Game, a: FormId| g.world.inventory_mut(actor).is_ok_and(|inv| inv.count(a) > 0);
        let mut first = None;
        for a in choices {
            first = first.or(Some(a));
            if carried(self, a) {
                return Some(a);
            }
        }
        first
    }

    /// An item's full health (DATA health).
    fn full_health(&self, item: FormId) -> f64 {
        match crate::nvse::record_value(self, item, "DATA", "health") {
            Some(XVal::Num(x)) => x,
            _ => 0.0,
        }
    }

    /// The cells within `depth` grid squares of an exterior cell (the cell itself only
    /// indoors).
    fn cells_within(&self, cell: FormId, depth: i64) -> Vec<FormId> {
        self.scan_cells(cell, depth)
    }

    /// Every variable of a reference's (or a quest's) script to 0 (ResetAllVariables).
    fn reset_variables(&mut self, r: FormId) {
        if let Some((key, _)) = self.instance_of(r) {
            if let Some(i) = self.instances.get_mut(&key) {
                i.vars.clear();
            }
        }
    }
}

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, ctx: &RunCtx, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let base = |g: &Game, f: FormId| fnv_game::functions::base_of(g, f).unwrap_or(f);
    let v = match name {
        // Ammo [documented: GetWeaponCanUseAmmo; HasAmmoEquipped;
        // GetEquippedWeaponCanUseAmmo; IsEquippedAmmoInList; GetEquippedWeaponUsesAmmoList;
        // GetPlayerCurrentAmmo].
        // The weapon is the calling reference (an inventory reference works), the ammo the
        // argument [observed: nvse-fourth, 10mm 1, 5.56 0; two form arguments crash the
        // original, so the compiler keeps refusing them].
        "getweaponcanuseammo" => {
            let (Some(w), Some(ammo)) = (subject.map(|s| base(g, s)), form(args, 0)) else { return Some(Ok(XVal::Num(0.0))) };
            yes(g.weapon_ammo(w).contains(&ammo))
        }
        "hasammoequipped" => {
            let a = subject.unwrap_or(FormId(0));
            let want = form(args, 0);
            yes(want.is_some() && g.ammo_in_use(a) == want)
        }
        "getequippedweaponcanuseammo" => {
            let a = subject.unwrap_or(FormId(0));
            let w = fnv_game::functions::items::equipped_weapon(g, a);
            yes(w.zip(form(args, 0)).is_some_and(|(w, ammo)| g.weapon_ammo(w).contains(&ammo)))
        }
        "isequippedammoinlist" => {
            let a = subject.unwrap_or(FormId(0));
            let l = fnv_game::functions::list_members(g, form(args, 0).unwrap_or(FormId(0)));
            yes(g.ammo_in_use(a).is_some_and(|x| l.contains(&x)))
        }
        "getequippedweaponusesammolist" => {
            let a = subject.unwrap_or(FormId(0));
            let w = fnv_game::functions::items::equipped_weapon(g, a);
            let nam0 = w.and_then(|w| crate::nvse::record_value(g, w, "NAM0", ""));
            yes(matches!((nam0, form(args, 0)), (Some(XVal::Ref(r)), Some(l)) if r == l.0))
        }
        "getplayercurrentammo" => XVal::Ref(g.ammo_in_use(FormId::PLAYER_REF).map_or(0, |a| a.0)),
        // [documented: GetPlayerCurrentAmmoRounds; observed: 12, a full clip, after
        // equipping a 10mm pistol with 20 rounds carried] the engine's magazine count;
        // without one (headless) the clip as it would be loaded [hypothesis].
        "getplayercurrentammorounds" => {
            let n = match g.player_magazine {
                Some(m) => f64::from(m),
                None => {
                    let w = fnv_game::functions::items::equipped_weapon(g, FormId::PLAYER_REF);
                    let clip = match w.and_then(|w| crate::nvse::record_value(g, w, "DATA", "clip_size")) {
                        Some(XVal::Num(x)) => x,
                        _ => 0.0,
                    };
                    let carried = g.ammo_in_use(FormId::PLAYER_REF).map_or(0, |a| g.world.inventory_mut(FormId::PLAYER_REF).map(|inv| inv.count(a)).unwrap_or(0));
                    clip.min(f64::from(carried))
                }
            };
            XVal::Num(n)
        }
        // Condition [documented: GetEquippedCurrentHealth; GetCurrentHealth;
        // SetCurrentHealth; SetEquippedCurrentHealth]: health points, the item's full
        // health times its condition.
        "getequippedcurrenthealth" | "setequippedcurrenthealth" => {
            let set = name.starts_with("set");
            let a = subject.unwrap_or(FormId(0));
            let slot = int(args, usize::from(set), -1);
            // Out-of-bounds equipment slots return 100000.0 on GetEquippedCurrentHealth,
            // while valid empty slots return 0.0 [observed: 2026-11-25,
            // `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 +
            // xNVSE 6.4.9 + JIP LN 57.30, `w6d4_03_current_and_equipped_health_edges` and
            // `w6d4p2_03_equipped_health_full_and_oob` (`wave6d4_equipped_health_oob.json`):
            // `init(s5=79.9,s2=149.9,s0=0.0,neg=100000.0,oob=100000.0)`; hypothesis: exact
            // valid slot upper bound is 0..20 matching the 20 Fallout biped/equip slots,
            // and OOB slots short-circuit before subject validation].
            if !set && !(0..20).contains(&slot) {
                return Some(Ok(XVal::Num(100_000.0)));
            }
            let item = equipped_in_slot(g, a, slot);
            let Some(item) = item else { return Some(Ok(XVal::Num(0.0))) };
            let full = g.full_health(item);
            if set {
                let hp = match args.first() {
                    Some(XVal::Num(x)) => *x,
                    _ => 0.0,
                };
                let c = if full > 0.0 { (hp / full) as f32 } else { 1.0 };
                if let Ok(inv) = g.world.inventory_mut(a) {
                    inv.map_equipped(item, |mut e| {
                        e.condition = Some(c.clamp(0.0, 1.0));
                        e
                    });
                }
                XVal::Num(0.0)
            } else {
                let c = g.world.inventory_mut(a).ok().and_then(|inv| inv.condition_in_use(item)).unwrap_or(1.0);
                XVal::Num(full * f64::from(c))
            }
        }
        "getcurrenthealth" | "setcurrenthealth" => {
            let r = subject.unwrap_or(FormId(0));
            let Some((c, item)) = g.temp_item(r) else {
                return Some(Ok(world_ref_health(g, r, name == "setcurrenthealth", args)));
            };
            let full = g.full_health(item);
            let Ok(inv) = g.world.inventory_mut(c) else { return Some(Ok(XVal::Num(0.0))) };
            let group = inv.groups().find(|(i, _, _)| *i == item).map(|(_, e, _)| e);
            if name == "getcurrenthealth" {
                XVal::Num(full * f64::from(group.map_or(1.0, |e| e.condition_or_whole())))
            } else {
                let hp = match args.first() {
                    Some(XVal::Num(x)) => *x,
                    _ => 0.0,
                };
                let to = if full > 0.0 { (hp / full) as f32 } else { 1.0 };
                if let Some(e) = group {
                    inv.set_condition_one(item, e, to.clamp(0.0, 1.0));
                }
                XVal::Num(0.0)
            }
        }
        // Setters [documented: SetIsPlayable; SetQuestItem] `flag [item]`.
        // On a weapon IsPlayable keeps reading the record [observed: nvse-fourth,
        // SetIsPlayable 0 on the 10mm pistol leaves IsPlayable 1].
        "setisplayable" => {
            let it = form(args, 1).or(subject).map(|f| base(g, f)).unwrap_or(FormId(0));
            if g.data.sig(g.unclone(it)) != Some(*b"WEAP") {
                g.set_item_playable(it, args.first().is_some_and(XVal::truthy));
            }
            XVal::Num(0.0)
        }
        "setquestitem" => {
            let it = form(args, 1).or(subject).map(|f| base(g, f)).unwrap_or(FormId(0));
            g.world.set_quest_object(it, args.first().is_some_and(XVal::truthy));
            XVal::Num(0.0)
        }
        // Inventory references [documented: CopyIR; CopyIRAlt; RemoveMeIR; EquipMe;
        // UnequipMe; CreateTempRef]: one stands for a container's whole stack of an item.
        "copyir" | "copyiralt" => {
            let (Some((c, item)), Some(to)) = (subject.and_then(|r| g.temp_item(r)), form(args, 0)) else {
                return Some(Ok(if name == "copyir" { XVal::Num(0.0) } else { XVal::Ref(0) }));
            };
            // One item, not the stack [observed: nvse-fourth, Doc's stimpaks 2 to 3].
            let _ = c;
            let ok = g.world.add_item(to, item, 1).is_ok();
            if name == "copyir" { yes(ok) } else { XVal::Ref(if ok { g.temp_ref(to, item).0 } else { 0 }) }
        }
        "removemeir" => {
            let Some((c, item)) = subject.and_then(|r| g.temp_item(r)) else { return Some(Ok(XVal::Num(0.0))) };
            let n = g.world.inventory_mut(c).map(|inv| inv.count(item)).unwrap_or(0);
            // The whole stack; returns 1 on successful removal both when moving to a
            // target container and when deleting without a target [observed: 2026-11-25,
            // `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 +
            // xNVSE 6.4.9 + JIP LN 57.30, `w6d4p3_10b_uifloat_inherited_and_copyir`
            // (`wave6d4_remove_me_ir.json`): `ui(x=-999.0/-999.0,v=-999.0/-999.0)|copy(r=1,d=0->1,altV=1,d=2)|rm(r=1,d=2,p=8)|eq(0,0,del=1,g=1)`].
            let gone = g.world.remove_item(c, item, n).unwrap_or(0);
            match (form(args, 0), gone > 0) {
                (Some(to), true) => XVal::Num(f64::from(u8::from(g.world.add_item(to, item, gone).is_ok()))),
                (None, true) => XVal::Num(1.0),
                _ => XVal::Num(0.0),
            }
        }
        "equipme" | "unequipme" => {
            let Some((c, item)) = subject.and_then(|r| g.temp_item(r)) else { return Some(Ok(XVal::Num(0.0))) };
            // Both take no parameters, so they set no NoUnequip / NoEquip lock
            // [documented: GECK wiki EquipMe, UnequipMe; `schemas/script/functions.json`].
            // Passing EquipItem's flag here locked a mod's holstered weapon on for good (#6184).
            let f = if name == "equipme" { "EquipItem" } else { "UnequipItem" };
            if let Err(e) = fnv_game::functions::console::call_words(g, Some(c), f, &[format!("{:08X}", item.0)], "EquipMe") {
                return Some(Err(e));
            }
            XVal::Num(0.0)
        }
        // [documented: EquipItem2] EquipItem with its OnEquip block run.
        "equipitem2" => {
            let a = subject.unwrap_or(FormId(0));
            let Some(item) = form(args, 0) else { return Some(Ok(XVal::Num(0.0))) };
            let words: Vec<String> = std::iter::once(format!("{:08X}", base(g, item).0)).chain(args.iter().skip(1).map(|v| format!("{}", v.num().unwrap_or(0.0) as i64))).collect();
            if let Err(e) = fnv_game::functions::console::call_words(g, Some(a), "EquipItem", &words, "EquipItem2") {
                return Some(Err(e));
            }
            XVal::Num(0.0)
        }
        // [documented: CreateTempRef] an inventory reference in no container, for one
        // frame.
        "createtempref" => match form(args, 0) {
            Some(f) => XVal::Ref(g.temp_ref(FormId(0), base(g, f)).0),
            None => XVal::Ref(0),
        },
        // [documented: BuildRef; GetLocalRefIndex; observed:
        // `w6d11_08_form_resolution_gffm_buildref_sourcemod`, `br(c=1,p=1,dm=1,z=1,m=0,dyn=1)`]
        // resolves loaded plugin records, PlayerRef, and dynamic 0xFF world references.
        "buildref" => {
            let m = int(args, 0, -1);
            let id = ((m as u32) << 24) | (int(args, 1, 0) as u32 & 0x00FF_FFFF);
            let fid = FormId(id);
            let ok = m >= 0
                && (g.data.sig(fid).is_some()
                    || id == FormId::PLAYER_REF.0
                    || g.world.get(fid).is_ok()
                    || fnv_game::mcm_shim::synthetic_form_sig(g, fid).is_some());
            XVal::Ref(if ok { id } else { 0 })
        }
        "getlocalrefindex" => XVal::Num(f64::from(form(args, 0).or(subject).map_or(0, |f| f.0 & 0x00FF_FFFF))),
        // [documented: GetSelfAlt] the calling reference, or none.
        "getselfalt" => XVal::Ref(ctx.self_ref.map_or(0, |r| r.0)),
        // Age class from the NPC's race `ONAM` (older) / `YNAM` (younger) chain:
        // Adult = 1 (`ONAM` & `YNAM`), Old = 2 (`YNAM` only), loaded non-actor = -1
        // [observed: 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas
        // 1.4.0.525 + xNVSE 6.4.9 + JIP LN 57.30, `w6d4_06_headparts_lev_refs_age_grids_ingrid`
        // (`age(1,2)`) and `w6d4p3_06b_age_class_races` (`p=1,doc=2,sun=1,tru=0,dog=0,dr=-1`,
        // `wave6d4_age_class.json`): Player/SunnyRef Adult=1, DocMitchellREF Old=2,
        // DocMitchellDresserRef=-1; `0x00104E8A`/`0x00104E86` in `w6d4p3_06b` are non-persistent
        // unloaded `STAT` refs rather than Trudy/Cheyenne so `GetFormFromMod` resolved them to
        // null `00000000` and the null-ref calls returned `0`]. Child = 0 (`ONAM` only),
        // ageless `RACE` / `CREA` = -1 (unprobed), and optional `actor` arg remain [hypothesis].
        "getageclass" => {
            let target = form(args, 0).or(subject);
            let age = target.and_then(|r| {
                let b = base(g, r);
                if g.data.sig(g.unclone(b)) != Some(*b"NPC_") {
                    return None;
                }
                let race = g.unclone(g.actor_race(r)?);
                let has_older = g.other.unlisted2.race_sets.contains_key(&(race, false, false))
                    || g.data.race_older.contains_key(&race);
                let has_younger = g.other.unlisted2.race_sets.contains_key(&(race, false, true))
                    || g.data.race_younger.contains_key(&race);
                match (has_older, has_younger) {
                    (true, false) => Some(0.0),
                    (true, true) => Some(1.0),
                    (false, true) => Some(2.0),
                    (false, false) => None,
                }
            });
            XVal::Num(age.unwrap_or(-1.0))
        }
        // [documented: GetHeadParts; observed: Doc 2, [0] 0B5BEA, the record's last] the
        // NPC's PNAM head parts, from the last back.
        "getheadparts" => {
            let a = form(args, 0).or(subject).map(|f| base(g, f)).unwrap_or(FormId(0));
            // GenericAddForm's and the others' changes first (`crate::nvse_lists`).
            let items: Vec<XVal> = match g.other.generic.get(&(10, a)) {
                Some(l) => l.iter().map(|f| XVal::Ref(f.0)).collect(),
                None => g
                    .data
                    .record_fields
                    .get(&a)
                    .into_iter()
                    .flatten()
                    .filter(|(s, _)| s == b"PNAM")
                    .filter_map(|(_, v)| v.as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()))
                    .map(XVal::Ref)
                    .rev()
                    .collect(),
            };
            let entries = items.into_iter().enumerate().map(|(i, v)| (XKey::Num(i as f64), v)).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // [documented: GetGridsToLoad] uGridsToLoad: 5 [hypothesis: the game's default,
        // NVForever has no such setting].
        "getgridstoload" => XVal::Num(5.0),
        // [documented: GetInGrid; GetInGridInCell] the target within `depth` grid squares
        // of the centre cell (the player's) [hypothesis: depth defaults to the loaded
        // grid's half, 2].
        "getingrid" | "getingridincell" => {
            let k = usize::from(name == "getingridincell");
            let center = if k == 1 { form(args, 0) } else { g.cell_of(FormId::PLAYER_REF) };
            let target = form(args, k);
            let depth = int(args, k + 1, 2);
            yes(match (center, target.and_then(|t| g.cell_of(t))) {
                (Some(c), Some(t)) => c == t || g.cells_within(c, depth).contains(&t),
                _ => false,
            })
        }
        // Vertical pitch angle in degrees (`-atan2(dz, hypot(dx, dy))`, negative above,
        // positive below, independent of the calling reference's X angle) [observed:
        // 2026-11-25, `GSDocMitchellHouse` (`0x00103DF9`), Fallout: New Vegas 1.4.0.525 +
        // xNVSE 6.4.9 + JIP LN 57.30, `w6d4p3_02_heading_angle_x_placed_weap` (placed weapon ~100u above:
        // `-44.66` at caller X=0, +30, -30) and `w6d4p4_02b_heading_angle_x_exact_coords`
        // (`doc` dz=-0.7 -> +0.05 / rev -0.05, `dr` dz=+98.3 -> -6.59, `ch` dz=+38.0 -> -1.76,
        // `do` dz=-0.5 -> +0.23; `wave6d4_heading_angle_x.json`); design: zero-distance
        // self-target returns 0.0 rather than `-nan(ind)` and `+ 0.0` normalizes `-0.0`].
        "getheadinganglex" => {
            let (Some(r), Some(t)) = (subject, form(args, 0)) else { return Some(Ok(XVal::Num(0.0))) };
            let (Some(a), Some(b)) = (g.ref_pos_rot(r), g.ref_pos_rot(t)) else { return Some(Ok(XVal::Num(0.0))) };
            let dz = f64::from(b.0[2] - a.0[2]);
            let horiz = f64::from(b.0[0] - a.0[0]).hypot(f64::from(b.0[1] - a.0[1]));
            let deg = if horiz == 0.0 && dz == 0.0 { 0.0 } else { -dz.atan2(horiz).to_degrees() + 0.0 };
            XVal::Num(deg)
        }
        // [documented: GetLevCharacterRefs; GetLevCreatureRefs] the leveled list's entries
        // as an array of forms [hypothesis: forms only, without levels].
        "getlevcharacterrefs" | "getlevcreaturerefs" => {
            let l = form(args, 0).unwrap_or(FormId(0));
            let items: Vec<XVal> = g.lev_list(l).map(|d| d.entries.iter().map(|e| XVal::Ref(e.1 .0)).collect()).unwrap_or_default();
            let entries = items.into_iter().enumerate().map(|(i, v)| (XKey::Num(i as f64), v)).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // [documented: CompareScripts "true if the compiled scripts are identical";
        // observed: nvse-fourth, a script against itself gives 0 in xNVSE 6.4.9, and two
        // different ones 0] 0.
        "comparescripts" => XVal::Num(0.0),
        // [documented: ResetAllVariables] every variable of the reference's (or quest's)
        // script to 0.
        "resetallvariables" => {
            let r = subject.unwrap_or(FormId(0));
            g.reset_variables(r);
            XVal::Num(0.0)
        }
        _ => return None,
    };
    Some(Ok(v))
}

/// GetCurrentHealth / SetCurrentHealth on a reference in the world (not an inventory
/// reference): the reference's own condition, a fraction of its base's full health. A
/// placed weapon or armour starts at its XHLP (docs/spec-notes/simulation.md §3), 1 without
/// one; the reference's state keeps it (`RefState::extra`, saved with the reference, and
/// carried into the inventory entry when the item is picked up, `World::activate_as`)
/// [design: fnv-sim world.rs]. The setter changes only a weapon or armour reference,
/// the item kinds that carry a condition [hypothesis], and returns 0 like the inventory
/// reference's.
fn world_ref_health(g: &mut Game, r: FormId, set: bool, args: &[XVal]) -> XVal {
    let item = fnv_game::functions::base_of(g, r).unwrap_or(r);
    let full = g.full_health(item);
    if !set {
        let condition = match g.world.peek(r) {
            Some(s) => s.extra.condition,
            None => g.world.placed.get(r).and_then(|p| p.health),
        };
        return XVal::Num(full * f64::from(condition.unwrap_or(1.0)));
    }
    let hp = match args.first() {
        Some(XVal::Num(x)) => *x,
        _ => 0.0,
    };
    let carries_condition = matches!(g.data.sig(item).as_ref(), Some(b"WEAP" | b"ARMO"));
    if full > 0.0 && carries_condition {
        if let Ok(s) = g.world.get(r) {
            s.extra.condition = Some(((hp / full) as f32).clamp(0.0, 1.0));
        }
    }
    XVal::Num(0.0)
}

/// The item an actor wears in an equipment slot: 5 the weapon, else the worn item whose
/// BMDT biped flags include the slot (as GetEquippedObject).
fn equipped_in_slot(g: &mut Game, actor: FormId, slot: i64) -> Option<FormId> {
    if slot == 5 {
        return fnv_game::functions::items::equipped_weapon(g, actor);
    }
    let worn = g.world.inventory_mut(actor).map(|inv| inv.equipped()).unwrap_or_default();
    worn.into_iter().find(|&i| match crate::nvse::record_value(g, i, "BMDT", "biped_flags") {
        Some(XVal::Num(bits)) => (0..32).contains(&slot) && (bits as u64) & (1 << slot) != 0,
        _ => false,
    })
}

#[cfg(test)]
#[path = "w6d11_buildref_tests.rs"]
mod w6d11_buildref_tests;

#[cfg(test)]
#[path = "w6d_nvse_items_rest_parity_tests.rs"]
mod w6d_nvse_items_rest_parity_tests;
