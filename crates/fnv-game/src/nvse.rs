//! xNVSE's (and FOSE's) functions that read or change the game, called by name from the
//! script VM through `Host::ext_call` (the remaining-xNVSE phase,
//! docs/handoff/xnvse-remaining.md). The VM keeps the pure ones (strings, arrays, math);
//! these need the game's records, inventories and lists. Behaviour from the wiki export's
//! pages [documented: <page>], record fields from the Layer 1 schema; the rest is marked.

use crate::game::{Game, RunCtx};
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// Wrapper around the session `field_overrides` map that also indexes weapon-model keys
/// (`MODL/`, `WNAM/`, `MWD1/`–`MWD7/`, `WNM1/`–`WNM7/`) and caches [`Game::weapon_model_stamp`]
/// so per-frame renderer polls stay O(1) instead of scanning or hashing overrides every
/// frame [design].
pub(crate) struct FieldOverrides {
    map: std::collections::HashMap<(FormId, String), XVal>,
    weapon_model_keys: std::collections::HashSet<(FormId, String)>,
    weapon_model_stamp_dirty: std::sync::atomic::AtomicBool,
    weapon_model_stamp_cache: std::sync::atomic::AtomicU64,
}

impl Default for FieldOverrides {
    fn default() -> Self {
        Self {
            map: std::collections::HashMap::new(),
            weapon_model_keys: std::collections::HashSet::new(),
            weapon_model_stamp_dirty: std::sync::atomic::AtomicBool::new(false),
            weapon_model_stamp_cache: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

impl FieldOverrides {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[inline]
    fn is_weapon_model_key(key: &str) -> bool {
        matches!(
            key.as_bytes(),
            b"MODL/"
                | b"WNAM/"
                | [b'M', b'W', b'D', b'1'..=b'7', b'/']
                | [b'W', b'N', b'M', b'1'..=b'7', b'/']
        )
    }

    pub(crate) fn insert(&mut self, k: (FormId, String), v: XVal) -> Option<XVal> {
        let is_wm = Self::is_weapon_model_key(&k.1);
        if is_wm {
            self.weapon_model_keys.insert(k.clone());
        }
        let prev = self.map.insert(k, v);
        if is_wm {
            self.weapon_model_stamp_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        prev
    }

    pub(crate) fn remove(&mut self, k: &(FormId, String)) -> Option<XVal> {
        let prev = self.map.remove(k);
        if prev.is_some() && Self::is_weapon_model_key(&k.1) {
            self.weapon_model_keys.remove(k);
            self.weapon_model_stamp_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        prev
    }

    pub(crate) fn weapon_model_keys(&self) -> impl Iterator<Item = (&(FormId, String), &XVal)> {
        self.weapon_model_keys.iter().filter_map(|k| self.map.get_key_value(k))
    }

    #[inline]
    pub(crate) fn cached_weapon_model_stamp(&self) -> Option<u64> {
        if self.weapon_model_stamp_dirty.load(std::sync::atomic::Ordering::Relaxed) {
            None
        } else {
            Some(self.weapon_model_stamp_cache.load(std::sync::atomic::Ordering::Relaxed))
        }
    }

    #[inline]
    pub(crate) fn store_weapon_model_stamp(&self, stamp: u64) {
        self.weapon_model_stamp_cache.store(stamp, std::sync::atomic::Ordering::Relaxed);
        self.weapon_model_stamp_dirty.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

impl std::ops::Deref for FieldOverrides {
    type Target = std::collections::HashMap<(FormId, String), XVal>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::Index<&(FormId, String)> for FieldOverrides {
    type Output = XVal;
    #[inline]
    fn index(&self, key: &(FormId, String)) -> &Self::Output {
        &self.map[key]
    }
}

#[cfg(test)]
#[path = "weapon_model_stamp_tests.rs"]
mod weapon_model_stamp_tests;

thread_local! {
    /// The `(form, "SUB/path")` key [`field_override`] looks up, kept so a lookup builds
    /// it in place instead of allocating a `String` (it keeps its capacity).
    static FIELD_KEY: std::cell::RefCell<(FormId, String)> = std::cell::RefCell::new((FormId(0), String::with_capacity(32)));
}

/// What a setter put in `form`'s `sub`/`path` field this session (`g.field_overrides`,
/// key `"SUB/path"`), without allocating: the map is skipped when empty, and the key is
/// built in [`FIELD_KEY`]. The same answer as `g.field_overrides.get(&(form,
/// format!("{sub}/{path}")))`, which cost one `String` a lookup and up to two a [`field`]
/// [observed: 2026-12-12, the script profiler, 244-plugin load order: GetEquippedObject
/// (a lookup per worn item) 3.7–4.5 µs × 34–66 calls a frame, GetModelPath 3 µs × 49].
fn field_override(g: &Game, form: FormId, sub: &str, path: &str) -> Option<XVal> {
    if g.field_overrides.is_empty() {
        return None;
    }
    FIELD_KEY.with(|key| {
        let mut key = key.borrow_mut();
        key.0 = form;
        key.1.clear();
        key.1.push_str(sub);
        key.1.push('/');
        key.1.push_str(path);
        g.field_overrides.get(&*key).cloned()
    })
}

/// A record field of `form`: a number, a form or a string (`GameData::record_field`),
/// or what a setter put there this session.
fn field(g: &Game, form: FormId, sub: &str, path: &str) -> Option<XVal> {
    use serde_json::Value as Json;
    if let Some(v) = field_override(g, form, sub, path) {
        return Some(v);
    }
    // A clone reads its original's fields (TempCloneForm).
    // Cloned PROJ records snapshot all active overrides at clone creation time
    // [observed: w4g_02_tempcloneform_world_proj_csty], and `MODL/` is snapshotted at
    // clone creation (`Game::snapshot_model_path`) [observed:
    // w4g_02_tempcloneform_world_proj_csty, w4g_13_isidleplaying_and_idle_replace], so
    // untouched fields fall back directly to the authored record rather than inheriting
    // post-clone source edits.
    let orig = g.unclone(form);
    if orig != form && g.data.sig(orig) != Some(*b"PROJ") && sub != "MODL" {
        if let Some(v) = field_override(g, orig, sub, path) {
            return Some(v);
        }
    }
    Some(match g.data.record_field(orig, sub, path)? {
        Json::Number(n) => XVal::Num(record_float(n.as_f64()?)),
        Json::String(s) if s.starts_with("0x") => XVal::Ref(u32::from_str_radix(&s[2..], 16).ok()?),
        Json::String(s) => XVal::Str(s.clone()),
        _ => return None,
    })
}

/// A record's number as the game reads it: a float32 field by its shortest decimal (1.3,
/// not 1.29999995), so that `x * 1000` floors to 1300 [observed: gaps9, Floor of
/// GetWeaponAnimAttackMult × 1000 on the machete (1.3 in the record) reads 1300].
pub(crate) fn record_float(x: f64) -> f64 {
    let f = x as f32;
    if x.fract() != 0.0 && f64::from(f) == x {
        format!("{f}").parse().unwrap_or(x)
    } else {
        x
    }
}

/// A number a script hands a record setter, made fit for the field it goes to: `None`
/// for NaN or infinity (nothing is set), else clamped to `lo..=hi`, the field's range
/// [hypothesis: the game keeps its record fields in range; NVForever never stores a value
/// a field cannot hold]. Every record setter of the extender batches uses it.
pub(crate) fn field_number(v: f64, lo: f64, hi: f64) -> Option<f64> {
    v.is_finite().then(|| v.clamp(lo, hi))
}

/// The range of an f32 field.
pub(crate) const F32: (f64, f64) = (-(f32::MAX as f64), f32::MAX as f64);
/// The range of a u8 field.
pub(crate) const U8: (f64, f64) = (0.0, 255.0);
/// The range of a u32 field.
pub(crate) const U32: (f64, f64) = (0.0, u32::MAX as f64);

/// A weapon's models as scripts changed them this session ([`Game::weapon_model_changes`]);
/// `None` where a script left the record's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeaponModelChange {
    /// `MODL`, then `MWD1`…`MWD7`: the path set, relative to `meshes\` (`Some(None)`: an
    /// empty path).
    pub world: [Option<Option<String>>; 8],
    /// `WNAM`, then `WNM1`…`WNM7`: the first-person form set (`None`: cleared) and its
    /// `MODL`.
    pub first_person: [Option<(Option<FormId>, Option<String>)>; 8],
}

/// [`field`] for the sibling files.
pub(crate) fn record_value(g: &Game, form: FormId, sub: &str, path: &str) -> Option<XVal> {
    field(g, form, sub, path)
}

fn num_of(v: Option<XVal>) -> XVal {
    match v {
        Some(XVal::Num(x)) => XVal::Num(x),
        _ => XVal::Num(0.0),
    }
}

fn form_of(v: Option<XVal>) -> XVal {
    match v {
        Some(XVal::Ref(r)) => XVal::Ref(r),
        _ => XVal::Ref(0),
    }
}

pub(crate) fn as_form(v: Option<&XVal>) -> Option<FormId> {
    match v? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        XVal::Num(x) if *x >= 1.0 && x.fract() == 0.0 => Some(FormId(*x as u32)),
        _ => None,
    }
}

fn int_of(v: Option<&XVal>, dflt: i64) -> i64 {
    match v {
        Some(XVal::Num(x)) => *x as i64,
        _ => dflt,
    }
}

/// The WEAP fields of the GetWeapon… getters [documented: each page names the trait;
/// the field is the schema's of that name, schemas/fnv].
fn weapon_field(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "getweaponcliprounds" => ("DATA", "clip_size"),
        "getattackdamage" => ("DATA", "base_damage"),
        "getweaponammo" => ("NAM0", ""),
        "getweaponammouse" => ("DNAM", "ammo_use"),
        "getweaponactionpoints" => ("DNAM", "override_action_points"),
        "getweaponaimarc" => ("DNAM", "aim_arc"),
        "getweaponanimattackmult" => ("DNAM", "animation_attack_multiplier"),
        "getweaponanimjamtime" => ("DNAM", "jam_time"),
        "getweaponanimmult" => ("DNAM", "animation_multiplier"),
        "getweaponanimreloadtime" => ("DNAM", "reload_time"),
        "getweaponanimshotspersec" => ("DNAM", "attack_shots_per_sec"),
        "getweaponattackanimation" => ("DNAM", "attack_animation"),
        "getweaponbasevatschance" => ("DNAM", "base_vats_to_hit_chance"),
        "getweaponcritchance" => ("CRDT", "crit_percent_mult"),
        "getweaponcritdamage" => ("CRDT", "critical_damage"),
        "getweaponcriteffect" => ("CRDT", "effect"),
        "getweaponfiredelaymin" => ("DNAM", "semi_automatic_fire_delay_min"),
        "getweaponfiredelaymax" => ("DNAM", "semi_automatic_fire_delay_max"),
        "getweaponfirerate" => ("DNAM", "fire_rate"),
        "getweaponflags1" => ("DNAM", "flags1"),
        "getweaponflags2" => ("DNAM", "flags2"),
        "getweaponhandgrip" => ("DNAM", "grip_animation"),
        "getweaponlimbdamagemult" => ("DNAM", "limb_dmg_mult"),
        "getweaponmaxrange" => ("DNAM", "max_range"),
        "getweaponminrange" => ("DNAM", "min_range"),
        "getweaponminspread" => ("DNAM", "min_spread"),
        "getweaponnumprojectiles" => ("DNAM", "projectile_count"),
        "getweaponprojectile" => ("DNAM", "projectile"),
        "getweaponreach" => ("DNAM", "reach"),
        "getweaponregenrate" => ("DNAM", "regen_rate"),
        "getweaponreloadanim" => ("DNAM", "reload_animation"),
        "getweaponrequiredskill" => ("DNAM", "skill_req"),
        "getweaponrequiredstrength" => ("DNAM", "strength_req"),
        "getweaponresisttype" => ("DNAM", "resist_type"),
        "getweaponrumbleduration" => ("DNAM", "rumble_duration"),
        "getweaponrumbleleftmotor" => ("DNAM", "rumble_left_motor_strength"),
        "getweaponrumblerightmotor" => ("DNAM", "rumble_right_motor_strength"),
        "getweaponrumblewavelength" => ("DNAM", "rumble_wavelength"),
        // FOSE / NVSE aliases `GetSightFOV` / `SetSightFOV` for `WEAP` `DNAM/sight_fov`
        // [documented: GECK Wiki GetWeaponSightFOV / SetWeaponSightFOV (aliases GetSightFOV / SetSightFOV); schemas/script/functions.json].
        "getsightfov" | "getweaponsightfov" => ("DNAM", "sight_fov"),
        "getweaponsightusage" => ("DNAM", "sight_usage"),
        "getweaponskill" => ("DNAM", "skill"),
        "getweaponspread" => ("DNAM", "spread"),
        "getweapontype" => ("DNAM", "animation_type"),
        _ => return None,
    })
}

impl Game<'_> {
    /// The session's male (MODL) and female (MOD3) worn-model paths. World models
    /// (MOD2 and MOD4) are separate fields. An empty string clears that sex's override
    /// for appearance, while script getters continue to read back the written value.
    pub fn biped_model_path_overrides(&self, armor: FormId) -> [Option<&str>; 2] {
        let original = self.unclone(armor);
        ["MODL/", "MOD3/"].map(|sub| {
            let key = (armor, sub.to_owned());
            let value = self.field_overrides.get(&key).or_else(|| {
                if original != armor && sub == "MOD3/" {
                    self.field_overrides.get(&(original, key.1))
                } else {
                    None
                }
            });
            match value {
                Some(XVal::Str(path)) if !path.trim().is_empty() => Some(path.as_str()),
                _ => None,
            }
        })
    }

    /// Session critical damage used by both scripts and engine hit calculations.
    /// See ext-last-core.md, critical weapon damage. Authored data stays in the
    /// combat loader; this view supplies only script changes to that data.
    pub fn weapon_critical_damage_override(&self, weapon: FormId) -> Option<u32> {
        let key = "CRDT/critical_damage";
        let value = self.field_overrides.get(&(weapon, key.into()))
            .or_else(|| self.field_overrides.get(&(self.unclone(weapon), key.into())))?;
        match value {
            XVal::Num(value) => Some(*value as u32),
            _ => None,
        }
    }

    /// Session `DNAM/on_hit` override for a `WEAP` (clone-first, original fallback),
    /// from `SetWeaponOnHitSetting` (0 Normal, 1 Dismember Only, 2 Explode Only,
    /// 3 No Dismember/Explode) [documented: JIP LN SetWeaponOnHitSetting].
    /// Returns `None` for non-weapons, absent edits, or out-of-range values.
    pub fn weapon_on_hit_override(&self, weapon: FormId) -> Option<u8> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        let key = "DNAM/on_hit";
        let value = self.field_overrides.get(&(weapon, key.into()))
            .or_else(|| self.field_overrides.get(&(original, key.into())))?;
        match value {
            XVal::Num(n) if n.is_finite() => {
                let code = n.trunc() as i64;
                (0..=3).contains(&code).then_some(code as u8)
            }
            _ => None,
        }
    }

    /// Snapshot `source`'s effective `WEAP CRDT critical_damage` onto its `TempCloneForm`
    /// `clone` at clone creation time so later edits to `source` do not leak into `clone`,
    /// and edits to `clone` do not affect `source` [hypothesis; design: `ext-last-core.md`
    /// §7 — initial inheritance on `TempCloneForm` is observed in
    /// `core_16_set_weapon_crit_damage_edge`, while post-clone isolation remains a
    /// hypothesis].
    pub(crate) fn snapshot_weapon_crit_damage(&mut self, source: FormId, clone: FormId) {
        if self.data.sig(self.unclone(source)) != Some(*b"WEAP") {
            return;
        }
        let value = field(self, source, "CRDT", "critical_damage").unwrap_or(XVal::Num(0.0));
        self.field_overrides.insert((clone, "CRDT/critical_damage".into()), value);
    }

    /// Session `DNAM/flags1` override for a `WEAP` (clone-first, original fallback),
    /// from `SetWeaponFlag`, `SetWeaponFlags1`, `SetWeaponIsAutomatic`, or
    /// `LNSetIsPlayable`. Returns `None` for non-weapons, absent edits, or non-finite
    /// values [design].
    pub fn weapon_flags1_override(&self, weapon: FormId) -> Option<u8> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        let key = "DNAM/flags1";
        let value = self.field_overrides.get(&(weapon, key.into()))
            .or_else(|| self.field_overrides.get(&(original, key.into())))?;
        match value {
            XVal::Num(n) if n.is_finite() => Some((n.trunc() as i64 as u64 & 0xFF) as u8),
            _ => None,
        }
    }

    /// Session `DNAM/flags2` override for a `WEAP` (clone-first, original fallback),
    /// from `SetWeaponFlag` (bits 8-31), `SetWeaponFlags2`, or `SetWeaponLongBursts`.
    /// Returns `None` for non-weapons, absent edits, or non-finite values [design, #5680].
    pub fn weapon_flags2_override(&self, weapon: FormId) -> Option<u32> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        let key = "DNAM/flags2";
        let value = self.field_overrides.get(&(weapon, key.into()))
            .or_else(|| self.field_overrides.get(&(original, key.into())))?;
        match value {
            XVal::Num(n) if n.is_finite() => Some((n.trunc() as i64 as u64 & 0xFFFF_FFFF) as u32),
            _ => None,
        }
    }

