//! xNVSE's mod local data, GetUserTime, inventory references and temporary clones
//! [documented: their pages; observed: the peer's nvse-data and nvse-inv probes in the
//! original game, 2026-10-26].

use crate::traits::*;
use fnv_game::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;
// Shared with the rules, so defined in `fnv_game::ext_state` (#9648).
pub use fnv_game::ext_state::nvse_data::{CLONE_BASE, CLONE_LOCAL};
pub(crate) use fnv_game::ext_state::nvse_data::next_revision;

/// Whether `id` is a temporary clone's identity (above [`CLONE_LOCAL`] or [`CLONE_BASE`]). Each game
/// numbers its own clones, so the host's `0x00FE0018` is not the form a guest's
/// `0x00FE0018` is, and a reference of one cannot be shared between games.
pub fn is_clone_alias(id: FormId) -> bool {
    (CLONE_LOCAL + 1..=0x00FF_FFFF).contains(&id.0) || (CLONE_BASE + 1..fnv_game::game::COMPILED_BASE).contains(&id.0)
}

fn text(args: &[XVal], k: usize) -> String {
    match args.get(k) {
        Some(XVal::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        _ => None,
    }
}

fn yes(b: bool) -> XVal {
    XVal::Num(f64::from(u8::from(b)))
}

/// What this module adds to `Game`.
pub trait NvseDataGame {
    fn clones_revision(&self) -> u64;
}

impl NvseDataGame for Game<'_> {
    /// Read-only view of active `TempCloneForm` alias -> parent mappings.
    /// A number that changes whenever the clone list does and is never the same in two
    /// games: a reader keyed on it walks `clones` only when it changed (#9315).
    fn clones_revision(&self) -> u64 {
        self.clones_revision
    }
}

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let v = match name {
        // Keys without regard to case; numbers, strings and forms [observed: nvse-data;
        // the values last for the session, hypothesis].
        "setmodlocaldata" => {
            let v = args.get(1).cloned().unwrap_or(XVal::Num(0.0));
            g.mod_data.insert(text(args, 0).to_lowercase(), (text(args, 0), v));
            XVal::Num(1.0)
        }
        "getmodlocaldata" => g.mod_data.get(&text(args, 0).to_lowercase()).map_or(XVal::Num(0.0), |(_, v)| v.clone()),
        "modlocaldataexists" => yes(g.mod_data.contains_key(&text(args, 0).to_lowercase())),
        "removemodlocaldata" => yes(g.mod_data.remove(&text(args, 0).to_lowercase()).is_some()),
        "getallmodlocaldata" => {
            let entries = g.mod_data.values().map(|(k, v)| (XKey::Str(k.clone()), v.clone())).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
        // [documented: GetUserTime; observed: a string map of the 8 keys] the computer's
        // local time.
        "getusertime" => {
            let now = jiff::Timestamp::now().to_zoned_datetime(fnv_game::local_time::system_zone());
            let pairs: [(&str, u32); 8] = [
                ("Year", now.year().max(0) as u32),
                ("Month", now.month() as u32),
                ("DayOfWeek", now.weekday().to_sunday_zero_offset() as u32),
                ("Day", now.day() as u32),
                ("Hour", now.hour() as u32),
                ("Minute", now.minute() as u32),
                ("Second", now.second() as u32),
                ("Millisecond", (now.millisecond() as u32).min(999)),
            ];
            let entries = pairs.iter().map(|(k, v)| (XKey::Str((*k).to_string()), XVal::Num(f64::from(*v)))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::StringMap, entries))
        }
        // [documented: IsInventoryRef; observed: 1 on foreach's reference, 0 on a world
        // reference].
        "isinventoryref" => yes(subject.is_some_and(|r| g.temp_item(r).is_some())),
        // [documented: GetInvRefsForItem] the container's inventory references of an item:
        // one per kind of item here [hypothesis: the original may give one per stack].
        "getinvrefsforitem" => {
            let item = form(args, 0).unwrap_or(FormId(0));
            let c = subject.unwrap_or(FormId(0));
            let has = g.world.inventory_mut(c).map(|inv| inv.iter().any(|(i, n)| i == item && n > 0)).unwrap_or(false);
            let refs = if has { vec![XVal::Ref(g.temp_ref(c, item).0)] } else { Vec::new() };
            let entries = refs.into_iter().enumerate().map(|(i, r)| (XKey::Num(i as f64), r)).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, entries))
        }
        // [documented: IsEquipped; observed: 1 after EquipItem, 0 after UnequipItem] on an
        // inventory reference: its item is worn by its container.
        "isequipped" => match subject.and_then(|r| g.temp_item(r)) {
            Some((c, item)) => yes(g.world.inventory_mut(c).is_ok_and(|inv| inv.is_equipped(item))),
            None => XVal::Num(0.0),
        },
        // [documented: TempCloneForm; IsClonedForm; observed: the clone keeps the
        // original's name, type and fields] a new form standing for the original, for the
        // session.
        "tempcloneform" => {
            // [documented: TempCloneForm; observed: `w6d5p3_27_tempcloneform_caller_clean`]
            // An explicit non-null form overrides the calling reference; an omitted or
            // explicit null (`0`) form falls back to the calling reference's base.
            let original = form(args, 0).or_else(|| subject.and_then(|r| fnv_game::functions::base_of(g, r)));
            let Some(f) = original else { return Some(Ok(XVal::Ref(0))) };
            let local = args.get(1).is_some_and(XVal::truthy);
            let id = match g.next_clone_identity(local) {
                Ok(id) => id,
                Err(error) => return Some(Err(error)),
            };
            g.snapshot_combat_style(f, id);
            g.snapshot_sound_traits(f, id);
            g.snapshot_explosion_traits(f, id);
            g.snapshot_sound_flags(f, id);
            g.snapshot_magic_traits(f, id);
            g.snapshot_magic_effects(f, id);
            g.snapshot_ammo_traits(f, id);
            g.snapshot_projectile_traits(f, id);
            g.snapshot_weapon_sounds(f, id);
            g.snapshot_object_effect(f, id);
            g.snapshot_weapon_crit_damage(f, id);
            g.snapshot_model_path(f, id);
            g.clones.insert(id, f);
            g.clones_revision = next_revision();
            // A clone of an item goes into containers (MCM's list of mods, `World`).
            g.world.add_clone_item(id, f);
            g.snapshot_armor_overrides(f, id);
            XVal::Ref(id.0)
        }
        // Both the cloned base form and a placed reference whose base is a temporary clone
        // report 1 [observed: `w6d5_28_tempcloneform_scene_bases_placeatme`, icR=1, icB=1].
        "isclonedform" => yes(form(args, 0).or(subject).is_some_and(|f| {
            g.clones.contains_key(&f)
                || fnv_game::functions::base_of(g, f).is_some_and(|b| g.clones.contains_key(&b))
        })),
        _ => return None,
    };
    Some(Ok(v))
}