    /// Session `DNAM/sight_fov` override for a `WEAP` (clone-first, original fallback),
    /// from `SetSightFOV` / `SetWeaponSightFOV` [documented: GECK Wiki GetWeaponSightFOV /
    /// SetWeaponSightFOV (aliases GetSightFOV / SetSightFOV); schemas/script/functions.json;
    /// design: #6867]. Returns `None` for non-weapons, absent edits, or non-finite values,
    /// leaving unmodded weapons unchanged.
    pub fn weapon_sight_fov_override(&self, weapon: FormId) -> Option<f32> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        let key = "DNAM/sight_fov";
        let value = self.field_overrides.get(&(weapon, key.into()))
            .or_else(|| self.field_overrides.get(&(original, key.into())))?;
        match value {
            XVal::Num(n) if n.is_finite() => Some(*n as f32),
            _ => None,
        }
    }

    /// Session `MOD3` scope-model path override for a `WEAP` (clone-first, original
    /// fallback), from `SetScopeModelPath` or `RemoveScopeModelPath` (which stores an
    /// empty string). Returns `None` for non-weapons or absent edits [design, #5680].
    pub fn weapon_scope_model_override(&self, weapon: FormId) -> Option<&str> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        for key in ["MOD3/", "MOD3/model"] {
            if let Some(XVal::Str(s)) = self
                .field_overrides
                .get(&(weapon, key.into()))
                .or_else(|| self.field_overrides.get(&(original, key.into())))
            {
                return Some(s.as_str());
            }
        }
        None
    }

    /// Effective `DNAM/flags1` bitmask for a `WEAP` (session override first, else
    /// authored record; `0` when the weapon has no `DNAM`), or `None` for non-weapons.
    pub fn weapon_flags1(&self, weapon: FormId) -> Option<u8> {
        let original = self.unclone(weapon);
        if self.data.sig(original) != Some(*b"WEAP") {
            return None;
        }
        match field(self, weapon, "DNAM", "flags1") {
            Some(XVal::Num(n)) if n.is_finite() => Some((n.trunc() as i64 as u64 & 0xFF) as u8),
            _ => Some(0),
        }
    }

    /// Effective weapon `Is Automatic` state (`DNAM/flags1` bit 1), honoring live
    /// session overrides before `FormStore`.
    pub fn weapon_is_automatic(&self, weapon: FormId) -> bool {
        if let Some(flags1) = self.weapon_flags1_override(weapon) {
            return flags1 & (1 << 1) != 0;
        }
        self.world.forms.item(self.unclone(weapon)).as_deref().and_then(|i| i.weapon_traits.as_ref()).is_some_and(|t| t.automatic)
    }

    /// Effective weapon `Can't Drop` state (`DNAM/flags1` bit 3), honoring live session
    /// overrides before `FormStore`.
    pub fn weapon_cant_drop(&self, weapon: FormId) -> bool {
        if let Some(flags1) = self.weapon_flags1_override(weapon) {
            return flags1 & (1 << 3) != 0;
        }
        self.world.forms.item(self.unclone(weapon)).is_some_and(|i| i.cant_drop)
    }

    /// Whether an item form is playable (`IsPlayable` / `LNIsPlayable`): for `WEAP`,
    /// live `DNAM/flags1` bit 7 (`Non-Playable`) overrides take precedence; for other
    /// items, `playable_overrides` then `World`'s live item overrides / `FormStore`
    /// [design].
    pub fn is_item_playable(&self, item: FormId) -> bool {
        if let Some(flags1) = self.weapon_flags1_override(item) {
            return flags1 & (1 << 7) == 0;
        }
        if let Some(&playable) = self.playable_overrides.get(&item) {
            return playable;
        }
        self.world.resolve_item(item).is_some() && !self.world.effective_non_playable(item)
    }

    /// Whether an item form is marked non-playable (for inventory/equipment filters
    /// such as `GetEquippedItems` and `GetAllItemRefs`), honoring live `DNAM/flags1`
    /// bit 7, `playable_overrides`, and `World`'s live item overrides while keeping
    /// non-item forms `false`.
    pub fn is_item_non_playable(&self, item: FormId) -> bool {
        if let Some(flags1) = self.weapon_flags1_override(item) {
            return flags1 & (1 << 7) != 0;
        }
        if let Some(&playable) = self.playable_overrides.get(&item) {
            return !playable;
        }
        self.world.effective_non_playable(item)
    }

    /// The weapons whose models scripts changed this session (SetWeaponModel, SetModelPath,
    /// SetWeapon1stPersonModel), for the renderer's record view to draw
    /// (docs/spec-notes/weapon-mods.md §8). Like the critical damage above, the authored
    /// models stay with the renderer's loader; this gives only the changes.
    pub fn weapon_model_changes(&self) -> std::collections::BTreeMap<FormId, WeaponModelChange> {
        let mut out: std::collections::BTreeMap<FormId, WeaponModelChange> = Default::default();
        for (w, first, slot, v) in self.weapon_model_entries() {
            let c = out.entry(w).or_default();
            if first {
                let f = match v { XVal::Ref(r) if *r != 0 => Some(FormId(*r)), _ => None };
                // The form's MODL as the schema gives it (GetScopeModelPath's two places).
                let model = f.and_then(|f| field(self, f, "MODL", "").or_else(|| field(self, f, "MODL", "model")));
                c.first_person[slot] = Some((f, match model { Some(XVal::Str(p)) if !p.is_empty() => Some(p), _ => None }));
            } else if let XVal::Str(p) = v {
                c.world[slot] = Some(Some(p.clone()).filter(|p| !p.is_empty()));
            }
        }
        out
    }

    /// A number that changes whenever [`Game::weapon_model_changes`] would give something
    /// else, read without building it: the renderer asks every frame.
    pub fn weapon_model_stamp(&self) -> u64 {
        if let Some(cached) = self.field_overrides.cached_weapon_model_stamp() {
            return cached;
        }
        use std::hash::{Hash, Hasher};
        let mut n = 0u64;
        let mut sum = 0u64;
        for (w, first, slot, v) in self.weapon_model_entries() {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (w.0, first, slot).hash(&mut h);
            match v {
                XVal::Str(s) => s.hash(&mut h),
                XVal::Ref(r) => r.hash(&mut h),
                _ => {}
            }
            // The map has no order: a sum of the entries' hashes does not depend on one.
            sum = sum.wrapping_add(h.finish());
            n += 1;
        }
        let stamp = sum ^ n.rotate_left(32);
        self.field_overrides.store_weapon_model_stamp(stamp);
        stamp
    }

    /// The model fields of WEAP records scripts set: (weapon, first person, slot 0–7, value);
    /// slot 0 is MODL or WNAM, 1–7 are MWD1–MWD7 or WNM1–WNM7.
    fn weapon_model_entries(&self) -> impl Iterator<Item = (FormId, bool, usize, &XVal)> {
        self.field_overrides.weapon_model_keys().filter_map(|((w, key), v)| {
            let (first, slot) = match key.as_bytes() {
                b"MODL/" => (false, 0),
                b"WNAM/" => (true, 0),
                [b'M', b'W', b'D', k @ b'1'..=b'7', b'/'] => (false, usize::from(*k - b'0')),
                [b'W', b'N', b'M', k @ b'1'..=b'7', b'/'] => (true, usize::from(*k - b'0')),
                _ => return None,
            };
            (self.data.sig(*w) == Some(*b"WEAP")).then_some((*w, first, slot, v))
        })
    }

    /// The members of a form list, with the session's ListAddForm/ListRemove… edits.
    pub(crate) fn edited_list(&mut self, list: FormId) -> &mut Vec<FormId> {
        if !self.list_edits.contains_key(&list) {
            let now = crate::functions::list_members(self, list);
            self.list_edits.insert(list, now);
        }
        self.list_edits.get_mut(&list).expect("inserted above")
    }
}

/// Whether a call of the numbered extender `opcode` reaches a handler, as the game runs
/// one: by the names the opcode table gives it (`command_opcodes.json`, the function
/// table's own name), as `Game::extender_condition` and source-compiled units' calls do.
/// Use the same discovery as the registry so `fnvtool script coverage` and `script stubs`
/// also recognize setters that require a value (#1408).
pub fn reaches_handler(g: &mut Game, table: &fnv_script::FunctionTable, opcode: u16) -> bool {
    let mut names = crate::nvse_debug::opcode_names(u32::from(opcode));
    names.extend(table.get(opcode).map(|f| f.name.clone()));
    names.iter().any(|n| probe_handler(g, n).owner().is_some())
}

/// The extender's flow statements are the script compiler's own lines
/// (fnv_script::compile::parse `extender`), not calls a query can make.
fn is_flow_statement(lower: &str) -> bool {
    matches!(lower, "let" | "eval" | "while" | "foreach" | "loop" | "break" | "continue" | "label" | "goto")
}

/// Try the expression through the VM and `Game::ext_call`. A query can succeed
/// while skipping an unbuilt function, so check its events too.
fn script_runs(g: &mut Game, expression: &str) -> bool {
    let from = g.events.len();
    let r = g.run_query(&format!("Begin Function {{}}\nSetFunctionValue ({expression})\nEnd"), RunCtx { self_ref: Some(FormId::PLAYER_REF), ..RunCtx::default() });
    let not_built = g.events[from..].iter().any(|e| matches!(&e.kind, crate::trace::EventKind::Skipped { what, .. } if what.starts_with("not built yet")));
    g.events.truncate(from);
    r.is_ok() && !not_built
}

/// The owner [`extender_registry`] names for a function [`call`]'s own arms answer (below
/// the dispatchers: the `Get…`/`Set…` field functions, [`OWN_NAMES`]).
pub const OWNER_CALL: &str = "call";
/// The owner [`extender_registry`] names for a function the script VM, `Game::ext_call`'s
/// handlers before [`call`] or the script compiler (flow statements) answer.
pub const OWNER_SCRIPT: &str = "script";

/// What answers an extender function by name on the player in an empty game.
/// The [`extender_registry`] test compares this with the checked-in list (#7895).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandlerProbe {
    /// Every dispatcher of [`NVSE_DISPATCHERS`] that answers (or panics: it took the
    /// name), in dispatch order; the first one wins in [`call`].
    pub dispatchers: Vec<&'static str>,
    /// [`call`]'s own arms answer (no dispatcher does).
    pub call: bool,
    /// Neither does; the script VM or compiler does ([`OWNER_SCRIPT`]).
    pub script: bool,
}

impl HandlerProbe {
    /// The owner the registry names: the first dispatcher, else [`OWNER_CALL`], else
    /// [`OWNER_SCRIPT`]; `None` when nothing answers.
    pub fn owner(&self) -> Option<&'static str> {
        self.dispatchers.first().copied().or(self.call.then_some(OWNER_CALL)).or(self.script.then_some(OWNER_SCRIPT))
    }
}

/// Probe `name` (any case) without arguments, retrying unresolved setters with
/// arguments. Use a disposable game because the handlers can change its state.
pub fn probe_handler(g: &mut Game, name: &str) -> HandlerProbe {
    let lower = name.to_ascii_lowercase();
    if is_flow_statement(&lower) {
        return HandlerProbe { script: true, ..HandlerProbe::default() };
    }
    let probe = probe_invocation(g, &lower, &[], &lower);
    if probe.owner().is_none() && lower.starts_with("set") {
        // Field setters need a value. Two positive integers cover both value [form]
        // and SetBaseItemValue's form value (as_form accepts integer form IDs).
        // Repeat the entire lookup for forwarding dispatchers and compiler aliases.
        return probe_invocation(g, &lower, &[XVal::Num(1.0), XVal::Num(2.0)], &format!("{lower} 1 2"));
    }
    probe
}

fn probe_invocation(g: &mut Game, name: &str, args: &[XVal], expression: &str) -> HandlerProbe {
    let dispatchers = answering_dispatchers(g, name, args);
    if !dispatchers.is_empty() {
        return HandlerProbe { dispatchers, ..HandlerProbe::default() };
    }
    let on = Some(FormId::PLAYER_REF);
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(g, &RunCtx::default(), name, on, args).is_some())).unwrap_or(true) {
        return HandlerProbe { call: true, ..HandlerProbe::default() };
    }
    // The compiler can read an unknown word as literal text. Require a command
    // binding before counting a successful query. The table already excludes
    // compiler.not_commands, some of which still have direct handlers above.
    let table = &g.data.table;
    let bound = table.unnumbered.contains_key(name) || table.by_name(name).is_some();
    let script = bound && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| script_runs(g, expression))).unwrap_or(true);
    HandlerProbe { script, ..HandlerProbe::default() }
}

/// Every dispatcher of [`NVSE_DISPATCHERS`] that answers `name` (lower case) called with
/// `args` on the player in `g` (or panics: it took the name), in dispatch order. The
/// registry's jump to a name's dispatcher is the ordered walk's answer only while no
/// earlier one answers it, whatever the arguments (the `extender_registry` test).
pub fn answering_dispatchers(g: &mut Game, name: &str, args: &[XVal]) -> Vec<&'static str> {
    let on = Some(FormId::PLAYER_REF);
    NVSE_DISPATCHERS
        .iter()
        .filter(|(_, dispatch)| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(g, &RunCtx::default(), name, on, on, args).is_some())).unwrap_or(true)
        })
        .map(|(label, _)| *label)
        .collect()
}

/// The names of [`NVSE_DISPATCHERS`], in dispatch order.
pub fn dispatcher_names() -> impl Iterator<Item = &'static str> {
    NVSE_DISPATCHERS.iter().map(|(label, _)| *label)
}

/// The registry of the implemented extender functions (#7895), checked in as
/// `crates/fnv-game/data/extender_registry.tsv`: every extender name and alias of the
/// function catalogue that reaches a handler, lower case, with its owner (a dispatcher of
/// [`NVSE_DISPATCHERS`] by name, [`OWNER_CALL`] or [`OWNER_SCRIPT`]). [`call`] reads it to
/// go straight to a function's dispatcher. The test `extender_registry` probes every
/// catalogue name ([`probe_handler`]) and fails when a listed name no longer reaches its
/// owner, an unlisted one does, or two dispatchers answer one name: removing an
/// implementation needs the list edited in the same change, in view of review.
pub const EXTENDER_REGISTRY_TSV: &str = include_str!("../data/extender_registry.tsv");

/// [`EXTENDER_REGISTRY_TSV`]'s rows: (name, owner), in the file's (name) order. Lines
/// starting with `#` and blank lines are comments.
pub fn extender_registry() -> &'static [(&'static str, &'static str)] {
    static ROWS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> = std::sync::OnceLock::new();
    ROWS.get_or_init(|| {
        EXTENDER_REGISTRY_TSV
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect()
    })
}

/// The dispatcher [`extender_registry`] names for `name` (lower case), as an index into
/// [`NVSE_DISPATCHERS`].
fn registered_dispatcher(name: &str) -> Option<usize> {
    static IX: std::sync::OnceLock<std::collections::HashMap<&'static str, usize>> = std::sync::OnceLock::new();
    IX.get_or_init(|| {
        let slot: std::collections::HashMap<&str, usize> = dispatcher_names().enumerate().map(|(i, n)| (n, i)).collect();
        extender_registry().iter().filter_map(|(name, owner)| Some((*name, *slot.get(owner)?))).collect()
    })
    .get(name)
    .copied()
}

/// An xNVSE function by catalogue name (lower case); `None` when it is not built here.
/// `on` is the reference it was called on, else the calling reference.
type NvseDispatchFn = fn(&mut Game, &RunCtx, &str, Option<FormId>, Option<FormId>, &[XVal]) -> Option<Result<XVal, String>>;

/// Ordered module dispatchers for [`call`], preserving exact precedence while allowing
/// [`extender_registry`] and [`NVSE_DISPATCH_CACHE`] to jump directly to the owning slot
/// in O(1) [design].
///
/// Each is named by its module (or what it takes, for the inline ones): the owner
/// [`extender_registry`] names for each extender function (#7895).
const NVSE_DISPATCHERS: &[(&str, NvseDispatchFn)] = &[
    ("texture_filter", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::texture_filter::call(g, name, args) }),
    ("nvse_faction_modifiers", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_faction_modifiers::call(g, name, args) }),
    ("nvse_actor_queries", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_actor_queries::call(g, name, on.or(ctx.self_ref), args) }),
    ("casino", |g, _, name, _, _, args| (name == "setcasinowinningslevel").then(|| crate::casino::set_winnings_level(g, args))),
    ("delayed", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::delayed::call(g, ctx, name, on, args) }),
    ("script_input", |g, _, name, _, _, args| {
        let v = crate::script_input::call(&mut g.input, name, args)?;
        // EnableKey frees the key whatever holds it, so DisableKeyEx's mask groups on it
        // go too; else a later EnableKeyEx would find a stale group and keep the key
        // disabled [hypothesis: ITR's groups sit on top of DisableKey's one switch].
        if name == "enablekey" {
            if let Some(k) = args.first().and_then(|a| a.num().ok()).and_then(|c| u16::try_from(c as i64).ok()) {
                g.other.itr.key_masks.remove(&k);
            }
        }
        Some(Ok(v))
    }),
    ("hardcore_tracking", |g, _, name, _, _, _| {
        // ext-last-core.md: irreversible achievement eligibility, independent of the
        // Hardcore needs switch. The existing saved field feeds IsAlwaysHardcore.
        if name == "disablehardcoretracking" {
            g.player.hardcore_was_off = true;
            Some(Ok(XVal::Num(0.0)))
        } else {
            None
        }
    }),
    ("ui_projection", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::ui_projection::call(g, name, subject, args) }),
    ("nvse_lutana", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_lutana::call(g, ctx, name, subject, args) }),
    ("nvse_ttw", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_ttw::call(g, ctx, name, subject, args) }),
    ("nvse_unlisted", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_unlisted::call(g, ctx, name, subject, args) }),
    ("nvse_unlisted2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_unlisted2::call(g, ctx, name, subject, args) }),
    ("nvse_json", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_json::call(g, name, args) }),
    ("nvse_refs", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_refs::call(g, name, subject, args) }),
    ("nvse_misc", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_misc::call(g, name, subject, args) }),
    ("nvse_data", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_data::call(g, name, subject, args) }),
    ("nvse_notes", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_notes::call(g, name, subject, args) }),
    ("nvse_nx", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_nx::call(g, name, subject, args) }),
    ("nvse_actor", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_actor::call(g, name, subject, args) }),
    ("nvse_items", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_items::call(g, ctx, name, subject, args) }),
    ("nvse_amata", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_amata::call(g, name, subject, args) }),
    ("nvse_jip", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip::call(g, name, subject, args) }),
    ("nvse_other", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_other::call(g, ctx, name, subject, args) }),
    ("nvse_jg1", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg1::call(g, ctx, name, subject, args) }),
    ("nvse_jg2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg2::call(g, ctx, name, subject, args) }),
    ("nvse_jg3", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg3::call(g, ctx, name, subject, args) }),
    ("nvse_jg4", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg4::call(g, ctx, name, subject, args) }),
    ("nvse_jg5", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg5::call(g, ctx, name, subject, args) }),
    ("nvse_jg6", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg6::call(g, ctx, name, subject, args) }),
    ("drivables", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::drivables::call(g, name, subject, args) }),
    ("nvse_jg7", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg7::call(g, ctx, name, subject, args) }),
    ("nvse_jg8", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg8::call(g, name, subject, args) }),
    ("nvse_jg9", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg9::call(g, name, subject, args) }),
    ("nvse_jg10", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg10::call(g, name, subject, args) }),
    ("nvse_sup1", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup1::call(g, ctx, name, subject, args) }),
    ("nvse_dialogue", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_dialogue::call(g, ctx, name, subject, args) }),
    ("nvse_sup3", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup3::call(g, ctx, name, subject, args) }),
    ("nvse_sup6", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup6::call(g, ctx, name, subject, args) }),
    ("nvse_sup5", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup5::call(g, ctx, name, subject, args) }),
    ("nvse_sup7", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup7::call(g, ctx, name, subject, args) }),
    ("nvse_jg_nif", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jg_nif::call(g, ctx, name, subject, args) }),
    ("nvse_sup4", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sup4::call(g, ctx, name, subject, args) }),
    ("nvse_jip5", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip5::call(g, ctx, name, subject, args) }),
    ("nvse_jip6", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip6::call(g, ctx, name, subject, args) }),
    ("nvse_jip7", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip7::call(g, ctx, name, subject, args) }),
    ("nvse_jip8", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip8::call(g, ctx, name, subject, args) }),
    ("nvse_jip9", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip9::call(g, ctx, name, subject, args) }),
    ("nvse_jip10", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip10::call(g, ctx, name, subject, args) }),
    ("nvse_jip14", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip14::call(g, ctx, name, subject, args) }),
    ("nvse_jip11", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip11::call(g, ctx, name, subject, args) }),
    ("nvse_jip13", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip13::call(g, ctx, name, subject, args) }),
    ("nvse_jip12", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip12::call(g, ctx, name, subject, args) }),
    ("nvse_pp", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_pp::call(g, name, subject, args) }),
    ("nvse_lu2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_lu2::call(g, ctx, name, subject, args) }),
    ("nvse_lu3", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_lu3::call(g, ctx, name, subject, args) }),
    ("nvse_showoff5", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_showoff5::call(g, ctx, name, subject, args) }),
    ("nvse_showoff2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_showoff2::call(g, ctx, name, subject, args) }),
    ("nvse_showoff3", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_showoff3::call(g, ctx, name, subject, args) }),
    ("nvse_showoff4", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_showoff4::call(g, ctx, name, subject, args) }),
    ("nvse_anh", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_anh::call(g, ctx, name, subject, args) }),
    ("nvse_itr1", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_itr1::call(g, ctx, name, subject, args) }),
    ("nvse_itr2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_itr2::call(g, ctx, name, subject, args) }),
    ("nvse_knvse", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_knvse::call(g, ctx, name, subject, args) }),
    ("nvse_jippp", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jippp::call(g, ctx, name, subject, args) }),
    ("nvse_vheyes", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_vheyes::call(g, ctx, name, subject, args) }),
    ("nvse_small", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_small::call(g, ctx, name, subject, args) }),
    ("nvse_one111", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_one111::call(g, name, subject, args) }),
    ("nvse_rest", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_rest::call(g, ctx, name, subject, args) }),
    ("nvse_console", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_console::call(g, name, subject, args) }),
    ("nvse_lists", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_lists::call(g, name, subject, args) }),
    ("nvse_leveled", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_leveled::call(g, name, args) }),
    ("mod_files", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::mod_files::call(g, name, args) }),
    ("nvse_proj", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_proj::call(g, name, subject, args) }),
    ("nvse_sound", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_sound::call(g, name, subject, args) }),
    ("nvse_traits", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_traits::call(g, name, args) }),
    ("nvse_anim", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_anim::call(g, name, subject, args) }),
    ("nif_blocks", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nif_blocks::call(g, name, subject, args) }),
    ("nvse_jip2", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip2::call(g, ctx, name, subject, args) }),
    ("anims", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::anims::call_ext(g, name, subject, args) }),
    ("nvse_showoff", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_showoff::call(g, name, subject, args) }),
    ("nvse_hud", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_hud::call(g, name, subject, args) }),
    ("nvse_jip3", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip3::call(g, ctx, name, subject, args) }),
    ("nvse_jip4", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_jip4::call(g, name, subject, args) }),
    ("nvse_gaps", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_gaps::call(g, ctx, name, subject, args) }),
    ("nvse_plugins", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_plugins::call(g, ctx, name, subject, args) }),
    ("script_runner", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::script_runner::call(g, name, args) }),
    // The UI functions, over the menus' tile tree (docs/design/ui-tile-tree.md §5.1);
    // before the `set…` setters below, which would read SetUIFloat as a record field's
    // setter.
    ("ui_functions", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::ui_functions::call(g, name, args) }),
    // The rest of the tile functions (task T9; docs/spec-notes/menu-xml.md §9).
    ("ui_more", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::ui_more::call(g, name, subject, args) }),
    ("nvse_settings", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_settings::call(g, name, args) }),
    ("nvse_tokens", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_tokens::call(g, name, subject, args) }),
    ("nvse_handler_lists", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_handler_lists::call(g, name, args) }),
    ("nvse_debug", |g, ctx, name, on, subject, args| { let _ = (ctx, on, subject); crate::nvse_debug::call(g, name, args) }),
];

thread_local! {
    static NVSE_DISPATCH_CACHE: std::cell::RefCell<std::collections::HashMap<String, usize>> =
        std::cell::RefCell::new(std::collections::HashMap::with_capacity(256));
}

/// Names [`call`]'s own arms answer (below the dispatchers) and that no dispatcher of
/// [`NVSE_DISPATCHERS`] takes, so [`call`] skips the dispatcher walk for them. The
/// [`NVSE_DISPATCH_CACHE`] only remembers a dispatcher that answered, so before this each
/// call of these names asked all 92 dispatchers by name first [observed: 2026-12-12, the
/// script profiler, 244-plugin load order: GetEquippedObject 3.7–4.5 µs × 34–66 calls a
/// frame, GetVariable 4.7–5.1 µs × 13–18, GetModelPath 3 µs × 49 (NS.esp
/// SOAMainSCRIPT), where SetUIFloatAlt, cached to its dispatcher, took 0.9 µs;
/// hypothesis: the walk was most of their time, the arms themselves read a field]. A name
/// may only be listed while no dispatcher answers it (`nvse_dispatch_tests` checks each
/// against every dispatcher); skipping a walk that ends in `None` changes nothing.
const OWN_NAMES: [&str; 12] = [
    "getequippedobject",
    "getvariable",
    "getrefvariable",
    "hasvariable",
    "getstringvariable",
    "getarrayvariable",
    "setvariable",
    "setrefvariable",
    "setstringvariable",
    "getmodelpath",
    "geticonpath",
    "gettexturepath",
];

pub fn call(g: &mut Game, ctx: &RunCtx, name: &str, on: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let subject = on.or(ctx.self_ref);
    // The registry's dispatcher for the name, else the one it last went to; a miss (an
    // argument shape that dispatcher does not take) walks them all, in order.
    let known = registered_dispatcher(name).or_else(|| NVSE_DISPATCH_CACHE.with(|c| c.borrow().get(name).copied()));
    if let Some(idx) = known {
        if let Some(r) = NVSE_DISPATCHERS[idx].1(g, ctx, name, on, subject, args) {
            return Some(r);
        }
    }
    if !OWN_NAMES.contains(&name) {
        for (idx, (_, dispatch)) in NVSE_DISPATCHERS.iter().enumerate() {
            if let Some(r) = dispatch(g, ctx, name, on, subject, args) {
                NVSE_DISPATCH_CACHE.with(|c| {
                    let mut m = c.borrow_mut();
                    if m.len() < 4096 {
                        m.insert(name.to_string(), idx);
                    }
                });
                return Some(r);
            }
        }
    }
    // The item a getter reads: its argument, else the calling reference's base form.
    let item = |g: &Game, k: usize| -> Option<FormId> {
        as_form(args.get(k)).or(subject).map(|f| crate::functions::base_of(g, f).unwrap_or(f))
    };
    // Setters: `Set… value [form]` (SetBaseItemValue: `form value`) change the field the
    // matching getter reads, for the session [documented: their pages; hypothesis: not
    // saved, and only the getters see the change, not combat or the menus].
    if let Some(rest) = name.strip_prefix("set") {
        let get = format!("get{rest}");
        let (value, form_at) = if name == "setbaseitemvalue" { (args.get(1), 0) } else { (args.first(), 1) };
        let f = item(g, form_at).unwrap_or(FormId(0));
        let orig_sig = g.data.sig(g.unclone(f));
        let target = match get.as_str() {
            "getbaseitemvalue" => Some(("DATA", "value")),
            "getweight" if orig_sig == Some(*b"AMMO") => Some(("DAT2", "weight")),
            "getweight" if orig_sig == Some(*b"ALCH") => Some(("DATA", "")),
            "getweight" => Some(("DATA", "weight")),
            "getarmorarmorrating" => Some(("DNAM", "dr")),
            "getarmordt" => Some(("DNAM", "dt")),
            "getammoconsumedpercent" => {
                if orig_sig != Some(*b"AMMO") {
                    return Some(Ok(XVal::Num(0.0)));
                }
                if let Some(v) = value.and_then(|v| v.num().ok()).and_then(|x| field_number(x, F32.0, F32.1)) {
                    g.field_overrides.insert((f, "DAT2/consumed_percentage".into()), XVal::Num(v));
                }
                return Some(Ok(XVal::Num(0.0)));
            }
            // [documented: SetHairLength; SetNPCWeight] the NPC base's LNAM and NAM7.
            "gethairlength" => Some(("LNAM", "")),
            "getnpcweight" => Some(("NAM7", "")),
            // [observed: nvse-setters, SetObjectHealth 123 then GetBaseHealth 123].
            "getobjecthealth" => Some(("DATA", "health")),
            // A creature's attack damage is not set [observed: atk1, SetAttackDamage 50 on
            // VStreetCrBrahmin2 still reads 0, though the page names creatures].
            "getattackdamage" if orig_sig == Some(*b"CREA") => return Some(Ok(XVal::Num(0.0))),
            g2 => weapon_field(g2),
        };
        if let (Some((sub, path)), Some(v)) = (target, value) {
            // `WEAP CRDT critical_damage` is an unsigned 16-bit integer: negative values
            // wrap mod 65536 [observed: 2026-11-23, GSDocMitchellHouse (0x00103DF9),
            // Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9 with the 10 official base
            // masters, clean-room script probe `core_16_set_weapon_crit_damage_edge`:
            // `SetWeaponCritDamage -5` -> `65531.0`; no DLL or source consulted].
            let stored = if name == "setweaponcritdamage" {
                match v {
                    XVal::Num(n) if n.is_finite() => XVal::Num(f64::from(n.trunc() as i64 as u16)),
                    XVal::Num(_) => XVal::Num(0.0),
                    other => other.clone(),
                }
            } else {
                v.clone()
            };
            g.field_overrides.insert((f, format!("{sub}/{path}")), stored.clone());
            g.sync_item_field_override(f, sub, path, &stored);
            return Some(Ok(XVal::Num(0.0)));
        }
        // The flag setters: one bit of DNAM's flags.
        let bit = match name {
            "setweaponisautomatic" => Some(("flags1", 1)),
            "setweaponlongbursts" => Some(("flags2", 11)),
            _ => None,
        };
        if let (Some((path, bit)), Some(v)) = (bit, value) {
            let now = match field(g, f, "DNAM", path) {
                Some(XVal::Num(x)) => x as u64,
                _ => 0,
            };
            let new = if v.truthy() { now | (1 << bit) } else { now & !(1 << bit) };
            g.field_overrides.insert((f, format!("DNAM/{path}")), XVal::Num(new as f64));
            return Some(Ok(XVal::Num(0.0)));
        }
        // [documented: SetName] the base form's name.
        if name == "setname" {
            let text = match value {
                Some(XVal::Str(t)) => t.clone(),
                _ => String::new(),
            };
            g.set_name_override(f, text);
            return Some(Ok(XVal::Num(0.0)));
        }
    }
    if let Some((sub, path)) = weapon_field(name) {
        let w = item(g, 0).unwrap_or(FormId(0));
        // A creature reads 0 [observed: atk1, VStreetCrBrahmin2; the page says it works on
        // creatures].
        if name == "getattackdamage" && g.data.sig(w) == Some(*b"CREA") {
            return Some(Ok(XVal::Num(0.0)));
        }
        let v = field(g, w, sub, path);
        return Some(Ok(match name {
            "getweaponammo" | "getweaponprojectile" | "getweaponcriteffect" => form_of(v),
            // An index into the page's own list, not the record's code [documented:
            // GetWeaponAttackAnimation; observed: nvse-forms, pistol 9, hunting rifle 1].
            "getweaponattackanimation" => XVal::Num(match num_of(v) {
                XVal::Num(c) => attack_animation_index(c as i64),
                _ => 0.0,
            }),
            // The record's DEFAULT (255) reads 0 [observed: nvse-forms]; HandGrip1–6 as 1–6
            // [hypothesis: the page's grip table is not in the export].
            "getweaponhandgrip" => XVal::Num(match num_of(v) {
                XVal::Num(c) if (230.0..=235.0).contains(&c) => c - 229.0,
                _ => 0.0,
            }),
            // None (-1) reads as unsigned [observed: nvse-forms, 4294967295].
            "getweaponresisttype" => match num_of(v) {
                XVal::Num(x) if x < 0.0 => XVal::Num(x + 4_294_967_296.0),
                other => other,
            },
            _ => num_of(v),
        }));
    }
    let v = match name {
        // [documented: GetWeaponIsAutomatic, GetWeaponHasScope, GetWeaponLongBursts] flag
        // bits of DNAM (schema WeaponDNAM: flags1 bit 1 Is Automatic, bit 2 Has Scope;
        // flags2 bit 11 Long Burst).
        "getweaponisautomatic" | "getweaponhasscope" | "getweaponlongbursts" => {
            let w = item(g, 0).unwrap_or(FormId(0));
            let (sub, bit) = match name {
                "getweaponisautomatic" => ("flags1", 1),
                "getweaponhasscope" => ("flags1", 2),
                _ => ("flags2", 11),
            };
            let bits = match field(g, w, "DNAM", sub) {
                Some(XVal::Num(x)) => x as u64,
                _ => 0,
            };
            XVal::Num(f64::from(u8::from(bits & (1 << bit) != 0)))
        }
        // [documented: GetWeight; GetItemValue; GetBaseHealth; GetArmorArmorRating;
        // GetArmorDT] the item's DATA / DNAM fields; ALCH keeps its weight in DATA and
        // its value in ENIT.
        "getweight" | "getitemvalue" | "getbasehealth" | "getarmorarmorrating" | "getarmordt" => {
            let f = item(g, 0).unwrap_or(FormId(0));
            let orig_sig = g.data.sig(g.unclone(f));
            let alch = orig_sig == Some(*b"ALCH");
            // [observed: nvse-forms, Stimpak value 0] an ALCH's value (ENIT) is not what
            // GetItemValue reads.
            if alch && name == "getitemvalue" {
                return Some(Ok(XVal::Num(0.0)));
            }
            let (sub, path) = match (name, alch) {
                ("getweight", true) => ("DATA", ""),
                // AMMO keeps its weight in DAT2 [observed: nvse-forms, 10mm ammo 0.033].
                ("getweight", false) if orig_sig == Some(*b"AMMO") => ("DAT2", "weight"),
                ("getweight", false) => ("DATA", "weight"),
                ("getitemvalue", false) => ("DATA", "value"),
                ("getbasehealth", _) => ("DATA", "health"),
                ("getarmorarmorrating", _) => ("DNAM", "dr"),
                _ => ("DNAM", "dt"),
            };
            num_of(field(g, f, sub, path))
        }
        // [documented: GetAmmoSpeed; GetAmmoConsumedPercent; GetAmmoCasing].
        "getammospeed" | "getammoconsumedpercent" | "getammocasing" => {
            let a = item(g, 0).unwrap_or(FormId(0));
            match name {
                "getammospeed" => num_of(field(g, a, "DATA", "speed")),
                "getammoconsumedpercent" => num_of(field(g, a, "DAT2", "consumed_percentage")),
                _ => form_of(field(g, a, "DAT2", "consumed_ammo")),
            }
        }
        // [documented: GetName] the full name of a form; on a reference always its
        // base's, neither the reference's own FULL nor SetRefName's name; a static
        // without one reads "<no name>" [observed: plugins3, the Goodsprings map marker
        // and the 605 references round the player; gaps4, Doc after SetRefName].
        "getname" => XVal::Str(shown_name(g, as_form(args.first()).or(subject).unwrap_or(FormId(0)))),
        // [documented: GetParentCell] the cell the reference is in.
        "getparentcell" => XVal::Ref(subject.and_then(|r| g.cell_of(r)).map_or(0, |c| c.0)),
        // [documented: GetInventoryObject] the base form of the container's nth kind of
        // item, in FormID order [hypothesis: the order is not documented]; 0 past the end.
        "getinventoryobject" => {
            let c = subject.unwrap_or(FormId(0));
            let n = int_of(args.first(), 0);
            let items: Vec<FormId> = g.world.inventory_mut(c).map(|inv| inv.iter().filter(|(_, k)| *k > 0).map(|(i, _)| i).collect()).unwrap_or_default();
            XVal::Ref(usize::try_from(n).ok().and_then(|n| items.get(n)).map_or(0, |f| f.0))
        }
        // [documented: GetEquippedObject] the item in an equipment slot: 5 the weapon,
        // otherwise the worn item whose biped flags (BMDT) include the slot.
        "getequippedobject" => {
            let a = subject.unwrap_or(FormId(0));
            let slot = int_of(args.first(), -1);
            if slot == 5 {
                XVal::Ref(crate::functions::items::equipped_weapon(g, a).map_or(0, |w| w.0))
            } else {
                let worn = g.world.inventory_mut(a).map(|inv| inv.equipped()).unwrap_or_default();
                // A slot outside 0–31 matches no item, so its fields are not read; each
                // read is `field`'s allocation-free override lookup, then the record's
                // decoded BMDT (`field_override`).
                let hit = if (0..32).contains(&slot) {
                    worn.into_iter().find(|&i| match field(g, i, "BMDT", "biped_flags") {
                        Some(XVal::Num(bits)) => (bits as u64) & (1 << slot) != 0,
                        _ => false,
                    })
                } else {
                    None
                };
                XVal::Ref(hit.map_or(0, |f| f.0))
            }
        }
        // Variables by name of a reference's or a quest's script [documented:
        // GetVariable; SetVariable; HasVariable; GetRefVariable; SetRefVariable;
        // GetStringVariable; SetStringVariable; GetArrayVariable]: the parent is the last
        // argument, else the calling reference.
        "getvariable" | "getrefvariable" | "hasvariable" | "getstringvariable" | "getarrayvariable" | "setvariable" | "setrefvariable" | "setstringvariable" => {
            let setter = name.starts_with("set");
            // Borrowed from the arguments, not copied: one `String` a call less.
            let var: &str = match args.first() {
                Some(XVal::Str(v)) => v.as_str(),
                _ => "",
            };
            let parent = as_form(args.get(if setter { 2 } else { 1 })).or(subject).unwrap_or(FormId(0));
            // AddScriptVariable's variables too (`crate::nvse_jip10`).
            let slot = g.instance_of(parent).and_then(|(key, script)| Some((key, script, g.data.script(script).and_then(|u| u.var_index(var)).or_else(|| g.added_var_index(script, var))?)));
            let Some((key, script, i)) = slot else {
                return Some(Ok(match name {
                    "getstringvariable" => XVal::Str(String::new()),
                    "getrefvariable" => XVal::Ref(0),
                    "getarrayvariable" => XVal::Array(0),
                    _ => XVal::Num(0.0),
                }));
            };
            let now = g.var(key, i);
            match name {
                "hasvariable" => XVal::Num(1.0),
                // A ref variable reads as its form ID's bits taken as a double [observed:
                // nvse-vars, the player gives 9.88131e-323].
                "getvariable" => XVal::Num(match now {
                    fnv_script::vm::Value::Ref(f) => f64::from_bits(u64::from(f)),
                    fnv_script::vm::Value::Num(x) => x,
                }),
                "getrefvariable" => XVal::Ref(now.as_form().unwrap_or(0)),
                "getstringvariable" => XVal::Str(g.ext.text(now.num() as u32).unwrap_or_default().to_string()),
                "getarrayvariable" => XVal::Array(now.num() as u32),
                "setvariable" => {
                    let v = match args.get(1) {
                        Some(XVal::Num(x)) => *x,
                        _ => 0.0,
                    };
                    // Stored as given, an int variable too [observed: nvse-vars, 2.75 reads
                    // back 2.75].
                    g.store_raw(key, Some(script), i, fnv_script::vm::Value::Num(v));
                    XVal::Num(0.0)
                }
                "setrefvariable" => {
                    let v = as_form(args.get(1)).map_or(0, |f| f.0);
                    g.store(key, Some(script), i, fnv_script::vm::Value::Ref(v), "SetRefVariable", false);
                    XVal::Num(0.0)
                }
                _ => {
                    let text = match args.get(1) {
                        Some(XVal::Str(t)) => t.clone(),
                        _ => String::new(),
                    };
                    let id = now.num() as u32;
                    if g.ext.text(id).is_some() {
                        g.ext.set_text(id, text);
                    } else {
                        let id = g.ext.new_string(text);
                        g.store(key, Some(script), i, fnv_script::vm::Value::Num(f64::from(id)), "SetStringVariable", false);
                    }
                    XVal::Num(0.0)
                }
            }
        }
        // [documented: GetScript; IsScripted] the base form's script.
        "getscript" | "isscripted" => {
            let f = item(g, 0).unwrap_or(FormId(0));
            let s = g.base_script(f);
            if name == "getscript" { XVal::Ref(s.map_or(0, |s| s.0)) } else { XVal::Num(f64::from(u8::from(s.is_some()))) }
        }
        // [documented: GetRace; observed: nvse-forms, Doc Mitchell 0042C3, his RNAM though
        // he has a template (not using Traits); tmpl2 (#1057), PrimmNCRTrooper3 answers its
        // "Use Traits" template's race; tmpl3, a placed reference whose Traits come from a
        // leveled list answers the race of the actor the list gave it] the actor's race
        // record, as the character creator or AgeRace changed it.
        "getrace" => {
            // The argument first: `GetRace rF` on a base form [observed: nvse-forms].
            let a = as_form(args.first()).or(subject).unwrap_or(FormId(0));
            // A base form: its Traits template's through NPC records; a chain ending at a
            // list keeps the record's own (actors.md §2.2).
            let own = crate::functions::base_of(g, a)
                .is_none()
                .then(|| match field(g, g.data.base_template_source(a, |d| d.template_traits), "RNAM", "") {
                    Some(XVal::Ref(r)) if r != 0 => Some(FormId(r)),
                    _ => None,
                })
                .flatten();
            XVal::Ref(own.or_else(|| g.actor_race(a)).map_or(0, |r| r.0))
        }
        // [documented: GetNthModName] the plugin's file name at a load-order index.
        "getnthmodname" => XVal::Str(usize::try_from(int_of(args.first(), -1)).ok().and_then(|i| g.data.load_order.get(i).cloned()).unwrap_or_default()),
        "getnumloadedmods" => XVal::Num(g.data.load_order.len() as f64),
        // [documented: GetEquipType; observed: nvse-forms, 10mm pistol 2, leather armor 7,
        // stimpak 11, 10mm ammo 0] the item's ETYP.
        "getequiptype" => {
            let f = item(g, 0).unwrap_or(FormId(0));
            if let Some(d) = g.ingestible_def(f) {
                XVal::Num(if d.equip_type >= 0 { d.equip_type as f64 } else { 0.0 })
            } else {
                num_of(field(g, f, "ETYP", ""))
            }
        }
        // [documented: GetRepairList; GetModelPath; GetIconPath].
        "getrepairlist" => form_of(field(g, item(g, 0).unwrap_or(FormId(0)), "REPL", "")),
        // GetTexturePath: the icon (ICON) [observed: nvse-misc, pistol, stimpak, caps, the
        // Action Boy perk].
        "getmodelpath" | "geticonpath" | "gettexturepath" => {
            let f = item(g, 0).unwrap_or(FormId(0));
            let sub = if name == "getmodelpath" { "MODL" } else { "ICON" };
            match field(g, f, sub, "").or_else(|| field(g, f, sub, "model")) {
                Some(XVal::Str(t)) => XVal::Str(t),
                _ => XVal::Str(String::new()),
            }
        }
        // The actor base form [documented: GetBaseNumFactions; GetBaseNthFaction;
        // GetBaseNthRank; GetHair; GetEyes; GetHairLength; GetHairColor; GetNPCHeight;
        // GetNPCWeight; GetActorBaseFlagsLow/High]: the argument, else the calling
        // reference's base.
        "getbasenumfactions" | "getbasenthfaction" | "getbasenthrank" => {
            let n = int_of(args.first(), 0);
            let a = if name == "getbasenumfactions" { item(g, 0) } else { item(g, 1) }.unwrap_or(FormId(0));
            // Counted from the record's last SNAM back [observed: nvse-actors, Sunny's
            // and Doc's factions]; the Use Factions template's [observed: o5, tmpl3 (#1057)].
            let src = g.data.base_template_source(a, |d| d.template_factions);
            let mut f = g.data.actors.get(&src).map(|d| d.factions.clone()).unwrap_or_default();
            f.reverse();
            let nth = usize::try_from(n).ok().and_then(|n| f.get(n));
            match name {
                "getbasenumfactions" => XVal::Num(f.len() as f64),
                "getbasenthfaction" => XVal::Ref(nth.map_or(0, |x| x.0 .0)),
                _ => XVal::Num(nth.map_or(0.0, |x| f64::from(x.1))),
            }
        }
        "gethair" | "geteyes" => form_of(field(g, item(g, 0).unwrap_or(FormId(0)), if name == "gethair" { "HNAM" } else { "ENAM" }, "")),
        "gethairlength" | "getnpcheight" | "getnpcweight" => {
            let sub = match name {
                "gethairlength" => "LNAM",
                "getnpcheight" => "NAM6",
                _ => "NAM7",
            };
            match num_of(field(g, item(g, 0).unwrap_or(FormId(0)), sub, "")) {
                // A height of 0 in the record reads 1 [observed: nvse-actors, Doc, Sunny
                // and Trudy].
                XVal::Num(x) if name == "getnpcheight" && x == 0.0 => XVal::Num(1.0),
                v => v,
            }
        }
        // `GetHairColor which [npc]`: 1 red, 2 green, 3 blue, 0 all packed as
        // red + green × 256 + blue × 65536 [observed: nvse-actors, Doc 191/183/183 gives
        // 12040127].
        "gethaircolor" => {
            let a = item(g, 1).unwrap_or(FormId(0));
            let c = |k: &str| match field(g, a, "HCLR", k) {
                Some(XVal::Num(x)) => x,
                _ => 0.0,
            };
            XVal::Num(match int_of(args.first(), 0) {
                1 => c("red"),
                2 => c("green"),
                3 => c("blue"),
                _ => c("red") + c("green") * 256.0 + c("blue") * 65536.0,
            })
        }
        // The ACBS flags' low and high 16 bits [documented: GetActorBaseFlagsLow, GetActorBaseFlagsHigh].
        "getactorbaseflagslow" | "getactorbaseflagshigh" => {
            let b = as_form(args.first()).or(subject).map(|f| g.actor_flags_target(f)).unwrap_or(FormId(0));
            let bits = g.actor_base_flags_raw(b);
            XVal::Num(f64::from(if name.ends_with("low") { bits & 0xFFFF } else { bits >> 16 }))
        }
        // AI packages of the reference's base: the "AI Packages" template's list whenever
        // the flag is set, the base's own list beside it unread [documented: GetPackageCount;
        // GetNthPackage; observed: nvse-misc, Doc 9, 0 = 15ED62; tmpl2 (#1057)].
        "getpackagecount" | "getnthpackage" => {
            let b = item(g, usize::MAX).unwrap_or(FormId(0));
            let src = g.data.base_template_source(b, |d| d.template_packages);
            let list = g.data.actors.get(&src).map(|d| d.packages.clone()).unwrap_or_default();
            // AddPackageAt's and RemovePackageAt's list first.
            let list = g.other.package_lists.get(&b).cloned().unwrap_or(list);
            if name == "getpackagecount" {
                XVal::Num(list.len() as f64)
            } else {
                XVal::Ref(usize::try_from(int_of(args.first(), -1)).ok().and_then(|n| list.get(n)).map_or(0, |p| p.0))
            }
        }
        // [documented: GetPackageTargetDistance] the target's count / distance.
        "getpackagetargetdistance" => {
            let p = as_form(args.first()).unwrap_or(FormId(0));
            XVal::Num(g.package_def(&p).and_then(|d| d.target).map_or(0.0, |t| f64::from(t.count_distance)))
        }
        "getcurrentpackage" => XVal::Ref(as_form(args.first()).or(subject).and_then(|a| g.current_package(a)).map_or(0, |p| p.0)),
        // [documented: GetQuestObjectiveCount; GetNthQuestObjective; observed: nvse-misc,
        // VCG02 9 objectives, 0–3 = 10, 5, 20, 30: record order].
        "getquestobjectivecount" | "getnthquestobjective" => {
            let q = g.data.quests.get(&as_form(args.first()).unwrap_or(FormId(0)));
            let order = q.map(|q| q.objective_order.clone()).unwrap_or_default();
            if name == "getquestobjectivecount" {
                XVal::Num(order.len() as f64)
            } else {
                XVal::Num(usize::try_from(int_of(args.get(1), -1)).ok().and_then(|n| order.get(n)).map_or(-1.0, |&i| f64::from(i)))
            }
        }
        // [documented: GetParentCellOwner; GetOwningFactionRequiredRank] the cell's owner
        // and the faction rank a reference's owner needs.
        "getparentcellowner" => XVal::Ref(subject.and_then(|r| g.cell_of(r)).and_then(|c| g.cell_ownership(c)).map_or(0, |o| o.owner.0)),
        "getowningfactionrequiredrank" => XVal::Num(subject.and_then(|r| g.owner_rank(r)).map_or(0.0, f64::from)),
        // `GetBipedModelPath which [form]`: 0 male biped (MODL), 1 female biped (MOD3),
        // 2 male ground (MOD2), 3 female ground (MOD4), 4 male biped icon (ICON)
        // [observed: nvse-misc, leather armor; observed:
        // w6d13_44_model_icon_texture_scope_and_biped_paths_all, bm(l0=32,l4=63,...)].
        "getbipedmodelpath" => {
            let f = item(g, 1).unwrap_or(FormId(0));
            let sub = match int_of(args.first(), -1) {
                0 => "MODL",
                1 => "MOD3",
                2 => "MOD2",
                3 => "MOD4",
                4 => "ICON",
                _ => "",
            };
            match field(g, f, sub, "").or_else(|| field(g, f, sub, "model")) {
                Some(XVal::Str(t)) => XVal::Str(t),
                _ => XVal::Str(String::new()),
            }
        }
        // [documented: GetNumRanks; GetNthFactionRankName] a faction's ranks.
        "getnumranks" => XVal::Num(g.data.faction_ranks(as_form(args.first()).unwrap_or(FormId(0))).len() as f64),
        // [documented: GetFactionRankNames; GetFactionRankFemaleNames; observed:
        // nvse-actors, BoS 8 names, [0] "Squire"] the titles as an array.
        "getfactionranknames" | "getfactionrankfemalenames" => {
            let ranks = g.data.faction_ranks(as_form(args.first()).unwrap_or(FormId(0)));
            let female = name.contains("female");
            let entries = ranks.into_iter().enumerate().map(|(i, r)| (fnv_script::vm::XKey::Num(i as f64), XVal::Str(if female { r.1 } else { r.0 }))).collect();
            XVal::Array(g.ext.new_array(fnv_script::vm::ArrayKind::List, entries))
        }
        "getnthfactionrankname" => {
            let ranks = g.data.faction_ranks(as_form(args.first()).unwrap_or(FormId(0)));
            let f = as_form(args.first()).unwrap_or(FormId(0));
            let i = usize::try_from(int_of(args.get(1), -1)).ok();
            let r = i.and_then(|i| ranks.get(i));
            let female = args.get(2).is_some_and(XVal::truthy);
            // SetNthFactionRankNameEx's title first.
            match i.and_then(|i| g.other.ranks.get(&(f, i, female))) {
                Some(t) => XVal::Str(t.clone()),
                None => XVal::Str(r.map(|r| if female { r.1.clone() } else { r.0.clone() }).unwrap_or_default()),
            }
        }
        // Form lists [documented: ListGetNthForm; ListGetFormIndex; ListAddForm;
        // ListRemoveForm; ListRemoveNthForm; ListClear]. The changes last for the session:
        // "Forms added to a list with this function will not persist across savegames"
        // [documented: ListAddForm].
        "listgetnthform" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            let n = int_of(args.get(1), 0);
            let m = crate::functions::list_members(g, l);
            XVal::Ref(usize::try_from(n).ok().and_then(|n| m.get(n)).map_or(0, |f| f.0))
        }
        "listgetformindex" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            let f = as_form(args.get(1));
            let m = crate::functions::list_members(g, l);
            XVal::Num(f.and_then(|f| m.iter().position(|&x| x == f)).map_or(-1.0, |i| i as f64))
        }
        "listaddform" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            let Some(f) = as_form(args.get(1)) else { return Some(Ok(XVal::Num(-1.0))) };
            let at = int_of(args.get(2), -2);
            let dupes = args.get(3).is_some_and(XVal::truthy);
            let list = g.edited_list(l);
            if dupes && list.contains(&f) {
                return Some(Ok(XVal::Num(-1.0)));
            }
            // -2 or past the end: at the end [documented]; another negative index fails
            // [hypothesis].
            let i = match usize::try_from(at) {
                Ok(i) if i <= list.len() => i,
                _ if at == -2 => list.len(),
                Ok(_) => list.len(),
                Err(_) => return Some(Ok(XVal::Num(-1.0))),
            };
            list.insert(i, f);
            XVal::Num(i as f64)
        }
        "listremoveform" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            let f = as_form(args.get(1));
            let list = g.edited_list(l);
            match f.and_then(|f| list.iter().position(|&x| x == f)) {
                Some(i) => {
                    list.remove(i);
                    XVal::Num(i as f64)
                }
                None => XVal::Num(-1.0),
            }
        }
        // Negative indices (-1, -2) remove an entry and return a non-zero form on
        // non-empty lists (and 0 on empty/OOB) [observed:
        // `w6d11_03_listremove_and_listremoventh_edges`,
        // `nth(n1=1,c2=2,m1=1,c3=1,m2=1,c4=2)|big=1,clr=0,emp=1,bad=0`]. Removing the
        // last element (for both omitted and negative indices) is [hypothesis]
        // (`w6d11_03` checks non-zero return and decremented counts, not position).
        "listremoventhform" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            let list = g.edited_list(l);
            let n = int_of(args.get(1), -1);
            let idx = if n < 0 {
                list.len().checked_sub(1)
            } else {
                usize::try_from(n).ok().filter(|&n| n < list.len())
            };
            match idx {
                Some(n) => XVal::Ref(list.remove(n).0),
                None => XVal::Ref(0),
            }
        }
        "listclear" => {
            let l = as_form(args.first()).unwrap_or(FormId(0));
            g.edited_list(l).clear();
            XVal::Num(0.0)
        }
        _ => return None,
    };
    Some(Ok(v))
}

/// GetWeaponAttackAnimation's index of a WEAP DNAM attack-animation code [documented:
/// GetWeaponAttackAnimation's list; the codes are the schema's, WeaponDNAM].
fn attack_animation_index(code: i64) -> f64 {
    let order: [i64; 23] = [255, 38, 44, 50, 56, 62, 68, 26, 74, 32, 80, 86, 114, 120, 126, 132, 138, 102, 108, 144, 150, 156, 162];
    order.iter().position(|&c| c == code).map_or(0.0, |i| i as f64)
}

/// GetName's name of a form (module notes at its arm): the base's full name, as set
/// names change it; "<no name>" for a static without one; empty otherwise.
pub(crate) fn shown_name(g: &Game, f: FormId) -> String {
    let named = |x: FormId| g.renamed(x).map(str::to_string).or_else(|| g.data.full_names.get(&g.unclone(x)).cloned());
    let b = crate::functions::base_of(g, f).filter(|&b| b != f).unwrap_or(f);
    named(b).or_else(|| (g.data.sig(b) == Some(*b"STAT")).then(|| "<no name>".to_string())).unwrap_or_default()
}

impl Game<'_> {
    /// The name a script gave `form` (SetName, SetNameEx, SetFullNameAlt, LNSetName: the
    /// session's) or a save baked in, which GetName reads before the record's FULL
    /// ([`shown_name`]). `None`: the record's name stands.
    pub fn renamed(&self, form: FormId) -> Option<&str> {
        self.name_overrides.get(&form).or_else(|| self.forms.saved_names.get(&form)).map(String::as_str)
    }

    /// Sets the session's name of `form` (SetName and its family).
    pub(crate) fn set_name_override(&mut self, form: FormId, name: String) {
        self.name_overrides.insert(form, name);
        self.names_changed();
    }

    /// Notes a change to the set names (`name_overrides` or `forms.saved_names`) for
    /// [`Game::sync_world_names`].
    pub(crate) fn names_changed(&mut self) {
        self.names_stamp += 1;
    }

    /// Gives the world a copy of [`Game::renamed`]'s names when it does not hold the
    /// latest (`fnv_sim::World::renamed`): the menus read names from the world (#7305).
    /// Each frame runs it; a caller that builds a menu right after a script renamed
    /// something may run it first.
    pub fn sync_world_names(&mut self) {
        if self.world.renamed_stamp() == self.names_stamp {
            return;
        }
        let mut names = self.forms.saved_names.clone();
        names.extend(self.name_overrides.iter().map(|(&f, n)| (f, n.clone())));
        self.world.set_renamed(self.names_stamp, std::sync::Arc::new(names));
    }
}

#[cfg(test)]
#[path = "w6d11_listremoventh_tests.rs"]
mod w6d11_listremoventh_tests;

#[cfg(test)]
#[path = "nvse_dispatch_tests.rs"]
mod dispatch_tests;

#[cfg(test)]
mod sight_fov_tests {
    use super::*;
    use crate::data::GameData;
    use crate::game::{Game, GameConfig};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + data.len());
        out.extend_from_slice(sig);
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    fn record(sig: &[u8; 4], fid: u32, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(24 + body.len());
        out.extend_from_slice(sig);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&fid.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn grup(label: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(24 + body.len());
        out.extend_from_slice(b"GRUP");
        out.extend_from_slice(&((24 + body.len()) as u32).to_le_bytes());
        out.extend_from_slice(label);
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn get_and_set_sight_fov_override_weap_dnam_and_ignore_non_weapons() {
        const WEAP_ID: u32 = 0x0001_0001;
        const MISC_ID: u32 = 0x0001_0002;
        let mut dnam = vec![0u8; 204];
        // WEAP DNAM sight_fov sits at offset 28 (f32) in the FNV schema.
        dnam[28..32].copy_from_slice(&45.0f32.to_le_bytes());
        let mut weap_body = Vec::new();
        weap_body.extend(sub(b"EDID", b"SyntheticRifle\0"));
        weap_body.extend(sub(b"DNAM", &dnam));
        let misc_body = sub(b"EDID", b"SyntheticMisc\0");

        let mut raw = Vec::new();
        raw.extend(record(b"TES4", 0, &sub(b"HEDR", &[0u8; 12])));
        raw.extend(grup(b"WEAP", &record(b"WEAP", WEAP_ID, &weap_body)));
        raw.extend(grup(b"MISC", &record(b"MISC", MISC_ID, &misc_body)));

        let plugin = Plugin::parse(&raw, "SyntheticTest.esp".into()).unwrap();
        let plugins = [plugin];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
        let world = World::new(&forms, &refs, SimConfig::default());
        let mut g = Game::new(&data, world, GameConfig::default());
        let ctx = RunCtx::default();

        assert_eq!(g.weapon_sight_fov_override(FormId(WEAP_ID)), None);
        assert_eq!(g.weapon_sight_fov_override(FormId(MISC_ID)), None);

        let before = call(&mut g, &ctx, "getsightfov", None, &[XVal::Ref(WEAP_ID)]);
        assert_eq!(before, Some(Ok(XVal::Num(45.0))));

        let _ = call(&mut g, &ctx, "setsightfov", None, &[XVal::Num(72.5), XVal::Ref(WEAP_ID)]);
        assert_eq!(g.weapon_sight_fov_override(FormId(WEAP_ID)), Some(72.5));
        assert_eq!(call(&mut g, &ctx, "getsightfov", None, &[XVal::Ref(WEAP_ID)]), Some(Ok(XVal::Num(72.5))));
        assert_eq!(call(&mut g, &ctx, "getweaponsightfov", None, &[XVal::Ref(WEAP_ID)]), Some(Ok(XVal::Num(72.5))));
        assert_eq!(g.weapon_sight_fov_override(FormId(MISC_ID)), None);
    }
}
